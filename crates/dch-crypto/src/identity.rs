use std::{
    fs,
    io::{self, Write},
    path::Path,
};

use rand::{RngCore, rngs::OsRng};
use zeroize::Zeroizing;

use crate::{DeviceId, PublicKey, protect};

const MAGIC: &[u8; 5] = b"DCHI\x01";

/// Par de claves Ed25519 del equipo. Su clave pública es la identidad real.
pub struct Identity {
    seed: Zeroizing<[u8; 32]>,
    public: PublicKey,
}

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("no se pudo acceder al archivo de identidad: {0}")]
    Io(#[from] io::Error),
    /// Nunca se sustituye en silencio: cambiaría el ID y rompería las autorizaciones.
    #[error("el archivo de identidad está dañado o pertenece a otra cuenta de Windows")]
    Unreadable,
    #[error("el sistema no pudo proteger la clave")]
    Protect,
}

impl Identity {
    pub fn generate() -> Self {
        let mut seed = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(seed.as_mut());
        Self::from_seed(seed)
    }

    fn from_seed(seed: Zeroizing<[u8; 32]>) -> Self {
        let public = ed25519_dalek::SigningKey::from_bytes(&seed)
            .verifying_key()
            .to_bytes();
        Self { seed, public }
    }

    /// Lee la identidad, o la crea solo si el archivo no existe.
    pub fn load_or_create(path: &Path) -> Result<Self, IdentityError> {
        match fs::read(path) {
            Ok(raw) => Self::parse(&raw),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::create(path),
            Err(e) => Err(e.into()),
        }
    }

    fn parse(raw: &[u8]) -> Result<Self, IdentityError> {
        let blob = raw.strip_prefix(MAGIC).ok_or(IdentityError::Unreadable)?;
        let clear = protect::open(blob).ok_or(IdentityError::Unreadable)?;
        let seed: [u8; 32] = clear
            .as_slice()
            .try_into()
            .map_err(|_| IdentityError::Unreadable)?;
        Ok(Self::from_seed(Zeroizing::new(seed)))
    }

    fn create(path: &Path) -> Result<Self, IdentityError> {
        let me = Self::generate();
        let blob = protect::seal(me.seed.as_ref()).ok_or(IdentityError::Protect)?;
        let dir = path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        let tmp = path.with_extension(format!("tmp{}-{}", std::process::id(), OsRng.next_u32()));
        let written = (|| {
            let mut f = fs::File::create_new(&tmp)?;
            f.write_all(MAGIC)?;
            f.write_all(&blob)?;
            f.sync_all()?;
            // `hard_link` falla si el destino ya existe: dos arranques simultáneos no se pisan.
            fs::hard_link(&tmp, path)
        })();
        let _ = fs::remove_file(&tmp);
        match written {
            Ok(()) => Ok(me),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Self::parse(&fs::read(path)?),
            Err(e) => Err(e.into()),
        }
    }

    pub fn public(&self) -> PublicKey {
        self.public
    }
    /// Semilla para el transporte. No registrarla ni guardarla.
    pub fn seed(&self) -> &[u8; 32] {
        &self.seed
    }
    pub fn device_id(&self) -> DeviceId {
        DeviceId::derive(&self.public, 0)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn persiste_cifrada() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub").join("identity.bin");
        let a = Identity::load_or_create(&p).unwrap();
        let b = Identity::load_or_create(&p).unwrap();
        assert_eq!(a.public(), b.public());
        let raw = fs::read(&p).unwrap();
        assert!(
            !raw.windows(32).any(|w| w == a.seed()),
            "la clave está en claro"
        );
        assert_eq!(
            fs::read_dir(p.parent().unwrap()).unwrap().count(),
            1,
            "quedan temporales"
        );
    }

    #[test]
    fn danada_no_se_sustituye() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("identity.bin");
        Identity::load_or_create(&p).unwrap();
        let mut raw = fs::read(&p).unwrap();
        *raw.last_mut().unwrap() ^= 1;
        fs::write(&p, &raw).unwrap();
        assert!(matches!(
            Identity::load_or_create(&p),
            Err(IdentityError::Unreadable)
        ));
        assert_eq!(fs::read(&p).unwrap(), raw);
        fs::write(&p, b"").unwrap();
        assert!(matches!(
            Identity::load_or_create(&p),
            Err(IdentityError::Unreadable)
        ));
    }

    #[test]
    fn creacion_simultanea() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("identity.bin");
        let keys: Vec<_> = std::thread::scope(|s| {
            let h: Vec<_> = (0..8)
                .map(|_| s.spawn(|| Identity::load_or_create(&p).unwrap().public()))
                .collect();
            h.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(keys.iter().all(|k| *k == keys[0]));
    }
}
