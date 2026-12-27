use std::{
    fmt,
    ops::{BitAnd, BitOr},
};

/// Conjunto de permisos de una sesión.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Permissions(u32);

impl Permissions {
    pub const NONE: Self = Self(0);
    pub const VIEW: Self = Self(1);
    pub const INPUT: Self = Self(1 << 1);
    pub const CLIPBOARD: Self = Self(1 << 2);
    pub const FILES_TO_HOST: Self = Self(1 << 3);
    pub const FILES_FROM_HOST: Self = Self(1 << 4);
    pub const SYSTEM_INFO: Self = Self(1 << 5);
    /// Avisos de administrador, bloqueo, inicio de sesión y cambio de usuario. Requiere el
    /// servicio instalado y que el usuario lo marque a mano en cada sesión.
    pub const ADMIN: Self = Self(1 << 6);

    const NAMES: [(Self, &str); 7] = [
        (Self::VIEW, "ver pantalla"),
        (Self::INPUT, "controlar mouse y teclado"),
        (Self::CLIPBOARD, "portapapeles"),
        (Self::FILES_TO_HOST, "recibir archivos"),
        (Self::FILES_FROM_HOST, "enviar archivos"),
        (Self::SYSTEM_INFO, "ver información del equipo"),
        (
            Self::ADMIN,
            "pantallas de administrador y cambio de usuario",
        ),
    ];
    // Reinicio y apagado no están aquí: todavía no existen.

    /// Ignora los bits desconocidos: una versión futura no obtiene permisos que esta no entiende.
    pub fn from_bits(b: u32) -> Self {
        Self(b & Self::NAMES.iter().fold(0, |a, (p, _)| a | p.0))
    }
    pub fn bits(self) -> u32 {
        self.0
    }
    pub fn contains(self, o: Self) -> bool {
        self.0 & o.0 == o.0
    }
}

impl BitOr for Permissions {
    type Output = Self;
    fn bitor(self, o: Self) -> Self {
        Self(self.0 | o.0)
    }
}
impl BitAnd for Permissions {
    type Output = Self;
    fn bitand(self, o: Self) -> Self {
        Self(self.0 & o.0)
    }
}

impl fmt::Display for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v: Vec<_> = Self::NAMES
            .iter()
            .filter(|(p, _)| self.contains(*p))
            .map(|(_, n)| *n)
            .collect();
        f.write_str(
            if v.is_empty() {
                "ninguno".into()
            } else {
                v.join(", ")
            }
            .as_str(),
        )
    }
}
impl fmt::Debug for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{self}]")
    }
}
