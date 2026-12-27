//! Lo que la sesión necesita del escritorio. Es sustituible para poder probar los permisos sin
//! tocar el equipo donde se ejecutan las pruebas.
use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use dch_media::{Area, Pace, ScreenEvent, ScreenInfo};
use dch_proto::{Input, Media, Pointer, ScreenIssue, newer};
use dch_transport::{FileStream, Link};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::{Gate, lock};

pub type BoxFuture<T> = std::pin::Pin<Box<dyn Future<Output = T> + Send>>;

pub trait Desktop: Send + Sync + 'static {
    /// Empieza a capturar. Al soltar el resultado, la captura se detiene.
    fn capture(&self, out: mpsc::Sender<ScreenEvent>) -> io::Result<Box<dyn Capture>>;
    fn input(&self) -> Box<dyn InputSink>;
    /// Atiende una operación de archivos con los permisos del usuario del escritorio.
    fn files(&self, _s: FileStream, _gate: Arc<Gate>) -> BoxFuture<Option<dch_files::Done>> {
        Box::pin(async { None })
    }
    fn screens(&self) -> Vec<ScreenInfo> {
        vec![]
    }
    /// Lleva a la pantalla de inicio de sesión sin cerrar la del usuario.
    fn switch_user(&self) {}
    /// Avisa por `out` de lo que copie el usuario. `None` si no hay portapapeles.
    fn clipboard(&self, _out: mpsc::UnboundedSender<String>) -> Option<Box<dyn ClipSink>> {
        None
    }
}
pub trait ClipSink: Send {
    fn set(&self, text: String);
}
pub trait Capture: Send {
    fn pace(&self) -> &Pace;
    /// Falso si ese fotograma ya estaba confirmado.
    fn ack(&self, seq: u32) -> bool {
        self.pace().ack(seq)
    }
    fn request_key(&self) {
        self.pace().request_key()
    }
    fn set_rtt(&self, rtt: Duration) {
        self.pace().set_rtt(rtt, 60)
    }
    /// Monitor capturado, si hay imagen. Sin imagen no se acepta entrada: sería a ciegas.
    fn area(&self) -> Option<Area>;
    fn select(&self, _name: Option<String>) {}
    /// Monitor pedido; `None` es el principal.
    fn selected(&self) -> Option<String> {
        None
    }
}
/// Al soltarlo debe liberar las teclas y botones que mantenga pulsados.
pub trait InputSink: Send {
    fn move_to(&mut self, x: u16, y: u16, area: Area);
    fn apply(&mut self, input: &Input, area: Area);
    fn release_all(&mut self);
}

/// El escritorio real del usuario que ha iniciado sesión.
#[cfg(windows)]
#[derive(Default)]
pub struct WindowsDesktop {
    pub options: dch_media::CaptureOptions,
    /// Carpeta donde se guarda lo recibido. `None` rechaza los archivos.
    pub downloads: Option<std::path::PathBuf>,
}
#[cfg(windows)]
mod real {
    use super::*;
    impl Desktop for WindowsDesktop {
        fn capture(&self, out: mpsc::Sender<ScreenEvent>) -> io::Result<Box<dyn Capture>> {
            Ok(Box::new(dch_media::ScreenCapture::start(
                self.options,
                out,
            )?))
        }
        fn input(&self) -> Box<dyn InputSink> {
            Box::<dch_input::Injector>::default()
        }
        fn files(&self, mut s: FileStream, gate: Arc<Gate>) -> BoxFuture<Option<dch_files::Done>> {
            let Some(home) = self.downloads.clone() else {
                return Box::pin(async { None });
            };
            Box::pin(async move {
                let r = dch_files::serve(&mut s.rx, &mut s.tx, &home, &*gate).await;
                let _ = s.tx.finish();
                // Al soltar el flujo se perdería una explicación aún sin entregar.
                let _ = tokio::time::timeout(Duration::from_secs(5), s.tx.stopped()).await;
                r
            })
        }
        fn screens(&self) -> Vec<ScreenInfo> {
            dch_media::screens()
        }
        fn clipboard(&self, out: mpsc::UnboundedSender<String>) -> Option<Box<dyn ClipSink>> {
            Some(Box::new(dch_input::Clipboard::start(out).ok()?))
        }
    }
    impl ClipSink for dch_input::Clipboard {
        fn set(&self, text: String) {
            Self::set(self, text)
        }
    }
    impl Capture for dch_media::ScreenCapture {
        fn pace(&self) -> &Pace {
            &self.pace
        }
        fn area(&self) -> Option<Area> {
            self.area.get()
        }
        fn select(&self, name: Option<String>) {
            self.choice.set(name)
        }
        fn selected(&self) -> Option<String> {
            self.choice.get()
        }
    }
    impl InputSink for dch_input::Injector {
        fn move_to(&mut self, x: u16, y: u16, a: Area) {
            Self::move_to(self, x.into(), y.into(), (a.left, a.top, a.width, a.height))
        }
        fn apply(&mut self, i: &Input, a: Area) {
            Self::apply(self, i, (a.left, a.top, a.width, a.height))
        }
        fn release_all(&mut self) {
            Self::release_all(self)
        }
    }
}

