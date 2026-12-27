//! Texto del portapapeles, en trozos para no retener el canal de control.
use crate::{Body, ProtoError};

/// Mayor texto que se comparte. Lo que lo supere no se envía.
pub const MAX_CLIP: usize = 1024 * 1024;
const CHUNK: usize = 16 * 1024;

#[derive(Clone, PartialEq, prost::Message)]
pub struct Clip {
    #[prost(bytes = "vec", tag = "1")]
    pub data: Vec<u8>,
    #[prost(bool, tag = "2")]
    pub last: bool,
}

/// Mensajes que llevan `text`. Vacío si es demasiado grande.
pub fn clip_messages(text: &str) -> Vec<Body> {
    if text.is_empty() || text.len() > MAX_CLIP {
        return vec![];
    }
    let n = text.len().div_ceil(CHUNK);
    let parts = text.as_bytes().chunks(CHUNK).enumerate();
    parts
        .map(|(i, c)| {
            Body::Clip(Clip {
                data: c.to_vec(),
                last: i + 1 == n,
            })
        })
        .collect()
}

/// Reúne los trozos recibidos.
#[derive(Default)]
pub struct ClipBuffer(Vec<u8>);
impl ClipBuffer {
    pub fn push(&mut self, c: Clip) -> Result<Option<String>, ProtoError> {
        if self.0.len() + c.data.len() > MAX_CLIP {
            return Err(ProtoError::TooLarge(self.0.len() + c.data.len()));
        }
        self.0.extend(c.data);
        if !c.last {
            return Ok(None);
        }
        let all = std::mem::take(&mut self.0);
        String::from_utf8(all)
            .map(Some)
            .map_err(|_| ProtoError::Malformed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn texto_grande_en_trozos() {
        let text = "añ€😀".repeat(9000);
        let (mut b, mut got) = (ClipBuffer::default(), None);
        for m in clip_messages(&text) {
            assert!(got.is_none());
            let Body::Clip(c) = m else { panic!() };
            got = b.push(c).unwrap();
        }
        assert_eq!(got, Some(text));
        assert!(clip_messages(&"a".repeat(MAX_CLIP + 1)).is_empty());
        let big = Clip {
            data: vec![0; MAX_CLIP + 1],
            last: false,
        };
        assert!(ClipBuffer::default().push(big).is_err());
    }
}
