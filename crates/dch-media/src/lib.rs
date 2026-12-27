//! Captura y codificación de la pantalla. No conoce la red ni los permisos.
//!
//! Regla central: nunca se acumulan fotogramas. Si el receptor no ha confirmado los anteriores,
//! no se codifica uno nuevo; cuando pueda recibirlo, verá el estado actual y no el pasado.
mod cursor;
mod nv12;
mod pace;
#[cfg(windows)]
mod windows;
#[cfg(all(windows, feature = "diagnostico"))]
pub use windows::pattern::{Encoded, encode_pattern};

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use dch_proto::{CursorShape, ScreenIssue};
pub use pace::Pace;

#[derive(Debug)]
pub enum ScreenEvent {
    Frame {
        seq: u32,
        key: bool,
        width: u16,
        height: u16,
        data: Vec<u8>,
        /// Momento de la captura, para medir la latencia.
        at: Instant,
    },
    Cursor(CursorShape),
    /// Relativo al monitor, 0 a 65535.
    Pointer {
        x: u16,
        y: u16,
        visible: bool,
    },
    Unavailable(ScreenIssue),
}

/// Monitor conectado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenInfo {
    /// Nombre que le da Windows.
    pub name: String,
    pub area: Area,
    pub primary: bool,
}
#[cfg(windows)]
pub use windows::{
    screens::screens,
    station::{follow_input_desktop, input_desktop},
};

/// Monitor elegido. `None` es el principal.
#[derive(Clone, Default)]
pub struct Choice(Arc<Mutex<Option<String>>>);
impl Choice {
    pub fn get(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
    pub fn set(&self, name: Option<String>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = name
    }
}

/// Rectángulo del monitor capturado, en píxeles del escritorio virtual.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// Área compartida con quien inyecta la entrada. `None` mientras no hay captura.
#[derive(Clone, Default)]
pub struct SharedArea(Arc<Mutex<Option<Area>>>);
impl SharedArea {
    pub fn get(&self) -> Option<Area> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn set(&self, a: Option<Area>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = a
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CaptureOptions {
    pub max_fps: u32,
    /// Bits por segundo a 1080p; se escala con la resolución.
    pub bitrate_1080p: u32,
    /// Resolución máxima enviada. Las pantallas mayores se reducen.
    pub max_width: u32,
    pub max_height: u32,
    /// Seguir también los escritorios protegidos. Solo sirve ejecutándose como SYSTEM.
    pub protected: bool,
    /// No usar la tarjeta gráfica para el vídeo aunque se pueda. Para comprobar esa vía.
    pub software: bool,
}
impl Default for CaptureOptions {
    fn default() -> Self {
        Self {
            max_fps: 60,
            bitrate_1080p: 8_000_000,
            max_width: 3840,
            max_height: 2160,
            protected: false,
            software: false,
        }
    }
}

/// Captura de un monitor. Termina al soltarla o al cerrarse el canal.
#[cfg(windows)]
pub struct ScreenCapture {
    pub pace: Arc<Pace>,
    pub area: SharedArea,
    pub choice: Choice,
}

#[cfg(windows)]
impl ScreenCapture {
    pub fn start(
        options: CaptureOptions,
        out: tokio::sync::mpsc::Sender<ScreenEvent>,
    ) -> std::io::Result<Self> {
        let (pace, area) = (Arc::new(Pace::default()), SharedArea::default());
        let choice = Choice::default();
        let (p, a, c) = (pace.clone(), area.clone(), choice.clone());
        std::thread::Builder::new()
            .name("dch-captura".into())
            .spawn(move || windows::run(options, &out, &p, &a, &c))?;
        Ok(Self { pace, area, choice })
    }
}
#[cfg(windows)]
impl Drop for ScreenCapture {
    fn drop(&mut self) {
        self.pace.stop()
    }
}

/// Tamaño de salida: par, dentro del máximo y con la misma proporción.
fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let even = |v: u64| (v as u32).max(2) & !1;
    let (w, h, mw, mh) = (w as u64, h as u64, max_w as u64, max_h as u64);
    if w <= mw && h <= mh {
        (even(w), even(h))
    } else if w * mh >= h * mw {
        (even(mw), even(h * mw / w))
    } else {
        (even(w * mh / h), even(mh))
    }
}

#[cfg(test)]
mod tests {
    use super::fit;
    #[test]
    fn ajuste_de_tamano() {
        assert_eq!(fit(1366, 768, 3840, 2160), (1366, 768));
        assert_eq!(fit(1367, 769, 3840, 2160), (1366, 768));
        assert_eq!(fit(5120, 1440, 3840, 2160), (3840, 1080));
        assert_eq!(fit(2160, 3840, 3840, 2160), (1214, 2160));
        assert_eq!(fit(1, 1, 3840, 2160), (2, 2));
    }
}
