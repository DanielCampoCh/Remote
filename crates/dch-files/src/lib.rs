//! Transferencia de archivos sobre un flujo cifrado por operación.
//!
//! Lo recibido se escribe en `nombre.dchpart`. Solo si el SHA-256 completo coincide recibe su
//! nombre definitivo, y nunca sustituye a otro archivo. Si se corta, la próxima vez continúa.
#![forbid(unsafe_code)]
mod path;
mod wire;

use std::{
    io::{self, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::{
    fs::{self, File, OpenOptions},
    io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt},
};

pub use path::valid_name;
use wire::{Get, Message, Offer, Position, recv, send};

const CHUNK: usize = 256 * 1024;
const MAX_ENTRIES: usize = 5000;

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("ruta o nombre no admitido")]
    BadPath,
    #[error("no hay permiso para transferir archivos")]
    Forbidden,
    #[error("no hay espacio suficiente en el disco de destino")]
    NoSpace,
    #[error("el archivo llegó alterado y se descartó")]
    Corrupt,
    #[error("el archivo cambió durante la transferencia")]
    Changed,
    #[error("la carpeta tiene demasiados elementos")]
    TooMany,
    #[error("respuesta inesperada del otro equipo")]
    Protocol,
    #[error("se interrumpió la conexión")]
    Lost,
    /// Explicado por el otro equipo.
    #[error("{0}")]
    Remote(String),
    #[error("{0}")]
    Io(String),
}
impl From<io::Error> for FileError {
    fn from(e: io::Error) -> Self {
        Self::Io(match e.kind() {
            io::ErrorKind::PermissionDenied => {
                "Windows no permite acceder a ese archivo o carpeta".into()
            }
            io::ErrorKind::NotFound => "el archivo o la carpeta ya no existe".into(),
            io::ErrorKind::StorageFull => "se llenó el disco de destino".into(),
            _ => e.to_string(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    pub size: u64,
    /// Segundos desde 1970.
    pub modified: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Folder {
    /// Ruta completa. Vacía en la lista de discos.
    pub path: String,
    pub entries: Vec<Entry>,
}

/// Qué ocurrió en el equipo que atiende, para su registro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub name: String,
    pub size: u64,
    /// Llegó a este equipo.
    pub received: bool,
    pub ok: bool,
}

/// Qué se permite ahora. Se consulta también durante la transferencia: retirarlo la corta.
pub trait Gate: Send + Sync {
    fn receive(&self) -> bool;
    fn send(&self) -> bool;
    /// Hay movimiento: la sesión no está inactiva.
    fn moved(&self) {}
}

fn seconds(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

async fn hash_prefix(f: &mut File, len: u64) -> io::Result<Sha256> {
    f.seek(SeekFrom::Start(0)).await?;
    let mut h = Sha256::new();
    let mut left = len;
    let mut b = vec![0; CHUNK];
    while left > 0 {
        let n = left.min(CHUNK as u64) as usize;
        let part = b.get_mut(..n).unwrap_or_default();
        f.read_exact(part).await?;
        h.update(&*part);
        left -= n as u64;
    }
    Ok(h)
}

/// Archivo a medio recibir.
struct Part {
    file: File,
    path: PathBuf,
    dir: PathBuf,
    name: String,
    have: u64,
    hash: Sha256,
}

impl Part {
    async fn open(target: &Path, size: u64) -> Result<Self, FileError> {
        let dir = target.parent().ok_or(FileError::BadPath)?.to_path_buf();
        let name = target.file_name().and_then(|n| n.to_str());
        let name = name.ok_or(FileError::BadPath)?.to_owned();
        fs::create_dir_all(&dir).await?;
        let path = dir.join(format!("{name}.dchpart"));
        // Un enlace con ese nombre haría escribir en otro sitio.
        if let Ok(m) = fs::symlink_metadata(&path).await
            && !m.is_file()
        {
            return Err(FileError::BadPath);
        }
        let mut o = OpenOptions::new();
        o.read(true).write(true).create(true).truncate(false);
        // Nadie más puede escribirlo a la vez.
        #[cfg(windows)]
        o.share_mode(1);
        let mut file = o.open(&path).await?;
        let mut have = file.metadata().await?.len();
        if have > size {
            have = 0;
        }
        let hash = hash_prefix(&mut file, have).await?;
        Ok(Self {
            file,
            path,
            dir,
            name,
            have,
            hash,
        })
    }

    fn position(&self) -> Position {
        Position {
            offset: self.have,
            hash: self.hash.clone().finalize().to_vec(),
        }
    }

    /// Continúa desde `at`: lo que ya había, o cero si el origen es distinto.
    async fn start(&mut self, at: u64, size: u64) -> Result<(), FileError> {
        let d = self.dir.clone();
        let room = tokio::task::spawn_blocking(move || fs4::available_space(&d)).await;
        if let Ok(Ok(room)) = room
            && room < size.saturating_sub(at)
        {
            return Err(FileError::NoSpace);
        }
        if at != self.have {
            if at != 0 {
                return Err(FileError::Protocol);
            }
            (self.have, self.hash) = (0, Sha256::new());
        }
        self.file.set_len(at).await?;
        self.file.seek(SeekFrom::Start(at)).await?;
        Ok(())
    }

    /// Recibe el resto y le da su nombre definitivo.
    async fn receive(
        mut self,
        rx: &mut (impl AsyncRead + Unpin),
        size: u64,
        modified: i64,
        step: impl Fn(u64) -> Result<(), FileError>,
    ) -> Result<PathBuf, FileError> {
        let mut b = vec![0; CHUNK];
        while self.have < size {
            let n = (size - self.have).min(CHUNK as u64) as usize;
            let n = match rx.read(b.get_mut(..n).unwrap_or_default()).await {
                Ok(n) if n > 0 => n,
                _ => {
                    // Lo escrito se conserva para continuar.
                    let _ = self.file.flush().await;
                    return Err(FileError::Lost);
                }
            };
            let part = b.get(..n).unwrap_or_default();
            self.file.write_all(part).await?;
            self.hash.update(part);
            self.have += n as u64;
            if let Err(e) = step(self.have) {
                let _ = self.file.flush().await;
                return Err(e);
            }
        }
        let mut sum = [0; 32];
        rx.read_exact(&mut sum).await.map_err(|_| FileError::Lost)?;
        self.file.flush().await?;
        self.file.sync_all().await?;
        let ok = self.hash.finalize().as_slice() == sum;
        let std = self.file.into_std().await;
        if modified > 0 {
            let _ = std.set_modified(UNIX_EPOCH + Duration::from_secs(modified as u64));
        }
        drop(std);
        if !ok {
            fs::remove_file(&self.path).await?;
            return Err(FileError::Corrupt);
        }
        // Windows avisará al abrir un programa que vino de otro equipo.
        #[cfg(windows)]
        let _ = fs::write(
            format!("{}:Zone.Identifier", self.path.display()),
            "[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .await;
        settle(&self.path, &self.dir, &self.name).await
    }
}

/// Da el nombre final sin sustituir nada: `informe (2).pdf`.
async fn settle(part: &Path, dir: &Path, name: &str) -> Result<PathBuf, FileError> {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    for n in 1..10_000 {
        let p = if n == 1 {
            dir.join(name)
        } else {
            dir.join(format!("{stem} ({n}){ext}"))
        };
        // `create_new` reserva el nombre: dos transferencias no pueden elegir el mismo.
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
            .await
        {
            Ok(f) => {
                drop(f);
                fs::rename(part, &p).await?;
                return Ok(p);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(FileError::TooMany)
}

/// Envía desde donde el otro extremo ya tenga, si coincide.
async fn transmit(
    file: &mut File,
    tx: &mut (impl AsyncWrite + Unpin),
    mut hash: Sha256,
    at: u64,
    size: u64,
    step: impl Fn(u64) -> Result<(), FileError>,
) -> Result<(), FileError> {
    file.seek(SeekFrom::Start(at)).await?;
    let mut b = vec![0; CHUNK];
    let mut sent = at;
    while sent < size {
        let n = (size - sent).min(CHUNK as u64) as usize;
        let n = file.read(b.get_mut(..n).unwrap_or_default()).await?;
        if n == 0 {
            return Err(FileError::Changed);
        }
        let part = b.get(..n).unwrap_or_default();
        hash.update(part);
        tx.write_all(part).await.map_err(|_| FileError::Lost)?;
        sent += n as u64;
        step(sent)?;
    }
    let sum = hash.finalize();
    tx.write_all(&sum).await.map_err(|_| FileError::Lost)?;
    tx.flush().await.map_err(|_| FileError::Lost)
}

/// Punto de partida común: (posición, hash de lo anterior).
async fn agree(f: &mut File, p: &Position, size: u64) -> Result<(u64, Sha256), FileError> {
    if p.offset > 0 && p.offset <= size {
        let h = hash_prefix(f, p.offset).await?;
        if h.clone().finalize().as_slice() == p.hash {
            return Ok((p.offset, h));
        }
    }
    Ok((0, Sha256::new()))
}

async fn list(path: &str) -> Result<Folder, FileError> {
    if path.is_empty() {
        let mut entries = vec![];
        for l in 'A'..='Z' {
            let p = format!("{l}:\\");
            // Una unidad de red caída podría tardar mucho en responder.
            let m = tokio::time::timeout(Duration::from_millis(500), fs::metadata(&p)).await;
            if matches!(m, Ok(Ok(_))) {
                entries.push(Entry {
                    name: p,
                    folder: true,
                    size: 0,
                    modified: 0,
                });
            }
        }
        return Ok(Folder {
            path: String::new(),
            entries,
        });
    }
    let dir = path::absolute(path)?;
    let mut r = fs::read_dir(&dir).await?;
    let mut entries = vec![];
    while let Some(e) = r.next_entry().await? {
        // Los enlaces no se siguen: podrían formar ciclos o salir de la carpeta elegida.
        let Ok(m) = e.metadata().await else { continue };
        let (Ok(name), false) = (e.file_name().into_string(), m.is_symlink()) else {
            continue;
        };
        if entries.len() >= MAX_ENTRIES {
            return Err(FileError::TooMany);
        }
        entries.push(Entry {
            name,
            folder: m.is_dir(),
            size: if m.is_dir() { 0 } else { m.len() },
            modified: m.modified().map_or(0, seconds),
        });
    }
    entries.sort_by_key(|e| (!e.folder, e.name.to_lowercase()));
    Ok(Folder {
        path: dir.to_string_lossy().into_owned(),
        entries,
    })
}

/// Atiende una operación pedida por el controlador. `home` es la carpeta de llegada por defecto.
pub async fn serve<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rx: &mut R,
    tx: &mut W,
    home: &Path,
    gate: &dyn Gate,
) -> Option<Done> {
    let mut done = None;
    let r = serve_inner(rx, tx, home, gate, &mut done).await;
    if let Err(e) = &r {
        let _ = send(tx, Message::Error(e.to_string())).await;
    }
    if let Some(d) = &mut done {
        d.ok = r.is_ok()
    }
    done
}

async fn serve_inner<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rx: &mut R,
    tx: &mut W,
    home: &Path,
    gate: &dyn Gate,
    done: &mut Option<Done>,
) -> Result<(), FileError> {
    let permit = |ok: bool| {
        if ok {
            Ok(())
        } else {
            Err(FileError::Forbidden)
        }
    };
    match recv(rx).await? {
        Message::List(p) => {
            permit(gate.send() || gate.receive())?;
            let f = match p.as_str() {
                // Carpeta de llegada, creada la primera vez.
                "." => {
                    fs::create_dir_all(home).await?;
                    list(&home.to_string_lossy()).await?
                }
                p => list(p).await?,
            };
            send(tx, Message::Folder(f.into())).await
        }
        Message::Put(o) => {
            permit(gate.receive())?;
            let base = if o.folder == "." {
                home.to_path_buf()
            } else {
                path::absolute(&o.folder)?
            };
            let target = base.join(path::relative(&o.name)?);
            *done = Some(Done {
                name: o.name.clone(),
                size: o.size,
                received: true,
                ok: false,
            });
            let mut part = Part::open(&target, o.size).await?;
            send(tx, Message::Position(part.position())).await?;
            let Message::Position(p) = recv(rx).await? else {
                return Err(FileError::Protocol);
            };
            part.start(p.offset, o.size).await?;
            let step = |_| {
                gate.moved();
                permit(gate.receive())
            };
            let at = part.receive(rx, o.size, o.modified, step).await?;
            send(tx, Message::Saved(at.to_string_lossy().into_owned())).await
        }
        Message::Get(g) => {
            permit(gate.send())?;
            let p = path::absolute(&g.path)?;
            let mut f = File::open(&p).await?;
            let m = f.metadata().await?;
            if !m.is_file() {
                return Err(FileError::BadPath);
            }
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_owned();
            let size = m.len();
            *done = Some(Done {
                name,
                size,
                received: false,
                ok: false,
            });
            let have = g.have.unwrap_or_default();
            let (at, hash) = agree(&mut f, &have, size).await?;
            let offer = Offer {
                size,
                modified: m.modified().map_or(0, seconds),
                offset: at,
                ..Offer::default()
            };
            send(tx, Message::Offer(offer)).await?;
            let step = |_| {
                gate.moved();
                permit(gate.send())
            };
            transmit(&mut f, tx, hash, at, size, step).await?;
            // El otro extremo confirma que lo guardó.
            match recv(rx).await? {
                Message::Saved(_) => Ok(()),
                _ => Err(FileError::Protocol),
            }
        }
        _ => Err(FileError::Protocol),
    }
}

/// Contenido de una carpeta del otro equipo. `""` son los discos y `"."` la de llegada.
pub async fn browse<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rx: &mut R,
    tx: &mut W,
    path: &str,
) -> Result<Folder, FileError> {
    send(tx, Message::List(path.into())).await?;
    match recv(rx).await? {
        Message::Folder(f) => Ok(f.into()),
        _ => Err(FileError::Protocol),
    }
}

/// Envía `local` a `folder` con el nombre relativo `name`. Devuelve dónde quedó.
pub async fn upload<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rx: &mut R,
    tx: &mut W,
    local: &Path,
    folder: &str,
    name: &str,
    progress: impl Fn(u64, u64),
) -> Result<String, FileError> {
    let mut f = File::open(local).await?;
    let m = f.metadata().await?;
    let size = m.len();
    let modified = m.modified().map_or(0, seconds);
    let offer = Offer {
        folder: folder.into(),
        name: name.into(),
        size,
        modified,
        offset: 0,
    };
    send(tx, Message::Put(offer)).await?;
    let Message::Position(p) = recv(rx).await? else {
        return Err(FileError::Protocol);
    };
    let (at, hash) = agree(&mut f, &p, size).await?;
    send(
        tx,
        Message::Position(Position {
            offset: at,
            hash: vec![],
        }),
    )
    .await?;
    let step = |n| {
        progress(n, size);
        Ok(())
    };
    let sent = transmit(&mut f, tx, hash, at, size, step).await;
    if let Err(e) = sent
        && !matches!(e, FileError::Lost)
    {
        return Err(e);
    }
    // Si el otro extremo cortó, aquí explica por qué.
    match recv(rx).await? {
        Message::Saved(p) => Ok(p),
        _ => Err(FileError::Protocol),
    }
}

/// Trae `remote` y lo guarda en `folder` con el nombre relativo `name`.
pub async fn download<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rx: &mut R,
    tx: &mut W,
    remote: &str,
    folder: &Path,
    name: &str,
    progress: impl Fn(u64, u64),
) -> Result<PathBuf, FileError> {
    let target = folder.join(path::relative(name)?);
    // El tamaño se sabrá después; lo que ya haya se ofrece para continuar.
    let mut part = Part::open(&target, u64::MAX).await?;
    let get = Get {
        path: remote.into(),
        have: Some(part.position()),
    };
    send(tx, Message::Get(get)).await?;
    let Message::Offer(o) = recv(rx).await? else {
        return Err(FileError::Protocol);
    };
    if o.offset > o.size {
        return Err(FileError::Protocol);
    }
    part.start(o.offset, o.size).await?;
    let step = |n| {
        progress(n, o.size);
        Ok(())
    };
    let at = part.receive(rx, o.size, o.modified, step).await?;
    let _ = send(tx, Message::Saved(String::new())).await;
    Ok(at)
}

/// Archivos de una carpeta local: (ruta, nombre relativo con `/`). No sigue enlaces.
pub async fn walk(root: &Path) -> Result<Vec<(PathBuf, String)>, FileError> {
    let name = root
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(FileError::BadPath)?;
    if !fs::metadata(root).await?.is_dir() {
        return Ok(vec![(root.into(), name.into())]);
    }
    let (mut out, mut todo) = (vec![], vec![(root.to_path_buf(), name.to_owned())]);
    while let Some((dir, rel)) = todo.pop() {
        let mut r = fs::read_dir(&dir).await?;
        while let Some(e) = r.next_entry().await? {
            let t = e.file_type().await?;
            let Ok(n) = e.file_name().into_string() else {
                continue;
            };
            let item = (e.path(), format!("{rel}/{n}"));
            if t.is_dir() {
                todo.push(item)
            } else if t.is_file() {
                out.push(item)
            }
            if out.len() + todo.len() > MAX_ENTRIES * 4 {
                return Err(FileError::TooMany);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
