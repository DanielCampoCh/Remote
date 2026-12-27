//! Lógica del controlador. La comparten escritorio y móvil.
#![forbid(unsafe_code)]
pub mod keys;
pub mod orders;

use std::{
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    time::Duration,
};

use dch_crypto::{AuthError, ClientAuth, DeviceId, auth_context, normalize_password};
pub use dch_files::{FileError, Folder, walk};
use dch_proto::{
    Body, Button, ClipBuffer, CloseCode, Empty, Hello, Input, InputEvent, Key, MAX_MEDIA, Media,
    Pointer, Screen, VERSION_MAX, VERSION_MIN, Wheel, clip_messages,
};
use dch_session::Permissions;
use dch_transport::{
    Closed, Control, LOCATOR_PORT, Link, LinkError, Node, NodeError, Route, Target,
};

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error(transparent)]
    Node(#[from] NodeError),
    #[error("contraseña incorrecta, o el equipo no es quien dice ser")]
    WrongPassword,
    #[error("demasiados intentos; espera {0} s")]
    RateLimited(u32),
    #[error("el usuario rechazó la conexión")]
    Denied,
    #[error("el usuario no respondió")]
    ConsentTimeout,
    #[error("el equipo ya está en otra sesión")]
    Busy,
    #[error("versiones incompatibles")]
    Incompatible,
    #[error("se perdió la conexión")]
    Lost,
    #[error("respuesta inesperada del equipo")]
    Protocol,
    #[error("escribe el ID de 9 dígitos o la dirección IP del otro equipo")]
    BadAddress,
    #[error("ese es este mismo equipo")]
    Myself,
}

/// Localiza un equipo por lo que escribió el usuario: su ID, su IP o IP:PUERTO.
pub async fn locate(node: &Node, text: &str) -> Result<Target, ConnectError> {
    let text = text.trim();
    let t = if let Ok(id) = text.parse::<DeviceId>() {
        if id == node.id() {
            return Err(ConnectError::Myself);
        }
        node.find(id, Duration::from_secs(10)).await?
    } else {
        let ip = |_| {
            text.parse::<IpAddr>()
                .map(|ip| SocketAddr::new(ip, LOCATOR_PORT))
        };
        let at = text.parse::<SocketAddr>().or_else(ip);
        node.locate(at.map_err(|_| ConnectError::BadAddress)?)
            .await?
    };
    if t.key == node.key() {
        return Err(ConnectError::Myself);
    }
    Ok(t)
}

