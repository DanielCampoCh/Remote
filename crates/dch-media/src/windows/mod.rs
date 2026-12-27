//! Desktop Duplication → NV12 en GPU → H.264. Aquí se concentra el código `unsafe` del crate:
//! llamadas COM cuyos punteros de salida pertenecen a variables locales vivas.
#![allow(unsafe_code)]
mod encoder;
#[cfg(feature = "diagnostico")]
pub mod pattern;
pub mod screens;
pub mod station;

use std::{
    mem::ManuallyDrop,
    time::{Duration, Instant},
};

use dch_proto::ScreenIssue;
use tokio::sync::mpsc::Sender;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        Media::{MediaFoundation::*, *},
        System::Com::*,
        UI::HiDpi::*,
    },
    core::{Interface, Result},
};

use crate::{Area, CaptureOptions, Choice, Pace, ScreenEvent, SharedArea, cursor, fit, nv12};
use encoder::{Encoder, Picture};

/// Tras el último cambio se repite la imagen unas veces: el texto quieto gana nitidez.
const REFINE: u32 = 6;
const REFINE_EVERY: Duration = Duration::from_millis(80);
const RETRY: Duration = Duration::from_millis(400);
/// Si el codificador no entrega un fotograma en este plazo, se reconstruye.
const ENCODER_TIMEOUT: Duration = Duration::from_secs(2);
/// Sin tarjeta gráfica todo recae en el procesador: no se envía más que 1080p.
const CPU_MAX: (u32, u32) = (1920, 1080);

enum Stop {
    /// El receptor se fue o se pidió parar.
    Done,
    /// Se eligió otro monitor.
    Switch,
    Issue(ScreenIssue, String),
}
impl From<windows::core::Error> for Stop {
    fn from(e: windows::core::Error) -> Self {
        let protected = [E_ACCESSDENIED, DXGI_ERROR_ACCESS_LOST];
        let issue = if protected.contains(&e.code()) {
            ScreenIssue::Protected
        } else {
            ScreenIssue::Failed
        };
        Self::Issue(issue, e.to_string())
    }
}

pub fn run(
    o: CaptureOptions,
    out: &Sender<ScreenEvent>,
    pace: &Pace,
    area: &SharedArea,
    choice: &Choice,
) {
    // SAFETY: inicialización por hilo, emparejada con su cierre al final de esta función.
    let started = unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        timeBeginPeriod(1);
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().is_ok()
            && MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok()
    };
    let mut told = None;
    let mut failures = 0u32;
    while started && !pace.stopped() {
        let Err(stop) = capture(&o, out, pace, area, choice, &mut told);
        area.set(None);
        let (issue, why) = match stop {
            Stop::Issue(i, w) => (i, w),
            Stop::Switch => continue,
            Stop::Done => break,
        };
        // Un cambio de escritorio o de resolución también da ACCESS_LOST y se arregla al
        // instante: solo se avisa si el segundo intento también falla.
        failures = if told.is_none() { failures + 1 } else { 0 };
        if failures >= 2 {
            tracing::info!("sin imagen ({issue:?}): {why}");
            told = Some(issue);
            failures = 0;
            if out.blocking_send(ScreenEvent::Unavailable(issue)).is_err() {
                break;
            }
        }
        std::thread::sleep(if told.is_some() { RETRY } else { RETRY / 8 });
    }
    if !started {
        let _ = out.blocking_send(ScreenEvent::Unavailable(ScreenIssue::Unsupported));
    }
    // SAFETY: todos los objetos COM de `capture` ya se liberaron.
    unsafe {
        let _ = MFShutdown();
        CoUninitialize();
        timeEndPeriod(1);
    }
}

fn find(name: Option<&str>) -> Result<(IDXGIAdapter1, IDXGIOutput1, DXGI_OUTPUT_DESC)> {
    // SAFETY: llamadas DXGI sin punteros propios.
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1()?;
        for a in (0..).map_while(|i| f.EnumAdapters1(i).ok()) {
            for out in (0..).map_while(|i| a.EnumOutputs(i).ok()) {
                let d = out.GetDesc()?;
                let r = d.DesktopCoordinates;
                let wanted = match name {
                    Some(n) => screens::text(&d.DeviceName) == n,
                    None => r.left == 0 && r.top == 0,
                };
                if d.AttachedToDesktop.as_bool() && wanted {
                    return Ok((a, out.cast()?, d));
                }
            }
        }
    }
    Err(DXGI_ERROR_NOT_FOUND.into())
}

