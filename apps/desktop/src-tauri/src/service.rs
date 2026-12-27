//! Aplicación con el servicio instalado: recibir ayuda lo hace el servicio, y esta ventana
//! pregunta, muestra y presta el portapapeles y los archivos de su usuario.
use std::{
    collections::VecDeque,
    sync::{Mutex, atomic::AtomicBool, atomic::Ordering::SeqCst},
    time::Duration,
};

use dch_crypto::Identity;
use dch_input::Clipboard;
use dch_service::ipc::{self, FromApp, Status, ToApp};
use dch_store::{Entry, Settings};
use dch_transport::{Node, NodeOptions};
use tauri::{AppHandle, Manager};
use tokio::{
    net::windows::named_pipe::NamedPipeClient,
    sync::{mpsc, oneshot},
};

use crate::{
    files, receive,
    state::{App, changed, lock, server},
};

const GONE: &str = "el servicio de DCH Remote no responde";

pub struct Service {
    pub pipe: String,
    /// Servicio de prueba, sin privilegios.
    pub trial: bool,
    lost: AtomicBool,
    out: Mutex<Option<mpsc::UnboundedSender<FromApp>>>,
    status: Mutex<Option<Status>>,
    /// Responde en el mismo orden en que se le pregunta.
    history: Mutex<VecDeque<oneshot::Sender<Vec<Entry>>>>,
}

impl Service {
    pub fn new(pipe: String, trial: bool) -> Self {
        Self {
            pipe,
            trial,
            lost: AtomicBool::new(false),
            out: Mutex::default(),
            status: Mutex::default(),
            history: Mutex::default(),
        }
    }
    pub fn send(&self, m: FromApp) -> Result<(), String> {
        let out = lock(&self.out);
        let sent = out.as_ref().is_some_and(|o| o.send(m).is_ok());
        sent.then_some(()).ok_or_else(|| GONE.into())
    }
    pub fn status(&self) -> Status {
        lock(&self.status).clone().unwrap_or_default()
    }
    pub fn failure(&self) -> Option<String> {
        self.lost.load(SeqCst).then(|| GONE.into())
    }
    /// Los ajustes de recepción son del equipo, no de cada usuario.
    pub fn settings(&self, own: Settings) -> Result<Settings, String> {
        let st = lock(&self.status);
        let st = st.as_ref().filter(|s| !s.id.is_empty()).ok_or(GONE)?;
        Ok(Settings {
            name: own.name,
            background: own.background,
            ..st.settings.clone()
        })
    }
    /// Guarda y lo da por hecho aquí, para no mostrar lo anterior mientras el servicio confirma.
    pub fn save(&self, s: &Settings) -> Result<(), String> {
        self.send(FromApp::Save(s.clone()))?;
        if let Some(st) = lock(&self.status).as_mut() {
            st.settings = s.clone()
        }
        Ok(())
    }
    pub async fn history(&self, before: Option<i64>) -> Result<Vec<Entry>, String> {
        let (tx, rx) = oneshot::channel();
        {
            // Juntos: el orden de la cola debe ser el del envío.
            let mut q = lock(&self.history);
            self.send(FromApp::History(before))?;
            q.push_back(tx);
        }
        let r = tokio::time::timeout(Duration::from_secs(5), rx).await;
        r.ok().and_then(Result::ok).ok_or_else(|| GONE.into())
    }
}

/// Abre la red para ayudar a otros y atiende al servicio hasta que se cierre la aplicación.
pub async fn start(app: &AppHandle, identity: Identity) -> Result<(), String> {
    let s = app.state::<App>();
    let v = s.service.as_ref().ok_or("sin servicio")?;
    let options = NodeOptions {
        // De este equipo ya informa el servicio.
        advertise: false,
        locator_port: None,
        ..NodeOptions::default()
    };
    let node = Node::bind(&identity, options)
        .await
        .map_err(|e| e.to_string())?;
    let _ = s.node.set(node);
    changed(app);
    loop {
        match ipc::connect(&v.pipe, v.trial).await {
            Ok(p) => attend(app, v, p).await,
            Err(e) => tracing::warn!("servicio: {e}"),
        }
        v.lost.store(true, SeqCst);
        *lock(&v.out) = None;
        *lock(&v.status) = None;
        lock(&v.history).clear();
        receive::withdraw(app);
        changed(app);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn attend(app: &AppHandle, v: &Service, pipe: NamedPipeClient) {
    let (mut r, mut w) = tokio::io::split(pipe);
    let (tx, mut out) = mpsc::unbounded_channel();
    let _ = tx.send(FromApp::Hello);
    *lock(&v.out) = Some(tx.clone());
    let (copied_tx, mut copied) = mpsc::unbounded_channel();
    let write = async {
        loop {
            let m = tokio::select! {
                Some(m) = out.recv() => m,
                Some(t) = copied.recv() => FromApp::Clip(t),
                else => return,
            };
            if ipc::send(&mut w, &m).await.is_err() {
                return;
            }
        }
    };
    let read = async {
        let mut board: Option<Clipboard> = None;
        loop {
            let m = match ipc::recv(&mut r).await {
                Ok(m) => m,
                Err(e) => return tracing::warn!("servicio: {e}"),
            };
            match m {
                ToApp::Status(s) => {
                    v.lost.store(false, SeqCst);
                    follow_server(app, v, &s).await;
                    *lock(&v.status) = Some(s);
                    changed(app)
                }
                ToApp::Ask(a) => match a {
                    Some(a) => receive::question(app, a, tx.clone()),
                    None => receive::withdraw(app),
                },
                ToApp::Watch(false) => board = None,
                ToApp::Watch(true) => {
                    if board.is_none() {
                        board = Clipboard::start(copied_tx.clone()).ok()
                    }
                }
                ToApp::Clip(t) => {
                    if let Some(b) = &board {
                        b.set(t)
                    }
                }
                ToApp::File {
                    token,
                    receive,
                    send,
                } => {
                    let (app, tx) = (app.clone(), tx.clone());
                    let (name, trial) = (v.pipe.clone(), v.trial);
                    tauri::async_runtime::spawn(async move {
                        let home = files::downloads(&app)?;
                        let p = ipc::connect(&name, trial).await.ok()?;
                        let d = ipc::serve_file(p, token, (receive, send), &home).await?;
                        tx.send(FromApp::Filed {
                            token,
                            name: d.name,
                            size: d.size,
                            received: d.received,
                            ok: d.ok,
                        })
                        .ok()
                    });
                }
                ToApp::History(rows) => {
                    if let Some(q) = lock(&v.history).pop_front() {
                        let _ = q.send(rows);
                    }
                }
            }
        }
    };
    tokio::select! { () = write => {}, () = read => {} }
}

/// El servidor propio se configura una vez y sirve para recibir y para ayudar.
async fn follow_server(app: &AppHandle, v: &Service, new: &Status) {
    let old = lock(&v.status).as_ref().map(|s| s.settings.server.clone());
    // Sin ID: quien usa ahora el equipo es otro usuario.
    if new.id.is_empty() || old.as_ref() == Some(&new.settings.server) {
        return;
    }
    if let Some(n) = app.state::<App>().node.get() {
        n.set_server(server(&new.settings)).await
    }
}
