//! Cifrado de la clave en reposo con DPAPI: solo puede leerla la misma cuenta de Windows.
//! Único módulo con código `unsafe` de este crate.
use zeroize::Zeroizing;

const ENTROPY: &[u8] = b"dch-remote identity v1";

#[cfg(windows)]
#[allow(unsafe_code)]
fn dpapi(input: &[u8], seal: bool) -> Option<Zeroizing<Vec<u8>>> {
    use windows::Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let blob = |b: &[u8]| {
        Some(CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(b.len()).ok()?,
            pbData: b.as_ptr().cast_mut(),
        })
    };
    let (data, entropy) = (blob(input)?, blob(ENTROPY)?);
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: las entradas viven durante toda la llamada y la API no las modifica. `out` lo reserva
    // Windows; se copia, se borra y se libera una sola vez, y solo si la llamada tuvo éxito.
    unsafe {
        if seal {
            CryptProtectData(
                &data,
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
            .ok()?;
        } else {
            CryptUnprotectData(
                &data,
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
            .ok()?;
        }
        if out.pbData.is_null() {
            return None;
        }
        let raw = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = Zeroizing::new(raw.to_vec());
        zeroize::Zeroize::zeroize(raw);
        LocalFree(Some(HLOCAL(out.pbData.cast())));
        Some(copy)
    }
}

/// En móvil se usarán Keystore y Keychain (Fase 5). Mientras tanto, falla en vez de guardar en claro.
#[cfg(not(windows))]
fn dpapi(_: &[u8], _: bool) -> Option<Zeroizing<Vec<u8>>> {
    let _ = ENTROPY;
    None
}

pub fn seal(b: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    dpapi(b, true)
}
pub fn open(b: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    dpapi(b, false)
}
