//! Lo que las páginas pueden pedir. Cada orden solo se acepta desde su ventana.
use std::{
    sync::{Arc, atomic::Ordering::SeqCst},
    time::{Duration, Instant},
};

use dch_client::Folder;
use dch_service::ipc::{Ask, FromApp, Inbound, chosen};
use dch_store::{Entry, Settings};
use dch_transport::{LOCATOR_PORT, ServerCode, ServerState};
use serde::Serialize;
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::{
    files::{self, Transfers, Wanted},
    state::{self, App, changed, limits, lock},
    tray,
    viewer::{self, Command},
    windows::{CONSENT, INDICATOR, MAIN, VIEWER},
};

type Res<T> = Result<T, String>;

fn only(w: &WebviewWindow, kind: &str) -> Res<()> {
    if w.label().starts_with(kind) {
        Ok(())
    } else {
        Err("orden no permitida en esta ventana".into())
    }
}
fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Serialize)]
pub struct Outbound {
    id: String,
    started: i64,
}
#[derive(Serialize)]
pub struct Status {
    /// Recibe el servicio de Windows, no esta ventana.
    service: bool,
    ready: bool,
    failure: Option<String>,
    id: String,
    password: String,
    addresses: Vec<String>,
    /// Se puede conectar escribiendo la IP.
    by_ip: bool,
    advertised: bool,
    /// off, connecting u online.
    server: &'static str,
    inbound: Option<Inbound>,
    outbound: Vec<Outbound>,
}

#[tauri::command]
pub fn status(w: WebviewWindow, s: State<'_, App>) -> Res<Status> {
    only(&w, MAIN)?;
    let outbound = lock(&s.viewers)
        .values()
        .filter(|v| !v.ended)
        .map(|v| Outbound {
            id: v.id.clone(),
            started: v.started,
        })
        .collect();
    if let Some(v) = &s.service {
        let x = v.status();
        return Ok(Status {
            service: true,
            ready: s.node().is_some(),
            failure: lock(&s.failure).clone().or(v.failure()),
            id: x.id,
            password: x.password,
            addresses: x.addresses,
            by_ip: x.by_ip,
            advertised: x.settings.advertise,
            server: match x.server.as_str() {
                "online" => "online",
                "connecting" => "connecting",
                _ => "off",
            },
            inbound: x.inbound,
            outbound,
        });
    }
    let h = s.host.get();
    let mut addresses: Vec<String> = h
        .map(|h| h.node().local_addrs())
        .unwrap_or_default()
        .iter()
        .filter(|a| a.is_ipv4() && !a.ip().is_loopback())
        .map(|a| a.ip().to_string())
        .collect();
    addresses.dedup();
    Ok(Status {
        service: false,
        ready: h.is_some(),
        failure: lock(&s.failure).clone(),
        id: h.map(|h| h.node().id().to_string()).unwrap_or_default(),
        password: h.map(|h| h.password().borrow().clone()).unwrap_or_default(),
        addresses,
        by_ip: h
            .and_then(|h| h.node().locator())
            .is_some_and(|a| a.port() == LOCATOR_PORT),
        advertised: s.store.settings().map_err(text)?.advertise,
        server: match h.map(|h| *h.node().server_state().borrow()) {
            Some(ServerState::Online) => "online",
            Some(ServerState::Connecting) => "connecting",
            _ => "off",
        },
        inbound: lock(&s.inbound).clone(),
        outbound,
    })
}

#[derive(Serialize)]
pub struct Nearby {
    id: String,
    address: String,
}
#[tauri::command]
pub fn nearby(w: WebviewWindow, s: State<'_, App>) -> Res<Vec<Nearby>> {
    only(&w, MAIN)?;
    let own = s.service.as_ref().map(|v| v.status().id);
    let mut v: Vec<Nearby> = s
        .node()
        .map(|n| n.nearby())
        .unwrap_or_default()
        .iter()
        .filter(|t| Some(t.id.to_string()) != own)
        .take(50)
        .map(|t| Nearby {
            id: t.id.to_string(),
            address: t
                .addrs
                .iter()
                .find(|a| a.is_ipv4())
                .map(|a| a.ip().to_string())
                .unwrap_or_default(),
        })
        .collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(v)
}

#[tauri::command]
pub async fn new_password(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    only(&w, MAIN)?;
    if let Some(v) = &s.service {
        return v.send(FromApp::NewPassword);
    }
    let h = s.host.get().ok_or("la red todavía no está lista")?;
    h.new_password().await.map_err(text)
}

#[tauri::command]
pub async fn connect(app: AppHandle, w: WebviewWindow, to: String, password: String) -> Res<()> {
    only(&w, MAIN)?;
    viewer::dial(&app, &to, &password).await
}
#[tauri::command]
pub fn cancel_connect(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    only(&w, MAIN)?;
    lock(&s.dialing).take();
    Ok(())
}

fn end(s: &App) {
    if let Some(v) = &s.service {
        let _ = v.send(FromApp::End);
    }
    if let Some(h) = s.host.get() {
        h.end_session();
    }
}
#[tauri::command]
pub fn end_inbound(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    only(&w, MAIN)?;
    end(&s);
    Ok(())
}