type Flying = Arc<Mutex<VecDeque<(u32, Instant)>>>;

/// Transmisión en curso. Existe solo mientras la sesión permite ver la pantalla.
pub(crate) struct View {
    capture: Box<dyn Capture>,
    task: JoinHandle<()>,
    flying: Flying,
    delays: Vec<Duration>,
    since: Instant,
}
impl Drop for View {
    fn drop(&mut self) {
        self.task.abort()
    }
}

impl View {
    pub fn start(desktop: &dyn Desktop, link: &Link) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel(8);
        let capture = desktop.capture(tx)?;
        let flying = Flying::default();
        Ok(Self {
            capture,
            task: tokio::spawn(pump(link.clone(), rx, flying.clone())),
            flying,
            delays: vec![],
            since: Instant::now(),
        })
    }
    pub fn area(&self) -> Option<Area> {
        self.capture.area()
    }
    pub fn select(&self, name: String) {
        self.capture.select(Some(name))
    }
    pub fn selected(&self) -> Option<String> {
        self.capture.selected()
    }
    pub fn request_key(&self) {
        self.capture.request_key()
    }
    pub fn set_rtt(&self, rtt: Duration) {
        self.capture.set_rtt(rtt)
    }

    /// El visor confirma después de dibujar: mide captura, codificación, red, imagen y regreso.
    pub fn ack(&mut self, seq: u32) {
        if !self.capture.ack(seq) {
            return;
        }
        let mut f = lock(&self.flying);
        while let Some((s, at)) = f.front().copied()
            && !newer(s, seq)
        {
            f.pop_front();
            self.delays.push(at.elapsed());
        }
        drop(f);
        let span = self.since.elapsed();
        if span >= Duration::from_secs(5) {
            self.delays.sort_unstable();
            let at = |p: usize| {
                let i = self.delays.len().saturating_sub(1) * p / 100;
                self.delays.get(i).map_or(0.0, |d| d.as_secs_f64() * 1e3)
            };
            tracing::info!(
                "vídeo: {:.1} fps, captura→dibujado→confirmación p50 {:.1} ms, p99 {:.1} ms",
                self.delays.len() as f64 / span.as_secs_f64(),
                at(50),
                at(99)
            );
            self.delays.clear();
            self.since = Instant::now();
        }
    }
}

async fn pump(link: Link, mut rx: mpsc::Receiver<ScreenEvent>, flying: Flying) {
    let mut moves = 0u32;
    while let Some(e) = rx.recv().await {
        let block = match e {
            ScreenEvent::Pointer { x, y, visible } => {
                moves = moves.wrapping_add(1);
                let p = Pointer {
                    seq: moves,
                    x,
                    y,
                    visible,
                };
                link.send_datagram(p.encode());
                continue;
            }
            ScreenEvent::Frame {
                seq,
                key,
                width,
                height,
                data,
                at,
            } => {
                lock(&flying).push_back((seq, at));
                Media::Frame {
                    seq,
                    key,
                    width,
                    height,
                    data,
                }
            }
            ScreenEvent::Cursor(c) => Media::Cursor(c),
            ScreenEvent::Unavailable(i) => Media::Unavailable(i),
        };
        if link.send_block(&block.encode()).await.is_err() {
            return;
        }
    }
    // La captura terminó sin que nadie la detuviera.
    let m = Media::Unavailable(ScreenIssue::Failed);
    let _ = link.send_block(&m.encode()).await;
}
