//! Escritorio visto desde «red»: todo lo hace otro proceso.
#![forbid(unsafe_code)]
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

use dch_files::{Done, Gate as _};
use dch_host::{BoxFuture, Capture, ClipSink, Desktop, Gate, InputSink};
use dch_media::{Area, Pace, ScreenEvent, ScreenInfo};
use dch_proto::{Body, Empty, Input, InputEvent, Media, ScreenIssue};
use dch_transport::FileStream;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
};

use crate::{
    apps::Apps,
    ipc::{self, BarText, FromAgent, FromScreen, ToAgent, ToApp, ToScreen, kind},
    lock,
};

#[derive(Default)]
struct State {
    out: Option<mpsc::Sender<ScreenEvent>>,
    area: Option<Area>,
    screens: Vec<ScreenInfo>,
    selected: Option<String>,
    bar: Option<BarText>,
    clip: Option<mpsc::UnboundedSender<String>>,
}

/// Lo que pide el usuario desde la barra roja.
#[derive(Clone, Copy, Debug)]
pub enum BarOrder {
    End,
    Pause(bool),
}

pub struct Link {
    to: std::sync::mpsc::Sender<Vec<u8>>,
    state: Mutex<State>,
    /// El usuario concedió el permiso de administrador en esta sesión.
    pub admin: AtomicBool,
    /// Sesión de Windows de quien aceptó.
    pub origin: Mutex<Option<u32>>,
    trial: bool,
    pub apps: Arc<Apps>,
    bar: mpsc::UnboundedSender<BarOrder>,
}

impl Link {
    pub fn new(
        to: std::sync::mpsc::Sender<Vec<u8>>,
        apps: Arc<Apps>,
        bar: mpsc::UnboundedSender<BarOrder>,
        trial: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            to,
            state: Mutex::default(),
            admin: AtomicBool::new(false),
            origin: Mutex::default(),
            trial,
            apps,
            bar,
        })
    }
    /// Quien usa ahora el equipo es quien aceptó, o se concedió el cambio de usuario.
    /// Si no, sus archivos y su portapapeles no entran en la sesión.
    fn reaches_user(&self) -> bool {
        let now = crate::win::active_session();
        self.trial || self.admin.load(SeqCst) || (now.is_some() && *lock(&self.origin) == now)
    }
    fn screen(&self, m: &ToScreen) {
        let _ = self.to.send(ipc::text(kind::TEXT, m));
    }
    fn agent(&self, m: &ToAgent) {
        let _ = self.to.send(ipc::text(kind::AGENT, m));
    }
    pub fn set_bar(&self, t: Option<BarText>) {
        if let Some(t) = &t {
            self.screen(&ToScreen::Bar(t.clone()))
        }
        lock(&self.state).bar = t;
    }
    /// Texto copiado por el usuario, desde su aplicación.
    pub fn copied(&self, t: String) {
        if let Some(c) = &lock(&self.state).clip
            && self.reaches_user()
        {
            let _ = c.send(t);
        }
    }
    /// La aplicación que ahora atiende debe vigilar el portapapeles si la sesión lo usa.
    pub fn refresh_clipboard(&self) {
        let on = lock(&self.state).clip.is_some() && self.reaches_user();
        self.apps.tell(ToApp::Watch(on));
    }

    fn event(&self, e: ScreenEvent) {
        let full = {
            let s = lock(&self.state);
            s.out
                .as_ref()
                .is_some_and(|o| matches!(o.try_send(e), Err(mpsc::error::TrySendError::Full(_))))
        };
        // Se perdió un bloque: lo siguiente debe poder dibujarse sin él.
        if full {
            self.screen(&ToScreen::Key)
        }
    }

    /// Mensaje del supervisor o de «pantalla».
    pub fn received(&self, raw: &[u8]) {
        let Some((k, body)) = raw.split_first() else {
            return;
        };
        match *k {
            kind::MEDIA => match Media::decode(body) {
                Ok(Media::Frame {
                    seq,
                    key,
                    width,
                    height,
                    data,
                }) => self.event(ScreenEvent::Frame {
                    seq,
                    key,
                    width,
                    height,
                    data,
                    at: Instant::now(),
                }),
                Ok(Media::Cursor(c)) => self.event(ScreenEvent::Cursor(c)),
                Ok(Media::Unavailable(i)) => self.event(ScreenEvent::Unavailable(i)),
                Err(_) => {}
            },
            kind::POINTER => {
                if let [a, b, c, d, v] = *body {
                    self.event(ScreenEvent::Pointer {
                        x: u16::from_le_bytes([a, b]),
                        y: u16::from_le_bytes([c, d]),
                        visible: v != 0,
                    })
                }
            }
            kind::AGENT => match serde_json::from_slice(body) {
                Ok(FromAgent::Up) => {
                    let (bar, selected) = {
                        let s = lock(&self.state);
                        (s.bar.clone(), s.selected.clone())
                    };
                    self.screen(&ToScreen::Select(selected));
                    if let Some(b) = bar {
                        self.screen(&ToScreen::Bar(b))
                    }
                }
                Ok(FromAgent::Down) => {
                    lock(&self.state).area = None;
                    self.event(ScreenEvent::Unavailable(ScreenIssue::Protected))
                }
                Err(_) => {}
            },
            kind::TEXT => match serde_json::from_slice(body) {
                Ok(FromScreen::Area(a)) => {
                    lock(&self.state).area = a.map(|(left, top, width, height)| Area {
                        left,
                        top,
                        width,
                        height,
                    })
                }
                Ok(FromScreen::Screens(l)) => {
                    let info = |(name, left, top, width, height, primary)| ScreenInfo {
                        name,
                        primary,
                        area: Area {
                            left,
                            top,
                            width,
                            height,
                        },
                    };
                    lock(&self.state).screens = l.into_iter().map(info).collect()
                }
                Ok(FromScreen::Selected(n)) => lock(&self.state).selected = n,
                Ok(FromScreen::End) => drop(self.bar.send(BarOrder::End)),
                Ok(FromScreen::Pause(on)) => drop(self.bar.send(BarOrder::Pause(on))),
                Err(_) => {}
            },
            _ => {}
        }
    }
}