/// Fila del historial. Con el servicio hay dos: el del equipo y el de este usuario.
#[derive(Serialize)]
pub struct Row {
    #[serde(flatten)]
    entry: Entry,
    service: bool,
}
const PAGE: u32 = 50;
/// `before` y `before_service`: última fila ya mostrada de cada uno.
#[tauri::command]
pub async fn history(
    w: WebviewWindow,
    s: State<'_, App>,
    before: Option<i64>,
    before_service: Option<i64>,
) -> Res<Vec<Row>> {
    only(&w, MAIN)?;
    let mut own = s
        .store
        .history(before, PAGE)
        .map_err(text)?
        .into_iter()
        .peekable();
    let mut other = match &s.service {
        Some(v) => v.history(before_service).await?,
        None => vec![],
    }
    .into_iter()
    .peekable();
    let mut rows = vec![];
    while rows.len() < PAGE as usize {
        let service = match (own.peek(), other.peek()) {
            (Some(a), Some(b)) => b.started > a.started,
            (a, _) => a.is_none(),
        };
        let next = if service { other.next() } else { own.next() };
        let Some(entry) = next else { break };
        rows.push(Row { entry, service })
    }
    Ok(rows)
}
#[tauri::command]
pub fn clear_history(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    only(&w, MAIN)?;
    if let Some(v) = &s.service {
        v.send(FromApp::ClearHistory)?;
    }
    s.store.clear().map_err(text)
}

#[derive(Serialize)]
pub struct SettingsInfo {
    settings: Settings,
    /// Nombre de Windows, si no se elige otro.
    own: String,
    /// Arranque con Windows. `None` si esta copia no puede ofrecerlo.
    startup: Option<bool>,
    service: bool,
}
#[tauri::command]
pub fn get_settings(w: WebviewWindow, s: State<'_, App>) -> Res<SettingsInfo> {
    only(&w, MAIN)?;
    let own = s.store.settings().map_err(text)?;
    Ok(SettingsInfo {
        settings: match &s.service {
            Some(v) => v.settings(own)?,
            None => own,
        },
        service: s.service.is_some(),
        own: state::my_name(&Settings::default()),
        startup: (!s.custom && s.service.is_none()).then(tray::starts_with_windows),
    })
}
#[tauri::command]
pub async fn save_settings(
    w: WebviewWindow,
    s: State<'_, App>,
    settings: Settings,
    startup: Option<bool>,
) -> Res<Settings> {
    only(&w, MAIN)?;
    if !settings.server.trim().is_empty() {
        settings.server.parse::<ServerCode>().map_err(text)?;
    }
    let old = s.store.settings().map_err(text)?;
    if let Some(on) = startup.filter(|_| !s.custom && s.service.is_none()) {
        tray::set_start(on)?;
    }
    let saved = s.store.save_settings(settings).map_err(text)?;
    s.store
        .expire(saved.history_days, state::now())
        .map_err(text)?;
    if let Some(v) = &s.service {
        let before = v.settings(saved.clone())?.server;
        v.save(&saved)?;
        if let Some(n) = s.node().filter(|_| saved.server != before) {
            n.set_server(state::server(&saved)).await;
        }
    }
    if let Some(h) = s.host.get() {
        h.set_limits(limits(&saved));
        h.node().set_advertise(saved.advertise);
        if saved.server != old.server {
            h.node().set_server(state::server(&saved)).await;
        }
    }
    changed(w.app_handle());
    Ok(saved)
}

/// Respuesta al aviso de que hay sesiones abiertas.
#[tauri::command]
pub async fn quit(app: AppHandle, w: WebviewWindow, confirm: bool) -> Res<()> {
    only(&w, MAIN)?;
    if confirm {
        state::quit(app).await
    } else {
        app.state::<App>().warned.store(false, SeqCst)
    }
    Ok(())
}

#[tauri::command]
pub fn consent_info(w: WebviewWindow, s: State<'_, App>) -> Res<Ask> {
    only(&w, CONSENT)?;
    let a = lock(&s.asking);
    let a = a.as_ref().filter(|a| a.label == w.label());
    a.map(|a| a.info.clone())
        .ok_or_else(|| "la solicitud ya no está activa".into())
}
/// `allow`: `None` rechaza; si acepta, lista los permisos marcados además de ver.
#[tauri::command]
pub fn consent_answer(w: WebviewWindow, s: State<'_, App>, allow: Option<Vec<String>>) -> Res<()> {
    only(&w, CONSENT)?;
    let mut a = lock(&s.asking);
    if a.as_ref().is_some_and(|a| a.label == w.label())
        && let Some(a) = a.take()
        && let Some(c) = allow
    {
        let _ = a.answer.send(chosen(&c));
    }
    Ok(())
}

