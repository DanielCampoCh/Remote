use std::time::{Duration, Instant};

use dch_crypto::{AuthError, PasswordServer, ServerAuth, generate_password};
use dch_session::{AttemptLimiter, Peer};
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
#[error("no se pudo generar la contraseña temporal")]
pub struct PasswordError;

pub struct Prepared {
    text: Zeroizing<String>,
    server: PasswordServer,
}
impl Prepared {
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// Genera una contraseña y su verificador en un hilo aparte (Argon2 es costoso).
pub async fn prepare() -> Result<Prepared, PasswordError> {
    tokio::task::spawn_blocking(|| {
        let text = generate_password();
        PasswordServer::new(&text).map(|server| Prepared { text, server })
    })
    .await
    .map_err(|_| PasswordError)?
    .map_err(|_| PasswordError)
}

/// Contraseña vigente y su límite de intentos, bajo el mismo bloqueo.
pub struct TempPassword {
    server: PasswordServer,
    generation: u64,
    born: Instant,
    pub limiter: AttemptLimiter,
}

pub struct Attempt {
    auth: ServerAuth,
    generation: u64,
}

impl TempPassword {
    pub fn new(p: Prepared) -> Self {
        Self {
            server: p.server,
            generation: 0,
            born: Instant::now(),
            limiter: AttemptLimiter::default(),
        }
    }

    pub fn replace(&mut self, p: Prepared) {
        self.server = p.server;
        self.generation += 1;
        self.born = Instant::now();
        self.limiter.rotated();
    }

    pub fn expires_in(&self, ttl: Duration, now: Instant) -> Duration {
        ttl.saturating_sub(now.saturating_duration_since(self.born))
    }

    pub fn respond(&self, request: &[u8], context: &[u8]) -> Result<(Attempt, Vec<u8>), AuthError> {
        let (auth, out) = self.server.respond(request, context)?;
        Ok((
            Attempt {
                auth,
                generation: self.generation,
            },
            out,
        ))
    }

    /// Un intento iniciado con una contraseña ya sustituida no es válido.
    pub fn verify(&mut self, a: Attempt, finish: &[u8], who: &[Peer]) -> Result<(), AuthError> {
        if a.generation != self.generation {
            return Err(AuthError::WrongPassword);
        }
        a.auth.verify(finish)?;
        self.limiter.succeed(who);
        Ok(())
    }
}
