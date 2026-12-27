//! Consola de diagnóstico entre dos equipos: identidad, contraseña, consentimiento y enlace.
//!
//! `host` no comparte la pantalla ni acepta control: eso exige el indicador visible de la
//! aplicación. `connect` sí mide el vídeo cuando el otro equipo ejecuta la aplicación.
#![forbid(unsafe_code)]
use std::{
    error::Error,
    future::Future,
    io::{BufRead, Write},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use dch_client::{Event, Progress, Session};
use dch_crypto::Identity;
use dch_host::{Capture, Consent, ConsentRequest, Desktop, Host, HostConfig, HostEvent, InputSink};
use dch_proto::Media;
use dch_session::Permissions;
use dch_transport::{LOCATOR_PORT, Node, NodeOptions, Route};
use tokio::sync::{Mutex, mpsc, oneshot};

const HELP: &str = "Uso:
  dch-lab host [--data CARPETA]
  dch-lab connect <ID | IP | IP:PUERTO> [--data CARPETA]
  dch-lab list [--data CARPETA]";

type Res<T> = Result<T, Box<dyn Error + Send + Sync>>;

/// Lee la entrada en un hilo propio: la lectura de consola no se puede cancelar.
fn stdin_lines() -> mpsc::UnboundedReceiver<String> {
    let (tx, rx) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(l.trim().to_owned()).is_err() {
                break;
            }
        }
    });
    rx
}
fn say(s: &str) {
    println!("{s}");
    let _ = std::io::stdout().flush();
}

type Question = (ConsentRequest, oneshot::Sender<bool>);
struct Console(Arc<Mutex<mpsc::Sender<Question>>>);
impl Consent for Console {
    fn ask(&self, r: ConsentRequest) -> impl Future<Output = Option<Permissions>> + Send {
        let (q, want) = (self.0.clone(), r.requested);
        async move {
            let (tx, rx) = oneshot::channel();
            q.lock().await.send((r, tx)).await.ok()?;
            rx.await.ok()?.then_some(want)
        }
    }
}

/// Sin escritorio: `HostConfig::allowed` tampoco concede verlo ni controlarlo.
struct NoDesktop;
struct NoInput;
impl Desktop for NoDesktop {
    fn capture(
        &self,
        _: mpsc::Sender<dch_media::ScreenEvent>,
    ) -> std::io::Result<Box<dyn Capture>> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    fn input(&self) -> Box<dyn InputSink> {
        Box::new(NoInput)
    }
}
impl InputSink for NoInput {
    fn move_to(&mut self, _: u16, _: u16, _: dch_media::Area) {}
    fn apply(&mut self, _: &dch_proto::Input, _: dch_media::Area) {}
    fn release_all(&mut self) {}
}

