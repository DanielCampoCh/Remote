//! Pruebas sobre conexiones QUIC reales en la interfaz local, incluidos ataques.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
use std::{
    future::Future,
    net::IpAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

use dch_client::{ConnectError, Event, connect};
use dch_crypto::{ClientAuth, Identity, auth_context, normalize_password};
use dch_host::{
    Capture, ClipSink, Consent, ConsentRequest, Desktop, Host, HostConfig, HostEvent, InputSink,
};
use dch_media::{Area, Pace, ScreenEvent, ScreenInfo};
use dch_proto::{Body, CloseCode, Hello, Input, InputEvent, Media, Pointer};
use dch_session::{Limits, Permissions};
use dch_transport::{Node, NodeOptions, Target};
use tokio::{
    sync::mpsc::{Sender, UnboundedReceiver, UnboundedSender},
    time::timeout,
};

const S: Duration = Duration::from_secs(1);
const LOCAL: NodeOptions = NodeOptions {
    advertise: false,
    discover: false,
    locator_port: None,
    bind: Some(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
    relay_only: false,
};

#[derive(Clone)]
struct Fake {
    answer: Option<Permissions>,
    wait: Duration,
    asked: Arc<AtomicUsize>,
}
impl Consent for Fake {
    fn ask(&self, _: ConsentRequest) -> impl Future<Output = Option<Permissions>> + Send {
        self.asked.fetch_add(1, SeqCst);
        let (a, w) = (self.answer, self.wait);
        async move {
            tokio::time::sleep(w).await;
            a
        }
    }
}
fn yes() -> Fake {
    Fake {
        answer: Some(Permissions::from_bits(u32::MAX)),
        wait: Duration::ZERO,
        asked: Arc::default(),
    }
}

/// Escritorio simulado: genera fotogramas numerados y anota la entrada recibida.
#[derive(Clone, Default)]
struct FakeDesktop {
    log: Arc<Mutex<Vec<String>>>,
    captures: Arc<AtomicUsize>,
    blind: bool,
    /// Dos monitores y portapapeles.
    rich: bool,
}
struct FakeCapture(Arc<Pace>, Arc<AtomicUsize>, bool, Mutex<Option<String>>);
impl Drop for FakeCapture {
    fn drop(&mut self) {
        self.0.stop();
        self.1.fetch_sub(1, SeqCst);
    }
}
impl Capture for FakeCapture {
    fn select(&self, n: Option<String>) {
        *self.3.lock().unwrap() = n
    }
    fn selected(&self) -> Option<String> {
        self.3.lock().unwrap().clone()
    }
    fn pace(&self) -> &Pace {
        &self.0
    }
    fn area(&self) -> Option<Area> {
        (!self.2).then_some(Area {
            left: 0,
            top: 0,
            width: 100,
            height: 100,
        })
    }
}
struct FakeInput(Arc<Mutex<Vec<String>>>);
impl InputSink for FakeInput {
    fn move_to(&mut self, x: u16, y: u16, _: Area) {
        self.0.lock().unwrap().push(format!("mover {x},{y}"))
    }
    fn apply(&mut self, i: &Input, _: Area) {
        self.0.lock().unwrap().push(match i {
            Input::Key(k) => format!("tecla {} {}", k.scan, k.down),
            Input::Button(b) => format!("botón {} {}", b.button, b.down),
            Input::Wheel(w) => format!("rueda {}", w.dy),
            Input::ReleaseAll(_) => "?".into(),
        })
    }
    fn release_all(&mut self) {
        self.0.lock().unwrap().push("soltar".into())
    }
}
impl ClipSink for FakeInput {
    fn set(&self, t: String) {
        self.0.lock().unwrap().push(format!("pegar {}", t.len()))
    }
}
impl Desktop for FakeDesktop {
    fn capture(&self, out: Sender<ScreenEvent>) -> std::io::Result<Box<dyn Capture>> {
        self.captures.fetch_add(1, SeqCst);
        let pace = Arc::new(Pace::default());
        let p = pace.clone();
        std::thread::spawn(move || {
            while !p.stopped() {
                std::thread::sleep(Duration::from_millis(2));
                if p.ready() {
                    let (key, seq) = (p.take_key(), p.next_seq());
                    let f = ScreenEvent::Frame {
                        seq,
                        key,
                        width: 100,
                        height: 100,
                        data: vec![seq as u8; 50_000],
                        at: Instant::now(),
                    };
                    if out.blocking_send(f).is_err() {
                        return;
                    }
                }
            }
        });
        Ok(Box::new(FakeCapture(
            pace,
            self.captures.clone(),
            self.blind,
            Mutex::default(),
        )))
    }
    fn screens(&self) -> Vec<ScreenInfo> {
        if !self.rich {
            return vec![];
        }
        let one = |n: &str, left| ScreenInfo {
            name: n.into(),
            area: Area {
                left,
                top: 0,
                width: 100,
                height: 100,
            },
            primary: left == 0,
        };
        vec![one("A", 0), one("B", 100)]
    }
    fn clipboard(&self, out: UnboundedSender<String>) -> Option<Box<dyn ClipSink>> {
        if !self.rich {
            return None;
        }
        self.log.lock().unwrap().push("portapapeles".into());
        let _ = out.send("copiado aquí".repeat(5000));
        Some(Box::new(FakeInput(self.log.clone())))
    }
    fn input(&self) -> Box<dyn InputSink> {
        Box::new(FakeInput(self.log.clone()))
    }
}
impl FakeDesktop {
    /// Lo aplicado desde la última consulta, sin las liberaciones repetidas.
    fn seen(&self) -> Vec<String> {
        let mut v = std::mem::take(&mut *self.log.lock().unwrap());
        v.dedup();
        v
    }
}

struct Rig {
    host: Host,
    events: UnboundedReceiver<HostEvent>,
    target: Target,
}
async fn node() -> Node {
    Node::bind(&Identity::generate(), LOCAL).await.unwrap()
}
async fn rig(consent: Fake, config: HostConfig) -> Rig {
    rig_with(consent, config, FakeDesktop::default()).await
}
async fn rig_with(consent: Fake, config: HostConfig, desktop: FakeDesktop) -> Rig {
    let n = node().await;
    let target = Target {
        key: n.key(),
        id: n.id(),
        addrs: n.bound(),
        relay: None,
    };
    let (host, events) = Host::start(n, config, consent, desktop).await.unwrap();
    Rig {
        host,
        events,
        target,
    }
}
impl Rig {
    fn pw(&self) -> String {
        self.host.password().borrow().clone()
    }
    async fn dial(&self, n: &Node, pw: &str) -> Result<dch_client::Session, ConnectError> {
        timeout(
            10 * S,
            connect(
                n,
                &self.target,
                pw,
                "Técnico",
                Permissions::VIEW | Permissions::INPUT,
                |_| {},
            ),
        )
        .await
        .expect("colgado")
    }
    async fn ended(&mut self) -> HostEvent {
        loop {
            if let e @ HostEvent::SessionEnded { .. } = timeout(5 * S, self.events.recv())
                .await
                .expect("sin cierre")
                .unwrap()
            {
                return e;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sesion_completa_y_finalizacion_inmediata() {
    let mut r = rig(yes(), HostConfig::default()).await;
    let (c, pw) = (node().await, r.pw());
    // Escrita a mano, en minúsculas y con espacio.
    let mut s = r
        .dial(&c, &format!("{} {}", pw[..4].to_lowercase(), &pw[4..]))
        .await
        .unwrap();
    assert_eq!(
        s.granted,
        Permissions::VIEW | Permissions::INPUT,
        "solo lo solicitado"
    );
    s.ping(42).await.unwrap();
    assert_eq!(s.next().await, Event::Pong(42));
    assert!(r.host.revoke(Permissions::INPUT));
    assert_eq!(
        s.next().await,
        Event::Permissions {
            granted: Permissions::VIEW,
            paused: false
        }
    );
    assert!(r.host.pause(true));
    assert_eq!(
        s.next().await,
        Event::Permissions {
            granted: Permissions::VIEW,
            paused: true
        }
    );
    // Finaliza el equipo asistido.
    let t = Instant::now();
    assert!(r.host.end_session());
    let Event::Closed(cl) = s.next().await else {
        panic!()
    };
    assert!(
        t.elapsed() < S && cl.by_peer && cl.code == Some(CloseCode::Finished),
        "{cl:?}"
    );
    assert!(matches!(
        r.ended().await,
        HostEvent::SessionEnded {
            by_peer: false,
            started: true,
            ..
        }
    ));
    // La contraseña cambió; finaliza el controlador.
    assert_ne!(r.pw(), pw);
    assert!(matches!(
        r.dial(&c, &pw).await,
        Err(ConnectError::WrongPassword)
    ));
    let s = r.dial(&c, &r.pw()).await.unwrap();
    let t = Instant::now();
    s.end();
    assert!(matches!(
        r.ended().await,
        HostEvent::SessionEnded {
            by_peer: true,
            code: CloseCode::Finished,
            ..
        }
    ));
    assert!(t.elapsed() < S, "{:?}", t.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn contrasena_erronea_no_molesta_al_usuario_y_se_bloquea() {
    let f = yes();
    let r = rig(f.clone(), HostConfig::default()).await;
    let c = node().await;
    for _ in 0..3 {
        assert!(matches!(
            r.dial(&c, "22222222").await,
            Err(ConnectError::WrongPassword)
        ))
    }
    // Ni con la contraseña correcta ni con otra identidad desde la misma IP.
    for n in [c, node().await] {
        let Err(ConnectError::RateLimited(w)) = r.dial(&n, &r.pw()).await else {
            panic!("no se bloqueó")
        };
        assert!((1..=30).contains(&w), "{w}");
    }
    assert_eq!(f.asked.load(SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn rechazo_y_falta_de_respuesta() {
    let mut r = rig(
        Fake {
            answer: None,
            ..yes()
        },
        HostConfig::default(),
    )
    .await;
    let (c, pw) = (node().await, r.pw());
    assert!(matches!(r.dial(&c, &pw).await, Err(ConnectError::Denied)));
    assert!(matches!(
        r.ended().await,
        HostEvent::SessionEnded {
            started: false,
            code: CloseCode::Denied,
            ..
        }
    ));
    assert_ne!(r.pw(), pw, "la contraseña usada caduca aunque se rechace");

    let limits = Limits {
        consent: S,
        ..Limits::default()
    };
    let r = rig(
        Fake {
            wait: 60 * S,
            ..yes()
        },
        HostConfig {
            limits,
            ..HostConfig::default()
        },
    )
    .await;
    assert!(matches!(
        r.dial(&c, &r.pw()).await,
        Err(ConnectError::ConsentTimeout)
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn una_sola_sesion_y_caducidad() {
    let limits = Limits {
        idle: Some(2 * S),
        ..Limits::default()
    };
    let r = rig(
        yes(),
        HostConfig {
            limits,
            ..HostConfig::default()
        },
    )
    .await;
    let (a, b, pw) = (node().await, node().await, r.pw());
    let mut s = r.dial(&a, &pw).await.unwrap();
    assert!(matches!(r.dial(&b, &pw).await, Err(ConnectError::Busy)));
    let Event::Closed(c) = timeout(5 * S, s.next()).await.unwrap() else {
        panic!()
    };
    assert_eq!(c.code, Some(CloseCode::Idle));
}

#[tokio::test(flavor = "multi_thread")]
async fn la_contrasena_caduca_por_tiempo() {
    let r = rig(
        yes(),
        HostConfig {
            password_ttl: 2 * S,
            ..HostConfig::default()
        },
    )
    .await;
    let (old, mut w) = (r.pw(), r.host.password());
    w.borrow_and_update();
    timeout(6 * S, w.changed()).await.unwrap().unwrap();
    assert_ne!(old, r.pw());
}

fn hello() -> Body {
    Body::Hello(Hello {
        version_min: dch_proto::VERSION_MIN,
        version_max: dch_proto::VERSION_MAX,
        device_name: "x".into(),
        requested_permissions: u32::MAX,
    })
}

/// Un servidor de directorio malicioso entrega la clave del atacante, que reenvía todo al equipo real.
#[tokio::test(flavor = "multi_thread")]
async fn intermediario_no_puede_reenviar_la_autenticacion() {
    let f = yes();
    let r = rig(f.clone(), HostConfig::default()).await;
    let (evil, victim, pw) = (Arc::new(node().await), node().await, r.pw());
    let fake = Target {
        key: evil.key(),
        id: evil.id(),
        addrs: evil.bound(),
        relay: None,
    };
    let (e, real) = (evil.clone(), r.target.clone());
    let relay = tokio::spawn(async move {
        let up = e.accept().await.unwrap().establish().await.unwrap();
        let mut from = up.accept_control().await.unwrap();
        let down = e.connect(&real).await.unwrap();
        let mut to = down.open_control().await.unwrap();
        let mut n = 0;
        loop {
            tokio::select! {
                m = from.recv() => match m { Ok(m) => to.send(m).await.unwrap(), Err(_) => return n },
                m = to.recv() => match m { Ok(m) => { n += 1; from.send(m).await.unwrap() } Err(_) => return n },
            }
        }
    });
    let got = connect(&victim, &fake, &pw, "víctima", Permissions::VIEW, |_| {}).await;
    assert!(
        matches!(got, Err(ConnectError::WrongPassword)),
        "{:?}",
        got.err()
    );
    assert_eq!(
        timeout(5 * S, relay).await.unwrap().unwrap(),
        2,
        "debía reenviar saludo y respuesta"
    );
    assert_eq!(f.asked.load(SeqCst), 0);
}

/// Mensajes fuera de orden: nada se salta la contraseña ni el consentimiento.
#[tokio::test(flavor = "multi_thread")]
async fn saltarse_pasos_cierra_la_conexion() {
    let f = yes();
    let r = rig(f.clone(), HostConfig::default()).await;
    for first in [
        Body::Ping(1),
        Body::AuthStart(vec![0; 96]),
        Body::AuthFinish(vec![0; 64]),
        Body::SessionState(Default::default()),
    ] {
        let n = node().await;
        let l = n.connect(&r.target).await.unwrap();
        l.open_control().await.unwrap().send(first).await.unwrap();
        assert_eq!(
            timeout(3 * S, l.closed()).await.unwrap().code,
            Some(CloseCode::Protocol)
        );
        // Tras el saludo tampoco.
        let l = n.connect(&r.target).await.unwrap();
        let mut c = l.open_control().await.unwrap();
        c.send(hello()).await.unwrap();
        c.recv().await.unwrap();
        c.send(Body::Ping(1)).await.unwrap();
        assert_eq!(
            timeout(3 * S, l.closed()).await.unwrap().code,
            Some(CloseCode::Protocol)
        );
    }
    assert_eq!(f.asked.load(SeqCst), 0);
}

/// El atacante obtiene la respuesta y se marcha sin confirmar: el intento debe contar igual.
#[tokio::test(flavor = "multi_thread")]
async fn abandonar_a_medias_cuenta_como_intento() {
    let r = rig(yes(), HostConfig::default()).await;
    let n = node().await;
    let mut codes = vec![];
    for _ in 0..4 {
        let l = n.connect(&r.target).await.unwrap();
        let mut c = l.open_control().await.unwrap();
        c.send(hello()).await.unwrap();
        c.recv().await.unwrap();
        c.send(Body::AuthStart(
            ClientAuth::start(normalize_password("22222222")).unwrap().1,
        ))
        .await
        .unwrap();
        match c.recv().await {
            Ok(Body::AuthResponse(_)) => l.close(CloseCode::Finished, 0),
            _ => codes.push(l.closed().await.code),
        }
    }
    assert_eq!(codes, [Some(CloseCode::RateLimited)]);
}

/// Un intento abierto antes de cambiar la contraseña no sirve después, aunque fuera correcta.
#[tokio::test(flavor = "multi_thread")]
async fn cambiar_la_contrasena_anula_intentos_en_curso() {
    let r = rig(yes(), HostConfig::default()).await;
    let n = node().await;
    let l = n.connect(&r.target).await.unwrap();
    let mut c = l.open_control().await.unwrap();
    c.send(hello()).await.unwrap();
    c.recv().await.unwrap();
    let (st, m1) = ClientAuth::start(normalize_password(&r.pw())).unwrap();
    c.send(Body::AuthStart(m1)).await.unwrap();
    let Ok(Body::AuthResponse(m2)) = c.recv().await else {
        panic!()
    };
    r.host.new_password().await.unwrap();
    let m3 = st
        .finish(
            &m2,
            &auth_context(&r.target.key, &n.key(), &l.channel_binding().unwrap()),
        )
        .unwrap();
    c.send(Body::AuthFinish(m3)).await.unwrap();
    assert_eq!(
        timeout(3 * S, l.closed()).await.unwrap().code,
        Some(CloseCode::WrongPassword)
    );
}

/// Conexiones mudas: expiran, liberan plazas y el equipo sigue disponible.
#[tokio::test(flavor = "multi_thread")]
async fn conexiones_mudas_no_agotan_el_equipo() {
    let limits = Limits {
        handshake: 2 * S,
        ..Limits::default()
    };
    let r = rig(
        yes(),
        HostConfig {
            limits,
            ..HostConfig::default()
        },
    )
    .await;
    let n = node().await;
    let mut held = vec![];
    for _ in 0..12 {
        if let Ok(Ok(l)) = timeout(S, n.connect(&r.target)).await {
            held.push(l)
        }
    }
    assert!(
        held.len() <= 8,
        "demasiadas conexiones sin autenticar: {}",
        held.len()
    );
    tokio::time::sleep(3 * S).await;
    r.dial(&node().await, &r.pw()).await.unwrap();
}

fn frame(m: Media) -> (u32, bool) {
    match m {
        Media::Frame { seq, key, data, .. } => {
            assert_eq!(data, vec![seq as u8; 50_000]);
            (seq, key)
        }
        m => panic!("{m:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn el_video_llega_en_orden_y_espera_confirmacion() {
    let d = FakeDesktop::default();
    let r = rig_with(yes(), HostConfig::default(), d.clone()).await;
    let n = node().await;
    let mut s = r.dial(&n, &r.pw()).await.unwrap();
    let m = s.media();
    let next = || async { timeout(3 * S, m.next()).await.expect("sin vídeo").unwrap() };
    assert_eq!(
        frame(next().await),
        (1, true),
        "empieza con imagen completa"
    );
    assert_eq!(frame(next().await), (2, false));
    // Sin confirmar, no llega nada más.
    let wait = tokio::spawn({
        let m = s.media();
        async move { m.next().await }
    });
    // Confirmar lo que no se ha enviado no abre la puerta.
    s.ack(500).await.unwrap();
    tokio::time::sleep(S / 2).await;
    assert!(!wait.is_finished(), "envió sin confirmación");
    s.ack(2).await.unwrap();
    let got = timeout(3 * S, wait).await.unwrap().unwrap().unwrap();
    assert_eq!(frame(got), (3, false));
    s.request_keyframe().await.unwrap();
    let mut key = false;
    for n in 4..200 {
        let (seq, k) = frame(next().await);
        assert_eq!(seq, n);
        s.ack(seq).await.unwrap();
        key |= k;
    }
    assert!(key, "no atendió la petición de imagen completa");
    // Retirar el permiso detiene la captura de verdad.
    assert_eq!(d.captures.load(SeqCst), 1);
    r.host.revoke(Permissions::VIEW);
    tokio::time::sleep(S / 2).await;
    assert_eq!(d.captures.load(SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn sin_permiso_de_ver_no_se_captura() {
    let d = FakeDesktop::default();
    let f = Fake {
        answer: Some(Permissions::INPUT),
        ..yes()
    };
    let r = rig_with(f, HostConfig::default(), d.clone()).await;
    let n = node().await;
    let mut s = r.dial(&n, &r.pw()).await.unwrap();
    assert!(timeout(S / 2, s.media().next()).await.is_err());
    assert_eq!(d.captures.load(SeqCst), 0);
    // Y sin imagen tampoco se controla a ciegas.
    s.key(30, false, true).await.unwrap();
    s.ping(1).await.unwrap();
    assert_eq!(s.next().await, Event::Pong(1));
    assert!(!d.seen().iter().any(|e| e.starts_with("tecla")));
}

#[tokio::test(flavor = "multi_thread")]
async fn la_entrada_respeta_permiso_pausa_y_revocacion() {
    let d = FakeDesktop::default();
    let r = rig_with(yes(), HostConfig::default(), d.clone()).await;
    let n = node().await;
    let mut s = r.dial(&n, &r.pw()).await.unwrap();
    let all = async |s: &mut dch_client::Session| {
        s.move_to(5, 6);
        tokio::time::sleep(S / 5).await;
        s.button(0, true, 5, 6).await.unwrap();
        s.wheel(0, 120, 5, 6).await.unwrap();
        s.key(30, false, true).await.unwrap();
        s.ping(1).await.unwrap();
        while s.next().await != Event::Pong(1) {}
    };
    all(&mut s).await;
    let every = ["mover 5,6", "botón 0 true", "rueda 120", "tecla 30 true"];
    assert_eq!(d.seen(), every);
    r.host.pause(true);
    all(&mut s).await;
    assert_eq!(d.seen(), ["soltar"], "en pausa: suelta y no aplica nada");
    r.host.pause(false);
    while s.next().await
        != (Event::Permissions {
            granted: s.granted,
            paused: false,
        })
    {}
    d.seen();
    all(&mut s).await;
    assert_eq!(d.seen(), every);
    s.release_all().await.unwrap();
    r.host.revoke(Permissions::INPUT);
    all(&mut s).await;
    assert_eq!(d.seen(), ["soltar"]);

    // Quien solo recibió permiso para ver tampoco puede mandar nada.
    let d = FakeDesktop::default();
    let f = Fake {
        answer: Some(Permissions::VIEW),
        ..yes()
    };
    let r = rig_with(f, HostConfig::default(), d.clone()).await;
    let n = node().await;
    let mut s = r.dial(&n, &r.pw()).await.unwrap();
    all(&mut s).await;
    assert_eq!(d.seen(), ["soltar"]);
}

/// Un datagrama atrasado no puede mover el puntero después de un clic posterior.
#[tokio::test(flavor = "multi_thread")]
async fn movimientos_atrasados_se_descartan() {
    let d = FakeDesktop::default();
    let r = rig_with(yes(), HostConfig::default(), d.clone()).await;
    // Se habla el protocolo a mano para poder desordenar.
    let n = node().await;
    let l = n.connect(&r.target).await.unwrap();
    let mut c = l.open_control().await.unwrap();
    c.send(hello()).await.unwrap();
    c.recv().await.unwrap();
    let (st, m1) = ClientAuth::start(normalize_password(&r.pw())).unwrap();
    c.send(Body::AuthStart(m1)).await.unwrap();
    let Ok(Body::AuthResponse(m2)) = c.recv().await else {
        panic!()
    };
    let context = auth_context(&r.target.key, &n.key(), &l.channel_binding().unwrap());
    c.send(Body::AuthFinish(st.finish(&m2, &context).unwrap()))
        .await
        .unwrap();
    c.recv().await.unwrap();
    c.recv().await.unwrap();
    let click = dch_proto::Button {
        button: 0,
        down: true,
        x: 1,
        y: 1,
        seq: 10,
    };
    c.send(Body::Input(InputEvent {
        input: Some(Input::Button(click)),
    }))
    .await
    .unwrap();
    c.send(Body::Ping(1)).await.unwrap();
    assert_eq!(c.recv().await.unwrap(), Body::Pong(1));
    for seq in [9, 10, 11, 8] {
        let p = Pointer {
            seq,
            x: seq as u16,
            y: 0,
            visible: true,
        };
        l.send_datagram(p.encode());
    }
    l.send_datagram(vec![1, 2, 3]);
    tokio::time::sleep(S / 2).await;
    assert_eq!(d.seen(), ["botón 0 true", "mover 11,0"]);
}

/// Con una pantalla protegida a la vista no se aplica entrada nueva.
#[tokio::test(flavor = "multi_thread")]
async fn sin_imagen_no_se_controla_a_ciegas() {
    let d = FakeDesktop {
        blind: true,
        ..Default::default()
    };
    let r = rig_with(yes(), HostConfig::default(), d.clone()).await;
    let n = node().await;
    let mut s = r.dial(&n, &r.pw()).await.unwrap();
    s.button(0, true, 1, 1).await.unwrap();
    s.key(30, false, true).await.unwrap();
    s.key(30, false, false).await.unwrap();
    s.ping(1).await.unwrap();
    assert_eq!(s.next().await, Event::Pong(1));
    assert_eq!(d.seen(), ["soltar"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn monitores_y_portapapeles() {
    let d = FakeDesktop {
        rich: true,
        ..Default::default()
    };
    let r = rig_with(yes(), HostConfig::default(), d.clone()).await;
    let n = node().await;
    let want = Permissions::VIEW | Permissions::INPUT | Permissions::CLIPBOARD;
    let pw = r.pw();
    let call = connect(&n, &r.target, &pw, "T", want, |_| {});
    let mut s = timeout(10 * S, call).await.unwrap().unwrap();
    let (mut list, mut text) = (vec![], String::new());
    while list.is_empty() || text.is_empty() {
        match timeout(5 * S, s.next()).await.unwrap() {
            Event::Screens(l) => list = l,
            Event::Clipboard(t) => text = t,
            _ => {}
        }
    }
    assert_eq!(text, "copiado aquí".repeat(5000));
    let shown = |l: &[dch_proto::Screen]| {
        l.iter()
            .map(|x| (x.name.clone(), x.current))
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(&list), [("A".into(), true), ("B".into(), false)]);
    // Uno inventado se ignora; uno real se confirma.
    s.select_screen("Z".into()).await.unwrap();
    s.select_screen("B".into()).await.unwrap();
    let Event::Screens(l) = timeout(5 * S, s.next()).await.unwrap() else {
        panic!()
    };
    assert_eq!(shown(&l), [("A".into(), false), ("B".into(), true)]);
    let settle = async |s: &mut dch_client::Session| {
        s.ping(1).await.unwrap();
        while s.next().await != Event::Pong(1) {}
    };
    s.send_clipboard("hola").await.unwrap();
    settle(&mut s).await;
    assert!(d.seen().contains(&"pegar 4".into()));
    // En pausa o sin permiso no se pega nada.
    r.host.pause(true);
    s.send_clipboard("no").await.unwrap();
    settle(&mut s).await;
    r.host.pause(false);
    r.host.revoke(Permissions::CLIPBOARD);
    settle(&mut s).await;
    s.send_clipboard("no").await.unwrap();
    settle(&mut s).await;
    assert!(!d.seen().contains(&"pegar 2".into()));
}
