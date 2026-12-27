//! Qué nombres y rutas se aceptan del otro equipo.
use std::path::{Component, Path, PathBuf, Prefix};

use crate::FileError;

const MAX_DEPTH: usize = 64;

/// ¿Es un nombre de archivo válido e inofensivo en Windows?
pub fn valid_name(n: &str) -> bool {
    let base = n.split('.').next().unwrap_or_default().trim_end();
    let base = base.to_uppercase();
    let numbered = |p: &str| {
        base.strip_prefix(p).is_some_and(|r| {
            let mut c = r.chars();
            matches!(
                (c.next(), c.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
    };
    let reserved = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&base.as_str())
        || numbered("COM")
        || numbered("LPT");
    !n.is_empty()
        && n.encode_utf16().count() <= 240
        && !reserved
        && !n.ends_with(['.', ' '])
        && !n.starts_with(' ')
        && !n
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
}

/// Ruta relativa con `/`, por ejemplo `fotos/playa.jpg`.
pub fn relative(s: &str) -> Result<PathBuf, FileError> {
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() > MAX_DEPTH || !parts.iter().all(|p| valid_name(p)) {
        return Err(FileError::BadPath);
    }
    Ok(parts.iter().collect())
}

/// Ruta completa en un disco con letra. Las de red se rechazan: abrirlas enviaría credenciales
/// de este usuario a otro servidor.
pub fn absolute(s: &str) -> Result<PathBuf, FileError> {
    let p = Path::new(s);
    let mut c = p.components();
    let disk = matches!(c.next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::Disk(_)))
        && matches!(c.next(), Some(Component::RootDir));
    let rest = c
        .all(|x| matches!(x, Component::Normal(n) if n.to_str().is_some_and(|n| !n.contains(':'))));
    if disk && rest && s.len() < 4096 && !s.contains('\0') {
        Ok(p.into())
    } else {
        Err(FileError::BadPath)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nombres_peligrosos() {
        for bad in [
            "", ".", "..", "a/b", "a\\b", "c:x", "a:b", "nul", "NUL.txt", "com1", "Lpt9.log", "a.",
            "a ", " a", "a\nb", "a?", "COM¹", "nul .txt",
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        for ok in [
            "a",
            "año 2026.pdf",
            ".env",
            "a.b.c",
            "común",
            "com10",
            "console.log",
        ] {
            assert!(valid_name(ok), "{ok:?}");
        }
    }
    #[test]
    fn rutas() {
        assert!(relative("a/b/c.txt").is_ok());
        for bad in ["../a", "a/../b", "/a", "a//b", "C:/a", "a\\..\\b", ""] {
            assert!(relative(bad).is_err(), "{bad:?}");
        }
        assert!(absolute("C:\\Users\\Ana").is_ok() && absolute("D:\\").is_ok());
        for bad in [
            "\\\\servidor\\x",
            "\\\\?\\C:\\x",
            "\\\\.\\pipe\\x",
            "C:x",
            "x",
            "\\x",
            "C:\\a\\..\\b",
            "C:\\a.txt:oculto",
            "//servidor/x",
        ] {
            assert!(absolute(bad).is_err(), "{bad:?}");
        }
    }
}
