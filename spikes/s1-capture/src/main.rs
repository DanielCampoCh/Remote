//! S1: captura (Desktop Duplication) -> NV12 en GPU -> H.264 (Media Foundation).
//! Uso: s1-capture <desktop|synthetic> <hw|sw> <fps> <segundos> [salida.bin]
//! En modo `desktop` lo codificado se descarta: nunca se guarda la pantalla real.
use std::{collections::HashMap, io::Write, mem::ManuallyDrop, time::{Duration, Instant}};
use anyhow::{Context, Result, bail, ensure};
use windows::{core::*, Win32::{
    Foundation::*, Graphics::{Direct3D::*, Direct3D11::*, Dxgi::{Common::*, *}},
    Media::{*, MediaFoundation::*}, System::{Com::*, Variant::VARIANT}, UI::HiDpi::*,
}};

fn pct(v: &mut [f64], p: f64) -> f64 { if v.is_empty() { return f64::NAN } v.sort_by(f64::total_cmp); v[((v.len() - 1) as f64 * p) as usize] }
fn show(name: &str, v: &mut [f64]) { println!("{name}: n={} p50={:.2} p95={:.2} p99={:.2} max={:.2} ms", v.len(), pct(v, 0.5), pct(v, 0.95), pct(v, 0.99), pct(v, 1.0)); }
fn pack(a: u32, b: u32) -> u64 { ((a as u64) << 32) | b as u64 }

struct Encoder { mft: IMFTransform, events: Option<IMFMediaEventGenerator>, need: u32, name: String }

unsafe fn media_type(sub: &GUID, w: u32, h: u32, fps: u32) -> Result<IMFMediaType> { unsafe {
    let t = MFCreateMediaType()?;
    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    t.SetGUID(&MF_MT_SUBTYPE, sub)?;
    t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
    t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
    t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
    Ok(t)
}}

impl Encoder {
    unsafe fn open(hw: bool, dev: &ID3D11Device, w: u32, h: u32, fps: u32) -> Result<Self> { unsafe {
        let out = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
        let flags = if hw { MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER } else { MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER };
        let (mut list, mut n) = (std::ptr::null_mut(), 0u32);
        MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, None, Some(&out), &mut list, &mut n)?;
        let acts: Vec<_> = (0..n as usize).filter_map(|i| std::ptr::read(list.add(i))).collect();
        CoTaskMemFree(Some(list as _));
        let mut last = anyhow::anyhow!("no hay codificadores");
        for a in acts {
            let (mut p, mut l) = (PWSTR::null(), 0);
            a.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut p, &mut l)?;
            let name = p.to_string()?; CoTaskMemFree(Some(p.0 as _));
            println!("codificador encontrado: {name}");
            match Self::configure(&a, hw, dev, w, h, fps, name) { Ok(e) => return Ok(e), Err(e) => { println!("  descartado: {e:#}"); last = e } }
        }
        Err(last)
    }}

    unsafe fn configure(a: &IMFActivate, hw: bool, dev: &ID3D11Device, w: u32, h: u32, fps: u32, name: String) -> Result<Self> { unsafe {
        let mft: IMFTransform = a.ActivateObject().context("activar")?;
        let mut events = None;
        if hw {
            mft.GetAttributes()?.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1).context("async")?;
            events = Some(mft.cast::<IMFMediaEventGenerator>()?);
            let (mut token, mut mgr) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
            let mgr = mgr.unwrap();
            mgr.ResetDevice(dev, token)?;
            mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize).context("d3d manager")?;
        }
        let api: ICodecAPI = mft.cast()?;
        let bitrate = 8_000_000u32;
        for (g, v, n) in [
            (&CODECAPI_AVEncCommonRateControlMode, VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32), "CBR"),
            (&CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(bitrate), "bitrate"),
            (&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32), "sin B"),
            (&CODECAPI_AVEncMPVGOPSize, VARIANT::from(fps * 60), "GOP"),
            (&CODECAPI_AVLowLatencyMode, VARIANT::from(true), "baja latencia"),
        ] { if let Err(e) = api.SetValue(g, &v) { println!("  opcion no admitida: {n} ({:#x})", e.code().0) } }
        let o = media_type(&MFVideoFormat_H264, w, h, fps)?;
        o.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
        o.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
        mft.SetOutputType(0, &o, 0).context("tipo de salida")?;
        mft.SetInputType(0, &media_type(&MFVideoFormat_NV12, w, h, fps)?, 0).context("tipo de entrada")?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        Ok(Self { mft, events, need: 0, name })
    }}

    /// Extrae una salida: (marca de tiempo, fotograma clave, datos).
    unsafe fn pull(&self) -> Result<Option<(i64, bool, Vec<u8>)>> { unsafe {
        let info = self.mft.GetOutputStreamInfo(0)?;
        let mut sample = None;
        if info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) == 0 {
            let s = MFCreateSample()?; s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1 << 22))?)?; sample = Some(s);
        }
        let mut b = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(sample), ..Default::default() }];
        let mut st = 0;
        let r = self.mft.ProcessOutput(0, &mut b, &mut st);
        let s = ManuallyDrop::take(&mut b[0].pSample);
        ManuallyDrop::drop(&mut b[0].pEvents);
        match r {
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => { let t = self.mft.GetOutputAvailableType(0, 0)?; self.mft.SetOutputType(0, &t, 0)?; return Ok(None) }
            r => r?,
        }
        let s = s.context("salida vacia")?;
        let buf = s.ConvertToContiguousBuffer()?;
        let (mut p, mut n) = (std::ptr::null_mut(), 0);
        buf.Lock(&mut p, None, Some(&mut n))?;
        let data = std::slice::from_raw_parts(p, n as usize).to_vec();
        buf.Unlock()?;
        Ok(Some((s.GetSampleTime()?, s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0, data)))
    }}

    unsafe fn poll(&mut self) -> Result<Option<(i64, bool, Vec<u8>)>> { unsafe {
        let Some(ev) = self.events.clone() else { return self.pull() };
        loop {
            match ev.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                Ok(e) => { let t = e.GetType()? as i32;
                    if t == METransformNeedInput.0 { self.need += 1 }
                    else if t == METransformHaveOutput.0 { if let Some(o) = self.pull()? { return Ok(Some(o)) } } }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(None),
                Err(e) => return Err(e.into()),
            }
        }
    }}
}

