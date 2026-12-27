//! Acceso en segundo plano: la conexión sobrevive al cambio de usuario y al bloqueo.
//!
//! Tres procesos, cada uno con lo mínimo:
//! - **supervisor** (SYSTEM): arranca a los otros dos. No toca la red ni interpreta sesiones.
//! - **red** (LocalService, sin privilegios): identidad, contraseñas, sesión y aplicación.
//! - **pantalla**: solo mientras hay sesión. Captura, mouse, teclado y barra roja. Corre como el
//!   usuario; como SYSTEM únicamente si se concedió el permiso de administrador.
//!
//! La aplicación de cada usuario habla con «red» por una tubería local (`ipc`).
#![cfg(windows)]
mod agent;
mod apps;
mod bar;
pub mod ipc;
mod net;
mod remote;
mod screen;
mod setup;
mod win;

use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard, PoisonError},
};

pub use setup::installed;

pub type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Punto de entrada de `dch-service.exe`.
pub fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["servicio"] => setup::run_as_service(),
        ["instalar"] => setup::install(),
        ["desinstalar"] => setup::uninstall(),
        ["borrar-datos"] => setup::forget(),
        ["red"] => net::run(net::Options::real()?),
        // Las opciones de prueba solo valen sin privilegios: no hay nada que ganar con ellas.
        ["red", data, pipe] => net::run(net::Options {
            data: PathBuf::from(data),
            pipe: (*pipe).into(),
            trial: true,
        }),
        ["pantalla"] => screen::run(false),
        ["pantalla", "protegida"] => screen::run(true),
        ["prueba", data, pipe] => {
            let (_keep, stop) = std::sync::mpsc::channel();
            // Los procesos que abre no comparten esta carpeta de trabajo.
            let data = std::path::absolute(data)?;
            let args = format!("\"{}\" {pipe}", data.display());
            agent::run(&agent::Mode::Trial(args), &stop)
        }
        _ => Err("uso: dch-service instalar | desinstalar | prueba CARPETA TUBERIA".into()),
    }
}
