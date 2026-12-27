//! Servidor propio: relay de iroh y directorio de ID en un solo proceso.
//!
//! No ve el contenido de las sesiones ni las contraseñas. Sí ve direcciones IP, claves públicas,
//! horarios y volumen. No guarda nada de eso: solo qué ID corresponde a cada clave.
#![forbid(unsafe_code)]
use std::{
    collections::HashMap,
    fs, io,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use data_encoding::BASE32_NOPAD;
use dch_crypto::{DeviceId, PublicKey};
use dch_proto::{Answer, Ask, DIRECTORY_ALPN, MAX_DIRECTORY};
use dch_transport::ServerCode;
use iroh::{
    Endpoint, RelayMode, RelayUrl, SecretKey,
    endpoint::{Connection, QuicTransportConfig, presets},
};
use iroh_relay::{
    RelayMap, RelayQuicConfig,
    server::{
        Access, AccessControl, AcmeConfig, CertConfig, ClientRequest, QuicConfig, RelayConfig,
        Server as Relay, ServerConfig, TlsConfig,
    },
};
use rand::{RngCore, rngs::OsRng};
use rusqlite::{Connection as Db, OptionalExtension, params};
use tokio::task::JoinHandle;

pub type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Búsquedas por minuto y equipo: recorrer los 900 millones de ID debe ser inviable.
const FINDS: u32 = 30;
const MAX_DEVICES: i64 = 1_000_000;

pub enum Listen {
    /// Certificado automático de Let's Encrypt. Requiere que el dominio apunte aquí.
    Domain { name: String, email: Option<String> },
    /// Sin TLS: solo para pruebas o detrás de un proxy que lo añada.
    Http { at: SocketAddr, url: Option<String> },
}
pub struct Options {
    pub data: PathBuf,
    pub listen: Listen,
    /// Puerto UDP para hablar directamente con el directorio. 0 elige uno.
    pub udp: u16,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lee un secreto de 32 bytes o lo crea la primera vez.
fn secret(p: &Path) -> io::Result<[u8; 32]> {
    match fs::read(p) {
        Ok(b) => b
            .try_into()
            .map_err(|_| io::Error::other(format!("{} está dañado", p.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut b = [0; 32];
            OsRng.fill_bytes(&mut b);
            let mut o = fs::OpenOptions::new();
            o.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            io::Write::write_all(&mut o.open(p)?, &b)?;
            Ok(b)
        }
        Err(e) => Err(e),
    }
}

/// Solo se admite a quien trae el acceso incluido en el código.
#[derive(Debug)]
struct Token(String);
impl AccessControl for Token {
    async fn on_connect(&self, r: &ClientRequest) -> Access {
        // Se compara completo siempre, sin revelar por el tiempo cuántas letras coinciden.
        let given = r.auth_token().unwrap_or_default();
        let same = given.len() == self.0.len()
            && given
                .bytes()
                .zip(self.0.bytes())
                .fold(0, |a, (x, y)| a | (x ^ y))
                == 0;
        if same {
            Access::Allow
        } else {
            Access::Deny { reason: None }
        }
    }
}

struct Directory {
    db: Mutex<Db>,
    /// Conexiones abiertas por equipo.
    online: Mutex<HashMap<PublicKey, u32>>,
    finds: Mutex<HashMap<PublicKey, (Instant, u32)>>,
}
impl Directory {
    fn open(p: &Path) -> Res<Self> {
        let db = Db::open(p)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
             CREATE TABLE IF NOT EXISTS devices(id INTEGER PRIMARY KEY, key BLOB NOT NULL UNIQUE) STRICT;",
        )?;
        Ok(Self {
            db: db.into(),
            online: Mutex::default(),
            finds: Mutex::default(),
        })
    }

    /// ID reservado para esta clave: el suyo de siempre o el primer candidato libre.
    fn register(&self, key: &PublicKey) -> rusqlite::Result<Option<u32>> {
        let db = lock(&self.db);
        let mine = db
            .query_row("SELECT id FROM devices WHERE key=?1", [key], |r| r.get(0))
            .optional()?;
        if mine.is_some() {
            return Ok(mine);
        }
        let n: i64 = db.query_row("SELECT count(*) FROM devices", [], |r| r.get(0))?;
        if n >= MAX_DEVICES {
            return Ok(None);
        }
        for c in 0..DeviceId::CANDIDATES {
            let id = DeviceId::derive(key, c).as_u32();
            let sql = "INSERT INTO devices(id,key) VALUES(?1,?2) ON CONFLICT(id) DO NOTHING";
            if db.execute(sql, params![id, key])? == 1 {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    fn find(&self, who: PublicKey, id: u32) -> rusqlite::Result<Answer> {
        {
            let mut f = lock(&self.finds);
            f.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(60));
            let (_, n) = f.entry(who).or_insert((Instant::now(), 0));
            *n += 1;
            if *n > FINDS {
                return Ok(Answer::TooMany);
            }
        }
        let key: Option<PublicKey> = lock(&self.db)
            .query_row("SELECT key FROM devices WHERE id=?1", [id], |r| r.get(0))
            .optional()?;
        // "No existe" y "no está conectado" se responden igual.
        Ok(match key {
            Some(k) if lock(&self.online).contains_key(&k) => Answer::Found(k),
            _ => Answer::NotFound,
        })
    }
}

/// Marca el equipo como conectado mientras viva.
struct Online(Arc<Directory>, PublicKey);
impl Online {
    fn new(d: &Arc<Directory>, k: PublicKey) -> Self {
        *lock(&d.online).entry(k).or_default() += 1;
        Self(d.clone(), k)
    }
}
impl Drop for Online {
    fn drop(&mut self) {
        let mut m = lock(&self.0.online);
        if let Some(n) = m.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.1);
            }
        }
    }
}

async fn attend(d: Arc<Directory>, c: Connection) {
    let who = *c.remote_id().as_bytes();
    let mut online = None;
    while let Ok((mut tx, mut rx)) = c.accept_bi().await {
        let ask = tokio::time::timeout(Duration::from_secs(10), rx.read_to_end(MAX_DIRECTORY));
        let Ok(Ok(raw)) = ask.await else { break };
        let answer = match Ask::decode(&raw) {
            Ok(Ask::Register) => d.register(&who).map(|r| match r {
                Some(id) => {
                    online.get_or_insert_with(|| Online::new(&d, who));
                    Answer::Registered(id)
                }
                None => Answer::TooMany,
            }),
            Ok(Ask::Find(id)) => d.find(who, id),
            Err(_) => break,
        };
        match answer {
            Ok(a) => {
                if tx.write_all(&a.encode()).await.is_err() || tx.finish().is_err() {
                    break;
                }
            }
            Err(e) => {
                tracing::error!("base de datos: {e}");
                break;
            }
        }
    }
    c.close(0u32.into(), b"");
}

pub struct Server {
    relay: Relay,
    ep: Endpoint,
    code: ServerCode,
    task: JoinHandle<()>,
}

impl Server {
    pub async fn start(o: Options) -> Res<Self> {
        fs::create_dir_all(&o.data)?;
        let key = SecretKey::from_bytes(&secret(&o.data.join("servidor.key"))?);
        let token = BASE32_NOPAD
            .encode(&secret(&o.data.join("acceso.key"))?)
            .to_ascii_lowercase();
        let any = |port| SocketAddr::new(IpAddr::from([0, 0, 0, 0]), port);

        let mut config = ServerConfig::default();
        let (mut relay, quic) = match &o.listen {
            Listen::Http { at, .. } => (RelayConfig::new(*at), None),
            Listen::Domain { name, email } => {
                let acme = AcmeConfig::letsencrypt(true)
                    .domains(vec![name.clone()])
                    .contact(email.iter().map(|e| format!("mailto:{e}")).collect())
                    .cache_path(o.data.join("certificados"));
                let provider = iroh_relay::tls::default_provider();
                let builder = rustls::ServerConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()?
                    .with_no_client_auth();
                let cert = CertConfig::LetsEncrypt {
                    acme_config: acme,
                    server_config_builder: builder,
                };
                let mut r = RelayConfig::new(any(80));
                r.tls = Some(TlsConfig::new(any(443), cert));
                (
                    r,
                    Some(QuicConfig::new(any(RelayQuicConfig::default().port))),
                )
            }
        };
        relay.access = Arc::new(Token(token.clone()));
        config.relay = Some(relay);
        config.quic = quic;
        let relay = Relay::spawn(config).await?;
        let url: RelayUrl = match &o.listen {
            Listen::Domain { name, .. } => format!("https://{name}").parse()?,
            Listen::Http { url: Some(u), .. } => u.parse()?,
            Listen::Http { .. } => {
                let at = relay.http_addr().ok_or("el relay no abrió su puerto")?;
                format!("http://{at}").parse()?
            }
        };
        let code = ServerCode {
            relay: url.clone(),
            key: *key.public().as_bytes(),
            token: token.clone(),
        };

        let home = iroh_relay::RelayConfig::new(
            url.clone(),
            (url.scheme() == "https").then(RelayQuicConfig::default),
        )
        .with_auth_token(token);
        let map = RelayMap::empty();
        map.insert(url, home.into());
        // Un equipo solo necesita hacer preguntas cortas.
        let quic = QuicTransportConfig::builder()
            .max_concurrent_bidi_streams(4u32.into())
            .max_concurrent_uni_streams(0u32.into())
            .build();
        let ep = Endpoint::builder(presets::Minimal)
            .secret_key(key)
            .alpns(vec![DIRECTORY_ALPN.to_vec()])
            .transport_config(quic)
            .relay_mode(RelayMode::Custom(map))
            .clear_ip_transports()
            .bind_addr(any(o.udp))?
            .bind()
            .await?;
        let d = Arc::new(Directory::open(&o.data.join("equipos.db"))?);
        let e = ep.clone();
        let task = tokio::spawn(async move {
            while let Some(i) = e.accept().await {
                let d = d.clone();
                tokio::spawn(async move {
                    if let Ok(Ok(c)) = tokio::time::timeout(Duration::from_secs(15), i).await {
                        attend(d, c).await
                    }
                });
            }
        });
        Ok(Self {
            relay,
            ep,
            code,
            task,
        })
    }

    /// Lo que se pega en los ajustes de cada equipo. Incluye el acceso: no debe publicarse.
    pub fn code(&self) -> &ServerCode {
        &self.code
    }

    pub async fn stop(self) {
        self.task.abort();
        self.ep.close().await;
        let _ = self.relay.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> Directory {
        Directory::open(Path::new(":memory:")).unwrap()
    }
    #[test]
    fn el_id_se_conserva_y_las_coincidencias_se_resuelven() {
        let d = dir();
        let first = DeviceId::derive(&[1; 32], 0).as_u32();
        // Otro equipo ya tenía ese número.
        lock(&d.db)
            .execute(
                "INSERT INTO devices VALUES(?1,?2)",
                params![first, [2u8; 32]],
            )
            .unwrap();
        let id = d.register(&[1; 32]).unwrap().unwrap();
        assert_eq!(id, DeviceId::derive(&[1; 32], 1).as_u32());
        assert_eq!(d.register(&[1; 32]).unwrap(), Some(id));
        assert_eq!(d.register(&[2; 32]).unwrap(), Some(first));
    }
    #[test]
    fn solo_se_encuentra_lo_conectado_y_con_limite() {
        let d = Arc::new(dir());
        let id = d.register(&[1; 32]).unwrap().unwrap();
        assert_eq!(d.find([9; 32], id).unwrap(), Answer::NotFound);
        let (a, b) = (Online::new(&d, [1; 32]), Online::new(&d, [1; 32]));
        drop(a);
        assert_eq!(d.find([9; 32], id).unwrap(), Answer::Found([1; 32]));
        drop(b);
        assert_eq!(d.find([9; 32], id).unwrap(), Answer::NotFound);
        for _ in 0..FINDS {
            let _ = d.find([9; 32], 5);
        }
        assert_eq!(d.find([9; 32], id).unwrap(), Answer::TooMany);
        assert_eq!(d.find([8; 32], id).unwrap(), Answer::NotFound);
    }
}