#[tauri::command]
pub fn indicator_ready(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    indicator_alive(w, s)
}
#[tauri::command]
pub fn indicator_alive(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    only(&w, INDICATOR)?;
    s.alive.send_replace(Some(Instant::now()));
    Ok(())
}
#[tauri::command]
pub fn indicator_info(w: WebviewWindow, s: State<'_, App>) -> Res<Option<Inbound>> {
    only(&w, INDICATOR)?;
    Ok(lock(&s.inbound).clone())
}
#[tauri::command]
pub fn indicator_pause(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    only(&w, INDICATOR)?;
    if let (Some(h), Some(i)) = (s.host.get(), lock(&s.inbound).as_mut())
        && h.pause(!i.paused)
    {
        i.paused = !i.paused
    }
    changed(w.app_handle());
    Ok(())
}
#[tauri::command]
pub fn indicator_end(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    only(&w, INDICATOR)?;
    end(&s);
    Ok(())
}
#[tauri::command]
pub fn indicator_drag(w: WebviewWindow) -> Res<()> {
    only(&w, INDICATOR)?;
    w.start_dragging().map_err(text)
}

fn tell(w: &WebviewWindow, s: &App, c: Command) -> Res<()> {
    only(w, VIEWER)?;
    if let Some(v) = lock(&s.viewers).get(w.label()) {
        v.send(c)
    }
    Ok(())
}
#[tauri::command]
pub fn viewer_start(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    tell(&w, &s, Command::Ready)
}
#[tauri::command]
pub fn viewer_orders(w: WebviewWindow, s: State<'_, App>, orders: Vec<String>) -> Res<()> {
    tell(&w, &s, Command::Orders(orders))
}
#[tauri::command]
pub fn viewer_fullscreen(w: WebviewWindow) -> Res<bool> {
    only(&w, VIEWER)?;
    let on = !w.is_fullscreen().map_err(text)?;
    w.set_fullscreen(on).map_err(text)?;
    Ok(on)
}
/// Mandar todo el teclado, también lo que Windows se reserva, mientras el visor tenga el foco.
#[tauri::command]
pub fn viewer_keys(w: WebviewWindow, s: State<'_, App>, on: bool) -> Res<()> {
    let window = w.hwnd().map_err(text)?.0 as isize;
    tell(&w, &s, Command::Keys(on.then_some(window)))
}
/// Pantalla de inicio de sesión del otro equipo, sin cerrar la sesión de su usuario.
#[tauri::command]
pub fn viewer_switch_user(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    tell(&w, &s, Command::SwitchUser)
}
#[tauri::command]
pub fn viewer_screen(w: WebviewWindow, s: State<'_, App>, name: String) -> Res<()> {
    tell(&w, &s, Command::Screen(name))
}

fn transfers(w: &WebviewWindow, s: &App) -> Res<Arc<Transfers>> {
    only(w, VIEWER)?;
    let v = lock(&s.viewers);
    let v = v.get(w.label()).filter(|v| !v.ended);
    v.map(|v| v.transfers.clone())
        .ok_or_else(|| "la sesión terminó".into())
}
#[tauri::command]
pub async fn viewer_files(w: WebviewWindow, s: State<'_, App>, path: String) -> Res<Folder> {
    let t = transfers(&w, &s)?;
    let list = tokio::time::timeout(Duration::from_secs(20), t.list(&path));
    list.await
        .map_err(|_| "el otro equipo no responde".to_owned())?
        .map_err(text)
}
/// Elige aquí qué enviar. La página nunca indica rutas de este equipo.
#[tauri::command]
pub async fn viewer_send(w: WebviewWindow, s: State<'_, App>, folder: bool) -> Res<()> {
    let t = transfers(&w, &s)?;
    let d = rfd::AsyncFileDialog::new().set_parent(&w);
    let picked = if folder {
        d.set_title("Carpeta para enviar")
            .pick_folder()
            .await
            .map(|f| vec![f])
    } else {
        d.set_title("Archivos para enviar").pick_files().await
    };
    let paths = picked.unwrap_or_default();
    let paths = paths.iter().map(|f| f.path().to_owned()).collect();
    t.send(w.app_handle(), w.label(), paths);
    Ok(())
}
#[tauri::command]
pub fn viewer_get(w: WebviewWindow, s: State<'_, App>, item: Wanted) -> Res<()> {
    transfers(&w, &s)?.get(w.app_handle(), w.label(), item);
    Ok(())
}
#[tauri::command]
pub fn viewer_cancel(w: WebviewWindow, s: State<'_, App>, id: u32) -> Res<()> {
    transfers(&w, &s)?.cancel(w.app_handle(), w.label(), id);
    Ok(())
}
#[tauri::command]
pub fn viewer_downloads(w: WebviewWindow) -> Res<()> {
    only(&w, VIEWER)?;
    let home = files::downloads(w.app_handle()).ok_or("no se encuentra la carpeta")?;
    files::reveal(&home).map_err(text)
}

/// Finaliza la sesión y cierra su ventana.
#[tauri::command]
pub async fn viewer_end(w: WebviewWindow, s: State<'_, App>) -> Res<()> {
    tell(&w, &s, Command::End)?;
    tokio::time::sleep(Duration::from_millis(100)).await;
    w.destroy().map_err(text)
}
