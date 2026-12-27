use std::time::{Duration, Instant};

use dch_proto::CloseCode;

use crate::Permissions;

/// Plazos. `None` significa sin límite: no son restricciones comerciales.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub handshake: Duration,
    pub consent: Duration,
    pub idle: Option<Duration>,
    pub max: Option<Duration>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            handshake: Duration::from_secs(15),
            consent: Duration::from_secs(60),
            idle: Some(Duration::from_secs(15 * 60)),
            max: Some(Duration::from_secs(12 * 3600)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Authenticating,
    AwaitingConsent,
    Active,
    Paused,
    Closed(CloseCode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("operación no permitida en el estado actual")]
pub struct Transition;

/// Sesión vista desde el equipo asistido, que es quien decide.
#[derive(Debug)]
pub struct Session {
    state: State,
    since: Instant,
    activity: Instant,
    limits: Limits,
    requested: Permissions,
    granted: Permissions,
}

impl Session {
    /// `requested` ya debe estar recortado a lo que permite la configuración del equipo.
    pub fn new(now: Instant, limits: Limits, requested: Permissions) -> Self {
        Self {
            state: State::Authenticating,
            since: now,
            activity: now,
            limits,
            requested,
            granted: Permissions::NONE,
        }
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn granted(&self) -> Permissions {
        self.granted
    }

    pub fn authenticated(&mut self, now: Instant) -> Result<(), Transition> {
        self.go(State::Authenticating, State::AwaitingConsent, now)
    }

    /// El usuario acepta. Nunca se concede más de lo solicitado.
    pub fn accept(&mut self, now: Instant, chosen: Permissions) -> Result<(), Transition> {
        self.go(State::AwaitingConsent, State::Active, now)?;
        self.activity = now;
        self.granted = chosen & self.requested;
        Ok(())
    }

    pub fn pause(&mut self) -> Result<(), Transition> {
        self.swap(State::Active, State::Paused)
    }
    pub fn resume(&mut self) -> Result<(), Transition> {
        self.swap(State::Paused, State::Active)
    }

    /// Retira permisos durante la sesión. No permite añadirlos.
    pub fn revoke(&mut self, p: Permissions) {
        self.granted = Permissions::from_bits(self.granted.bits() & !p.bits())
    }

    /// Debe consultarse en cada operación remota.
    pub fn allows(&self, p: Permissions) -> bool {
        match self.state {
            State::Active => self.granted.contains(p),
            State::Paused => self.granted.contains(p) && !self.changes_host(p),
            _ => false,
        }
    }
    fn changes_host(&self, p: Permissions) -> bool {
        let m = Permissions::INPUT | Permissions::CLIPBOARD | Permissions::FILES_TO_HOST;
        (p & m) != Permissions::NONE
    }

    pub fn touch(&mut self, now: Instant) {
        self.activity = now
    }

    /// Aplica los plazos. Devuelve el motivo si la sesión acaba de cerrarse.
    pub fn tick(&mut self, now: Instant) -> Option<CloseCode> {
        let past = |t: Instant, d: Duration| now.saturating_duration_since(t) >= d;
        let code = match self.state {
            State::Authenticating if past(self.since, self.limits.handshake) => {
                CloseCode::HandshakeTimeout
            }
            State::AwaitingConsent if past(self.since, self.limits.consent) => {
                CloseCode::ConsentTimeout
            }
            State::Active | State::Paused
                if self.limits.max.is_some_and(|d| past(self.since, d)) =>
            {
                CloseCode::MaxDuration
            }
            State::Active | State::Paused
                if self.limits.idle.is_some_and(|d| past(self.activity, d)) =>
            {
                CloseCode::Idle
            }
            _ => return None,
        };
        self.close(code);
        Some(code)
    }

    pub fn close(&mut self, code: CloseCode) {
        if !matches!(self.state, State::Closed(_)) {
            self.state = State::Closed(code)
        }
        self.granted = Permissions::NONE;
    }

    fn swap(&mut self, from: State, to: State) -> Result<(), Transition> {
        if self.state != from {
            return Err(Transition);
        }
        self.state = to;
        Ok(())
    }
    fn go(&mut self, from: State, to: State, now: Instant) -> Result<(), Transition> {
        self.swap(from, to)?;
        self.since = now;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: fn(u64) -> Duration = Duration::from_secs;

    fn active(now: Instant, req: Permissions, give: Permissions) -> Session {
        let mut s = Session::new(now, Limits::default(), req);
        s.authenticated(now).unwrap();
        s.accept(now, give).unwrap();
        s
    }

    #[test]
    fn nada_permitido_antes_de_aceptar() {
        let t = Instant::now();
        let mut s = Session::new(t, Limits::default(), Permissions::VIEW);
        assert!(!s.allows(Permissions::VIEW));
        assert_eq!(s.accept(t, Permissions::VIEW), Err(Transition));
        s.authenticated(t).unwrap();
        assert!(!s.allows(Permissions::VIEW));
        assert_eq!(s.authenticated(t), Err(Transition));
        s.accept(t, Permissions::VIEW).unwrap();
        assert!(s.allows(Permissions::VIEW) && !s.allows(Permissions::INPUT));
        assert!(!s.allows(Permissions::VIEW | Permissions::INPUT));
    }

    #[test]
    fn no_concede_mas_de_lo_pedido() {
        let s = active(
            Instant::now(),
            Permissions::VIEW,
            Permissions::VIEW | Permissions::INPUT,
        );
        assert_eq!(s.granted(), Permissions::VIEW);
        assert_eq!(Permissions::from_bits(u32::MAX).bits(), 0b111_1111);
    }

    #[test]
    fn pausa_revocacion_y_cierre() {
        let all = Permissions::from_bits(u32::MAX);
        let mut s = active(Instant::now(), all, all);
        s.pause().unwrap();
        assert!(
            s.allows(Permissions::VIEW)
                && !s.allows(Permissions::INPUT)
                && !s.allows(Permissions::FILES_TO_HOST)
        );
        assert_eq!(s.pause(), Err(Transition));
        s.resume().unwrap();
        s.revoke(Permissions::INPUT);
        assert!(!s.allows(Permissions::INPUT) && s.allows(Permissions::VIEW));
        s.close(CloseCode::Finished);
        s.close(CloseCode::Idle);
        assert_eq!(s.state(), State::Closed(CloseCode::Finished));
        assert!(!s.allows(Permissions::VIEW));
        assert_eq!(s.resume(), Err(Transition));
    }

    #[test]
    fn plazos() {
        let t = Instant::now();
        let mut s = Session::new(t, Limits::default(), Permissions::VIEW);
        assert_eq!(s.tick(t + S(14)), None);
        s.authenticated(t + S(14)).unwrap();
        assert_eq!(s.tick(t + S(73)), None);
        assert_eq!(s.tick(t + S(74)), Some(CloseCode::ConsentTimeout));
        assert_eq!(s.tick(t + S(999)), None);

        let mut s = active(t, Permissions::VIEW, Permissions::VIEW);
        s.touch(t + S(600));
        assert_eq!(s.tick(t + S(1499)), None);
        assert_eq!(s.tick(t + S(1500)), Some(CloseCode::Idle));

        let mut s = active(t, Permissions::VIEW, Permissions::VIEW);
        s.touch(t + S(12 * 3600));
        assert_eq!(s.tick(t + S(12 * 3600)), Some(CloseCode::MaxDuration));
    }
}
