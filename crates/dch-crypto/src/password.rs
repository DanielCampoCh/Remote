use rand::{Rng, rngs::OsRng};
use zeroize::Zeroizing;

/// Sin I, L, O, U, 0 ni 1, que se confunden al dictarlos. 30 símbolos: 8 dan 39 bits.
const ALPHABET: &[u8; 30] = b"23456789ABCDEFGHJKMNPQRSTVWXYZ";
const LENGTH: usize = 8;

pub fn generate_password() -> Zeroizing<String> {
    let mut out = String::with_capacity(LENGTH);
    out.extend(
        (0..LENGTH)
            .filter_map(|_| ALPHABET.get(OsRng.gen_range(0..ALPHABET.len())))
            .map(|b| *b as char),
    );
    Zeroizing::new(out)
}

/// Admite minúsculas, espacios y guiones al escribirla.
pub fn normalize_password(s: &str) -> Zeroizing<String> {
    let mut out = String::with_capacity(s.len());
    out.extend(
        s.chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase()),
    );
    Zeroizing::new(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn formato_y_variedad() {
        let all: HashSet<String> = (0..2000).map(|_| generate_password().to_string()).collect();
        assert_eq!(all.len(), 2000);
        assert!(
            all.iter()
                .all(|p| p.len() == LENGTH && p.bytes().all(|b| ALPHABET.contains(&b)))
        );
        let seen: HashSet<u8> = all.iter().flat_map(|p| p.bytes()).collect();
        assert_eq!(seen.len(), ALPHABET.len());
    }

    #[test]
    fn normaliza() {
        assert_eq!(*normalize_password(" ab2d-ef3h "), "AB2DEF3H");
    }
}
