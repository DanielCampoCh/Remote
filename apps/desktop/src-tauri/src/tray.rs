//! Icono junto al reloj y arranque con Windows.
use tauri::{
    AppHandle, Emitter, Manager,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use windows_registry::CURRENT_USER;

use crate::{
    state::{App, quit},
    windows::{MAIN, focus_main},
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "DCH Remote";
/// Arranca sin abrir la ventana.
pub const HIDDEN: &str = "--oculto";

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "abrir", "Abrir DCH Remote", true, None::<&str>)?;
    let exit = MenuItem::with_id(app, "salir", "Salir", true, None::<&str>)?;
    let mut b = TrayIconBuilder::with_id("dch")
        .tooltip("DCH Remote: disponible")
        .menu(&Menu::with_items(app, &[&open, &exit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| {
            if e.id() == "abrir" {
                focus_main(app)
            } else if e.id() == "salir" {
                leave(app)
            }
        })
        .on_tray_icon_event(|t, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                focus_main(t.app_handle())
            }
        });
    if let Some(i) = app.default_window_icon() {
        b = b.icon(i.clone());
    }
    b.build(app).map(drop)
}

fn leave(app: &AppHandle) {
    if app.state::<App>().busy() {
        focus_main(app);
        let _ = app.emit_to(MAIN, "cerrar", ());
    } else {
        tauri::async_runtime::spawn(quit(app.clone()));
    }
}

fn command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(format!("\"{}\" {HIDDEN}", exe.display()))
}
/// ¿Arranca este mismo ejecutable al iniciar sesión?
pub fn starts_with_windows() -> bool {
    let set = CURRENT_USER.open(RUN).and_then(|k| k.get_string(NAME));
    set.is_ok_and(|v| command().is_ok_and(|c| c.eq_ignore_ascii_case(&v)))
}
pub fn set_start(on: bool) -> Result<(), String> {
    let k = CURRENT_USER.create(RUN).map_err(|e| e.to_string())?;
    if on {
        k.set_string(NAME, command()?).map_err(|e| e.to_string())
    } else if k.get_string(NAME).is_ok() {
        k.remove_value(NAME).map_err(|e| e.to_string())
    } else {
        Ok(())
    }
}
