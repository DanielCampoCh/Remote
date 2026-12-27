//! Aplica la entrada remota. Quien llama ya ha comprobado los permisos.
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod hook;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use {
    clipboard::Clipboard,
    hook::{KeyCapture, RawKey},
    windows::Injector,
};

/// Marca de la entrada que inyecta este programa, para no confundirla con la del usuario.
pub const MARK: usize = 0x4443_4852;

/// Posición 0–65535 dentro de un tramo, en píxeles.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn pixel(v: u32, start: i32, len: i32) -> i32 {
    let span = (len - 1).max(0) as i64;
    start + ((v.min(65535) as i64 * span + 32767) / 65535) as i32
}

/// Píxel del escritorio virtual en la escala absoluta de `SendInput`. Se redondea hacia arriba
/// porque Windows trunca al deshacerlo.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn absolute(px: i32, start: i32, len: i32) -> i32 {
    let len = len.max(1) as i64;
    let d = (px - start).clamp(0, len as i32 - 1) as i64;
    ((d * 65536 + len - 1) / len).min(65535) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cada_pixel_se_puede_alcanzar() {
        for (start, len) in [(0, 2560), (-1366, 3926), (0, 7680), (0, 1)] {
            for px in start..start + len {
                let a = absolute(px, start, len) as i64;
                assert_eq!(start as i64 + a * len as i64 / 65536, px as i64, "{len}");
            }
        }
    }
    #[test]
    fn extremos_del_monitor() {
        assert_eq!(pixel(0, 2560, 1366), 2560);
        assert_eq!(pixel(65535, 2560, 1366), 2560 + 1365);
        assert_eq!(pixel(u32::MAX, 0, 100), 99);
    }
}
