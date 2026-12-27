//! Identidad del equipo, contraseña temporal y autenticación OPAQUE.
mod id;
mod identity;
mod pake;
mod password;
mod protect;

pub use id::{DeviceId, PublicKey};
pub use identity::{Identity, IdentityError};
pub use pake::{AuthError, ClientAuth, PasswordServer, ServerAuth, auth_context};
pub use password::{generate_password, normalize_password};