impl From<Closed> for ConnectError {
    fn from(c: Closed) -> Self {
        match c.code {
            Some(CloseCode::WrongPassword) => Self::WrongPassword,
            Some(CloseCode::RateLimited) => Self::RateLimited(c.detail),
            Some(CloseCode::Denied) => Self::Denied,
            Some(CloseCode::ConsentTimeout) => Self::ConsentTimeout,
            Some(CloseCode::Busy) => Self::Busy,
            Some(CloseCode::Incompatible) => Self::Incompatible,
            Some(CloseCode::Protocol) => Self::Protocol,
            _ => Self::Lost,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Connected,
    AwaitingConsent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Monitores del otro equipo.
    Screens(Vec<Screen>),
    /// Texto copiado en el otro equipo.
    Clipboard(String),
    Permissions {
        granted: Permissions,
        paused: bool,
    },
    Pong(u64),
    Closed(Closed),
}

/// Sesión aceptada por el usuario del otro equipo.
pub struct Session {
    link: Link,
    control: Control,
    pub granted: Permissions,
    moves: u32,
    incoming: ClipBuffer,
}

/// Flujos que el equipo asistido puede tener abiertos: fotogramas en vuelo más cursores.
const STREAMS: u32 = 32;

/// Conecta, demuestra la contraseña y espera el consentimiento.
pub async fn connect(
    node: &Node,
    target: &Target,
    password: &str,
    name: &str,
    want: Permissions,
    progress: impl Fn(Progress),
) -> Result<Session, ConnectError> {
    let link = node.connect(target).await?;
    progress(Progress::Connected);
    match negotiate(node, &link, target, password, name, want, progress).await {
        Ok((control, granted)) => {
            link.allow_streams(STREAMS);
            Ok(Session {
                link,
                control,
                granted,
                moves: 0,
                incoming: ClipBuffer::default(),
            })
        }
        Err(Failure::Ours(e, code)) => {
            link.close(code, 0);
            Err(e)
        }
        // El canal se cortó: el motivo real viene en el cierre de la conexión.
        Err(Failure::Link(LinkError::Closed)) => Err(
            match tokio::time::timeout(std::time::Duration::from_secs(2), link.closed()).await {
                Ok(c) => c.into(),
                Err(_) => ConnectError::Lost,
            },
        ),
        Err(Failure::Link(_)) => {
            link.close(CloseCode::Protocol, 0);
            Err(ConnectError::Protocol)
        }
    }
}

enum Failure {
    Ours(ConnectError, CloseCode),
    Link(LinkError),
}
impl From<LinkError> for Failure {
    fn from(e: LinkError) -> Self {
        Self::Link(e)
    }
}

async fn negotiate(
    node: &Node,
    link: &Link,
    target: &Target,
    password: &str,
    name: &str,
    want: Permissions,
    progress: impl Fn(Progress),
) -> Result<(Control, Permissions), Failure> {
    let odd = || Failure::Ours(ConnectError::Protocol, CloseCode::Protocol);
    let auth = |e| match e {
        AuthError::WrongPassword => {
            Failure::Ours(ConnectError::WrongPassword, CloseCode::WrongPassword)
        }
        _ => odd(),
    };
    let mut c = link.open_control().await?;
    c.send(Body::Hello(Hello {
        version_min: VERSION_MIN,
        version_max: VERSION_MAX,
        device_name: name.into(),
        requested_permissions: want.bits(),
    }))
    .await?;
    let Body::HelloAck(ack) = c.recv().await? else {
        return Err(odd());
    };
    if !(VERSION_MIN..=VERSION_MAX).contains(&ack.version) {
        return Err(Failure::Ours(
            ConnectError::Incompatible,
            CloseCode::Incompatible,
        ));
    }

    let (state, m1) = ClientAuth::start(normalize_password(password)).map_err(auth)?;
    c.send(Body::AuthStart(m1)).await?;
    let Body::AuthResponse(m2) = c.recv().await? else {
        return Err(odd());
    };
    let context = auth_context(&target.key, &node.key(), &link.channel_binding()?);
    let m3 = tokio::task::spawn_blocking(move || state.finish(&m2, &context))
        .await
        .map_err(|_| odd())?
        .map_err(auth)?;
    c.send(Body::AuthFinish(m3)).await?;

    let Body::AwaitingConsent(_) = c.recv().await? else {
        return Err(odd());
    };
    progress(Progress::AwaitingConsent);
    let Body::SessionState(s) = c.recv().await? else {
        return Err(odd());
    };
    Ok((c, Permissions::from_bits(s.permissions)))
}

impl Session {
    pub async fn ping(&mut self, n: u64) -> Result<(), LinkError> {
        self.control.send(Body::Ping(n)).await
    }
    pub fn route(&self) -> (Route, std::time::Duration) {
        self.link.route()
    }
    pub fn end(&self) {
        self.link.close(CloseCode::Finished, 0)
    }

    /// Imagen y cursor. Se reciben aparte para que nada los retrase.
    pub fn media(&self) -> MediaStream {
        MediaStream {
            link: self.link.clone(),
        }
    }

    pub fn files(&self) -> Files {
        Files(self.link.clone())
    }

    /// Confirma los fotogramas ya tratados. Sin esto, el otro equipo deja de enviar.
    pub async fn ack(&mut self, seq: u32) -> Result<(), LinkError> {
        self.control.send(Body::FrameAck(seq)).await
    }
    pub async fn request_keyframe(&mut self) -> Result<(), LinkError> {
        self.control.send(Body::RequestKeyframe(Empty {})).await
    }

    /// Lleva al otro equipo a la pantalla de inicio de sesión. Exige el permiso `ADMIN`.
    pub async fn switch_user(&mut self) -> Result<(), LinkError> {
        self.control.send(Body::SwitchUser(Empty {})).await
    }
    pub async fn select_screen(&mut self, name: String) -> Result<(), LinkError> {
        self.control.send(Body::SelectScreen(name)).await
    }
    /// Comparte un texto copiado aquí.
    pub async fn send_clipboard(&mut self, text: &str) -> Result<(), LinkError> {
        for m in clip_messages(text) {
            self.control.send(m).await?
        }
        Ok(())
    }

    /// Mueve el puntero. Coordenadas relativas al monitor, de 0 a 65535, en toda la entrada.
    pub fn move_to(&mut self, x: u16, y: u16) {
        self.moves = self.moves.wrapping_add(1);
        let p = Pointer {
            seq: self.moves,
            x,
            y,
            visible: true,
        };
        self.link.send_datagram(p.encode())
    }
    pub async fn button(
        &mut self,
        button: u32,
        down: bool,
        x: u16,
        y: u16,
    ) -> Result<(), LinkError> {
        let (x, y, seq) = (x.into(), y.into(), self.moves);
        self.input(Input::Button(Button {
            button,
            down,
            x,
            y,
            seq,
        }))
        .await
    }
    pub async fn wheel(&mut self, dx: i32, dy: i32, x: u16, y: u16) -> Result<(), LinkError> {
        let (x, y, seq) = (x.into(), y.into(), self.moves);
        self.input(Input::Wheel(Wheel { dx, dy, x, y, seq })).await
    }
    pub async fn key(&mut self, scan: u32, extended: bool, down: bool) -> Result<(), LinkError> {
        self.input(Input::Key(Key {
            scan,
            extended,
            down,
        }))
        .await
    }
    pub async fn release_all(&mut self) -> Result<(), LinkError> {
        self.input(Input::ReleaseAll(Empty {})).await
    }
    async fn input(&mut self, i: Input) -> Result<(), LinkError> {
        self.control
            .send(Body::Input(InputEvent { input: Some(i) }))
            .await
    }

    /// Siguiente suceso. Se puede cancelar sin perder datos.
    pub async fn next(&mut self) -> Event {
        let mut m = self.control.recv().await;
        while let Ok(Body::Clip(c)) = m {
            m = match self.incoming.push(c) {
                Ok(Some(t)) => return Event::Clipboard(t),
                Ok(None) => self.control.recv().await,
                Err(e) => Err(e.into()),
            }
        }
        match m {
            Ok(Body::Pong(n)) => Event::Pong(n),
            Ok(Body::Screens(s)) => Event::Screens(s.list),
            Ok(Body::SessionState(s)) => {
                self.granted = Permissions::from_bits(s.permissions);
                Event::Permissions {
                    granted: self.granted,
                    paused: s.paused,
                }
            }
            Ok(_) | Err(LinkError::Proto(_)) => {
                self.link.close(CloseCode::Protocol, 0);
                Event::Closed(self.link.closed().await)
            }
            Err(_) => Event::Closed(self.link.closed().await),
        }
    }
}

/// Archivos del otro equipo. Soltar el futuro de una operación la interrumpe.
#[derive(Clone)]
pub struct Files(Link);
impl Files {
    async fn open(&self) -> Result<dch_transport::FileStream, FileError> {
        self.0.open_files().await.map_err(|_| FileError::Lost)
    }
    /// `""` son los discos y `"."` la carpeta de llegada.
    pub async fn list(&self, path: &str) -> Result<Folder, FileError> {
        let mut s = self.open().await?;
        dch_files::browse(&mut s.rx, &mut s.tx, path).await
    }
    /// Archivos de una carpeta remota: (ruta, nombre relativo a partir de `name`, tamaño).
    pub async fn walk(
        &self,
        path: &str,
        name: &str,
    ) -> Result<Vec<(String, String, u64)>, FileError> {
        let mut out = vec![];
        let mut todo = vec![(path.to_owned(), name.to_owned())];
        while let Some((dir, rel)) = todo.pop() {
            for e in self.list(&dir).await?.entries {
                let at = format!("{}\\{}", dir.trim_end_matches('\\'), e.name);
                let rel = format!("{rel}/{}", e.name);
                if e.folder {
                    todo.push((at, rel))
                } else {
                    out.push((at, rel, e.size))
                }
                if out.len() + todo.len() > 20_000 {
                    return Err(FileError::TooMany);
                }
            }
        }
        Ok(out)
    }
    pub async fn upload(
        &self,
        local: &Path,
        folder: &str,
        name: &str,
        progress: impl Fn(u64, u64),
    ) -> Result<String, FileError> {
        let mut s = self.open().await?;
        dch_files::upload(&mut s.rx, &mut s.tx, local, folder, name, progress).await
    }
    pub async fn download(
        &self,
        remote: &str,
        folder: &Path,
        name: &str,
        progress: impl Fn(u64, u64),
    ) -> Result<PathBuf, FileError> {
        let mut s = self.open().await?;
        let r = dch_files::download(&mut s.rx, &mut s.tx, remote, folder, name, progress).await;
        let _ = s.tx.finish();
        let _ = tokio::time::timeout(Duration::from_secs(5), s.tx.stopped()).await;
        r
    }
}

pub struct MediaStream {
    link: Link,
}
impl MediaStream {
    /// En orden de envío. No cancelar a medias: usar una tarea propia.
    pub async fn next(&self) -> Result<Media, LinkError> {
        let r = match self.link.recv_block(MAX_MEDIA).await {
            Ok(b) => Media::decode(&b).map_err(LinkError::from),
            Err(e) => Err(e),
        };
        if let Err(LinkError::Proto(_)) = r {
            self.link.close(CloseCode::Protocol, 0)
        }
        r
    }
    /// Puntero del otro equipo. Puede llegar desordenado: compare `seq` con `newer`.
    pub async fn pointer(&self) -> Result<Pointer, LinkError> {
        loop {
            if let Some(p) = Pointer::decode(&self.link.recv_datagram().await?) {
                return Ok(p);
            }
        }
    }
}