fn main() -> Result<()> { unsafe {
    let a: Vec<String> = std::env::args().collect();
    ensure!(a.len() >= 5, "uso: s1-capture <desktop|synthetic> <hw|sw> <fps> <segundos> [salida]");
    let (desktop, hw, fps, secs) = (a[1] == "desktop", a[2] == "hw", a[3].parse::<u32>()?, a[4].parse::<u64>()?);
    ensure!(!(desktop && a.len() > 5), "la pantalla real no se guarda");
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    timeBeginPeriod(1);
    MFStartup(MF_VERSION, MFSTARTUP_FULL)?;

    let fac: IDXGIFactory1 = CreateDXGIFactory1()?;
    let mut chosen = None;
    for i in 0.. { let Ok(ad) = fac.EnumAdapters1(i) else { break };
        let d = ad.GetDesc1()?; let name = String::from_utf16_lossy(&d.Description); let name = name.trim_end_matches('\0').to_string();
        for j in 0.. { let Ok(o) = ad.EnumOutputs(j) else { break }; let r = o.GetDesc()?.DesktopCoordinates;
            println!("monitor {}x{} en ({},{}) - {name}", r.right - r.left, r.bottom - r.top, r.left, r.top);
            if chosen.is_none() || (r.left == 0 && r.top == 0) { chosen = Some((ad.clone(), o, r)) } } }
    let (adapter, output, r) = chosen.context("sin monitores")?;
    let (mut dev, mut ctx) = (None, None);
    D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
    let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
    let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
    let (w, h) = if desktop { ((r.right - r.left) as u32 & !1, (r.bottom - r.top) as u32 & !1) } else { (1920, 1080) };
    println!("codificando {w}x{h} a {fps} FPS");

    let tex = |fmt, bind: i32| -> Result<ID3D11Texture2D> {
        let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: fmt, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: bind as u32, ..Default::default() };
        let mut t = None; dev.CreateTexture2D(&d, None, Some(&mut t))?; Ok(t.unwrap()) };
    let bgra = tex(DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET.0)?;
    let pool = (0..6).map(|_| tex(DXGI_FORMAT_NV12, D3D11_BIND_RENDER_TARGET.0)).collect::<Result<Vec<_>>>()?;

    let (vd, vc): (ID3D11VideoDevice, ID3D11VideoContext) = (dev.cast()?, ctx.cast()?);
    let rate = DXGI_RATIONAL { Numerator: fps, Denominator: 1 };
    let en = vd.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC { InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, InputFrameRate: rate, InputWidth: w, InputHeight: h, OutputFrameRate: rate, OutputWidth: w, OutputHeight: h, Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED })?;
    let vp = vd.CreateVideoProcessor(&en, 0)?;
    // Escritorio RGB de rango completo -> BT.709 limitado (16-235). Sin esto el controlador
    // escribe rango completo y el receptor muestra un contraste falso.
    vc.VideoProcessorSetStreamColorSpace(&vp, 0, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
    vc.VideoProcessorSetOutputColorSpace(&vp, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (1 << 4) });
    let mut iv = None;
    vd.CreateVideoProcessorInputView(&bgra, &en, &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { FourCC: 0, ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() }, Some(&mut iv))?;
    let views = pool.iter().map(|t| { let mut v = None; vd.CreateVideoProcessorOutputView(t, &en, &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() }, Some(&mut v))?; Ok(v.unwrap()) }).collect::<Result<Vec<ID3D11VideoProcessorOutputView>>>()?;
    let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(iv), ..Default::default() }];

    let mut enc = Encoder::open(hw, &dev, w, h, fps)?;
    println!("USANDO: {}", enc.name);
    let dup = if desktop { Some(output.cast::<IDXGIOutput1>()?.DuplicateOutput(&dev)?) } else { None };
    let mut file = a.get(5).map(std::fs::File::create).transpose()?;
    let mut cpu = vec![0x30u8; (w * h * 4) as usize];

    let (mut cap, mut encl, mut total) = (vec![], vec![], vec![]);
    let (mut pend, mut bytes, mut keys, mut new, mut skipped, mut maxq) = (HashMap::new(), 0usize, 0, 0, 0, 0usize);
    let period = Duration::from_secs_f64(1.0 / fps as f64);
    let (start, n) = (Instant::now(), fps as u64 * secs);
    for i in 0..n {
        if !desktop { // Barra móvil sobre franjas finas, similar a texto.
            let x0 = (i as usize * 12) % (w as usize - 200);
            for y in 0..h as usize { let row = &mut cpu[y * w as usize * 4..][..w as usize * 4];
                for (x, p) in row.chunks_exact_mut(4).enumerate() { let v = if x >= x0 && x < x0 + 200 { 0xE0 } else if (y / 8 + x / 6) % 3 == 0 { 0x90 } else { 0x20 }; p.copy_from_slice(&[v, v, 0x60, 255]); } }
            ctx.UpdateSubresource(&bgra, 0, None, cpu.as_ptr() as _, w * 4, 0);
        }
        let due = start + period * i as u32;
        let (stamp, t0);
        loop { // Drena salidas hasta que toque el siguiente fotograma.
            while let Some((ts, key, d)) = enc.poll()? {
                if let Some((s0, s1)) = pend.remove(&ts) { let now = Instant::now(); let (s0, s1): (Instant, Instant) = (s0, s1); encl.push((now - s1).as_secs_f64() * 1e3); total.push((now - s0).as_secs_f64() * 1e3); }
                bytes += d.len(); keys += key as u32;
                if let Some(f) = &mut file { f.write_all(&(d.len() as u32).to_le_bytes())?; f.write_all(&(key as u32).to_le_bytes())?; f.write_all(&d)?; }
            }
            if Instant::now() >= due { t0 = Instant::now(); break }
            std::thread::sleep(Duration::from_micros(200));
        }
        if let Some(d) = &dup {
            let (mut fi, mut res) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            match d.AcquireNextFrame(0, &mut fi, &mut res) {
                Ok(()) => { if fi.LastPresentTime != 0 { new += 1; ctx.CopyResource(&bgra, &res.unwrap().cast::<ID3D11Texture2D>()?); } d.ReleaseFrame()?; }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                Err(e) => bail!("captura interrumpida: {e}"),
            }
        }
        if hw && enc.need == 0 { skipped += 1; continue }
        let k = i as usize % pool.len();
        vc.VideoProcessorBlt(&vp, &views[k], 0, &streams)?;
        ctx.Flush();
        let t1 = Instant::now();
        cap.push((t1 - t0).as_secs_f64() * 1e3);
        stamp = i as i64 * 10_000_000 / fps as i64;
        let s = MFCreateSample()?;
        let b = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &pool[k], 0, false)?;
        b.SetCurrentLength(b.GetMaxLength()?)?;
        s.AddBuffer(&b)?; s.SetSampleTime(stamp)?; s.SetSampleDuration(10_000_000 / fps as i64)?;
        pend.insert(stamp, (t0, t1)); maxq = maxq.max(pend.len());
        enc.mft.ProcessInput(0, &s, 0)?;
        enc.need = enc.need.saturating_sub(1);
    }
    let end = Instant::now() + Duration::from_millis(300);
    while Instant::now() < end { while let Some((ts, _, d)) = enc.poll()? { pend.remove(&ts); bytes += d.len(); } std::thread::sleep(Duration::from_millis(1)); }
    ManuallyDrop::drop(&mut streams[0].pInputSurface);
    show("captura+NV12 (CPU)", &mut cap); show("codificacion", &mut encl); show("captura->bitstream", &mut total);
    println!("enviados={} actualizaciones_reales={new} omitidos={skipped} claves={keys} retenidos_al_final={} max_en_vuelo={maxq} bitrate={:.2} Mbps", cap.len(), pend.len(), bytes as f64 * 8.0 / 1e6 / secs as f64);
    Ok(())
}}
