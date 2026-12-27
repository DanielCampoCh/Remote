//! Aplicación de escritorio: recibir y realizar conexiones en un solo proceso sin privilegios.
//!
//! - `receive`: este equipo como asistido (consentimiento, indicador, historial).
//! - `viewer`: este equipo como controlador.
//! - `commands`: lo único que las páginas pueden pedir; cada orden comprueba su ventana.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]
mod commands;
mod files;
mod receive;
mod service;
mod state;
mod tray;
mod viewer;
mod windows;

use std::{path::PathBuf, sync::atomic::Ordering::SeqCst};

use dch_crypto::Identity;
use dch_store::Store;
use service::Service;
use state::App;
use tauri::{DragDropEvent, Manager, RunEvent, WindowEvent};

/// Windows 10 no siempre lo trae. El instalador de DCH Remote lo añade.
const NO_WEBVIEW: &str = "A este equipo le falta Microsoft Edge WebView2, un componente gratuito de Windows.\n\nUsa el instalador de DCH Remote, que lo añade solo, o descárgalo de Microsoft:\nhttps://go.microsoft.com/fwlink/p/?LinkId=2124703";

type Res<T> = Result<T, Box<dyn std::error::Error>>;

struct Args {
    data: PathBuf,
    /// La carpeta se eligió a mano (`--data`), lo que permite varias copias a la vez.
    custom: bool,
    hidden: bool,
    /// Tubería de un servicio de prueba. Solo junto a `--data`.
    service: Option<String>,
}
fn args() -> Res<Args> {
    let mut a = std::env::args_os().skip(1);
    let (mut data, mut hidden, mut service) = (None::<PathBuf>, false, None);
    while let Some(x) = a.next() {
        if x == "--data" {
            data = Some(a.next().ok_or("falta la carpeta de --data")?.into());
        } else if x == "--servicio" {
            let name = a.next().and_then(|n| n.into_string().ok());
            service = Some(name.ok_or("falta la tubería de --servicio")?);
        } else if x == tray::HIDDEN {
            hidden = true;
        } else {
            return Err(format!("opción desconocida: {}", x.to_string_lossy()).into());
        }
    }
    let custom = data.is_some();
    if service.is_some() && !custom {
        return Err("--servicio necesita --data".into());
    }
    let data = match data {
        Some(d) => std::path::absolute(d)?,
        None => {
            let base = std::env::var_os("LOCALAPPDATA").ok_or("falta LOCALAPPDATA")?;
            PathBuf::from(base).join("DCH Remote")
        }
    };
    Ok(Args {
        data,
        custom,
        hidden,
        service,
    })
}

fn run() -> Res<()> {
    let Args {
        data,
        custom,
        hidden,
        service,
    } = args()?;
    let service = match service {
        Some(p) => Some(Service::new(p, true)),
        None if !custom && dch_service::installed() => {
            Some(Service::new(dch_service::ipc::PIPE.into(), false))
        }
        None => None,
    };
    if tauri::webview_version().is_err() {
        return Err(NO_WEBVIEW.into());
    }
    std::fs::create_dir_all(&data)?;
    // Si Tauri escucha los dispositivos de entrada, Windows no avisa a la captura de teclado del
    // visor (`KeyCapture`) justo cuando su ventana está delante.
    let mut b = tauri::Builder::default().device_event_filter(tauri::DeviceEventFilter::Always);
    if !custom {
        b = b.plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !args.iter().any(|a| a == tray::HIDDEN) {
                windows::focus_main(app)
            }
        }));
    }
    let identity = Identity::load_or_create(&data.join("identity.bin"))?;
    let store = Store::open(&data.join("datos.db"))?;
    store.expire(store.settings()?.history_days, state::now())?;
    b.register_asynchronous_uri_scheme_protocol("dchmedia", |ctx, _, responder| {
        viewer::serve(ctx.app_handle(), ctx.webview_label(), responder)
    })
    .invoke_handler(tauri::generate_handler![
        commands::status,
        commands::nearby,
        commands::new_password,
        commands::connect,
        commands::cancel_connect,
        commands::end_inbound,
        commands::history,
        commands::clear_history,
        commands::get_settings,
        commands::save_settings,
        commands::quit,
        commands::consent_info,
        commands::consent_answer,
        commands::indicator_ready,
        commands::indicator_alive,
        commands::indicator_info,
        commands::indicator_pause,
        commands::indicator_end,
        commands::indicator_drag,
        commands::viewer_start,
        commands::viewer_orders,
        commands::viewer_fullscreen,
        commands::viewer_end,
        commands::viewer_keys,
        commands::viewer_switch_user,
        commands::viewer_screen,
        commands::viewer_files,
        commands::viewer_send,
        commands::viewer_get,
        commands::viewer_cancel,
        commands::viewer_downloads,
    ])
    .setup(move |app| {
        app.manage(App::new(store, data, custom, service));
        let h = app.handle().clone();
        match tray::create(&h) {
            Ok(()) => h.state::<App>().tray.store(true, SeqCst),
            Err(e) => tracing::warn!("sin icono junto al reloj: {e}"),
        }
        windows::main(&h, !hidden || !h.state::<App>().tray.load(SeqCst))?;
        // Con el servicio, la barra roja es suya.
        let serviced = h.state::<App>().service.is_some();
        if !serviced {
            windows::indicator(&h)?;
        }
        tauri::async_runtime::spawn(async move {
            let r = if serviced {
                service::start(&h, identity).await
            } else {
                receive::start(&h, identity).await
            };
            if let Err(e) = r {
                h.state::<App>().fail(&h, e)
            }
        });
        Ok(())
    })
    .on_window_event(|w, e| match e {
        WindowEvent::CloseRequested { api, .. } => windows::closing(w, api),
        WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
            files::dropped(w.app_handle(), w.label(), paths.clone())
        }
        WindowEvent::Destroyed => windows::closed(w),
        _ => {}
    })
    .build(tauri::generate_context!())?
    .run(|app, e| {
        // Solo se sale por `state::quit`, que antes cierra las sesiones y el historial.
        if let RunEvent::ExitRequested {
            api, code: None, ..
        } = e
        {
            api.prevent_exit();
            tauri::async_runtime::spawn(state::quit(app.clone()));
        }
    });
    Ok(())
}

fn main() {
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    if let Err(e) = run() {
        eprintln!("{e}");
        windows::fatal(&e.to_string());
        std::process::exit(1)
    }
}
