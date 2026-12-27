//! Vídeo, cursor y posición del puntero. Formato binario fijo, sin copias innecesarias.
use crate::ProtoError;

/// Tope de un fotograma codificado.
pub const MAX_FRAME: usize = 8 * 1024 * 1024;
/// Lado máximo de la imagen del cursor.
pub const MAX_CURSOR: u16 = 256;
/// Tope de cualquier flujo de medios.
pub const MAX_MEDIA: usize = MAX_FRAME + 16;

const FRAME: u8 = 1;
const CURSOR: u8 = 2;
const STATUS: u8 = 3;

/// Por qué no hay imagen ahora mismo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ScreenIssue {
    /// Windows muestra un escritorio seguro: UAC, bloqueo o inicio de sesión.
    Protected = 1,
    /// Monitor girado o formato que esta versión no admite.
    Unsupported = 2,
    /// Fallo de captura o de codificación; se reintenta.
    Failed = 3,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorShape {
    pub width: u16,
    pub height: u16,
    pub hot_x: u16,
    pub hot_y: u16,
    /// RGBA sin premultiplicar, fila a fila.
    pub rgba: Vec<u8>,
}

/// Contenido de un flujo del equipo asistido al controlador.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Media {
    Frame {
        seq: u32,
        key: bool,
        width: u16,
        height: u16,
        /// H.264 en formato Annex B.
        data: Vec<u8>,
    },
    Cursor(CursorShape),
    /// Vuelve a haber imagen cuando llega el siguiente `Frame`.
    Unavailable(ScreenIssue),
}

fn take<const N: usize>(b: &mut &[u8]) -> Result<[u8; N], ProtoError> {
    let (head, rest) = b.split_first_chunk::<N>().ok_or(ProtoError::Malformed)?;
    *b = rest;
    Ok(*head)
}
fn u16_of(b: &mut &[u8]) -> Result<u16, ProtoError> {
    take(b).map(u16::from_le_bytes)
}

impl Media {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Frame {
                seq,
                key,
                width,
                height,
                data,
            } => {
                let mut o = Vec::with_capacity(10 + data.len());
                o.extend([FRAME, *key as u8]);
                o.extend(seq.to_le_bytes());
                o.extend(width.to_le_bytes());
                o.extend(height.to_le_bytes());
                o.extend_from_slice(data);
                o
            }
            Self::Cursor(c) => {
                let mut o = vec![CURSOR];
                for v in [c.width, c.height, c.hot_x, c.hot_y] {
                    o.extend(v.to_le_bytes())
                }
                o.extend_from_slice(&c.rgba);
                o
            }
            Self::Unavailable(i) => vec![STATUS, *i as u8],
        }
    }

    pub fn decode(raw: &[u8]) -> Result<Self, ProtoError> {
        if raw.len() > MAX_MEDIA {
            return Err(ProtoError::TooLarge(raw.len()));
        }
        let mut b = raw;
        let bad = ProtoError::Malformed;
        match take::<1>(&mut b)? {
            [FRAME] => {
                let [key] = take(&mut b)?;
                let seq = u32::from_le_bytes(take(&mut b)?);
                let (width, height) = (u16_of(&mut b)?, u16_of(&mut b)?);
                if key > 1 || width == 0 || height == 0 || b.is_empty() {
                    return Err(bad);
                }
                Ok(Self::Frame {
                    seq,
                    key: key == 1,
                    width,
                    height,
                    data: b.to_vec(),
                })
            }
            [CURSOR] => {
                let (width, height) = (u16_of(&mut b)?, u16_of(&mut b)?);
                let (hot_x, hot_y) = (u16_of(&mut b)?, u16_of(&mut b)?);
                let size = width as usize * height as usize * 4;
                let ok = (1..=MAX_CURSOR).contains(&width) && (1..=MAX_CURSOR).contains(&height);
                if !ok || hot_x >= width || hot_y >= height || b.len() != size {
                    return Err(bad);
                }
                Ok(Self::Cursor(CursorShape {
                    width,
                    height,
                    hot_x,
                    hot_y,
                    rgba: b.to_vec(),
                }))
            }
            [STATUS] => match b {
                [1] => Ok(Self::Unavailable(ScreenIssue::Protected)),
                [2] => Ok(Self::Unavailable(ScreenIssue::Unsupported)),
                [3] => Ok(Self::Unavailable(ScreenIssue::Failed)),
                _ => Err(bad),
            },
            _ => Err(bad),
        }
    }
}

/// Posición del puntero, en datagramas y en ambos sentidos. Relativa al monitor: 0 a 65535.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pointer {
    pub seq: u32,
    pub x: u16,
    pub y: u16,
    pub visible: bool,
}

impl Pointer {
    pub fn encode(&self) -> Vec<u8> {
        let mut o = self.seq.to_le_bytes().to_vec();
        o.extend(self.x.to_le_bytes());
        o.extend(self.y.to_le_bytes());
        o.push(self.visible as u8);
        o
    }
    pub fn decode(raw: &[u8]) -> Option<Self> {
        let mut b = raw;
        let p = Self {
            seq: u32::from_le_bytes(take(&mut b).ok()?),
            x: u16_of(&mut b).ok()?,
            y: u16_of(&mut b).ok()?,
            visible: take::<1>(&mut b).ok()? == [1],
        };
        b.is_empty().then_some(p)
    }
}

/// ¿Es `a` posterior a `b`? Tolera que el contador dé la vuelta.
pub fn newer(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ida_y_vuelta() {
        let cur = CursorShape {
            width: 2,
            height: 1,
            hot_x: 1,
            hot_y: 0,
            rgba: vec![9; 8],
        };
        for m in [
            Media::Frame {
                seq: 7,
                key: true,
                width: 2560,
                height: 1440,
                data: vec![0, 0, 1],
            },
            Media::Cursor(cur),
            Media::Unavailable(ScreenIssue::Protected),
        ] {
            assert_eq!(Media::decode(&m.encode()), Ok(m));
        }
        let p = Pointer {
            seq: 1,
            x: 2,
            y: 65535,
            visible: true,
        };
        assert_eq!(Pointer::decode(&p.encode()), Some(p));
        assert_eq!(Pointer::decode(&[0; 8]), None);
        assert_eq!(Pointer::decode(&[0; 10]), None);
    }

    #[test]
    fn rechaza_dimensiones_que_no_cuadran() {
        let c = |w: u16, h: u16, hx: u16, n: usize| {
            let mut o = vec![CURSOR];
            for v in [w, h, hx, 0] {
                o.extend(v.to_le_bytes())
            }
            o.extend(vec![0; n]);
            Media::decode(&o)
        };
        assert!(c(2, 2, 0, 16).is_ok());
        assert!(c(2, 2, 0, 15).is_err());
        assert!(c(2, 2, 2, 16).is_err());
        assert!(c(0, 2, 0, 0).is_err());
        assert!(c(300, 300, 0, 360_000).is_err());
        assert!(Media::decode(&[FRAME, 1, 0, 0, 0, 0, 1, 0, 1, 0]).is_err());
        assert!(Media::decode(&[]).is_err() && Media::decode(&[STATUS, 9]).is_err());
    }

    #[test]
    fn orden_con_desbordamiento() {
        assert!(newer(1, u32::MAX) && !newer(u32::MAX, 1) && !newer(5, 5));
    }
}
