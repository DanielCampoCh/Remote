//! Guarda el patrón codificado para `tests/imagen.mjs`. Uso: patron CARPETA
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).ok_or("falta la carpeta")?);
    let same = |w, h| ((w, h), (w, h));
    let sizes = [
        same(1920, 1080),
        same(1366, 768),
        same(1280, 720),
        same(1280, 1024),
        same(1440, 900),
        same(1600, 900),
        same(1680, 1050),
        same(1024, 768),
        same(2560, 1440),
        same(3840, 2160),
        ((1367, 769), (1366, 768)),
        ((5120, 1440), (3840, 1080)),
    ];
    for (i, e) in dch_media::encode_pattern(&sizes)?.into_iter().enumerate() {
        let head = format!(
            "{}|{}|{}|{}|{}|{}",
            e.adapter, e.encoder, e.from.0, e.from.1, e.to.0, e.to.1
        );
        match e.result {
            Ok(f) => {
                let mut raw = vec![];
                for x in f {
                    raw.extend((x.len() as u32).to_le_bytes());
                    raw.extend(x);
                }
                std::fs::write(dir.join(format!("{i}.bin")), raw)?;
                println!("{i}|{head}|");
            }
            Err(x) => println!("{i}|{head}|{x}"),
        }
    }
    Ok(())
}
#[cfg(not(windows))]
fn main() {}