/// Conversión con las funciones de vídeo de la tarjeta.
struct Gpu {
    video: ID3D11VideoContext,
    processor: ID3D11VideoProcessor,
    stream: [D3D11_VIDEO_PROCESSOR_STREAM; 1],
    targets: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    next: usize,
}
impl Drop for Gpu {
    fn drop(&mut self) {
        for s in &mut self.stream {
            // SAFETY: se suelta una sola vez; el campo no vuelve a usarse.
            unsafe { ManuallyDrop::drop(&mut s.pInputSurface) }
        }
    }
}

fn texture(dev: &ID3D11Device, (w, h): (u32, u32), format: DXGI_FORMAT) -> Result<ID3D11Texture2D> {
    let d = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    create(dev, &d)
}

fn create(dev: &ID3D11Device, d: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
    let mut t = None;
    // SAFETY: descriptor y salida locales.
    unsafe { dev.CreateTexture2D(d, None, Some(&mut t))? };
    t.ok_or_else(|| E_FAIL.into())
}

impl Gpu {
    fn new(
        dev: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        source: &ID3D11Texture2D,
        from: (u32, u32),
        to: (u32, u32),
        fps: u32,
    ) -> Result<Self> {
        // SAFETY: descriptores locales y texturas creadas por este mismo dispositivo.
        unsafe {
            let (vd, video): (ID3D11VideoDevice, ID3D11VideoContext) = (dev.cast()?, ctx.cast()?);
            let rate = DXGI_RATIONAL {
                Numerator: fps,
                Denominator: 1,
            };
            let en = vd.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                InputWidth: from.0,
                InputHeight: from.1,
                OutputFrameRate: rate,
                OutputWidth: to.0,
                OutputHeight: to.1,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            })?;
            let processor = vd.CreateVideoProcessor(&en, 0)?;
            // RGB completo → BT.709 limitado. Sin esto el receptor muestra un contraste falso
            // (docs/07-pruebas-tecnicas.md).
            let rgb = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
            let bt709 = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: 1 << 2 | 1 << 4,
            };
            video.VideoProcessorSetStreamColorSpace(&processor, 0, &rgb);
            video.VideoProcessorSetOutputColorSpace(&processor, &bt709);
            let mut input = None;
            let d = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            vd.CreateVideoProcessorInputView(source, &en, &d, Some(&mut input))?;
            let mut targets = vec![];
            for _ in 0..3 {
                let t = texture(dev, to, DXGI_FORMAT_NV12)?;
                let d = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                };
                let mut v = None;
                vd.CreateVideoProcessorOutputView(&t, &en, &d, Some(&mut v))?;
                targets.push((t, v.ok_or(E_FAIL)?));
            }
            let stream = [D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(input),
                ..Default::default()
            }];
            Ok(Self {
                video,
                processor,
                stream,
                targets,
                next: 0,
            })
        }
    }

    fn convert(&mut self) -> Result<&ID3D11Texture2D> {
        self.next = (self.next + 1) % self.targets.len();
        let (t, v) = self.targets.get(self.next).ok_or(E_FAIL)?;
        // SAFETY: vistas del mismo dispositivo, vivas en `self`.
        unsafe {
            self.video
                .VideoProcessorBlt(&self.processor, v, 0, &self.stream)?
        };
        Ok(t)
    }
}

/// Conversión con el procesador.
struct Cpu {
    ctx: ID3D11DeviceContext,
    source: ID3D11Texture2D,
    /// Copia que el procesador puede leer.
    readable: ID3D11Texture2D,
    from: (u32, u32),
    to: (u32, u32),
    out: Vec<u8>,
}
impl Cpu {
    fn new(
        dev: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        source: &ID3D11Texture2D,
        from: (u32, u32),
        to: (u32, u32),
    ) -> Result<Self> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: salida local.
        unsafe { source.GetDesc(&mut d) };
        d.Usage = D3D11_USAGE_STAGING;
        d.BindFlags = 0;
        d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        Ok(Self {
            ctx: ctx.clone(),
            source: source.clone(),
            readable: create(dev, &d)?,
            from,
            to,
            out: vec![0; nv12::size(to)],
        })
    }

    fn convert(&mut self) -> Result<&[u8]> {
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: `Map` deja legibles `RowPitch` bytes por fila hasta `Unmap`, y de la última solo
        // se cuentan los píxeles. La porción no sale de este bloque.
        unsafe {
            self.ctx.CopyResource(&self.readable, &self.source);
            self.ctx
                .Map(&self.readable, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let pitch = m.RowPitch as usize;
            let n = pitch * (self.from.1 as usize - 1) + self.from.0 as usize * 4;
            let src = std::slice::from_raw_parts(m.pData.cast::<u8>(), n);
            nv12::convert(src, pitch, self.from, self.to, &mut self.out);
            self.ctx.Unmap(&self.readable, 0);
        }
        Ok(&self.out)
    }
}

