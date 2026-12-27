//! Reglas de una sesión en el equipo asistido: estados, permisos, plazos y límite de intentos.
//! Sin red ni reloj propio: el tiempo se recibe como argumento.
#![forbid(unsafe_code)]
mod limiter;
mod permissions;
mod state;

pub use limiter::{AttemptLimiter, Peer};
pub use permissions::Permissions;
pub use state::{Limits, Session, State, Transition};
