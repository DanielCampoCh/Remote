//! Este equipo como controlador: conexión, ventana del visor y canal de imagen.
use std::{sync::Arc, time::Duration};

use dch_client::{ConnectError, Event, MediaStream, Progress, Session, orders::Order};
use dch_input::{Clipboard, KeyCapture, RawKey};
use dch_proto::{CloseCode, Screen, newer};
use dch_session::Permissions;
use dch_store::{Direction, Peer};
use dch_transport::Route;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, UriSchemeResponder, http::Response};
use tokio::sync::{Mutex, mpsc, oneshot};

use crate::{
    files::Transfers,
    receive::address,
    state::{App, changed, lock, logged, my_name, now, outcome},
    windows,
};

/// Bloques de imagen y cursor hacia la página.
type Blocks = Arc<Mutex<mpsc::Receiver<Vec<u8>>>>;

pub enum Command {
    Ready,
    Orders(Vec<String>),
    /// Capturar el teclado de esta ventana (HWND), o dejar de hacerlo.
    Keys(Option<isize>),
    Screen(String),
    SwitchUser,
    End,
}

pub struct Viewer {
    pub id: String,
    pub started: i64,
    pub ended: bool,
    pub transfers: Arc<Transfers>,
    commands: mpsc::UnboundedSender<Command>,
    blocks: Blocks,
}
impl Viewer {
    pub fn send(&self, c: Command) {
        let _ = self.commands.send(c);
    }
    pub fn end(&self) {
        self.send(Command::End)
    }
}

#[derive(Clone, Serialize)]
struct State {
    control: bool,
    paused: bool,
    files: bool,
    /// Pantallas de administrador y cambio de usuario.
    admin: bool,
    route: String,
    ms: f64,
    /// Clave del motivo cuando terminó.
    ended: Option<&'static str>,
}

#[derive(Clone, Serialize)]
struct Monitor {
    name: String,
    width: u32,
    height: u32,
    primary: bool,
    current: bool,
}
impl From<Screen> for Monitor {
    fn from(s: Screen) -> Self {
        Self {
            name: s.name,
            width: s.width,
            height: s.height,
            primary: s.primary,
            current: s.current,
        }
    }
}

/// Ctrl+Alt+Inicio devuelve el teclado a este equipo, como en Escritorio remoto.
#[derive(Default)]
struct Escape {
    ctrl: bool,
    alt: bool,
}
impl Escape {
    fn pressed(&mut self, k: RawKey) -> bool {
        match k.scan {
            0x1d => self.ctrl = k.down,
            0x38 => self.alt = k.down,
            0x47 if k.extended && k.down && self.ctrl && self.alt => {
                *self = Self::default();
                return true;
            }
            _ => {}
        }
        false
    }
}

fn failure(e: &ConnectError) -> Option<&'static str> {
    Some(match e {
        ConnectError::WrongPassword => "wrong_password",
        ConnectError::RateLimited(_) => "rate_limited",
        ConnectError::Denied => "denied",
        ConnectError::ConsentTimeout => "consent_timeout",
        ConnectError::Busy => "busy",
        ConnectError::Incompatible => "incompatible",
        ConnectError::Lost => "lost",
        ConnectError::Protocol => "error",
        // No se llegó a hablar con ningún equipo.
        _ => return None,
    })
}

/// Conecta y abre el visor. Se cancela soltando `App::dialing`.
pub async fn dial(app: &AppHandle, to: &str, password: &str) -> Result<(), String> {
    let s = app.state::<App>();
    let (tx, cancel) = oneshot::channel::<()>();
    {
        let mut d = lock(&s.dialing);
        if d.as_ref().is_some_and(|t| !t.is_closed()) {
            return Err("ya hay una conexión en curso".into());
        }
        *d = Some(tx);
    }
    tokio::select! {
        r = open(app, to, password) => r,
        _ = cancel => Err(String::new()),
    }
}

