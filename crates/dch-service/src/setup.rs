//! Alta y baja del servicio en Windows. Las llama el instalador, ya con permiso de administrador.
#![forbid(unsafe_code)]
use std::{
    ffi::OsString,
    process::Command,
    sync::{Mutex, mpsc},
    time::Duration,
};

use windows_service::{
    define_windows_service,
    service::{
        ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept,
        ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod,
        ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

use crate::{Res, agent, lock};

const NAME: &str = "DCHRemote";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RULES: [(&str, &str); 2] = [
    ("DCH Remote (servicio)", "dch-service.exe"),
    ("DCH Remote (aplicación)", "dch-app.exe"),
];

/// Redes y desde dónde. Windows marca como públicas muchas Wi-Fi domésticas: ahí solo se admite
/// a los equipos de la misma red.
const REACH: [(&str, &str); 2] = [
    ("profile=private,domain", "remoteip=any"),
    ("profile=public", "remoteip=localsubnet"),
];
/// Regla que se creaba a mano antes de que el instalador cubriera las redes públicas.
const MANUAL_RULE: &str = "DCH Remote (red local)";

define_windows_service!(entry, service_main);

pub fn run_as_service() -> Res<()> {
    Ok(service_dispatcher::start(NAME, entry)?)
}

fn service_main(_: Vec<OsString>) {
    // En la carpeta del programa solo escriben los administradores.
    if let Ok(exe) = std::env::current_exe() {
        let _ = crate::win::log_to(&exe.with_file_name("dch-service.log"));
    }
    if let Err(e) = serve() {
        tracing::error!("servicio: {e}")
    }
}

fn serve() -> Res<()> {
    let (tx, stop) = mpsc::channel();
    let tx = Mutex::new(Some(tx));
    let handler = move |c| match c {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            // Al soltar el emisor, el supervisor cierra la sesión y termina.
            lock(&tx).take();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let status = service_control_handler::register(NAME, handler)?;
    let set = |state, accept, code| {
        status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accept,
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: 0,
            wait_hint: Duration::from_secs(10),
            process_id: None,
        })
    };
    let both = ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN;
    set(ServiceState::Running, both, 0)?;
    let r = agent::run(&agent::Mode::Service, &stop);
    set(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        r.is_err().into(),
    )?;
    r
}

/// ¿Está el servicio en este equipo, funcione o no?
pub fn installed() -> bool {
    ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .and_then(|m| m.open_service(NAME, ServiceAccess::QUERY_STATUS))
        .is_ok()
}

fn firewall(args: &[&str]) -> bool {
    Command::new("netsh")
        .args(["advfirewall", "firewall"])
        .args(args)
        .output()
        .is_ok_and(|o| o.status.success())
}
fn remove_rules() {
    for name in RULES.map(|r| r.0).into_iter().chain([MANUAL_RULE]) {
        firewall(&["delete", "rule", &format!("name={name}")]);
    }
}

pub fn install() -> Res<()> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or("carpeta desconocida")?.to_owned();
    let access = ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE;
    let m = ServiceManager::local_computer(None::<&str>, access)?;
    let info = ServiceInfo {
        name: NAME.into(),
        display_name: "DCH Remote".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe.clone(),
        launch_arguments: vec!["servicio".into()],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS;
    let s = match m.open_service(NAME, access) {
        Ok(s) => {
            s.change_config(&info)?;
            s
        }
        Err(_) => m.create_service(&info, access)?,
    };
    s.set_description(
        "Permite recibir ayuda remota, siempre con el permiso de quien usa el equipo, y mantener la conexión al cambiar de usuario.",
    )?;
    let again = |secs| ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: Duration::from_secs(secs),
    };
    s.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86400)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![again(5), again(30), again(60)]),
    })?;
    remove_rules();
    for (name, file) in RULES {
        let ok = REACH.iter().all(|(profile, from)| {
            firewall(&[
                "add",
                "rule",
                &format!("name={name}"),
                "dir=in",
                "action=allow",
                "protocol=udp",
                profile,
                from,
                &format!("program={}", dir.join(file).display()),
            ])
        });
        if !ok {
            tracing::warn!("no se pudo abrir el cortafuegos para {file}");
        }
    }
    // Cada usuario que entre tendrá la aplicación junto al reloj, para poder aceptar o cortar.
    windows_registry::LOCAL_MACHINE.create(RUN)?.set_string(
        "DCH Remote",
        format!("\"{}\" --oculto", dir.join("dch-app.exe").display()),
    )?;
    if s.query_status()?.current_state == ServiceState::Stopped {
        s.start(&[] as &[&str])?;
    }
    Ok(())
}

/// Borra identidad, ajustes e historial del equipo. Solo si se marca al desinstalar.
pub fn forget() -> Res<()> {
    let data = crate::net::Options::real()?.data;
    if data.exists() {
        std::fs::remove_dir_all(data)?;
    }
    Ok(())
}

/// Detiene y elimina el servicio. No borra identidad ni historial.
pub fn uninstall() -> Res<()> {
    if let Ok(k) = windows_registry::LOCAL_MACHINE.create(RUN) {
        let _ = k.remove_value("DCH Remote");
    }
    remove_rules();
    let m = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let access = ServiceAccess::STOP | ServiceAccess::QUERY_STATUS | ServiceAccess::DELETE;
    let Ok(s) = m.open_service(NAME, access) else {
        return Ok(());
    };
    let _ = s.stop();
    for _ in 0..100 {
        if s.query_status()?.current_state == ServiceState::Stopped {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    s.delete()?;
    Ok(())
}
