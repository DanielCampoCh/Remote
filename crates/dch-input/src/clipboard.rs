//! Texto del portapapeles, en los dos sentidos.
#![allow(unsafe_code)]
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    time::Duration,
};

use tokio::sync::mpsc::UnboundedSender;
use windows::{Win32::System::DataExchange::*, core::w};

const EVERY: Duration = Duration::from_millis(250);

/// Avisa de cada texto que copie el usuario desde ahora; lo que ya hubiera antes no se envía.
/// Termina al soltarlo.
pub struct Clipboard(Sender<String>);

impl Clipboard {
    pub fn start(out: UnboundedSender<String>) -> std::io::Result<Self> {
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("dch-portapapeles".into())
            .spawn(move || run(&out, &rx))?;
        Ok(Self(tx))
    }
    pub fn set(&self, text: String) {
        let _ = self.0.send(text);
    }
}

/// Los gestores de contraseñas marcan así lo que no debe salir del equipo.
fn private() -> bool {
    // SAFETY: consultas sin punteros propios.
    unsafe {
        [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("Clipboard Viewer Ignore"),
        ]
        .into_iter()
        .any(|n| IsClipboardFormatAvailable(RegisterClipboardFormatW(n)).is_ok())
    }
}

fn run(out: &UnboundedSender<String>, orders: &Receiver<String>) {
    let Ok(mut board) = arboard::Clipboard::new() else {
        return tracing::warn!("portapapeles no disponible");
    };
    // SAFETY: contador sin parámetros.
    let version = || unsafe { GetClipboardSequenceNumber() };
    // El último texto visto o puesto: evita devolverlo al equipo del que vino.
    let (mut seen, mut last) = (version(), String::new());
    loop {
        match orders.recv_timeout(EVERY) {
            Ok(t) => {
                last.clone_from(&t);
                if let Err(e) = board.set_text(t) {
                    tracing::debug!("no se pudo copiar: {e}")
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = version();
        if now == seen {
            continue;
        }
        if private() {
            seen = now;
            continue;
        }
        match board.get_text() {
            Ok(t) => {
                seen = now;
                if t != last {
                    last.clone_from(&t);
                    if out.send(t).is_err() {
                        return;
                    }
                }
            }
            // Otra aplicación lo tiene abierto: se reintenta.
            Err(arboard::Error::ClipboardOccupied) => {}
            Err(_) => seen = now,
        }
    }
}