async fn open(app: &AppHandle, to: &str, password: &str) -> Result<(), String> {
    let s = app.state::<App>();
    let node = s.node().ok_or("la red todavía no está lista")?;
    let step = |t: &str| {
        let _ = app.emit_to(windows::MAIN, "progreso", t);
    };
    step("Buscando el equipo…");
    let target = dch_client::locate(node, to)
        .await
        .map_err(|e| e.to_string())?;
    // Con el servicio, el ID de este equipo es el suyo y no el de esta aplicación.
    let own = s.service.as_ref().map(|v| v.status().id);
    if own.as_ref() == Some(&target.id.to_string()) {
        return Err("ese ID es el de este mismo equipo".into());
    }
    let mut peer = Peer {
        id: Some(target.id.to_string()),
        name: String::new(),
        address: String::new(),
    };
    let settings = logged(s.store.settings()).unwrap_or_default();
    let want = Permissions::VIEW
        | Permissions::INPUT
        | Permissions::CLIPBOARD
        | Permissions::FILES_TO_HOST
        | Permissions::FILES_FROM_HOST
        | Permissions::ADMIN;
    let progress = |p| match p {
        Progress::Connected => step("Comprobando la contraseña…"),
        Progress::AwaitingConsent => step("Esperando a que acepten en el otro equipo…"),
    };
    let name = my_name(&settings);
    let r = dch_client::connect(node, &target, password, &name, want, progress);
    let session = match r.await {
        Ok(x) => x,
        Err(e) => {
            if let Some(o) = failure(&e) {
                logged(s.store.attempt(Direction::Out, &peer, o, now()));
                changed(app);
            }
            return Err(e.to_string());
        }
    };
    peer.address = address(session.route().0);
    let started = now();
    let what = session.granted.to_string();
    let row = logged(s.store.start(Direction::Out, &peer, &what, started));

    let label = s.label(windows::VIEWER);
    let (commands, rx) = mpsc::unbounded_channel();
    let (tx, blocks) = mpsc::channel(64);
    lock(&s.viewers).insert(
        label.clone(),
        Viewer {
            id: target.id.to_string(),
            started,
            ended: false,
            transfers: Transfers::new(session.files(), row),
            commands,
            blocks: Arc::new(Mutex::new(blocks)),
        },
    );
    let title = format!("{} - DCH Remote", target.id);
    if let Err(e) = windows::viewer(app, &label, &title) {
        session.end();
        lock(&s.viewers).remove(&label);
        if let Some(r) = row {
            logged(s.store.finish(r, "error", now()));
        }
        return Err(format!("no se pudo abrir el visor: {e}"));
    }
    changed(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let end = drive(&app, &label, session, rx, tx).await;
        let s = app.state::<App>();
        if let Some(r) = row {
            logged(s.store.finish(r, end, now()));
        }
        if let Some(v) = lock(&s.viewers).get_mut(&label) {
            v.ended = true
        }
        changed(&app);
    });
    Ok(())
}

