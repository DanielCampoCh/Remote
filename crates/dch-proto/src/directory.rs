//! Diálogo con el servidor propio: reservar el ID y buscar el de otro equipo.
//! La identidad de quien pregunta la garantiza la conexión, así que no viaja aquí.
use crate::ProtoError;

pub const DIRECTORY_ALPN: &[u8] = b"dch-directorio/1";
/// Tope de cualquier mensaje.
pub const MAX_DIRECTORY: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Register,
    Find(u32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// ID reservado para este equipo.
    Registered(u32),
    /// Clave del equipo buscado, que está conectado ahora.
    Found([u8; 32]),
    /// No existe o no está conectado.
    NotFound,
    TooMany,
}

fn number(b: &[u8]) -> Result<u32, ProtoError> {
    b.try_into()
        .map(u32::from_le_bytes)
        .map_err(|_| ProtoError::Malformed)
}
impl Ask {
    pub fn encode(self) -> Vec<u8> {
        match self {
            Self::Register => vec![1],
            Self::Find(id) => [&[2][..], &id.to_le_bytes()].concat(),
        }
    }
    pub fn decode(b: &[u8]) -> Result<Self, ProtoError> {
        match b {
            [1] => Ok(Self::Register),
            [2, id @ ..] => Ok(Self::Find(number(id)?)),
            _ => Err(ProtoError::Malformed),
        }
    }
}
impl Answer {
    pub fn encode(self) -> Vec<u8> {
        match self {
            Self::Registered(id) => [&[1][..], &id.to_le_bytes()].concat(),
            Self::Found(k) => [&[2][..], &k].concat(),
            Self::NotFound => vec![3],
            Self::TooMany => vec![4],
        }
    }
    pub fn decode(b: &[u8]) -> Result<Self, ProtoError> {
        match b {
            [1, id @ ..] => Ok(Self::Registered(number(id)?)),
            [2, k @ ..] => Ok(Self::Found(
                k.try_into().map_err(|_| ProtoError::Malformed)?,
            )),
            [3] => Ok(Self::NotFound),
            [4] => Ok(Self::TooMany),
            _ => Err(ProtoError::Malformed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ida_y_vuelta() {
        for a in [Ask::Register, Ask::Find(123_456_789)] {
            assert_eq!(Ask::decode(&a.encode()), Ok(a));
        }
        for a in [
            Answer::Registered(5),
            Answer::Found([7; 32]),
            Answer::NotFound,
            Answer::TooMany,
        ] {
            assert_eq!(Answer::decode(&a.encode()), Ok(a));
        }
        assert!(
            Ask::decode(&[2, 1]).is_err()
                && Answer::decode(&[2, 1]).is_err()
                && Ask::decode(&[]).is_err()
        );
    }
}
