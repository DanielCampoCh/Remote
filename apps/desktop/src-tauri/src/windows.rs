//! Las cuatro ventanas de la aplicación.
use std::sync::atomic::Ordering::SeqCst;

use tauri::{
    AppHandle, CloseRequestApi, Emitter, Manager, PhysicalPosition, Url, UserAttentionType,
    WebviewUrl, WebviewWindow, WebviewWindowBuilder, Window, Wry,
};

use crate::state::{App, lock, logged, quit};

pub const MAIN: &str = "principal";
pub const INDICATOR: &str = "indicador";
pub const CONSENT: &str = "consentimiento";
pub const VIEWER: &str = "visor";

fn ours(u: &Url) -> bool {
    u.scheme() == "tauri" || u.host_str() == Some("tauri.localhost")
}

fn window<'a>(
    app: &'a AppHandle,
    label: &str,
    page: &str,
    title: &str,
) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
    WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()))
        .title(title)
        .data_directory(app.state::<App>().data.join("webview"))
        .on_navigation(ours)
        .browser_extensions_enabled(false)
        .zoom_hotkeys_enabled(false)
        .general_autofill_enabled(false)
}

pub fn main(app: &AppHandle, visible: bool) -> tauri::Result<WebviewWindow> {
    window(app, MAIN, "index.html", "DCH Remote")
        .inner_size(980.0, 660.0)
        .min_inner_size(720.0, 520.0)
        .visible(visible)
        .center()
        .build()
}

pub fn indicator(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let label = app.state::<App>().label(INDICATOR);
    window(app, &label, "indicator.html", "DCH Remote: sesión activa")
        .inner_size(560.0, 56.0)
        .decorations(false)
        .resizable(false)
        .always_on_top(true)
        .focused(false)
        .visible(false)
        .build()
}

pub fn consent(app: &AppHandle, label: &str) -> tauri::Result<WebviewWindow> {
    let w = window(app, label, "consent.html", "Solicitud de conexión")
        .inner_size(460.0, 540.0)
        .resizable(false)
        .minimizable(false)
        .maximizable(false)
        .always_on_top(true)
        .center()
        .build()?;
    let _ = w.request_user_attention(Some(UserAttentionType::Critical));
    Ok(w)
}

pub fn viewer(app: &AppHandle, label: &str, title: &str) -> tauri::Result<WebviewWindow> {
    window(app, label, "viewer.html", title)
        .inner_size(1180.0, 710.0)
        .min_inner_size(720.0, 400.0)
        .center()
        .build()
}

pub fn find_indicator(app: &AppHandle) -> Option<WebviewWindow> {
    let all = app.webview_windows();
    all.into_values().find(|w| w.label().starts_with(INDICATOR))
}

/// Muestra u oculta la barra, siempre arriba y en el centro del monitor principal.
pub fn show_indicator(app: &AppHandle, on: bool) -> tauri::Result<()> {
    let w = find_indicator(app).ok_or(tauri::Error::WindowNotFound)?;
    if on {
        if let Some(m) = w.primary_monitor()? {
            let free = m.size().width.saturating_sub(w.outer_size()?.width);
            let x = m.position().x + free as i32 / 2;
            w.set_position(PhysicalPosition::new(x, m.position().y))?;
        }
        w.show()?;
        w.set_always_on_top(true)
    } else {
        w.hide()
    }
}

pub fn focus_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn is(w: &Window, kind: &str) -> bool {
    w.label().starts_with(kind)
}

pub fn closing(w: &Window, api: &CloseRequestApi) {
    let app = w.app_handle();
    let s = app.state::<App>();
    if is(w, MAIN) {
        api.prevent_close();
        let stay = logged(s.store.settings()).is_some_and(|x| x.background);
        if stay && s.tray.load(SeqCst) && w.hide().is_ok() {
            return;
        }
        // Un segundo intento sale aunque la página no responda.
        if s.busy() && !s.warned.swap(true, SeqCst) {
            let _ = app.emit_to(MAIN, "cerrar", ());
        } else {
            tauri::async_runtime::spawn(quit(app.clone()));
        }
    } else if is(w, INDICATOR) {
        // Cerrar el indicador es finalizar la sesión, no esconderlo.
        api.prevent_close();
        if let Some(h) = s.host.get() {
            h.end_session();
        }
    }
}

pub fn closed(w: &Window) {
    let s = w.state::<App>();
    if is(w, VIEWER) {
        // Al soltar el emisor, la sesión termina.
        lock(&s.viewers).remove(w.label());
        crate::state::changed(w.app_handle());
    } else if is(w, CONSENT) {
        // Cerrar la pregunta es rechazarla.
        let mut a = lock(&s.asking);
        if a.as_ref().is_some_and(|a| a.label == w.label()) {
            *a = None
        }
    } else if is(w, INDICATOR)
        && let Some(h) = s.host.get()
    {
        h.end_session();
    }
}

/// La aplicación no pudo arrancar y no hay ventana donde explicarlo.
pub fn fatal(text: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("DCH Remote")
        .set_description(format!("No se pudo iniciar la aplicación.\n\n{text}"))
        .show();
}
