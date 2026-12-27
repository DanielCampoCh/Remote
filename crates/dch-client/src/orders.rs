//! Órdenes de texto que manda la página del visor, validadas antes de usarlas.
use dch_transport::LinkError;

use crate::{Session, keys::scan_code};

#[derive(Debug, PartialEq)]
pub enum Order {
    Move(u16, u16),
    Button(u32, bool, u16, u16),
    Wheel(i32, i32, u16, u16),
    Key(u32, bool, bool),
    Ack(u32),
    Keyframe,
    Release,
}

impl Order {
    pub fn parse(s: &str) -> Option<Self> {
        fn n<T: std::str::FromStr>(s: &str) -> Option<T> {
            s.parse().ok()
        }
        let f: Vec<&str> = s.split(' ').collect();
        Some(match f.as_slice() {
            ["m", x, y] => Self::Move(n(x)?, n(y)?),
            ["b", b, d, x, y] => Self::Button(n(b)?, *d == "1", n(x)?, n(y)?),
            ["w", dx, dy, x, y] => Self::Wheel(n(dx)?, n(dy)?, n(x)?, n(y)?),
            ["t", code, d] => {
                let (scan, ext) = scan_code(code)?;
                Self::Key(scan, ext, *d == "1")
            }
            ["a", seq] => Self::Ack(n(seq)?),
            ["k"] => Self::Keyframe,
            ["r"] => Self::Release,
            _ => return None,
        })
    }

    pub async fn send(self, s: &mut Session) -> Result<(), LinkError> {
        match self {
            Self::Move(x, y) => {
                s.move_to(x, y);
                Ok(())
            }
            Self::Button(b, d, x, y) => s.button(b, d, x, y).await,
            Self::Wheel(dx, dy, x, y) => s.wheel(dx, dy, x, y).await,
            Self::Key(scan, ext, d) => s.key(scan, ext, d).await,
            Self::Ack(n) => s.ack(n).await,
            Self::Keyframe => s.request_keyframe().await,
            Self::Release => s.release_all().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Order::{self, *};
    #[test]
    fn ordenes_de_la_pagina() {
        let p = Order::parse;
        assert_eq!(p("m 0 65535"), Some(Move(0, 65535)));
        assert_eq!(p("b 1 1 5 6"), Some(Button(1, true, 5, 6)));
        assert_eq!(p("w 0 -120 5 6"), Some(Wheel(0, -120, 5, 6)));
        assert_eq!(p("t ArrowUp 0"), Some(Key(0x48, true, false)));
        for bad in ["", "m 1", "m 1 65536", "m a 1", "t Nada 1", "x", "b 1 1 5"] {
            assert_eq!(p(bad), None, "{bad}");
        }
    }
}
