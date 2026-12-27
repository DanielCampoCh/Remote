//! Diálogo entre los procesos. Cada mensaje lleva su longitud delante y un tope.
#![allow(unsafe_code)]
use std::io::{self, Read, Write};

use dch_session::Permissions;
use dch_store::{Entry, Settings};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::windows::named_pipe::NamedPipeClient,
};

/// Una imagen completa 4K cabe de sobra.
const MAX: usize = 16 * 1024 * 1024;
pub const PIPE: &str = "dch-remote";

// --- Entre el servicio y la aplicación -------------------------------------------------

/// Permisos que se eligen uno a uno en la pregunta. Ver la pantalla va siempre.
pub fn choices() -> [(&'static str, Permissions); 4] {
    [
        ("control", Permissions::INPUT),
        ("clipboard", Permissions::CLIPBOARD),
        (
            "files",
            Permissions::FILES_TO_HOST | Permissions::FILES_FROM_HOST,
        ),
        ("admin", Permissions::ADMIN),
    ]
}
/// Lo marcado en la pregunta.
pub fn chosen(keys: &[String]) -> Permissions {
    choices()
        .into_iter()
        .filter(|(k, _)| keys.iter().any(|x| x == k))
        .fold(Permissions::VIEW, |a, (_, p)| a | p)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    /// Distingue esta pregunta de las demás: una respuesta tardía no vale para otra.
    pub number: u64,
    pub id: String,
    pub name: String,
    pub route: String,
    /// Permisos que pide, y cuáles aparecen marcados.
    pub wants: Vec<String>,
    pub marked: Vec<String>,
    /// Segundos que quedan para responder.
    pub seconds: u64,
}
impl Ask {
    pub fn new(
        r: &dch_host::ConsentRequest,
        allowed: Permissions,
        route: String,
        s: &Settings,
        seconds: u64,
    ) -> Self {
        let keys = |f: &dyn Fn(&str, Permissions) -> bool| {
            let all = choices().into_iter().filter(|(k, p)| f(k, *p));
            all.map(|(k, _)| k.to_owned()).collect()
        };
        Self {
            number: 0,
            id: r.id.to_string(),
            name: r.claimed_name.clone(),
            route,
            wants: keys(&|_, p| (r.requested & allowed).contains(p)),
            // El de administrador nunca se propone: hay que marcarlo cada vez.
            marked: keys(&|k, _| match k {
                "control" => s.offer_control,
                "clipboard" => s.offer_clipboard,
                "files" => s.offer_files,
                _ => false,
            }),
            seconds,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Inbound {
    pub id: String,
    pub name: String,
    pub permissions: String,
    pub control: bool,
    /// Hay algo que pausar además de la imagen.
    pub pausable: bool,
    /// Último archivo transferido.
    pub file: String,
    pub paused: bool,
    pub started: i64,
    #[serde(skip)]
    pub row: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// Vacíos para quien no está usando el equipo en este momento.
    pub id: String,
    pub password: String,
    pub addresses: Vec<String>,
    pub by_ip: bool,
    /// off, connecting u online.
    pub server: String,
    pub inbound: Option<Inbound>,
    pub settings: Settings,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum ToApp {
    Status(Status),
    /// Pregunta abierta, o `None` si ya no hace falta.
    Ask(Option<Ask>),
    /// Vigilar o no lo que se copia.
    Watch(bool),
    Clip(String),
    /// Atender una operación de archivos en otra conexión con este número.
    File {
        token: u64,
        receive: bool,
        send: bool,
    },
    History(Vec<Entry>),
}
#[derive(Debug, Serialize, Deserialize)]
pub enum FromApp {
    Hello,
    /// Esta conexión lleva el contenido de esa operación de archivos.
    Stream(u64),
    /// Cómo acabó.
    Filed {
        token: u64,
        name: String,
        size: u64,
        received: bool,
        ok: bool,
    },
    /// Respuesta a esa pregunta; `None` rechaza.
    Answer(u64, Option<u32>),
    NewPassword,
    End,
    Pause(bool),
    Save(Settings),
    Clip(String),
    History(Option<i64>),
    ClearHistory,
}

pub async fn send<T: Serialize>(tx: &mut (impl AsyncWrite + Unpin), m: &T) -> io::Result<()> {
    let raw = serde_json::to_vec(m)?;
    let mut out = (raw.len() as u32).to_le_bytes().to_vec();
    out.extend(raw);
    tx.write_all(&out).await
}
pub async fn recv<T: DeserializeOwned>(rx: &mut (impl AsyncRead + Unpin)) -> io::Result<T> {
    let mut n = [0; 4];
    rx.read_exact(&mut n).await?;
    let n = u32::from_le_bytes(n) as u64;
    if n > MAX as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // La memoria crece con lo recibido, no con lo anunciado.
    let mut raw = vec![];
    rx.take(n).read_to_end(&mut raw).await?;
    Ok(serde_json::from_slice(&raw)?)
}

/// Se conecta al servicio. `trial` admite uno de prueba, que no corre como servicio.
pub async fn connect(pipe: &str, trial: bool) -> io::Result<NamedPipeClient> {
    const BUSY: i32 = 231;
    // Entre una conexión y la siguiente el servicio tarda un instante en preparar otro extremo.
    for _ in 0..100 {
        match open(pipe, trial) {
            Err(e) if e.raw_os_error() == Some(BUSY) => {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await
            }
            r => return r,
        }
    }
    open(pipe, trial)
}
fn open(pipe: &str, trial: bool) -> io::Result<NamedPipeClient> {
    use std::os::windows::{fs::OpenOptionsExt, io::IntoRawHandle};
    use windows::Win32::{Foundation::HANDLE, System::Pipes::GetNamedPipeServerSessionId};
    // Leer y escribir datos, sin el derecho a crear más extremos de la tubería. El servicio puede
    // saber quién llama, pero no actuar en su nombre.
    const ACCESS: u32 = 0x12_019b;
    const OVERLAPPED: u32 = 0x4000_0000;
    const IDENTIFICATION: u32 = 0x0001_0000;
    let f = std::fs::OpenOptions::new()
        .access_mode(ACCESS)
        .custom_flags(OVERLAPPED)
        .security_qos_flags(IDENTIFICATION)
        .open(format!(r"\\.\pipe\{pipe}"))?;
    let h = f.into_raw_handle();
    // SAFETY: el identificador es de una tubería abierta para uso asíncrono y cambia de dueño.
    let c = unsafe { NamedPipeClient::from_raw_handle(h)? };
    let mut session = u32::MAX;
    // SAFETY: identificador vivo y salida local.
    unsafe { GetNamedPipeServerSessionId(HANDLE(h), &mut session)? };
    // Solo los servicios viven en la sesión 0: nadie más puede hacerse pasar por este.
    if session != 0 && !trial {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(c)
}

struct Gate(bool, bool);
impl dch_files::Gate for Gate {
    fn receive(&self) -> bool {
        self.0
    }
    fn send(&self) -> bool {
        self.1
    }
}
/// Atiende una operación de archivos con los permisos de este usuario. La pausa y el final de la
/// sesión los aplica el servicio, cerrando la conexión.
pub async fn serve_file(
    mut pipe: NamedPipeClient,
    token: u64,
    (receive, send_): (bool, bool),
    home: &std::path::Path,
) -> Option<dch_files::Done> {
    send(&mut pipe, &FromApp::Stream(token)).await.ok()?;
    let (mut r, mut w) = tokio::io::split(pipe);
    dch_files::serve(&mut r, &mut w, home, &Gate(receive, send_)).await
}

// --- Entre los procesos del servicio ---------------------------------------------------

/// Primer byte de cada mensaje interno.
pub(crate) mod kind {
    /// Bloque de imagen, ya con el formato de la red.
    pub const MEDIA: u8 = 1;
    pub const POINTER: u8 = 2;
    pub const INPUT: u8 = 3;
    pub const TEXT: u8 = 4;
    /// Entre «red» y el supervisor; nunca llega a «pantalla».
    pub const AGENT: u8 = 5;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum ToAgent {
    /// `origin`: sesión de Windows de quien aceptó.
    Open {
        admin: bool,
        origin: Option<u32>,
    },
    Close,
    SwitchUser,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum FromAgent {
    /// Hay un proceso de pantalla nuevo, sin estado.
    Up,
    Down,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct BarText {
    pub text: String,
    pub paused: bool,
    pub pausable: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum ToScreen {
    Bar(BarText),
    Select(Option<String>),
    Ack(u32),
    Key,
    Rtt(u32),
    Move(u16, u16),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum FromScreen {
    /// (nombre, izquierda, arriba, ancho, alto, principal)
    Screens(Vec<(String, i32, i32, i32, i32, bool)>),
    Area(Option<(i32, i32, i32, i32)>),
    Selected(Option<String>),
    End,
    Pause(bool),
}

pub(crate) fn frame(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut v = ((body.len() + 1) as u32).to_le_bytes().to_vec();
    v.push(kind);
    v.extend(body);
    v
}
pub(crate) fn text<T: Serialize>(kind: u8, m: &T) -> Vec<u8> {
    frame(kind, &serde_json::to_vec(m).unwrap_or_default())
}
/// Lee un mensaje interno, con su primer byte. `Err` al cerrarse el otro extremo.
pub(crate) fn read(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut n = [0; 4];
    r.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n == 0 || n > MAX {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut raw = vec![];
    if r.take(n as u64).read_to_end(&mut raw)? != n {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(raw)
}
/// Reenvía un mensaje ya leído.
pub(crate) fn forward(w: &mut impl Write, raw: &[u8]) -> io::Result<()> {
    w.write_all(&(raw.len() as u32).to_le_bytes())?;
    w.write_all(raw)?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mensajes_internos() {
        let raw = text(kind::TEXT, &ToScreen::Move(1, 2));
        let got = read(&mut raw.as_slice()).unwrap();
        assert_eq!(got[0], kind::TEXT);
        assert_eq!(
            serde_json::from_slice::<ToScreen>(&got[1..]).unwrap(),
            ToScreen::Move(1, 2)
        );
        let mut again = vec![];
        forward(&mut again, &got).unwrap();
        assert_eq!(again, raw);
        assert!(read(&mut [255u8; 9].as_slice()).is_err());
        assert!(read(&mut [9u8, 0, 0, 0, 1].as_slice()).is_err());
    }
    #[test]
    fn el_permiso_de_administrador_nunca_viene_marcado() {
        let r = dch_host::ConsentRequest {
            claimed_name: String::new(),
            id: dch_crypto::DeviceId::derive(&[1; 32], 0),
            key: [1; 32],
            route: dch_transport::Route::Relay,
            requested: Permissions::from_bits(u32::MAX),
        };
        let s = Settings {
            offer_files: true,
            ..Settings::default()
        };
        let a = Ask::new(&r, Permissions::from_bits(u32::MAX), String::new(), &s, 1);
        assert_eq!(a.wants, ["control", "clipboard", "files", "admin"]);
        assert_eq!(a.marked, ["control", "clipboard", "files"]);
        assert_eq!(
            chosen(&["admin".into(), "x".into()]),
            Permissions::VIEW | Permissions::ADMIN
        );
    }
}