pub struct Remote(pub Arc<Link>);

struct RemoteCapture(Arc<Link>, Pace);
impl Drop for RemoteCapture {
    fn drop(&mut self) {
        self.0.agent(&ToAgent::Close);
        let mut s = lock(&self.0.state);
        let bar = s.bar.take();
        *s = State {
            // Lo demás era de la sesión que termina o de su proceso.
            bar,
            clip: s.clip.take(),
            ..State::default()
        };
    }
}
impl Capture for RemoteCapture {
    fn pace(&self) -> &Pace {
        &self.1
    }
    fn ack(&self, seq: u32) -> bool {
        self.0.screen(&ToScreen::Ack(seq));
        true
    }
    fn request_key(&self) {
        self.0.screen(&ToScreen::Key)
    }
    fn set_rtt(&self, rtt: Duration) {
        let us = u32::try_from(rtt.as_micros()).unwrap_or(u32::MAX);
        self.0.screen(&ToScreen::Rtt(us))
    }
    fn area(&self) -> Option<Area> {
        lock(&self.0.state).area
    }
    fn select(&self, name: Option<String>) {
        lock(&self.0.state).selected.clone_from(&name);
        self.0.screen(&ToScreen::Select(name))
    }
    fn selected(&self) -> Option<String> {
        lock(&self.0.state).selected.clone()
    }
}

struct RemoteHands(Arc<Link>);
impl RemoteHands {
    fn send(&self, i: Input) {
        let e = InputEvent { input: Some(i) };
        if let Ok(raw) = dch_proto::encode(Body::Input(e)) {
            let _ = self.0.to.send(ipc::frame(kind::INPUT, &raw));
        }
    }
}
impl InputSink for RemoteHands {
    fn move_to(&mut self, x: u16, y: u16, _: Area) {
        self.0.screen(&ToScreen::Move(x, y))
    }
    fn apply(&mut self, i: &Input, _: Area) {
        self.send(*i)
    }
    fn release_all(&mut self) {
        self.send(Input::ReleaseAll(Empty {}))
    }
}