enum Converter {
    Gpu(Gpu),
    Cpu(Cpu),
}
impl Converter {
    fn convert(&mut self) -> Result<Picture<'_>> {
        Ok(match self {
            Self::Gpu(c) => Picture::Gpu(c.convert()?),
            Self::Cpu(c) => Picture::Cpu(c.convert()?),
        })
    }
}

/// Sin funciones de vídeo no hay conversión en la tarjeta, pero sí se puede capturar.
fn device(adapter: &IDXGIAdapter1, video: bool) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut dev, mut ctx) = (None, None);
    let mut flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    if video {
        flags |= D3D11_CREATE_DEVICE_VIDEO_SUPPORT
    }
    // SAFETY: salidas locales; el adaptador sigue vivo. El codificador usa el dispositivo desde
    // sus propios hilos, por eso se protege.
    unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )?;
        let (dev, ctx) = (dev.ok_or(E_FAIL)?, ctx.ok_or(E_FAIL)?);
        let _ = dev
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true);
        Ok((dev, ctx))
    }
}

fn pointer(p: &DXGI_OUTDUPL_POINTER_POSITION, hot: POINT, a: &Area) -> ScreenEvent {
    // Windows da la esquina de la imagen; interesa el punto activo.
    let scale = |v: i32, n: i32| (v.clamp(0, n - 1) as i64 * 65535 / (n - 1).max(1) as i64) as u16;
    ScreenEvent::Pointer {
        x: scale(p.Position.x + hot.x, a.width),
        y: scale(p.Position.y + hot.y, a.height),
        visible: p.Visible.as_bool(),
    }
}