/// Atiende la sesión hasta que termina y devuelve el motivo.
async fn drive(
    app: &AppHandle,
    label: &str,
    mut s: Session,
    mut rx: mpsc::UnboundedReceiver<Command>,
    tx: mpsc::Sender<Vec<u8>>,
) -> &'static str {
    let mut feeding = Some(tx);
    let mut paused = false;
    // Pueden llegar antes de que la página escuche.
    let mut screens: Vec<Monitor> = vec![];
    let (keys_tx, mut keys) = mpsc::unbounded_channel();
    let (copied_tx, mut copied) = mpsc::unbounded_channel();
    let mut capture = None;
    let mut board: Option<Clipboard> = None;
    let mut escape = Escape::default();
    let files = Permissions::FILES_TO_HOST | Permissions::FILES_FROM_HOST;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let show = |s: &Session, paused: bool, ended| {
        let (r, rtt) = s.route();
        let state = State {
            control: !paused && s.granted.contains(Permissions::INPUT),
            paused,
            files: !paused && s.granted.contains(files),
            admin: !paused && s.granted.contains(Permissions::ADMIN),
            route: match r {
                Route::Relay => "Por relay".into(),
                r => address(r),
            },
            ms: rtt.as_secs_f64() * 1e3,
            ended,
        };
        let _ = app.emit_to(label, "estado", state);
    };
    loop {
        // Solo se vigila el portapapeles mientras esté permitido.
        let share = !paused && s.granted.contains(Permissions::CLIPBOARD);
        if share != board.is_some() {
            board = share
                .then(|| Clipboard::start(copied_tx.clone()).ok())
                .flatten();
        }
        tokio::select! {
            biased;
            e = s.next() => match e {
                Event::Permissions { paused: p, .. } => { paused = p; show(&s, paused, None) }
                Event::Pong(_) => {}
                Event::Screens(l) => {
                    screens = l.into_iter().map(Monitor::from).collect();
                    let _ = app.emit_to(label, "pantallas", &screens);
                }
                Event::Clipboard(t) => if let Some(b) = &board { b.set(t) },
                Event::Closed(c) => {
                    let end = match c.code {
                        None if !c.by_peer => "error",
                        code => outcome(code, true),
                    };
                    show(&s, paused, Some(end));
                    return end;
                }
            },
            Some(k) = keys.recv() => {
                if escape.pressed(k) {
                    capture = None;
                    let _ = s.release_all().await;
                    let _ = app.emit_to(label, "barra", ());
                } else {
                    let _ = s.key(k.scan, k.extended, k.down).await;
                }
            },
            Some(t) = copied.recv() => if board.is_some() { let _ = s.send_clipboard(&t).await; },
            c = rx.recv() => match c {
                // Se cerró la ventana o se pulsó Finalizar.
                None | Some(Command::End) => { s.end(); show(&s, paused, Some("finished")); return outcome(Some(CloseCode::Finished), false) }
                Some(Command::Ready) => {
                    let _ = app.emit_to(label, "pantallas", &screens);
                    if let Some(tx) = feeding.take() { feed(s.media(), s.media(), tx) }
                    show(&s, paused, None);
                }
                Some(Command::Keys(on)) => {
                    drop(capture.take());
                    if let Some(w) = on {
                        capture = KeyCapture::start(w, keys_tx.clone())
                            .inspect_err(|e| tracing::warn!("sin captura de teclado: {e}"))
                            .ok();
                    } else {
                        // Lo capturado antes se envía antes de soltar todo.
                        while let Ok(k) = keys.try_recv() { let _ = s.key(k.scan, k.extended, k.down).await; }
                        let _ = s.release_all().await;
                    }
                }
                Some(Command::SwitchUser) => { let _ = s.switch_user().await; }
                Some(Command::Screen(n)) => { let _ = s.select_screen(n).await; }
                Some(Command::Orders(list)) => for o in list {
                    match Order::parse(&o) {
                        // Un envío fallido se ve enseguida como cierre.
                        Some(o) => { let _ = o.send(&mut s).await; }
                        None => tracing::debug!("orden desconocida del visor"),
                    }
                },
            },
            _ = tick.tick() => show(&s, paused, None),
        }
    }
}

/// Reenvía imagen y puntero a la página. Termina al cerrarse la sesión o la ventana.
fn feed(m: MediaStream, m2: MediaStream, out: mpsc::Sender<Vec<u8>>) {
    let tx = out.clone();
    tauri::async_runtime::spawn(async move {
        while let Ok(b) = m.next().await {
            if tx.send(b.encode()).await.is_err() {
                return;
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        let mut last = 0;
        while let Ok(p) = m2.pointer().await {
            if newer(p.seq, last) {
                last = p.seq;
                let mut b = vec![4];
                b.extend(p.x.to_le_bytes());
                b.extend(p.y.to_le_bytes());
                b.push(p.visible as u8);
                // Si la página va retrasada, vale más la posición siguiente.
                let _ = out.try_send(b);
            }
            if out.is_closed() {
                return;
            }
        }
    });
}

/// Espera el siguiente bloque y añade los que ya estén en cola, cada uno con su longitud.
async fn next_blocks(b: Blocks) -> Option<Vec<u8>> {
    let mut rx = b.lock().await;
    let mut out = vec![];
    let mut item = rx.recv().await;
    while let Some(i) = item {
        out.extend((i.len() as u32).to_le_bytes());
        out.extend(i);
        item = rx.try_recv().ok();
    }
    (!out.is_empty()).then_some(out)
}

/// Responde a `dchmedia://`. Cada visor recibe solo su propia sesión.
pub fn serve(app: &AppHandle, label: &str, responder: UriSchemeResponder) {
    let blocks = lock(&app.state::<App>().viewers)
        .get(label)
        .map(|v| v.blocks.clone());
    tauri::async_runtime::spawn(async move {
        let data = match blocks {
            Some(b) => next_blocks(b).await,
            None => None,
        };
        let r = Response::builder()
            .status(if data.is_some() { 200 } else { 410 })
            .header("Content-Type", "application/octet-stream")
            .header("Cache-Control", "no-store")
            // Solo las páginas de la aplicación alcanzan este protocolo.
            .header("Access-Control-Allow-Origin", "*")
            .body(data.unwrap_or_default())
            .unwrap_or_default();
        responder.respond(r)
    });
}
