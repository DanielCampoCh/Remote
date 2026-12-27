//! Convierte las tres formas de cursor de Windows a RGBA.
use dch_proto::{CursorShape, MAX_CURSOR};

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub enum Kind {
    Monochrome,
    Color,
    MaskedColor,
}

const CLEAR: [u8; 4] = [0; 4];

/// Los píxeles que invierten el fondo no existen en RGBA: se pintan negros con borde blanco,
/// para que el cursor de texto se vea sobre cualquier color.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn convert(
    kind: Kind,
    width: u32,
    height: u32,
    pitch: u32,
    hot: (i32, i32),
    raw: &[u8],
) -> Option<CursorShape> {
    let height = if kind == Kind::Monochrome {
        height / 2
    } else {
        height
    };
    let max = MAX_CURSOR as u32;
    if width == 0 || height == 0 || width > max || height > max {
        return None;
    }
    let (w, h, pitch) = (width as usize, height as usize, pitch as usize);
    let mut px = vec![CLEAR; w * h];
    let mut invert = vec![false; w * h];
    for (i, (out, inv)) in px.iter_mut().zip(&mut invert).enumerate() {
        let (x, y) = (i % w, i / w);
        if kind == Kind::Monochrome {
            let bit = |row: usize| {
                let b = raw.get(row * pitch + x / 8)?;
                Some(b >> (7 - x % 8) & 1 == 1)
            };
            match (bit(y)?, bit(y + h)?) {
                (false, false) => *out = [0, 0, 0, 255],
                (false, true) => *out = [255; 4],
                (true, false) => {}
                (true, true) => *inv = true,
            }
        } else {
            let at = y * pitch + x * 4;
            let &[b, g, r, a] = raw.get(at..at + 4)?.first_chunk::<4>()?;
            match kind {
                Kind::Color => *out = [r, g, b, a],
                _ if a == 0 => *out = [r, g, b, 255],
                _ => *inv = [r, g, b] != [0; 3],
            }
        }
    }
    let on = |x: usize, y: usize| x < w && y < h && invert.get(y * w + x) == Some(&true);
    for (i, out) in px.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        if on(x, y) {
            *out = [0, 0, 0, 255]
        } else if *out == CLEAR
            && (on(x + 1, y)
                || on(x, y + 1)
                || on(x.wrapping_sub(1), y)
                || on(x, y.wrapping_sub(1)))
        {
            *out = [255; 4]
        }
    }
    let clamp = |v: i32, n: u32| v.clamp(0, n as i32 - 1) as u16;
    Some(CursorShape {
        width: width as u16,
        height: height as u16,
        hot_x: clamp(hot.0, width),
        hot_y: clamp(hot.1, height),
        rgba: px.concat(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monocromo() {
        // AND 0011, XOR 0101: negro, blanco, transparente, invertido.
        let c = convert(
            Kind::Monochrome,
            4,
            2,
            1,
            (9, -1),
            &[0b0011_0000, 0b0101_0000],
        )
        .unwrap();
        assert_eq!((c.width, c.height, c.hot_x, c.hot_y), (4, 1, 3, 0));
        let want = [[0, 0, 0, 255], [255; 4], [255; 4], [0, 0, 0, 255]];
        assert_eq!(
            c.rgba,
            want.concat(),
            "junto al invertido queda borde blanco"
        );
    }

    #[test]
    fn color_y_mascara() {
        let raw = [1, 2, 3, 4, 0, 0, 0, 255];
        let c = convert(Kind::Color, 2, 1, 8, (0, 0), &raw).unwrap();
        assert_eq!(c.rgba, [3, 2, 1, 4, 0, 0, 0, 255]);
        let raw = [1, 2, 3, 0, 0, 0, 0, 255];
        let c = convert(Kind::MaskedColor, 2, 1, 8, (0, 0), &raw).unwrap();
        assert_eq!(c.rgba, [3, 2, 1, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn datos_incompletos() {
        assert!(convert(Kind::Color, 2, 2, 8, (0, 0), &[0; 15]).is_none());
        assert!(convert(Kind::Color, 0, 2, 8, (0, 0), &[]).is_none());
        assert!(convert(Kind::Color, 999, 2, 8, (0, 0), &[0; 9999]).is_none());
        assert!(convert(Kind::Monochrome, 8, 1, 1, (0, 0), &[0]).is_none());
    }
}
