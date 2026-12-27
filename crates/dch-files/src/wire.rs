//! Mensajes de cada operación: longitud (u32) y Protocol Buffers. El contenido va sin envoltorio.
use prost::Message as _;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::{Entry, FileError, Folder};

/// Una lista de 5000 elementos cabe de sobra.
const MAX: usize = 4 * 1024 * 1024;

#[derive(Clone, PartialEq, prost::Message)]
struct Envelope {
    #[prost(oneof = "Message", tags = "1, 2, 3, 4, 5, 6, 7, 8")]
    body: Option<Message>,
}
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum Message {
    #[prost(string, tag = "1")]
    List(String),
    #[prost(message, tag = "2")]
    Folder(Listing),
    /// El controlador quiere enviar un archivo.
    #[prost(message, tag = "3")]
    Put(Offer),
    #[prost(message, tag = "4")]
    Get(Get),
    /// Respuesta a `Get`: lo que se va a enviar y desde dónde.
    #[prost(message, tag = "5")]
    Offer(Offer),
    #[prost(message, tag = "6")]
    Position(Position),
    #[prost(string, tag = "7")]
    Saved(String),
    #[prost(string, tag = "8")]
    Error(String),
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct Offer {
    #[prost(string, tag = "1")]
    pub folder: String,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(uint64, tag = "3")]
    pub size: u64,
    #[prost(int64, tag = "4")]
    pub modified: i64,
    #[prost(uint64, tag = "5")]
    pub offset: u64,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct Get {
    #[prost(string, tag = "1")]
    pub path: String,
    #[prost(message, optional, tag = "2")]
    pub have: Option<Position>,
}
/// Cuánto se tiene ya y su SHA-256.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Position {
    #[prost(uint64, tag = "1")]
    pub offset: u64,
    #[prost(bytes = "vec", tag = "2")]
    pub hash: Vec<u8>,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct Listing {
    #[prost(string, tag = "1")]
    path: String,
    #[prost(message, repeated, tag = "2")]
    entries: Vec<Item>,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Item {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(bool, tag = "2")]
    folder: bool,
    #[prost(uint64, tag = "3")]
    size: u64,
    #[prost(int64, tag = "4")]
    modified: i64,
}
impl From<Folder> for Listing {
    fn from(f: Folder) -> Self {
        let item = |e: Entry| Item {
            name: e.name,
            folder: e.folder,
            size: e.size,
            modified: e.modified,
        };
        Self {
            path: f.path,
            entries: f.entries.into_iter().map(item).collect(),
        }
    }
}
impl From<Listing> for Folder {
    fn from(f: Listing) -> Self {
        let entry = |e: Item| Entry {
            name: e.name,
            folder: e.folder,
            size: e.size,
            modified: e.modified,
        };
        Self {
            path: f.path,
            entries: f.entries.into_iter().map(entry).collect(),
        }
    }
}

pub async fn send(tx: &mut (impl AsyncWrite + Unpin), m: Message) -> Result<(), FileError> {
    let raw = Envelope { body: Some(m) }.encode_to_vec();
    if raw.len() > MAX {
        return Err(FileError::TooMany);
    }
    let mut out = (raw.len() as u32).to_le_bytes().to_vec();
    out.extend(raw);
    tx.write_all(&out).await.map_err(|_| FileError::Lost)?;
    tx.flush().await.map_err(|_| FileError::Lost)
}

pub async fn recv(rx: &mut (impl AsyncRead + Unpin)) -> Result<Message, FileError> {
    let mut n = [0; 4];
    rx.read_exact(&mut n).await.map_err(|_| FileError::Lost)?;
    let n = u32::from_le_bytes(n) as usize;
    if n > MAX {
        return Err(FileError::Protocol);
    }
    let mut raw = vec![];
    // La memoria crece con lo recibido, no con lo anunciado.
    let got = rx.take(n as u64).read_to_end(&mut raw).await;
    if !matches!(got, Ok(g) if g == n) {
        return Err(FileError::Lost);
    }
    match Envelope::decode(raw.as_slice()) {
        Ok(Envelope {
            body: Some(Message::Error(e)),
        }) => Err(FileError::Remote(
            e.chars().filter(|c| !c.is_control()).take(300).collect(),
        )),
        Ok(Envelope { body: Some(m) }) => Ok(m),
        _ => Err(FileError::Protocol),
    }
}
