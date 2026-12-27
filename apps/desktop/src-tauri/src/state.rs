use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use dch_host::Host;
use dch_proto::CloseCode;
use dch_service::ipc::Inbound;
use dch_session::Limits;
use dch_store::{Settings, Store};
use dch_transport::{Node, ServerCode};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{oneshot, watch};

use crate::{receive::Asking, service::Service, viewer::Viewer};

pub struct App {
    pub store: Store,
    pub data: PathBuf,
    /// Copia aparte abierta con `--data`: no toca el arranque de Windows ni Descargas.
    pub custom: bool,
    /// Hay icono junto al reloj, así que la ventana se puede cerrar sin perder el programa.
    pub tray: AtomicBool,
    /// Vacío hasta que el indicador está listo y la red abierta.
    pub host: OnceLock<Host>,
    /// Con el servicio instalado no hay `host`: la red de aquí solo sirve para ayudar a otros.
    pub service: Option<Service>,
    pub node: OnceLock<Node>,
    pub failure: Mutex<Option<String>>,
    pub asking: Mutex<Option<Asking>>,
    pub inbound: Mutex<Option<Inbound>>,
    pub viewers: Mutex<BTreeMap<String, Viewer>>,
    /// Conexión saliente en curso; soltarlo la cancela.
    pub dialing: Mutex<Option<oneshot::Sender<()>>>,
    /// Última señal de vida del indicador.
    pub alive: watch::Sender<Option<std::time::Instant>>,
    /// Ya se avisó de que hay sesiones abiertas al cerrar.
    pub warned: AtomicBool,
    next: AtomicU32,
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
/// El historial es importante, pero un fallo al escribirlo no debe cortar una sesión.
pub fn logged<T>(r: Result<T, dch_store::StoreError>) -> Option<T> {
    r.inspect_err(|e| tracing::error!("historial: {e}")).ok()
}

impl App {
    pub fn new(store: Store, data: PathBuf, custom: bool, service: Option<Service>) -> Self {
        Self {
            store,
            data,
            custom,
            tray: AtomicBool::new(false),
            host: OnceLock::new(),
            service,
            node: OnceLock::new(),
            failure: Mutex::default(),
            asking: Mutex::default(),
            inbound: Mutex::default(),
            viewers: Mutex::default(),
            dialing: Mutex::default(),
            alive: watch::channel(None).0,
            warned: AtomicBool::new(false),
            next: AtomicU32::new(1),
        }
    }
    /// Red con la que se ayuda a otros.
    pub fn node(&self) -> Option<&Node> {
        self.host.get().map(Host::node).or(self.node.get())
    }
    /// Nombre único: Windows tarda un instante en destruir la ventana anterior.
    pub fn label(&self, kind: &str) -> String {
        format!("{kind}-{}", self.next.fetch_add(1, SeqCst))
    }
    pub fn fail(&self, app: &AppHandle, e: String) {
        tracing::error!("{e}");
        *lock(&self.failure) = Some(e);
        changed(app);
    }
    /// El indicador respondió hace poco: se puede mostrar una sesión.
    pub fn indicator_ok(&self) -> bool {
        self.alive
            .borrow()
            .is_some_and(|t| t.elapsed() < crate::receive::INDICATOR_TIMEOUT)
    }
    pub fn busy(&self) -> bool {
        lock(&self.inbound).is_some() || lock(&self.viewers).values().any(|v| !v.ended)
    }
}

/// Avisa a todas las páginas; cada una vuelve a pedir lo que muestra.
pub fn changed(app: &AppHandle) {
    let _ = app.emit("cambio", ());
}

pub fn limits(s: &Settings) -> Limits {
    let some = |n: u32, unit: u64| (n > 0).then(|| Duration::from_secs(n as u64 * unit));
    Limits {
        idle: some(s.idle_minutes, 60),
        max: some(s.max_hours, 3600),
        ..Limits::default()
    }
}

/// Código del servidor propio. `None` si no hay o está dañado.
pub fn server(s: &Settings) -> Option<ServerCode> {
    s.server.parse().ok()
}

/// Nombre que se envía al otro equipo.
pub fn my_name(s: &Settings) -> String {
    if s.name.is_empty() {
        std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Equipo Windows".into())
    } else {
        s.name.clone()
    }
}

/// Clave con la que se guarda un final. La interfaz la traduce.
pub fn outcome(c: Option<CloseCode>, by_peer: bool) -> &'static str {
    match c {
        Some(CloseCode::Finished) if by_peer => "peer_finished",
        Some(CloseCode::Finished) => "finished",
        Some(CloseCode::Denied) => "denied",
        Some(CloseCode::ConsentTimeout) => "consent_timeout",
        Some(CloseCode::WrongPassword) => "wrong_password",
        Some(CloseCode::RateLimited) => "rate_limited",
        Some(CloseCode::Busy) => "busy",
        Some(CloseCode::Idle) => "idle",
        Some(CloseCode::MaxDuration) => "max_duration",
        Some(CloseCode::Incompatible) => "incompatible",
        None => "lost",
        Some(_) => "error",
    }
}

/// Cierra las sesiones avisando al otro equipo y sale.
pub async fn quit(app: AppHandle) {
    let s = app.state::<App>();
    lock(&s.viewers).values().for_each(Viewer::end);
    if let Some(n) = s.node() {
        if let Some(h) = s.host.get() {
            h.end_session();
        }
        // Un instante para que el cierre salga antes de apagar la red.
        tokio::time::sleep(Duration::from_millis(150)).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), n.close()).await;
    }
    logged(s.store.finish_all("finished", now()));
    app.exit(0)
}
