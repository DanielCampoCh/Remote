//! Este equipo como asistido.
use std::time::{Duration, Instant};

use dch_crypto::Identity;
use dch_host::{Consent, ConsentRequest, Host, HostConfig, HostEvent, WindowsDesktop};
use dch_service::ipc::{Ask, FromApp, Inbound, chosen};
use dch_session::Permissions;
use dch_store::{Direction, Peer, Transferred};
use dch_transport::{Node, NodeOptions, Route};
use tauri::{AppHandle, Manager};
use tokio::sync::{
    mpsc::{UnboundedReceiver, UnboundedSender},
    oneshot,
};

use crate::{
    files,
    state::{App, changed, limits, lock, logged, now, outcome, server},
    windows,
};

/// Sin respuesta del indicador durante este tiempo, la sesión se cierra.
pub const INDICATOR_TIMEOUT: Duration = Duration::from_secs(8);

/// Pregunta abierta. Al soltarla se rechaza.
pub struct Asking {
    pub label: String,
    pub info: Ask,
    pub answer: oneshot::Sender<Permissions>,
}
/// Sin el servicio, los permisos de administrador no se pueden ofrecer.
fn allowed() -> Permissions {
    chosen(&["control", "clipboard", "files"].map(String::from))
}

pub fn address(r: Route) -> String {
    match r {
        Route::Direct(a) => a.ip().to_canonical().to_string(),
        Route::Relay => "relay".into(),
        Route::Unknown => String::new(),
    }
}

struct Dialog(AppHandle);

/// Cierra la ventana aunque la pregunta se cancele por plazo o desconexión.
struct Closer(AppHandle, String);
impl Drop for Closer {
    fn drop(&mut self) {
        *lock(&self.0.state::<App>().asking) = None;
        if let Some(w) = self.0.get_webview_window(&self.1) {
            let _ = w.destroy();
        }
    }
}

impl Consent for Dialog {
    async fn ask(&self, r: ConsentRequest) -> Option<Permissions> {
        let app = &self.0;
        let s = app.state::<App>();
        if !s.indicator_ok() {
            tracing::error!("solicitud rechazada: el indicador no responde");
            return None;
        }
        let settings = logged(s.store.settings()).unwrap_or_default();
        let label = s.label(windows::CONSENT);
        let (answer, rx) = oneshot::channel();
        *lock(&s.asking) = Some(Asking {
            label: label.clone(),
            info: Ask::new(
                &r,
                allowed(),
                address(r.route),
                &settings,
                limits(&settings).consent.as_secs(),
            ),
            answer,
        });
        let _closer = Closer(app.clone(), label.clone());
        if let Err(e) = windows::consent(app, &label) {
            tracing::error!("no se pudo preguntar al usuario: {e}");
            return None;
        }
        // El equipo asistido ya limita lo concedido a lo que se pidió.
        rx.await.ok()
    }
}

/// Pregunta que llega del servicio.
pub fn question(app: &AppHandle, a: Ask, out: UnboundedSender<FromApp>) {
    let s = app.state::<App>();
    let known = lock(&s.asking)
        .as_ref()
        .is_some_and(|x| x.info.number == a.number);
    if known {
        return;
    }
    withdraw(app);
    let (label, number) = (s.label(windows::CONSENT), a.number);
    let (answer, rx) = oneshot::channel();
    *lock(&s.asking) = Some(Asking {
        label: label.clone(),
        info: a,
        answer,
    });
    if let Err(e) = windows::consent(app, &label) {
        tracing::error!("no se pudo preguntar al usuario: {e}");
        *lock(&s.asking) = None;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Cerrar la ventana es rechazar.
        let p = rx.await.ok().map(|p: Permissions| p.bits());
        let _ = out.send(FromApp::Answer(number, p));
        if let Some(w) = app.get_webview_window(&label) {
            let _ = w.destroy();
        }
    });
}
/// La pregunta ya no hace falta: caducó o el otro equipo se fue.
pub fn withdraw(app: &AppHandle) {
    let a = lock(&app.state::<App>().asking).take();
    if let Some(w) = a.and_then(|a| app.get_webview_window(&a.label)) {
        let _ = w.destroy();
    }
}

pub async fn start(app: &AppHandle, identity: Identity) -> Result<(), String> {
    let s = app.state::<App>();
    // Sin indicador no se atiende a nadie.
    let mut alive = s.alive.subscribe();
    let ready = tokio::time::timeout(Duration::from_secs(20), alive.wait_for(Option::is_some));
    if !matches!(ready.await, Ok(Ok(_))) {
        return Err("no se pudo abrir el indicador de sesión".into());
    }
    let settings = s.store.settings().map_err(|e| e.to_string())?;
    let options = NodeOptions {
        advertise: settings.advertise,
        ..NodeOptions::default()
    };
    let node = Node::bind(&identity, options)
        .await
        .map_err(|e| e.to_string())?;
    let config = HostConfig {
        limits: limits(&settings),
        allowed: allowed(),
        ..HostConfig::default()
    };
    let desktop = WindowsDesktop {
        downloads: files::downloads(app),
        ..WindowsDesktop::default()
    };
    let (host, events) = Host::start(node, config, Dialog(app.clone()), desktop)
        .await
        .map_err(|e| e.to_string())?;
    host.node().set_server(server(&settings)).await;
    let mut online = host.node().server_state();
    let mut password = host.password();
    let _ = s.host.set(host);
    let a = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                Ok(()) = password.changed() => {}
                Ok(()) = online.changed() => {}
                else => return,
            }
            changed(&a)
        }
    });
    tauri::async_runtime::spawn(follow(app.clone(), events));
    tauri::async_runtime::spawn(watch_indicator(app.clone()));
    changed(app);
    Ok(())
}

