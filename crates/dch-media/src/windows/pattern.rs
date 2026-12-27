//! Patrón de 16×9 bloques lisos, para comprobar que la imagen llega completa y en su sitio.
use super::*;

pub struct Encoded {
    pub adapter: String,
    pub encoder: String,
    pub from: (u32, u32),
    pub to: (u32, u32),
    pub result: std::result::Result<Vec<Vec<u8>>, String>,
}

/// Color del bloque, RGB.
fn color(cx: u32, cy: u32) -> [u8; 3] {
    [40 + cx * 12, 40 + cy * 22, 200 - cx * 8].map(|v| v as u8)
}

fn frames(
    dev: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    enc: &mut Encoder,
    from: (u32, u32),
    to: (u32, u32),
) -> Result<Vec<Vec<u8>>> {
    let mut px = Vec::with_capacity((from.0 * from.1 * 4) as usize);
    for y in 0..from.1 {
        for x in 0..from.0 {
            let [r, g, b] = color(x * 16 / from.0, y * 9 / from.1);
            px.extend([b, g, r, 255]);
        }
    }
    let t = texture(dev, from, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    // SAFETY: `px` tiene exactamente las filas indicadas.
    unsafe { ctx.UpdateSubresource(&t, 0, None, px.as_ptr().cast(), from.0 * 4, 0) };
    let mut conv = Converter::new(dev, ctx, &t, from, to, 30)?;
    let mut out = vec![];
    let end = Instant::now() + Duration::from_secs(4);
    let mut sent = 0;
    while out.len() < 8 && Instant::now() < end {
        while let Some((_, d)) = enc.poll()? {
            out.push(d)
        }
        if sent == out.len() && enc.accepts()? {
            enc.push(conv.convert()?, sent == 0)?;
            // SAFETY: contexto del propio dispositivo.
            unsafe { ctx.Flush() };
            sent += 1;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(out)
}

/// Codifica el patrón con todos los adaptadores y codificadores del equipo.
pub fn encode_pattern(sizes: &[((u32, u32), (u32, u32))]) -> Result<Vec<Encoded>> {
    let mut all = vec![];
    // SAFETY: inicialización del hilo y llamadas con salidas locales.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let f: IDXGIFactory1 = CreateDXGIFactory1()?;
        for a in (0..).map_while(|i| f.EnumAdapters1(i).ok()) {
            let adapter = String::from_utf16_lossy(&a.GetDesc1()?.Description)
                .trim_end_matches('\0')
                .to_owned();
            let (mut dev, mut ctx) = (None, None);
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
            let made = D3D11CreateDevice(
                &a,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            );
            let (Ok(()), Some(dev), Some(ctx)) = (made, dev, ctx) else {
                continue;
            };
            let _ = dev
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            for &(from, to) in sizes {
                for hardware in [true, false] {
                    for n in 0.. {
                        let Some((name, enc)) = Encoder::nth(&dev, hardware, n, to) else {
                            break;
                        };
                        let result = enc.and_then(|mut e| frames(&dev, &ctx, &mut e, from, to));
                        all.push(Encoded {
                            adapter: adapter.clone(),
                            encoder: name,
                            from,
                            to,
                            result: result.map_err(|e| e.to_string()),
                        });
                    }
                }
            }
        }
    }
    Ok(all)
}
