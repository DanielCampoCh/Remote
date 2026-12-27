use std::{net::SocketAddr, time::Duration};

use dch_crypto::PublicKey;
use dch_proto::{Body, CloseCode, ProtoError};
use iroh::{
    TransportAddr,
    endpoint::{Connection, ConnectionError, ReadToEndError, RecvStream, SendStream},
};

/// Conexión cifrada con un equipo cuya clave ya comprobó TLS.
#[derive(Clone)]
pub struct Link {
    conn: Connection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Direct(SocketAddr),
    Relay,
    Unknown,
}

/// Cómo terminó una conexión.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Closed {
    pub code: Option<CloseCode>,
    pub detail: u32,
    pub by_peer: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("conexión cerrada")]
    Closed,
    #[error(transparent)]
    Proto(#[from] ProtoError),
    #[error("no se pudo vincular la autenticación al canal")]
    Binding,
}

impl Link {
    pub(crate) fn new(conn: Connection) -> Self {
        Self { conn }
    }
    pub fn remote_key(&self) -> PublicKey {
        *self.conn.remote_id().as_bytes()
    }

    /// Valor que solo comparten los dos extremos de esta conexión TLS.
    pub fn channel_binding(&self) -> Result<[u8; 32], LinkError> {
        let mut out = [0u8; 32];
        self.conn
            .export_keying_material(&mut out, b"EXPORTER-dch-remote-auth", b"")
            .map_err(|_| LinkError::Binding)?;
        Ok(out)
    }

    pub async fn open_control(&self) -> Result<Control, LinkError> {
        let (tx, rx) = self.conn.open_bi().await.map_err(|_| LinkError::Closed)?;
        // Por delante del vídeo: aquí viajan la entrada y el cierre.
        let _ = tx.set_priority(10);
        Ok(Control {
            tx,
            rx,
            buf: vec![],
        })
    }
    pub async fn accept_control(&self) -> Result<Control, LinkError> {
        let (tx, rx) = self.conn.accept_bi().await.map_err(|_| LinkError::Closed)?;
        // Por delante del vídeo: aquí viajan la entrada y el cierre.
        let _ = tx.set_priority(10);
        Ok(Control {
            tx,
            rx,
            buf: vec![],
        })
    }

    pub fn close(&self, code: CloseCode, detail: u32) {
        self.conn
            .close((code as u32).into(), detail.to_string().as_bytes())
    }

    pub async fn closed(&self) -> Closed {
        match self.conn.closed().await {
            ConnectionError::ApplicationClosed(c) => Closed {
                code: CloseCode::from_u64(c.error_code.into_inner()),
                detail: std::str::from_utf8(&c.reason)
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0),
                by_peer: true,
            },
            ConnectionError::LocallyClosed => Closed {
                code: None,
                detail: 0,
                by_peer: false,
            },
            _ => Closed {
                code: None,
                detail: 0,
                by_peer: true,
            },
        }
    }

    pub fn route(&self) -> (Route, Duration) {
        self.conn.paths().iter().find(|p| p.is_selected()).map_or(
            (Route::Unknown, Duration::ZERO),
            |p| {
                let r = match p.remote_addr() {
                    TransportAddr::Ip(a) => Route::Direct(*a),
                    TransportAddr::Relay(_) => Route::Relay,
                    _ => Route::Unknown,
                };
                (r, p.rtt())
            },
        )
    }
}

impl Link {
    /// Cuántos flujos de un solo sentido puede abrir el otro extremo. Al conectar, ninguno.
    pub fn allow_streams(&self, n: u32) {
        self.conn.set_max_concurrent_uni_streams(n.into())
    }

    /// Operaciones de archivos simultáneas que puede abrir el controlador.
    pub fn allow_files(&self, n: u32) {
        // Uno más: el canal de control.
        self.conn.set_max_concurrent_bi_streams((n + 1).into())
    }
    pub async fn open_files(&self) -> Result<FileStream, LinkError> {
        let (tx, rx) = self.conn.open_bi().await.map_err(|_| LinkError::Closed)?;
        // Por detrás de la imagen y del control.
        let _ = tx.set_priority(-10);
        Ok(FileStream { rx, tx })
    }
    /// Se puede cancelar sin perder datos.
    pub async fn accept_files(&self) -> Result<FileStream, LinkError> {
        let (tx, rx) = self.conn.accept_bi().await.map_err(|_| LinkError::Closed)?;
        let _ = tx.set_priority(-10);
        Ok(FileStream { rx, tx })
    }

    /// Envía un bloque completo en su propio flujo.
    pub async fn send_block(&self, data: &[u8]) -> Result<(), LinkError> {
        let closed = |_| LinkError::Closed;
        let mut tx = self.conn.open_uni().await.map_err(closed)?;
        tx.write_all(data).await.map_err(|_| LinkError::Closed)?;
        tx.finish().map_err(|_| LinkError::Closed)
    }

    /// Recibe el siguiente bloque, en el orden en que se enviaron. No cancelar a medias.
    pub async fn recv_block(&self, max: usize) -> Result<Vec<u8>, LinkError> {
        let mut rx = self
            .conn
            .accept_uni()
            .await
            .map_err(|_| LinkError::Closed)?;
        match rx.read_to_end(max).await {
            Ok(v) => Ok(v),
            Err(ReadToEndError::TooLong) => Err(ProtoError::TooLarge(max).into()),
            Err(_) => Err(LinkError::Closed),
        }
    }

    /// Envío sin garantía de entrega. Se descarta en silencio si no cabe.
    pub fn send_datagram(&self, data: Vec<u8>) {
        let _ = self.conn.send_datagram(data.into());
    }
    /// Se puede cancelar sin perder datos.
    pub async fn recv_datagram(&self) -> Result<Vec<u8>, LinkError> {
        let b = self.conn.read_datagram().await;
        b.map(|b| b.to_vec()).map_err(|_| LinkError::Closed)
    }
}

/// Flujo propio de una operación de archivos. Al soltarlo se interrumpe.
pub struct FileStream {
    pub rx: RecvStream,
    pub tx: SendStream,
}

/// Canal de control: mensajes completos y ordenados.
pub struct Control {
    tx: SendStream,
    rx: RecvStream,
    buf: Vec<u8>,
}

impl Control {
    /// No cancelar a medias: dejaría un mensaje incompleto.
    pub async fn send(&mut self, m: Body) -> Result<(), LinkError> {
        self.tx
            .write_all(&dch_proto::encode(m)?)
            .await
            .map_err(|_| LinkError::Closed)
    }

    /// Se puede cancelar sin perder datos: lo leído queda en `buf`.
    pub async fn recv(&mut self) -> Result<Body, LinkError> {
        let mut chunk = [0u8; 4096];
        loop {
            if let Some(m) = dch_proto::decode(&mut self.buf)? {
                return Ok(m);
            }
            match self.rx.read(&mut chunk).await {
                Ok(Some(n)) => self.buf.extend(chunk.iter().take(n)),
                _ => return Err(LinkError::Closed),
            }
        }
    }
}