/// Lleva las sesiones entrantes al indicador, a la pantalla principal y al historial.
async fn follow(app: AppHandle, mut events: UnboundedReceiver<HostEvent>) {
    let s = app.state::<App>();
    // Quien se rechaza no llega a tener sesión, pero sí queda anotado.
    let mut last = Peer::default();
    while let Some(e) = events.recv().await {
        match e {
            HostEvent::SessionStarted { peer, granted } => {
                let p = Peer {
                    id: Some(peer.id.to_string()),
                    name: peer.claimed_name.clone(),
                    address: address(peer.route),
                };
                let started = now();
                let what = granted.to_string();
                let row = logged(s.store.start(Direction::In, &p, &what, started));
                *lock(&s.inbound) = Some(Inbound {
                    id: peer.id.to_string(),
                    name: peer.claimed_name,
                    permissions: what,
                    control: granted.contains(Permissions::INPUT),
                    pausable: granted != Permissions::VIEW,
                    file: String::new(),
                    paused: false,
                    started,
                    row,
                });
                if let Err(e) = windows::show_indicator(&app, true) {
                    tracing::error!("sin indicador visible: {e}");
                    if let Some(h) = s.host.get() {
                        h.end_session();
                    }
                }
            }
            HostEvent::SessionEnded {
                key,
                code,
                by_peer,
                started,
            } => {
                let result = outcome(Some(code), by_peer);
                let row = lock(&s.inbound).take().and_then(|i| i.row);
                if let Some(row) = row {
                    logged(s.store.finish(row, result, now()));
                } else if !started {
                    let id = dch_crypto::DeviceId::derive(&key, 0).to_string();
                    let known = last.id.as_ref() == Some(&id);
                    let p = if known {
                        std::mem::take(&mut last)
                    } else {
                        Peer {
                            id: Some(id),
                            ..Peer::default()
                        }
                    };
                    let result = match result {
                        "peer_finished" => "cancelled",
                        r => r,
                    };
                    logged(s.store.attempt(Direction::In, &p, result, now()));
                }
                let _ = windows::show_indicator(&app, false);
            }
            HostEvent::File(d) => {
                let f = Transferred {
                    name: d.name,
                    size: d.size,
                    received: d.received,
                    ok: d.ok,
                };
                if let Some(i) = lock(&s.inbound).as_mut() {
                    if f.ok {
                        let what = if f.received { "Recibido" } else { "Enviado" };
                        i.file = format!("{what}: {}", f.name);
                    }
                    if let Some(row) = i.row {
                        logged(s.store.add_file(row, &f));
                    }
                }
            }
            HostEvent::Asking(r) => {
                last = Peer {
                    id: Some(r.id.to_string()),
                    name: r.claimed_name,
                    address: address(r.route),
                }
            }
            HostEvent::AttemptFailed { ip, key, code } => {
                let p = Peer {
                    id: key.map(|k| dch_crypto::DeviceId::derive(&k, 0).to_string()),
                    name: String::new(),
                    address: ip.map(|i| i.to_string()).unwrap_or_default(),
                };
                logged(
                    s.store
                        .attempt(Direction::In, &p, outcome(Some(code), true), now()),
                );
            }
        }
        changed(&app);
    }
}

/// Pregunta al indicador si sigue vivo. La pregunta sale de aquí porque Windows puede frenar los
/// temporizadores de una página tapada. Si no responde, corta la sesión y abre otro.
async fn watch_indicator(app: AppHandle) {
    let s = app.state::<App>();
    let mut replaced: Option<Instant> = None;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if let Some(w) = windows::find_indicator(&app) {
            let _ = w.eval("window.dchPing?.()");
        }
        if s.indicator_ok() {
            continue;
        }
        if let Some(h) = s.host.get() {
            h.end_session();
        }
        // El nuevo necesita unos segundos para cargar.
        if replaced.is_none_or(|t| t.elapsed() > Duration::from_secs(20)) {
            tracing::error!("el indicador no responde; se cierra la sesión y se abre otro");
            replaced = Some(Instant::now());
            if let Some(w) = windows::find_indicator(&app) {
                let _ = w.destroy();
            }
            if let Err(e) = windows::indicator(&app) {
                tracing::error!("no se pudo abrir el indicador: {e}");
            }
        }
    }
}
