use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    time::{Duration, Instant},
};

/// Origen de un intento. Se limita por ambos: cambiar de clave no cuesta nada, cambiar de IP algo más.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Peer {
    Key([u8; 32]),
    Ip(IpAddr),
}

#[derive(Clone, Copy)]
struct Entry {
    failures: u32,
    last: Instant,
    until: Instant,
}

/// Límite de intentos de contraseña. Cada intento cuenta como fallo **desde que empieza** y solo
/// se perdona si termina bien; así cuentan también los que el atacante abandona a medias.
#[derive(Default)]
pub struct AttemptLimiter {
    peers: HashMap<Peer, Entry>,
    recent: VecDeque<Instant>,
    unsolved: u32,
}

impl AttemptLimiter {
    const FREE: u32 = 3;
    const FIRST_WAIT: u64 = 30;
    const MAX_WAIT: u64 = 15 * 60;
    const FORGET: Duration = Duration::from_secs(3600);
    const WINDOW: Duration = Duration::from_secs(60);
    /// Tope global por minuto, para quien cambie de clave y de IP. También acota la memoria.
    const PER_WINDOW: usize = 20;
    /// Fallos seguidos, de cualquier origen, que obligan a cambiar la contraseña.
    pub const ROTATE_AFTER: u32 = 10;

    /// Registra un intento o devuelve cuánto hay que esperar.
    pub fn begin(&mut self, who: &[Peer], now: Instant) -> Result<(), Duration> {
        self.peers
            .retain(|_, e| e.until > now || now.saturating_duration_since(e.last) < Self::FORGET);
        while self
            .recent
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= Self::WINDOW)
        {
            self.recent.pop_front();
        }
        let blocked = who
            .iter()
            .filter_map(|p| self.peers.get(p))
            .map(|e| e.until.saturating_duration_since(now))
            .max()
            .unwrap_or_default();
        if !blocked.is_zero() {
            return Err(blocked);
        }
        if self.recent.len() >= Self::PER_WINDOW {
            return Err(self.recent.front().map_or(Self::WINDOW, |t| {
                Self::WINDOW.saturating_sub(now.saturating_duration_since(*t))
            }));
        }
        self.recent.push_back(now);
        self.unsolved = self.unsolved.saturating_add(1);
        for p in who {
            let e = self.peers.entry(*p).or_insert(Entry {
                failures: 0,
                last: now,
                until: now,
            });
            e.failures = e.failures.saturating_add(1);
            e.last = now;
            if let Some(n) = e.failures.checked_sub(Self::FREE) {
                e.until =
                    now + Duration::from_secs((Self::FIRST_WAIT << n.min(10)).min(Self::MAX_WAIT));
            }
        }
        Ok(())
    }

    pub fn succeed(&mut self, who: &[Peer]) {
        self.unsolved = 0;
        for p in who {
            self.peers.remove(p);
        }
    }

    pub fn should_rotate(&self) -> bool {
        self.unsolved >= Self::ROTATE_AFTER
    }
    /// La contraseña cambió. Las esperas por origen se mantienen.
    pub fn rotated(&mut self) {
        self.unsolved = 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: fn(u64) -> Duration = Duration::from_secs;
    fn who(k: u8, ip: u8) -> [Peer; 2] {
        [Peer::Key([k; 32]), Peer::Ip([10, 0, 0, ip].into())]
    }

    #[test]
    fn espera_creciente() {
        let (mut l, t) = (AttemptLimiter::default(), Instant::now());
        for _ in 0..3 {
            assert_eq!(l.begin(&who(1, 1), t), Ok(()))
        }
        assert_eq!(l.begin(&who(1, 1), t), Err(S(30)));
        assert_eq!(
            l.begin(&who(2, 1), t),
            Err(S(30)),
            "cambiar de clave no evita el bloqueo"
        );
        assert_eq!(l.begin(&who(1, 2), t), Err(S(30)), "cambiar de IP tampoco");
        assert_eq!(
            l.begin(&who(3, 3), t),
            Ok(()),
            "otros equipos no se ven afectados"
        );
        assert_eq!(l.begin(&who(1, 1), t + S(30)), Ok(()));
        assert_eq!(l.begin(&who(1, 1), t + S(30)), Err(S(60)));
    }

    #[test]
    fn el_exito_perdona() {
        let (mut l, t) = (AttemptLimiter::default(), Instant::now());
        for _ in 0..20 {
            l.begin(&who(1, 1), t).ok();
            l.succeed(&who(1, 1));
        }
        assert!(!l.should_rotate());
        assert_eq!(l.begin(&who(1, 1), t + S(60)), Ok(()));
    }

    #[test]
    fn tope_global_y_rotacion() {
        let (mut l, t) = (AttemptLimiter::default(), Instant::now());
        for i in 0..20 {
            assert_eq!(l.should_rotate(), i >= 10);
            assert_eq!(l.begin(&who(i, i), t + S(i as u64)), Ok(()))
        }
        assert_eq!(l.begin(&who(99, 99), t + S(20)), Err(S(40)));
        assert_eq!(l.begin(&who(99, 99), t + S(60)), Ok(()));
        l.rotated();
        assert!(!l.should_rotate());
    }

    /// Un año de ataque continuo desde orígenes ilimitados: la probabilidad debe ser despreciable.
    #[test]
    fn coste_de_adivinar() {
        let intentos = 20.0 * 60.0 * 24.0 * 365.0;
        assert!(intentos / 30f64.powi(8) < 2e-5);
    }

    #[test]
    fn memoria_acotada() {
        let (mut l, t) = (AttemptLimiter::default(), Instant::now());
        for i in 0..20_000u32 {
            let b = i.to_le_bytes();
            let mut k = [0; 32];
            k[..4].copy_from_slice(&b);
            l.begin(
                &[Peer::Key(k), Peer::Ip(b.into())],
                t + Duration::from_millis(i as u64 * 1000),
            )
            .ok();
        }
        assert!(l.peers.len() <= 2 * 20 * 61, "{}", l.peers.len());
    }
}
