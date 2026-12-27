use std::{fmt, str::FromStr};

use sha2::{Digest, Sha256};

pub type PublicKey = [u8; 32];

/// Alias de 9 dígitos de un equipo. No es un secreto ni una prueba de identidad.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(u32);

impl DeviceId {
    /// Cuántos candidatos sucesivos se aceptan si el servidor ya tiene ocupado el primero.
    pub const CANDIDATES: u8 = 16;

    pub fn derive(key: &PublicKey, candidate: u8) -> Self {
        let h = Sha256::new()
            .chain_update(b"dch-remote device id v1")
            .chain_update(key)
            .chain_update([candidate])
            .finalize();
        let mut b = [0u8; 8];
        b.iter_mut().zip(h).for_each(|(d, s)| *d = s);
        Self((u64::from_le_bytes(b) % 900_000_000) as u32 + 100_000_000)
    }

    /// ¿Puede esta clave reclamar este ID? Descarta anuncios incoherentes, pero no autentica:
    /// con cálculo suficiente alguien puede encontrar otra clave con el mismo ID.
    pub fn belongs_to(self, key: &PublicKey) -> bool {
        (0..Self::CANDIDATES).any(|n| Self::derive(key, n) == self)
    }

    pub fn as_u32(self) -> u32 {
        self.0
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:03} {:03} {:03}",
            self.0 / 1_000_000,
            self.0 / 1000 % 1000,
            self.0 % 1000
        )
    }
}
impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({self})")
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("el ID debe tener 9 dígitos")]
pub struct InvalidId;

impl FromStr for DeviceId {
    type Err = InvalidId;
    fn from_str(s: &str) -> Result<Self, InvalidId> {
        let d: String = s
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .collect();
        if d.len() != 9 || !d.bytes().all(|b| b.is_ascii_digit()) {
            return Err(InvalidId);
        }
        d.parse()
            .ok()
            .filter(|n| *n >= 100_000_000)
            .map(Self)
            .ok_or(InvalidId)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estable_y_legible() {
        let id = DeviceId::derive(&[7; 32], 0);
        assert_eq!(id, DeviceId::derive(&[7; 32], 0));
        assert_ne!(id, DeviceId::derive(&[7; 32], 1));
        assert_eq!(id.to_string().parse(), Ok(id));
        assert_eq!(id.to_string().len(), 11);
        assert!(id.belongs_to(&[7; 32]) && !id.belongs_to(&[8; 32]));
        assert!(DeviceId::derive(&[7; 32], 15).belongs_to(&[7; 32]));
        assert!(!DeviceId::derive(&[7; 32], 16).belongs_to(&[7; 32]));
    }

    /// Fija el algoritmo: si cambia, cambiarían los ID de equipos ya instalados.
    #[test]
    fn vector_fijo() {
        assert_eq!(DeviceId::derive(&[0; 32], 0).as_u32(), VECTOR);
    }
    const VECTOR: u32 = 408178070; // calculado aparte con Node.js

    #[test]
    fn entradas_invalidas() {
        for s in [
            "",
            "12345678",
            "1234567890",
            "012345678",
            "12345678a",
            "１２３４５６７８９",
        ] {
            assert!(s.parse::<DeviceId>().is_err(), "{s}")
        }
        assert!("123-456 789".parse::<DeviceId>().is_ok());
    }
}