async fn host(node: Node) -> Res<()> {
    say(&format!("ID de este equipo: {}", node.id()));
    match node.locator() {
        Some(l) if l.port() == LOCATOR_PORT => say(&format!(
            "Direcciones: {}",
            node.local_addrs()
                .iter()
                .filter(|a| a.is_ipv4())
                .map(|a| a.ip().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        _ => say("Aviso: no se podrá conectar escribiendo la IP (puerto del localizador ocupado)"),
    }
    let (qtx, mut questions) = mpsc::channel::<Question>(1);
    let (host, mut events) = Host::start(
        node,
        HostConfig {
            allowed: Permissions::NONE,
            ..HostConfig::default()
        },
        Console(Arc::new(Mutex::new(qtx))),
        NoDesktop,
    )
    .await?;
    let mut pw = host.password();
    say(&format!("Contraseña temporal: {}", *pw.borrow_and_update()));
    say("Escriba 'fin' para cortar la sesión o 'salir' para cerrar.");
    let mut input = stdin_lines();
    let mut asking: Option<oneshot::Sender<bool>> = None;
    loop {
        tokio::select! {
            Ok(()) = pw.changed() => say(&format!("Nueva contraseña temporal: {}", *pw.borrow_and_update())),
            Some((r, tx)) = questions.recv() => {
                say(&format!("\n¿Permitir la conexión?\n  ID: {}\n  Dice llamarse: {} (sin verificar)\n  Ruta: {:?}\n  Pide: {}\n  Responda 's' o 'n' (60 s):", r.id, r.claimed_name, r.route, r.requested));
                asking = Some(tx);
            }
            Some(e) = events.recv() => { match e {
                HostEvent::Asking(_) | HostEvent::File(_) => {}
                HostEvent::SessionStarted { peer, granted } => say(&format!("SESIÓN ACTIVA con {} | permisos: {granted}", peer.id)),
                HostEvent::SessionEnded { code, by_peer, started, .. } => { asking = None; say(&format!("Sesión terminada: {code:?}, por el otro equipo: {by_peer}, llegó a activarse: {started}")) }
                HostEvent::AttemptFailed { ip, code, .. } => say(&format!("Intento fallido desde {}: {code:?}", ip.map_or("?".into(), |i| i.to_string()))),
            } }
            l = input.recv() => match l.as_deref() {
                None | Some("salir") => { host.shutdown().await; return Ok(()) }
                Some("fin") => { host.end_session(); }
                Some(a) => match asking.take() { Some(tx) => { let _ = tx.send(matches!(a, "s" | "S" | "si" | "sí")); } None => say("Orden desconocida") },
            },
        }
    }
}

async fn connect(node: &Node, to: &str) -> Res<()> {
    let t = Instant::now();
    let target = dch_client::locate(node, to).await?;
    say(&format!(
        "Equipo {} localizado en {} ms",
        target.id,
        t.elapsed().as_millis()
    ));
    let mut input = stdin_lines();
    say("Contraseña:");
    let pw = input.recv().await.ok_or("sin contraseña")?;
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    let t = Instant::now();
    let s = dch_client::connect(
        node,
        &target,
        &pw,
        &name,
        Permissions::VIEW | Permissions::INPUT,
        |p| match p {
            Progress::Connected => say(&format!(
                "Canal cifrado en {} ms; comprobando contraseña…",
                t.elapsed().as_millis()
            )),
            Progress::AwaitingConsent => {
                say("Contraseña correcta; esperando a que acepten en el otro equipo…")
            }
        },
    )
    .await?;
    say(&format!(
        "SESIÓN ACTIVA | permisos: {}\nEscriba 'fin' para terminar.",
        s.granted
    ));
    measure(s, &mut input).await
}

fn route(s: &Session) -> String {
    match s.route() {
        (Route::Direct(a), t) => format!("directa a {}, {:.1} ms", a.ip(), t.as_secs_f64() * 1e3),
        (r, t) => format!("{r:?}, {:.0} ms", t.as_secs_f64() * 1e3),
    }
}

/// Recibe el vídeo y lo mide sin mostrarlo.
async fn measure(mut s: Session, input: &mut mpsc::UnboundedReceiver<String>) -> Res<()> {
    let (tx, mut media) = mpsc::channel(64);
    let m = s.media();
    tokio::spawn(async move {
        while let Ok(b) = m.next().await {
            if tx.send(b).await.is_err() {
                return;
            }
        }
    });
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    let (mut sent, mut n) = (Instant::now(), 0u64);
    let (mut frames, mut bytes, mut size) = (0u32, 0usize, (0, 0));
    loop {
        tokio::select! {
            _ = tick.tick() => { n += 1; sent = Instant::now(); let _ = s.ping(n).await; }
            Some(b) = media.recv() => match b {
                Media::Frame { seq, width, height, data, .. } => {
                    frames += 1; bytes += data.len(); size = (width, height);
                    let _ = s.ack(seq).await;
                }
                Media::Unavailable(i) => say(&format!("Sin imagen: {i:?}")),
                Media::Cursor(_) => {}
            },
            e = s.next() => match e {
                Event::Screens(_) | Event::Clipboard(_) => {}
                Event::Pong(_) => {
                    say(&format!("respuesta en {:.1} ms, ruta {} | vídeo {}x{}: {frames} fotogramas, {} kB", sent.elapsed().as_secs_f64() * 1e3, route(&s), size.0, size.1, bytes / 1000));
                    (frames, bytes) = (0, 0);
                }
                Event::Permissions { granted, paused } => say(&format!("Permisos: {granted}{}", if paused { " (en pausa)" } else { "" })),
                Event::Closed(c) => { say(&format!("Sesión terminada: {:?}", c.code)); return Ok(()) }
            },
            l = input.recv() => if matches!(l.as_deref(), None | Some("fin")) { s.end(); say("Sesión finalizada"); return Ok(()) },
        }
    }
}

async fn run() -> Res<()> {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let data = match a.iter().position(|x| x == "--data") {
        Some(i) => PathBuf::from(a.drain(i..).nth(1).ok_or(HELP)?),
        None => {
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("falta LOCALAPPDATA; use --data")?)
                .join("DCH Remote")
        }
    };
    let me = Identity::load_or_create(&data.join("identity.bin"))?;
    let rest: Vec<&str> = a.iter().map(String::as_str).collect();
    let quiet = NodeOptions {
        advertise: false,
        locator_port: None,
        ..Default::default()
    };
    match rest.as_slice() {
        ["host"] => host(Node::bind(&me, NodeOptions::default()).await?).await,
        ["connect", to] => {
            let n = Node::bind(&me, quiet).await?;
            let r = connect(&n, to).await;
            n.close().await;
            r
        }
        ["list"] => {
            let n = Node::bind(&me, quiet).await?;
            tokio::time::sleep(Duration::from_secs(4)).await;
            let all = n.nearby();
            if all.is_empty() {
                say("Ningún equipo se anuncia en esta red")
            }
            all.iter()
                .for_each(|t| say(&format!("{}  {:?}", t.id, t.addrs)));
            n.close().await;
            Ok(())
        }
        _ => Err(HELP.into()),
    }
}

#[tokio::main]
async fn main() {
    // Diagnóstico: RUST_LOG=debug. Sin la variable solo se muestran errores.
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    if let Err(e) = run().await {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