struct RemoteClip(Arc<Link>);
impl Drop for RemoteClip {
    fn drop(&mut self) {
        lock(&self.0.state).clip = None;
        self.0.refresh_clipboard()
    }
}
impl ClipSink for RemoteClip {
    fn set(&self, text: String) {
        if self.0.reaches_user() {
            self.0.apps.tell(ToApp::Clip(text));
        }
    }
}

impl Desktop for Remote {
    fn capture(&self, out: mpsc::Sender<ScreenEvent>) -> io::Result<Box<dyn Capture>> {
        lock(&self.0.state).out = Some(out);
        let admin = self.0.admin.load(SeqCst);
        let origin = *lock(&self.0.origin);
        self.0.agent(&ToAgent::Open { admin, origin });
        Ok(Box::new(RemoteCapture(self.0.clone(), Pace::default())))
    }
    fn input(&self) -> Box<dyn InputSink> {
        Box::new(RemoteHands(self.0.clone()))
    }
    fn files(&self, s: FileStream, gate: Arc<Gate>) -> BoxFuture<Option<Done>> {
        Box::pin(relay(self.0.clone(), s, gate))
    }
    fn screens(&self) -> Vec<ScreenInfo> {
        lock(&self.0.state).screens.clone()
    }
    fn switch_user(&self) {
        self.0.agent(&ToAgent::SwitchUser)
    }
    fn clipboard(&self, out: mpsc::UnboundedSender<String>) -> Option<Box<dyn ClipSink>> {
        lock(&self.0.state).clip = Some(out);
        self.0.refresh_clipboard();
        Some(Box::new(RemoteClip(self.0.clone())))
    }
}

/// Une el flujo de la red con la aplicación del usuario, que es quien abre los archivos.
async fn relay(link: Arc<Link>, mut s: FileStream, gate: Arc<Gate>) -> Option<Done> {
    if !link.reaches_user() {
        return None;
    }
    let (pipe, done) = link.apps.stream(gate.receive(), gate.send()).await?;
    let (mut r, mut w) = tokio::io::split(pipe);
    let allowed = || (gate.receive() || gate.send()) && link.reaches_user();
    let sent = AtomicU64::new(0);
    let inbound = async {
        let mut b = vec![0; 256 * 1024];
        loop {
            match s.rx.read(&mut b).await {
                Ok(Some(n)) => {
                    gate.moved();
                    if !allowed() {
                        return;
                    }
                    // La aplicación acabó antes: puede haber una explicación por entregar.
                    if w.write_all(b.get(..n).unwrap_or_default()).await.is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                // Cancelado por el otro equipo.
                Err(_) => return,
            }
        }
        // No dirá nada más, pero puede faltarle recibir. Una tubería no puede cerrarse a medias,
        // así que el final se reconoce porque ya no sale nada.
        let mut before = u64::MAX;
        while before != sent.load(SeqCst) {
            before = sent.load(SeqCst);
            tokio::time::sleep(Duration::from_secs(60)).await
        }
    };
    let outbound = async {
        let mut b = vec![0; 256 * 1024];
        while let Ok(n) = r.read(&mut b).await {
            gate.moved();
            sent.fetch_add(n as u64, SeqCst);
            let part = b.get(..n).unwrap_or_default();
            if n == 0 || !allowed() || s.tx.write_all(part).await.is_err() {
                break;
            }
        }
        let _ = s.tx.finish();
        let _ = tokio::time::timeout(Duration::from_secs(5), s.tx.stopped()).await;
    };
    // La aplicación cierra su lado al acabar: eso pone fin a la operación.
    tokio::select! { () = inbound => {}, () = outbound => {} }
    drop((r, w));
    let end = tokio::time::timeout(Duration::from_secs(5), done).await;
    end.ok()?.ok()
}
