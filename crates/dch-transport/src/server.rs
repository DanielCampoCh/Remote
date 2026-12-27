//! Servidor propio: relay y directorio de ID. Sin él, solo hay red local.
//!
//! El servidor solo sirve para encontrarse y reenviar datos ya cifrados. No autentica a nadie
//! ante el usuario: si mintiera sobre una clave, la contraseña fallaría.
use std::{
    fmt,
    str::FromStr,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use data_encoding::BASE32_NOPAD;
use dch_crypto::{DeviceId, PublicKey};
use dch_proto::{Answer, Ask, DIRECTORY_ALPN, MAX_DIRECTORY};
use iroh::{Endpoint, EndpointAddr, RelayUrl, endpoint::Connection};
use iroh_relay::{RelayConfig, RelayQuicConfig};
use tokio::{sync::watch, task::JoinHandle, time::timeout};

const WAIT: Duration = Duration::from_secs(15);

/// Lo que el usuario pega en Ajustes: `https://dominio/#CLAVE.ACCESO`.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerCode {
    pub relay: RelayUrl,
    pub key: PublicKey,
    /// Impide que desconocidos usen el relay. No protege las sesiones, que van cifradas aparte.
    pub token: String,
}
impl fmt::Display for ServerCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = BASE32_NOPAD.encode(&self.key).to_ascii_lowercase();
        write!(f, "{}#{key}.{}", self.relay, self.token)
    }
}
impl fmt::Debug for ServerCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ServerCode({})", self.relay)
    }
}
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("el código del servidor no es válido; cópialo completo, tal como lo muestra el servidor")]
pub struct BadCode;
impl FromStr for ServerCode {
    type Err = BadCode;
    fn from_str(s: &str) -> Result<Self, BadCode> {
        let (url, rest) = s.trim().split_once('#').ok_or(BadCode)?;
        let (key, token) = rest.split_once('.').ok_or(BadCode)?;
        let raw = BASE32_NOPAD.decode(key.to_ascii_uppercase().as_bytes());
        let ok = (url.starts_with("https://") || url.starts_with("http://"))
            && token.len() >= 16
            && token.bytes().all(|b| b.is_ascii_alphanumeric());
        if !ok {
            return Err(BadCode);
        }
        Ok(Self {
            relay: url.parse().map_err(|_| BadCode)?,
            key: raw.ok().and_then(|r| r.try_into().ok()).ok_or(BadCode)?,
            token: token.into(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerState {
    /// Sin configurar.
    Off,
    Connecting,
    Online,
}

#[derive(Default)]
struct Current {
    relay: Option<RelayUrl>,
    task: Option<JoinHandle<()>>,
}
impl Drop for Current {
    fn drop(&mut self) {
        if let Some(t) = &self.task {
            t.abort()
        }
    }
}

pub(crate) struct Server {
    ep: Endpoint,
    id: watch::Sender<DeviceId>,
    state: Arc<watch::Sender<ServerState>>,
    conn: Arc<Mutex<Option<Connection>>>,
    current: tokio::sync::Mutex<Current>,
}

async fn ask(c: &Connection, a: Ask) -> Option<Answer> {
    let talk = async {
        let (mut tx, mut rx) = c.open_bi().await.ok()?;
        tx.write_all(&a.encode()).await.ok()?;
        tx.finish().ok()?;
        Answer::decode(&rx.read_to_end(MAX_DIRECTORY).await.ok()?).ok()
    };
    timeout(WAIT, talk).await.ok()?
}

impl Server {
    pub fn new(ep: Endpoint, id: watch::Sender<DeviceId>) -> Self {
        Self {
            ep,
            id,
            state: Arc::new(watch::channel(ServerState::Off).0),
            conn: Arc::default(),
            current: tokio::sync::Mutex::default(),
        }
    }
    pub fn state(&self) -> watch::Receiver<ServerState> {
        self.state.subscribe()
    }
    pub fn relay(&self) -> Option<RelayUrl> {
        let c = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        c.as_ref()?;
        drop(c);
        self.current.try_lock().ok()?.relay.clone()
    }

    pub async fn set(&self, code: Option<ServerCode>) {
        let mut cur = self.current.lock().await;
        if let Some(t) = cur.task.take() {
            t.abort();
            let _ = t.await;
        }
        if let Some(r) = cur.relay.take() {
            self.ep.remove_relay(&r).await;
        }
        let old = self
            .conn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(c) = old {
            c.close(0u32.into(), b"")
        }
        let Some(code) = code else {
            self.state.send_replace(ServerState::Off);
            return;
        };
        self.state.send_replace(ServerState::Connecting);
        // El descubrimiento de la dirección pública (QUIC) necesita el certificado del dominio.
        let https = code.relay.scheme() == "https";
        let config = RelayConfig::new(code.relay.clone(), https.then(RelayQuicConfig::default))
            .with_auth_token(code.token.clone());
        self.ep
            .insert_relay(code.relay.clone(), config.into())
            .await;
        cur.relay = Some(code.relay.clone());
        cur.task = Some(tokio::spawn(follow(
            self.ep.clone(),
            code,
            self.id.clone(),
            self.state.clone(),
            self.conn.clone(),
        )));
    }

    /// Clave del equipo que tiene ese ID, si está conectado al servidor.
    pub async fn find(&self, id: DeviceId) -> Option<Answer> {
        let c = self
            .conn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        ask(&c?, Ask::Find(id.as_u32())).await
    }
}

/// Mantiene la conexión con el directorio mientras el servidor esté configurado.
async fn follow(
    ep: Endpoint,
    code: ServerCode,
    id: watch::Sender<DeviceId>,
    state: Arc<watch::Sender<ServerState>>,
    slot: Arc<Mutex<Option<Connection>>>,
) {
    let put = |c| *slot.lock().unwrap_or_else(PoisonError::into_inner) = c;
    let mut pause = Duration::from_secs(1);
    let Ok(key) = iroh::PublicKey::from_bytes(&code.key) else {
        return tracing::error!("clave de servidor no válida");
    };
    loop {
        let addr = EndpointAddr::new(key).with_relay_url(code.relay.clone());
        match timeout(WAIT, ep.connect(addr, DIRECTORY_ALPN)).await {
            Ok(Ok(c)) => match ask(&c, Ask::Register).await {
                Some(Answer::Registered(n)) => {
                    // Solo se acepta un ID que corresponda a la clave propia.
                    match n.to_string().parse::<DeviceId>() {
                        Ok(n) if n.belongs_to(ep.id().as_bytes()) => {
                            id.send_if_modified(|v| std::mem::replace(v, n) != n);
                        }
                        _ => tracing::warn!("el servidor asignó un ID que no corresponde"),
                    }
                    tracing::info!("conectado al servidor {}", code.relay);
                    pause = Duration::from_secs(1);
                    put(Some(c.clone()));
                    state.send_replace(ServerState::Online);
                    let why = c.closed().await;
                    tracing::info!("se perdió el servidor: {why}");
                    put(None);
                    state.send_replace(ServerState::Connecting);
                }
                r => {
                    tracing::warn!("el servidor no aceptó el registro: {r:?}");
                    c.close(0u32.into(), b"");
                }
            },
            Ok(Err(e)) => tracing::debug!("sin servidor: {e}"),
            Err(_) => tracing::debug!("sin servidor: no responde"),
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(Duration::from_secs(30));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codigo_del_servidor() {
        let c = ServerCode {
            relay: "https://relay.ejemplo.com".parse().unwrap(),
            key: [9; 32],
            token: "abcdefghij0123456789".into(),
        };
        assert_eq!(c.to_string().parse(), Ok(c.clone()));
        assert_eq!(format!(" {c}\n").parse(), Ok(c.clone()));
        for bad in [
            "",
            "https://a.com",
            "https://a.com/#x.abcdefghij0123456789",
            "ftp://a.com/#",
            "https://a.com/#..",
        ] {
            assert_eq!(bad.parse::<ServerCode>(), Err(BadCode), "{bad}");
        }
        assert!(!format!("{c:?}").contains(&c.token));
    }
}
