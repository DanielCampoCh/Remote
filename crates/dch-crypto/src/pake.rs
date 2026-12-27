//! OPAQUE (RFC 9807). El equipo demuestra que conoce la contraseña y viceversa, sin enviarla.
//!
//! Cada respuesta del equipo permite a quien la recibe comprobar **una** contraseña. Por eso el
//! límite de intentos debe contarse al responder y no al recibir la confirmación: un atacante
//! puede callarse el resultado.
use opaque_ke::{
    CipherSuite, ClientLogin, ClientLoginFinishParameters, ClientRegistration,
    ClientRegistrationFinishParameters, CredentialFinalization, CredentialRequest,
    CredentialResponse, Ristretto255, ServerLogin, ServerLoginParameters, ServerRegistration,
    ServerSetup, TripleDh, argon2::Argon2, rand::rngs::OsRng,
};
use sha2::Sha512;
use zeroize::Zeroizing;

use crate::PublicKey;

struct Suite;
impl CipherSuite for Suite {
    type OprfCs = Ristretto255;
    type KeyExchange = TripleDh<Ristretto255, Sha512>;
    type Ksf = Argon2<'static>;
}

const USER: &[u8] = b"dch-remote";

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("contraseña incorrecta")]
    WrongPassword,
    #[error("mensaje de autenticación no válido")]
    Malformed,
    #[error("no se pudo preparar la contraseña")]
    Setup,
}

/// Datos que ambos extremos deben ver iguales: sus claves y esta conexión TLS concreta.
/// Un intermediario tiene dos conexiones distintas, por lo que no puede reenviar la autenticación.
pub fn auth_context(host: &PublicKey, controller: &PublicKey, channel: &[u8; 32]) -> Vec<u8> {
    [b"dch-remote auth v1".as_slice(), host, controller, channel].concat()
}

/// Verificador de una contraseña. No contiene la contraseña.
pub struct PasswordServer {
    setup: ServerSetup<Suite>,
    record: ServerRegistration<Suite>,
}

impl PasswordServer {
    /// Costoso a propósito (Argon2): no llamar desde un hilo asíncrono.
    pub fn new(password: &str) -> Result<Self, AuthError> {
        let e = |_| AuthError::Setup;
        let setup = ServerSetup::<Suite>::new(&mut OsRng);
        let start =
            ClientRegistration::<Suite>::start(&mut OsRng, password.as_bytes()).map_err(e)?;
        let reply = ServerRegistration::<Suite>::start(&setup, start.message, USER).map_err(e)?;
        let done = start
            .state
            .finish(
                &mut OsRng,
                password.as_bytes(),
                reply.message,
                ClientRegistrationFinishParameters::default(),
            )
            .map_err(e)?;
        Ok(Self {
            setup,
            record: ServerRegistration::finish(done.message),
        })
    }

    /// Responde a un intento. Quien llama ya debe haberlo contado.
    pub fn respond(
        &self,
        request: &[u8],
        context: &[u8],
    ) -> Result<(ServerAuth, Vec<u8>), AuthError> {
        let req =
            CredentialRequest::<Suite>::deserialize(request).map_err(|_| AuthError::Malformed)?;
        let params = ServerLoginParameters {
            context: Some(context),
            ..Default::default()
        };
        let r = ServerLogin::start(
            &mut OsRng,
            &self.setup,
            Some(self.record.clone()),
            req,
            USER,
            params,
        )
        .map_err(|_| AuthError::Malformed)?;
        Ok((
            ServerAuth {
                state: r.state,
                context: context.to_vec(),
            },
            r.message.serialize().to_vec(),
        ))
    }
}

pub struct ServerAuth {
    state: ServerLogin<Suite>,
    context: Vec<u8>,
}

impl ServerAuth {
    pub fn verify(self, finalization: &[u8]) -> Result<(), AuthError> {
        let f = CredentialFinalization::<Suite>::deserialize(finalization)
            .map_err(|_| AuthError::Malformed)?;
        let params = ServerLoginParameters {
            context: Some(&self.context),
            ..Default::default()
        };
        self.state
            .finish(f, params)
            .map(drop)
            .map_err(|_| AuthError::WrongPassword)
    }
}

pub struct ClientAuth {
    state: ClientLogin<Suite>,
    password: Zeroizing<String>,
}

impl ClientAuth {
    pub fn start(password: Zeroizing<String>) -> Result<(Self, Vec<u8>), AuthError> {
        let r = ClientLogin::<Suite>::start(&mut OsRng, password.as_bytes())
            .map_err(|_| AuthError::Setup)?;
        Ok((
            Self {
                state: r.state,
                password,
            },
            r.message.serialize().to_vec(),
        ))
    }

    /// Costoso (Argon2). Falla si la contraseña, las claves o la conexión no coinciden.
    pub fn finish(self, response: &[u8], context: &[u8]) -> Result<Vec<u8>, AuthError> {
        let resp =
            CredentialResponse::<Suite>::deserialize(response).map_err(|_| AuthError::Malformed)?;
        let params = ClientLoginFinishParameters {
            context: Some(context),
            ..Default::default()
        };
        let r = self
            .state
            .finish(&mut OsRng, self.password.as_bytes(), resp, params)
            .map_err(|_| AuthError::WrongPassword)?;
        Ok(r.message.serialize().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(
        server: &PasswordServer,
        pw: &str,
        ctx_host: &[u8],
        ctx_client: &[u8],
    ) -> Result<(), AuthError> {
        let (c, m1) = ClientAuth::start(Zeroizing::new(pw.into()))?;
        let (s, m2) = server.respond(&m1, ctx_host)?;
        s.verify(&c.finish(&m2, ctx_client)?)
    }

    #[test]
    fn contrasena_y_contexto() {
        let s = PasswordServer::new("AB2DEF3H").unwrap();
        let ctx = auth_context(&[1; 32], &[2; 32], &[3; 32]);
        assert_eq!(login(&s, "AB2DEF3H", &ctx, &ctx), Ok(()));
        assert_eq!(
            login(&s, "AB2DEF3J", &ctx, &ctx),
            Err(AuthError::WrongPassword)
        );
        for other in [
            auth_context(&[9; 32], &[2; 32], &[3; 32]),
            auth_context(&[1; 32], &[9; 32], &[3; 32]),
            auth_context(&[1; 32], &[2; 32], &[9; 32]),
        ] {
            assert_eq!(
                login(&s, "AB2DEF3H", &ctx, &other),
                Err(AuthError::WrongPassword)
            );
        }
    }

    #[test]
    fn mensajes_repetidos_o_alterados() {
        let s = PasswordServer::new("AB2DEF3H").unwrap();
        let (c, m1) = ClientAuth::start(Zeroizing::new("AB2DEF3H".into())).unwrap();
        let (s1, m2) = s.respond(&m1, b"x").unwrap();
        let m3 = c.finish(&m2, b"x").unwrap();
        assert_eq!(s1.verify(&m3), Ok(()));
        // Repetir la misma confirmación en un intento nuevo no sirve.
        let (s2, _) = s.respond(&m1, b"x").unwrap();
        assert_eq!(s2.verify(&m3), Err(AuthError::WrongPassword));
        assert!(matches!(
            s.respond(b"basura", b"x"),
            Err(AuthError::Malformed)
        ));
        assert!(matches!(
            s.respond(&[0xFF; 96], b"x"),
            Err(AuthError::Malformed)
        ));
    }
}