fn capture(
    o: &CaptureOptions,
    out: &Sender<ScreenEvent>,
    pace: &Pace,
    shared: &SharedArea,
    choice: &Choice,
    told: &mut Option<ScreenIssue>,
) -> std::result::Result<std::convert::Infallible, Stop> {
    if o.protected {
        station::follow_input_desktop();
    }
    let mut wanted = choice.get();
    let found = match (find(wanted.as_deref()), &wanted) {
        (Err(e), Some(_)) if e.code() == DXGI_ERROR_NOT_FOUND => {
            // Se desconectó el monitor elegido: se vuelve al principal.
            choice.set(None);
            wanted = None;
            find(None)
        }
        (r, _) => r,
    };
    let (adapter, output, desc) = found?;
    let r = desc.DesktopCoordinates;
    let area = Area {
        left: r.left,
        top: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    };
    if ![DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED].contains(&desc.Rotation) {
        return Err(Stop::Issue(
            ScreenIssue::Unsupported,
            "monitor girado".into(),
        ));
    }
    let size = (area.width as u32, area.height as u32);
    let mut to = fit(size.0, size.1, o.max_width, o.max_height);
    let (dev, ctx) = match device(&adapter, !o.software) {
        Err(e) if !o.software => {
            tracing::info!("la tarjeta gráfica no admite vídeo: {e}");
            device(&adapter, false)?
        }
        r => r?,
    };
    // SAFETY: dispositivo y salida del mismo adaptador.
    let dup = unsafe { output.DuplicateOutput(&dev)? };
    let desktop = texture(&dev, size, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    // Se prueba con una conversión: hay controladores que solo fallan al usarla.
    let gpu = if o.software {
        None
    } else {
        Gpu::new(&dev, &ctx, &desktop, size, to, o.max_fps)
            .and_then(|mut c| c.convert().map(drop).map(|()| c))
            .inspect_err(|e| tracing::info!("sin conversión de vídeo en la tarjeta: {e}"))
            .ok()
    };
    let hardware = gpu.is_some();
    let mut converter = match gpu {
        Some(c) => Converter::Gpu(c),
        None => {
            to = fit(
                size.0,
                size.1,
                o.max_width.min(CPU_MAX.0),
                o.max_height.min(CPU_MAX.1),
            );
            Converter::Cpu(Cpu::new(&dev, &ctx, &desktop, size, to)?)
        }
    };
    let scale = (to.0 as u64 * to.1 as u64 * 100 / (1920 * 1080)).clamp(40, 300);
    let bitrate = (o.bitrate_1080p as u64 * scale / 100) as u32;
    let mut enc = Encoder::open(&dev, hardware, to, o.max_fps, bitrate)?;
    tracing::info!("capturando {size:?} como {to:?} con {}", enc.name);
    shared.set(Some(area));
    pace.request_key();

    let period = Duration::from_secs(1) / enc.max_fps.min(o.max_fps).max(1);
    let (mut due, mut changed_at) = (Instant::now(), Instant::now());
    let (mut have, mut dirty, mut refine) = (false, false, 0);
    let mut hot = POINT::default();
    // Fotograma dentro del codificador: cuándo se capturó y cuándo se entregó.
    let mut inside: Option<(Instant, Instant)> = None;
    let send = |e| out.blocking_send(e).map_err(|_| Stop::Done);
    loop {
        if pace.stopped() || out.is_closed() {
            return Err(Stop::Done);
        }
        if choice.get() != wanted {
            return Err(Stop::Switch);
        }
        // 1. Lo que ya esté codificado.
        while let Some((key, data)) = enc.poll()? {
            let at = inside.take().map_or_else(Instant::now, |(t, _)| t);
            let seq = pace.next_seq();
            *told = None;
            send(ScreenEvent::Frame {
                seq,
                key,
                width: to.0 as u16,
                height: to.1 as u16,
                data,
                at,
            })?;
        }
        if inside.is_some_and(|(_, t)| t.elapsed() > ENCODER_TIMEOUT) {
            return Err(Stop::Issue(
                ScreenIssue::Failed,
                "el codificador no responde".into(),
            ));
        }
        // 2. Cambios de pantalla y de cursor.
        let now = Instant::now();
        let wait = if inside.is_some() || (dirty && !pace.ready()) {
            1
        } else if dirty {
            due.saturating_duration_since(now).as_millis().min(20) as u32
        } else {
            20
        };
        let (mut info, mut res) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
        // SAFETY: salidas locales; cada adquisición correcta se libera antes de la siguiente.
        unsafe {
            match dup.AcquireNextFrame(wait, &mut info, &mut res) {
                Ok(()) => {
                    if info.PointerShapeBufferSize > 0 {
                        let mut raw = vec![0u8; info.PointerShapeBufferSize as usize];
                        let (mut n, mut s) = (0, DXGI_OUTDUPL_POINTER_SHAPE_INFO::default());
                        dup.GetFramePointerShape(
                            raw.len() as u32,
                            raw.as_mut_ptr().cast(),
                            &mut n,
                            &mut s,
                        )?;
                        hot = s.HotSpot;
                        let kind = match s.Type {
                            1 => cursor::Kind::Monochrome,
                            2 => cursor::Kind::Color,
                            _ => cursor::Kind::MaskedColor,
                        };
                        if let Some(c) =
                            cursor::convert(kind, s.Width, s.Height, s.Pitch, (hot.x, hot.y), &raw)
                        {
                            send(ScreenEvent::Cursor(c))?;
                        }
                    }
                    if info.LastMouseUpdateTime != 0 {
                        send(pointer(&info.PointerPosition, hot, &area))?;
                    }
                    if info.LastPresentTime != 0
                        && let Some(res) = res
                    {
                        ctx.CopyResource(&desktop, &res.cast::<ID3D11Texture2D>()?);
                        (have, dirty, refine) = (true, true, REFINE);
                        changed_at = Instant::now();
                    }
                    dup.ReleaseFrame()?;
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                Err(e) => return Err(e.into()),
            }
        }
        // 3. Un fotograma nuevo, solo si hay motivo, sitio y es su turno.
        let now = Instant::now();
        let settle = refine > 0 && now.duration_since(changed_at) >= REFINE_EVERY;
        if have
            && (dirty || settle || pace.key_requested())
            && inside.is_none()
            && now >= due
            && pace.ready()
            && enc.accepts()?
        {
            if !dirty {
                refine -= u32::from(refine > 0);
                changed_at = now;
            }
            let key = pace.take_key();
            enc.push(converter.convert()?, key)?;
            // SAFETY: contexto del propio dispositivo.
            unsafe { ctx.Flush() };
            inside = Some((now, now));
            dirty = false;
            due = (due + period).max(now);
        }
    }
}
