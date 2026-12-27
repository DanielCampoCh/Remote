//! Conexiones entre equipos. Es el único crate que conoce iroh.
//!
//! Parte de `presets::Minimal`: sin DNS, relays ni directorios de terceros, y sin UPnP.
#![forbid(unsafe_code)]
mod discovery;
mod link;
mod locator;
mod server;

use std::{
    io,
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use dch_crypto::{DeviceId, Identity, PublicKey};
use dch_proto::{ALPN, Answer};
use iroh::{
    Endpoint, EndpointAddr, RelayMode, SecretKey,
    endpoint::{Incoming, QuicTransportConfig, presets},
};

pub use link::{Closed, Control, FileStream, Link, LinkError, Route};
pub use server::{BadCode, ServerCode, ServerState};
use tokio::sync::watch;

/// Puerto UDP del localizador (conexión escribiendo solo la IP).
pub const LOCATOR_PORT: u16 = 47110;

#[derive(Clone, Copy, Debug)]
pub struct NodeOptions {
    /// Anunciar este equipo en la red local.
    pub advertise: bool,
    /// Escuchar los anuncios de otros equipos.
    pub discover: bool,
    /// Responder a quien escriba la IP. `None` lo desactiva; el puerto 0 elige uno libre.
    pub locator_port: Option<u16>,
    /// Limitar a una interfaz. `None` usa todas.
    pub bind: Option<IpAddr>,
    /// Sin conexiones directas: todo pasa por el servidor. Para redes que bloquean UDP y pruebas.
    pub relay_only: bool,
}

impl Default for NodeOptions {
    fn default() -> Self {
        Self {
            advertise: true,
            discover: true,
            locator_port: Some(LOCATOR_PORT),
            bind: None,
            relay_only: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    #[error("no se pudo abrir la red: {0}")]
    Bind(String),
    #[error(
        "ningún equipo de la red anuncia ese ID; comprueba que está encendido o conecta escribiendo su IP. Si tampoco funciona, revisa el cortafuegos de Windows en ambos equipos"
    )]
    NotFound,
    /// Dos equipos anuncian el mismo ID: coincidencia o suplantación. No se elige por el usuario.
    #[error("varios equipos anuncian el mismo ID; conecte escribiendo la IP")]
    Ambiguous,
    #[error("no hay respuesta en esa dirección")]
    NoAnswer,
    #[error("ese equipo no está conectado: comprueba el ID y que tenga la aplicación abierta")]
    Offline,
    #[error("demasiadas búsquedas; espera un minuto")]
    TooMany,
    #[error("no se pudo conectar: {0}")]
    Connect(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Equipo localizado. La clave aún no está autenticada: lo hace la contraseña.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub key: PublicKey,
    pub id: DeviceId,
    pub addrs: Vec<SocketAddr>,
    /// Relay por el que se le encuentra, si no está en la red local.
    pub relay: Option<String>,
}

pub struct Node {
    ep: Endpoint,
    id: watch::Receiver<DeviceId>,
    server: server::Server,
    peers: Option<discovery::Discovery>,
    locator: Option<locator::Locator>,
}

impl Node {
    pub async fn bind(identity: &Identity, o: NodeOptions) -> Result<Self, NodeError> {
        let e = |e: &dyn std::fmt::Display| NodeError::Bind(e.to_string());
        // El servidor puede asignar otro si el primero ya está ocupado.
        let (id_tx, id) = watch::channel(identity.device_id());
        // Antes de autenticar solo hace falta un flujo. La Fase 2.1 de vídeo ampliará el límite
        // en cada conexión ya aceptada.
        let quic = QuicTransportConfig::builder()
            .max_concurrent_bidi_streams(1u32.into())
            .max_concurrent_uni_streams(0u32.into())
            .build();
        let mut b = Endpoint::builder(presets::Minimal)
            .secret_key(SecretKey::from_bytes(identity.seed()))
            .alpns(vec![ALPN.to_vec()])
            .transport_config(quic)
            // Vacío: no se usa ningún relay hasta configurar el servidor propio.
            .relay_mode(RelayMode::Custom(iroh_relay::RelayMap::empty()));
        if o.relay_only {
            b = b.clear_ip_transports();
        } else if let Some(ip) = o.bind {
            b = b
                .clear_ip_transports()
                .bind_addr(SocketAddr::new(ip, 0))
                .map_err(|x| e(&x))?;
        }
        let ep = b.bind().await.map_err(|x| e(&x))?;
        let peers = if o.advertise || o.discover {
            let d = discovery::Discovery::start(&ep, id.clone(), o.advertise, o.discover);
            Some(d.map_err(|x| e(&x))?)
        } else {
            None
        };
        let locator = match o.locator_port {
            None => None,
            Some(port) => {
                let quic_port = ep
                    .bound_sockets()
                    .iter()
                    .find(|a| a.is_ipv4())
                    .map(|a| a.port());
                let at = SocketAddr::new(o.bind.unwrap_or(IpAddr::from([0, 0, 0, 0])), port);
                match quic_port {
                    // Puerto ocupado: el resto funciona, así que se avisa y se continúa.
                    Some(q) => locator::Locator::start(at, *ep.id().as_bytes(), id.clone(), q)
                        .await
                        .inspect_err(|x| tracing::warn!("localizador inactivo en {at}: {x}"))
                        .ok(),
                    None => None,
                }
            }
        };
        Ok(Self {
            server: server::Server::new(ep.clone(), id_tx),
            ep,
            id,
            peers,
            locator,
        })
    }

    pub fn id(&self) -> DeviceId {
        *self.id.borrow()
    }

    /// Usa un servidor propio para Internet, o ninguno.
    pub async fn set_server(&self, code: Option<ServerCode>) {
        self.server.set(code).await
    }
    pub fn server_state(&self) -> watch::Receiver<ServerState> {
        self.server.state()
    }
    pub fn key(&self) -> PublicKey {
        *self.ep.id().as_bytes()
    }
    pub fn local_addrs(&self) -> Vec<SocketAddr> {
        self.ep.addr().ip_addrs().copied().collect()
    }
    pub fn bound(&self) -> Vec<SocketAddr> {
        self.ep.bound_sockets()
    }
    /// Dirección del localizador, si está activo.
    pub fn locator(&self) -> Option<SocketAddr> {
        self.locator.as_ref().map(|l| l.addr)
    }

    /// Empieza o deja de anunciar este equipo en la red local.
    pub fn set_advertise(&self, on: bool) {
        if let Some(p) = &self.peers {
            p.set_advertise(on)
        }
    }

    /// Equipos que se anuncian ahora en la red local.
    pub fn nearby(&self) -> Vec<Target> {
        self.peers.as_ref().map(|p| p.list()).unwrap_or_default()
    }

    /// Busca un ID en la red local y, si no aparece, en el servidor propio.
    pub async fn find(&self, id: DeviceId, wait: Duration) -> Result<Target, NodeError> {
        let start = tokio::time::Instant::now();
        let end = start + wait;
        let mut asked = false;
        loop {
            let mut hits = self.nearby().into_iter().filter(|t| t.id == id);
            match (hits.next(), hits.next()) {
                (Some(t), None) => return Ok(t),
                (Some(_), Some(_)) => return Err(NodeError::Ambiguous),
                // La red local es más rápida: se le da un momento de ventaja.
                _ if !asked && start.elapsed() > Duration::from_millis(700) => {
                    asked = true;
                    match (self.server.find(id).await, self.server.relay()) {
                        (Some(Answer::Found(key)), Some(r)) if id.belongs_to(&key) => {
                            return Ok(Target {
                                key,
                                id,
                                addrs: vec![],
                                relay: Some(r.to_string()),
                            });
                        }
                        (Some(Answer::TooMany), _) => return Err(NodeError::TooMany),
                        (Some(Answer::NotFound), _) => return Err(NodeError::Offline),
                        _ => {}
                    }
                }
                _ if tokio::time::Instant::now() >= end => return Err(NodeError::NotFound),
                _ => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }

    /// Pregunta a una dirección qué equipo es.
    pub async fn locate(&self, at: SocketAddr) -> Result<Target, NodeError> {
        locator::ask(at).await
    }

    pub async fn connect(&self, t: &Target) -> Result<Link, NodeError> {
        let key =
            iroh::PublicKey::from_bytes(&t.key).map_err(|e| NodeError::Connect(e.to_string()))?;
        let addr = t
            .addrs
            .iter()
            .fold(EndpointAddr::new(key), |a, s| a.with_ip_addr(*s));
        let addr = match t.relay.as_ref().and_then(|r| r.parse().ok()) {
            Some(r) => addr.with_relay_url(r),
            None => addr,
        };
        self.ep
            .connect(addr, ALPN)
            .await
            .map(Link::new)
            .map_err(|e| NodeError::Connect(e.to_string()))
    }

    /// Siguiente conexión entrante, todavía sin negociar. `None` si el nodo se cerró.
    pub async fn accept(&self) -> Option<Pending> {
        let inner = self.ep.accept().await?;
        let ip = match inner.remote_addr().into() {
            iroh::TransportAddr::Ip(a) => Some(a.ip().to_canonical()),
            _ => None,
        };
        Some(Pending { inner, ip })
    }

    pub async fn close(&self) {
        self.ep.close().await
    }
}

pub struct Pending {
    inner: Incoming,
    pub ip: Option<IpAddr>,
}

impl Pending {
    pub async fn establish(self) -> Result<Link, NodeError> {
        self.inner
            .await
            .map(Link::new)
            .map_err(|e| NodeError::Connect(e.to_string()))
    }
    pub fn refuse(self) {
        self.inner.refuse()
    }
}
