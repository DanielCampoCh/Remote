//! Lógica del equipo asistido: autentica, pide consentimiento y mantiene la sesión.
//!
//! Orden fijo: límite de intentos → contraseña → consentimiento → sesión. Quien no conoce la
//! contraseña no puede hacer aparecer la ventana de consentimiento ni saber si hay otra sesión.
#![forbid(unsafe_code)]
mod desktop;
mod password;

use std::{
    collections::HashMap,
    future::Future,
    net::IpAddr,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

use dch_crypto::{DeviceId, PublicKey, auth_context};
use dch_proto::{
    Body, ClipBuffer, CloseCode, Empty, HelloAck, Input, Pointer, Screen, Screens, SessionState,
    clip_messages, newer,
};
use dch_session::{Limits, Peer, Permissions, Session, State};
use dch_transport::{Control, Link, Node, Pending, Route};
use tokio::{
    sync::{Semaphore, mpsc, watch},
    task::{JoinHandle, JoinSet},
    time::timeout,
};

use desktop::View;
#[cfg(windows)]
pub use desktop::WindowsDesktop;
pub use desktop::{BoxFuture, Capture, ClipSink, Desktop, InputSink};
pub use password::PasswordError;
use password::TempPassword;

#[derive(Clone, Copy, Debug)]
pub struct HostConfig {
    pub limits: Limits,
    /// Permisos que este equipo admite como máximo.
    pub allowed: Permissions,
    pub password_ttl: Duration,
    /// Negociaciones simultáneas sin autenticar, en total y por IP.
    pub max_pending: usize,
    pub max_pending_per_ip: u32,
}
impl Default for HostConfig {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            allowed: Permissions::from_bits(u32::MAX),
            password_ttl: Duration::from_secs(24 * 3600),
            max_pending: 16,
            max_pending_per_ip: 4,
        }
    }
}

/// Lo que debe ver el usuario antes de aceptar.
#[derive(Clone, Debug)]
pub struct ConsentRequest {
    /// Declarado por el otro equipo; ya limpio, pero **no verificado**. La interfaz debe decirlo.
    pub claimed_name: String,
    /// Calculado a partir de su clave: este sí es fiable como identificador del equipo.
    pub id: DeviceId,
    pub key: PublicKey,
    pub route: Route,
    pub requested: Permissions,
}

/// Ventana de consentimiento. Si el futuro se descarta (plazo o desconexión), debe cerrarse.
pub trait Consent: Send + Sync + 'static {
    /// `None` rechaza la sesión.
    fn ask(&self, request: ConsentRequest) -> impl Future<Output = Option<Permissions>> + Send;
}

#[derive(Clone, Debug)]
pub enum HostEvent {
    /// Intento fallido o bloqueado antes de autenticarse.
    AttemptFailed {
        ip: Option<IpAddr>,
        key: Option<PublicKey>,
        code: CloseCode,
    },
    /// Se va a preguntar al usuario.
    Asking(ConsentRequest),
    SessionStarted {
        peer: ConsentRequest,
        granted: Permissions,
    },
    /// Terminó una transferencia, bien o mal.
    File(dch_files::Done),
    /// `started` es falso si se rechazó o nadie respondió.
    SessionEnded {
        key: PublicKey,
        code: CloseCode,
        by_peer: bool,
        started: bool,
    },
}

/// Permisos de archivos vigentes, compartidos con las transferencias en marcha.
#[derive(Default)]
pub struct Gate {
    receive: AtomicBool,
    send: AtomicBool,
    moved: AtomicBool,
}
impl dch_files::Gate for Gate {
    fn receive(&self) -> bool {
        self.receive.load(SeqCst)
    }
    fn send(&self) -> bool {
        self.send.load(SeqCst)
    }
    fn moved(&self) {
        self.moved.store(true, SeqCst)
    }
}

#[derive(Clone, Copy)]
enum Command {
    End,
    Pause(bool),
    Revoke(Permissions),
}

struct Shared {
    node: Node,
    desktop: Box<dyn Desktop>,
    config: HostConfig,
    /// Los de `config`, salvo que se cambien después.
    limits: Mutex<Limits>,
    password: Mutex<TempPassword>,
    shown: watch::Sender<String>,
    pending: Mutex<HashMap<IpAddr, u32>>,
    /// Sesión en curso (o esperando consentimiento). Solo se admite una.
    current: Mutex<Option<mpsc::UnboundedSender<Command>>>,
    events: mpsc::UnboundedSender<HostEvent>,
}

/// Operaciones de archivos a la vez.
const FILES: u32 = 8;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Host {
    shared: Arc<Shared>,
    tasks: Vec<JoinHandle<()>>,
}

impl Host {
    pub async fn start<C: Consent>(
        node: Node,
        config: HostConfig,
        consent: C,
        desktop: impl Desktop,
    ) -> Result<(Self, mpsc::UnboundedReceiver<HostEvent>), PasswordError> {
        let first = password::prepare().await?;
        let (events, rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            node,
            desktop: Box::new(desktop),
            config,
            limits: Mutex::new(config.limits),
            shown: watch::channel(first.text().to_owned()).0,
            password: Mutex::new(TempPassword::new(first)),
            pending: Mutex::default(),
            current: Mutex::default(),
            events,
        });
        let tasks = vec![
            tokio::spawn(accept_loop(shared.clone(), Arc::new(consent))),
            tokio::spawn(expire_loop(shared.clone())),
        ];
        Ok((Self { shared, tasks }, rx))
    }

    pub fn node(&self) -> &Node {
        &self.shared.node
    }
    /// Contraseña vigente; avisa cuando cambia.
    pub fn password(&self) -> watch::Receiver<String> {
        self.shared.shown.subscribe()
    }
    pub async fn new_password(&self) -> Result<(), PasswordError> {
        rotate(&self.shared).await
    }
    /// Cambia los plazos. Se aplican desde la siguiente sesión.
    pub fn set_limits(&self, l: Limits) {
        *lock(&self.shared.limits) = l
    }
    /// Finaliza la sesión en curso o cancela la que espera consentimiento.
    pub fn end_session(&self) -> bool {
        self.command(Command::End)
    }
    /// Bloquea o reanuda la interacción remota.
    pub fn pause(&self, on: bool) -> bool {
        self.command(Command::Pause(on))
    }
    pub fn revoke(&self, p: Permissions) -> bool {
        self.command(Command::Revoke(p))
    }
    fn command(&self, c: Command) -> bool {
        lock(&self.shared.current)
            .as_ref()
            .is_some_and(|t| t.send(c).is_ok())
    }

    pub async fn shutdown(self) {
        self.end_session();
        self.shared.node.close().await
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.tasks.iter().for_each(JoinHandle::abort)
    }
}

async fn rotate(s: &Shared) -> Result<(), PasswordError> {
    let next = password::prepare().await?;
    let mut p = lock(&s.password);
    // Dentro del bloqueo, para que lo mostrado y lo vigente no puedan cruzarse.
    s.shown.send_replace(next.text().to_owned());
    p.replace(next);
    Ok(())
}
async fn rotate_or_log(s: &Shared) {
    if let Err(e) = rotate(s).await {
        tracing::error!("no se pudo cambiar la contraseña: {e}")
    }
}

async fn expire_loop(s: Arc<Shared>) {
    loop {
        let left = lock(&s.password).expires_in(s.config.password_ttl, Instant::now());
        if left.is_zero() {
            rotate_or_log(&s).await;
            tokio::time::sleep(Duration::from_millis(50)).await
        } else {
            tokio::time::sleep(left.min(Duration::from_secs(60))).await
        }
    }
}

/// Reserva una plaza de negociación por IP y la libera al soltarse.
struct IpSlot {
    shared: Arc<Shared>,
    ip: Option<IpAddr>,
}
impl IpSlot {
    fn take(shared: &Arc<Shared>, ip: Option<IpAddr>) -> Option<Self> {
        if let Some(ip) = ip {
            let mut m = lock(&shared.pending);
            let n = m.entry(ip).or_insert(0);
            if *n >= shared.config.max_pending_per_ip {
                return None;
            }
            *n += 1;
        }
        Some(Self {
            shared: shared.clone(),
            ip,
        })
    }
}
impl Drop for IpSlot {
    fn drop(&mut self) {
        let Some(ip) = self.ip else { return };
        let mut m = lock(&self.shared.pending);
        if let Some(n) = m.get_mut(&ip) {
            *n -= 1;
            if *n == 0 {
                m.remove(&ip);
            }
        }
    }
}

/// Marca el equipo como ocupado y lo libera al soltarse.
struct Busy(Arc<Shared>);
impl Drop for Busy {
    fn drop(&mut self) {
        *lock(&self.0.current) = None
    }
}

async fn accept_loop<C: Consent>(s: Arc<Shared>, consent: Arc<C>) {
    let gate = Arc::new(Semaphore::new(s.config.max_pending));
    while let Some(p) = s.node.accept().await {
        let (Ok(permit), Some(slot)) = (gate.clone().try_acquire_owned(), IpSlot::take(&s, p.ip))
        else {
            p.refuse();
            continue;
        };
        let (s, consent) = (s.clone(), consent.clone());
        tokio::spawn(async move {
            let ip = p.ip;
            match timeout(s.config.limits.handshake, establish(p)).await {
                Ok(Some((link, control))) => {
                    let r = timeout(
                        s.config.limits.handshake,
                        authenticate(&s, &link, control, ip),
                    )
                    .await
                    .unwrap_or(Err((CloseCode::HandshakeTimeout, 0)));
                    drop((permit, slot));
                    match r {
                        Ok(a) => run(&s, &*consent, link, a).await,
                        Err((code, detail)) => {
                            link.close(code, detail);
                            let _ = s.events.send(HostEvent::AttemptFailed {
                                ip,
                                key: Some(link.remote_key()),
                                code,
                            });
                            let turn = lock(&s.password).limiter.should_rotate();
                            if turn {
                                rotate_or_log(&s).await
                            }
                        }
                    }
                }
                _ => tracing::debug!("negociación incompleta desde {ip:?}"),
            }
        });
    }
}

async fn establish(p: Pending) -> Option<(Link, Control)> {
    let link = p.establish().await.ok()?;
    let control = link.accept_control().await.ok()?;
    Some((link, control))
}

struct Authenticated {
    control: Control,
    name: String,
    requested: Permissions,
}

async fn authenticate(
    s: &Shared,
    link: &Link,
    mut c: Control,
    ip: Option<IpAddr>,
) -> Result<Authenticated, (CloseCode, u32)> {
    let bad = (CloseCode::Protocol, 0);
    let Ok(Body::Hello(h)) = c.recv().await else {
        return Err(bad);
    };
    let version =
        dch_proto::negotiate(h.version_min, h.version_max).ok_or((CloseCode::Incompatible, 0))?;
    c.send(Body::HelloAck(HelloAck { version }))
        .await
        .map_err(|_| bad)?;

    let Ok(Body::AuthStart(request)) = c.recv().await else {
        return Err(bad);
    };
    let key = link.remote_key();
    let context = auth_context(
        &s.node.key(),
        &key,
        &link
            .channel_binding()
            .map_err(|_| (CloseCode::Internal, 0))?,
    );
    let who: Vec<Peer> = [Some(Peer::Key(key)), ip.map(Peer::Ip)]
        .into_iter()
        .flatten()
        .collect();
    let (attempt, response) = {
        let mut p = lock(&s.password);
        // Se cuenta antes de responder: la respuesta ya permite probar una contraseña.
        p.limiter
            .begin(&who, Instant::now())
            .map_err(|d| (CloseCode::RateLimited, d.as_secs_f32().ceil() as u32))?;
        p.respond(&request, &context).map_err(|_| bad)?
    };
    c.send(Body::AuthResponse(response))
        .await
        .map_err(|_| bad)?;
    // Si el controlador se marcha aquí es que su contraseña no era correcta.
    let finish = match c.recv().await {
        Ok(Body::AuthFinish(f)) => f,
        Ok(_) => return Err(bad),
        Err(_) => return Err((CloseCode::WrongPassword, 0)),
    };
    lock(&s.password)
        .verify(attempt, &finish, &who)
        .map_err(|_| (CloseCode::WrongPassword, 0))?;
    Ok(Authenticated {
        control: c,
        name: dch_proto::sanitize_name(&h.device_name),
        requested: Permissions::from_bits(h.requested_permissions) & s.config.allowed,
    })
}

async fn run<C: Consent>(s: &Arc<Shared>, consent: &C, link: Link, a: Authenticated) {
    let (tx, commands) = mpsc::unbounded_channel();
    let busy = {
        let mut cur = lock(&s.current);
        if cur.is_some() {
            None
        } else {
            *cur = Some(tx);
            Some(Busy(s.clone()))
        }
    };
    let Some(busy) = busy else {
        return link.close(CloseCode::Busy, 0);
    };
    let key = link.remote_key();
    let (code, by_peer, started) = session(s, consent, &link, a, commands).await;
    if !by_peer {
        link.close(code, 0)
    }
    // La contraseña usada deja de valer antes de admitir otra sesión.
    rotate_or_log(s).await;
    drop(busy);
    let _ = s.events.send(HostEvent::SessionEnded {
        key,
        code,
        by_peer,
        started,
    });
}

/// Devuelve (motivo, lo cerró el otro extremo, llegó a estar activa).
async fn session<C: Consent>(
    s: &Shared,
    consent: &C,
    link: &Link,
    mut a: Authenticated,
    mut commands: mpsc::UnboundedReceiver<Command>,
) -> (CloseCode, bool, bool) {
    let mut st = Session::new(Instant::now(), *lock(&s.limits), a.requested);
    if st.authenticated(Instant::now()).is_err() {
        return (CloseCode::Internal, false, false);
    }
    if a.control
        .send(Body::AwaitingConsent(Empty {}))
        .await
        .is_err()
    {
        return (CloseCode::Finished, true, false);
    }
    let key = link.remote_key();
    let peer = ConsentRequest {
        claimed_name: a.name,
        id: DeviceId::derive(&key, 0),
        key,
        route: link.route().0,
        requested: a.requested,
    };
    let _ = s.events.send(HostEvent::Asking(peer.clone()));
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    let chosen = {
        let question = consent.ask(peer.clone());
        tokio::pin!(question);
        loop {
            tokio::select! {
                biased;
                c = link.closed() => return (c.code.unwrap_or(CloseCode::Finished), c.by_peer, false),
                Some(c) = commands.recv() => if let Command::End = c { return (CloseCode::Denied, false, false) },
                _ = tick.tick() => if let Some(code) = st.tick(Instant::now()) { return (code, false, false) },
                r = &mut question => break r,
            }
        }
    };
    let Some(chosen) = chosen else {
        return (CloseCode::Denied, false, false);
    };
    if st.accept(Instant::now(), chosen).is_err() {
        return (CloseCode::Internal, false, false);
    }
    let _ = s.events.send(HostEvent::SessionStarted {
        peer,
        granted: st.granted(),
    });
    let mut announce = true;
    let mut view: Option<View> = None;
    // Al salir por cualquier camino se suelta y libera las teclas pulsadas.
    let mut hands = s.desktop.input();
    let mut last_move = 0u32;
    let (clip_tx, mut copied) = mpsc::unbounded_channel();
    let mut board = None;
    let mut incoming = ClipBuffer::default();
    let mut screens = vec![];
    // Al salir se cortan las transferencias.
    let mut files = JoinSet::new();
    let gate = Arc::new(Gate::default());
    link.allow_files(FILES);
    let mut look = tokio::time::interval(Duration::from_secs(1));
    loop {
        gate.receive
            .store(st.allows(Permissions::FILES_TO_HOST), SeqCst);
        gate.send
            .store(st.allows(Permissions::FILES_FROM_HOST), SeqCst);
        if gate.moved.swap(false, SeqCst) {
            st.touch(Instant::now())
        }
        // El portapapeles se vigila solo mientras está permitido.
        match (st.allows(Permissions::CLIPBOARD), &board) {
            (true, None) => board = s.desktop.clipboard(clip_tx.clone()),
            (false, Some(_)) => {
                board = None;
                while copied.try_recv().is_ok() {}
            }
            _ => {}
        }
        // La captura existe exactamente mientras está permitida.
        if !st.allows(Permissions::VIEW) {
            view = None
        } else if view.is_none() {
            match View::start(&*s.desktop, link) {
                Ok(v) => view = Some(v),
                Err(e) => {
                    tracing::error!("no se pudo capturar la pantalla: {e}");
                    return (CloseCode::Internal, false, true);
                }
            }
        }
        if !st.allows(Permissions::INPUT) {
            hands.release_all()
        }
        if std::mem::take(&mut announce) {
            let m = SessionState {
                permissions: st.granted().bits(),
                paused: st.state() == State::Paused,
            };
            if a.control.send(Body::SessionState(m)).await.is_err() {
                return (CloseCode::Finished, true, true);
            }
        }
        tokio::select! {
            biased;
            c = link.closed() => return (c.code.unwrap_or(CloseCode::Finished), c.by_peer, true),
            Some(c) = commands.recv() => match c {
                Command::End => return (CloseCode::Finished, false, true),
                Command::Pause(on) => announce = if on { st.pause() } else { st.resume() }.is_ok(),
                Command::Revoke(p) => { st.revoke(p); announce = true }
            },
            _ = tick.tick() => {
                if let Some(code) = st.tick(Instant::now()) { return (code, false, true) }
                if let Some(v) = &view { v.set_rtt(link.route().1) }
            },
            _ = look.tick() => if let Some(v) = &view {
                let now = screen_list(s.desktop.screens(), v.selected());
                if now != screens {
                    screens.clone_from(&now);
                    if a.control.send(Body::Screens(Screens { list: now })).await.is_err() { return (CloseCode::Finished, true, true) }
                }
            },
            Ok(f) = link.accept_files() => { files.spawn(s.desktop.files(f, gate.clone())); },
            Some(r) = files.join_next() => if let Ok(Some(d)) = r { let _ = s.events.send(HostEvent::File(d)); },
            Some(t) = copied.recv() => if st.allows(Permissions::CLIPBOARD) {
                for m in clip_messages(&t) {
                    if a.control.send(m).await.is_err() { return (CloseCode::Finished, true, true) }
                }
            },
            m = a.control.recv() => match m {
                Ok(Body::SelectScreen(n)) => if let Some(v) = &view && screens.iter().any(|x| x.name == n) {
                    hands.release_all();
                    v.select(n);
                    look.reset_immediately()
                },
                Ok(Body::SwitchUser(_)) => if st.allows(Permissions::ADMIN) {
                    st.touch(Instant::now());
                    s.desktop.switch_user()
                },
                Ok(Body::Clip(c)) => match incoming.push(c) {
                    Ok(Some(t)) => if let Some(b) = &board { b.set(t) },
                    Ok(None) => {}
                    Err(_) => return (CloseCode::Protocol, false, true),
                },
                Ok(Body::Ping(n)) => if a.control.send(Body::Pong(n)).await.is_err() { return (CloseCode::Finished, true, true) },
                Ok(Body::FrameAck(n)) => if let Some(v) = &mut view { v.ack(n) },
                Ok(Body::RequestKeyframe(_)) => if let Some(v) = &view { v.request_key() },
                // Sin permiso se descarta: puede venir de camino cuando el usuario lo retira.
                Ok(Body::Input(e)) => if let Some(i) = e.input && st.allows(Permissions::INPUT) {
                    st.touch(Instant::now());
                    if let Input::Button(dch_proto::Button { seq, .. }) | Input::Wheel(dch_proto::Wheel { seq, .. }) = i
                        && newer(seq, last_move) { last_move = seq }
                    match (i, view.as_ref().and_then(View::area)) {
                        (Input::ReleaseAll(_), _) => hands.release_all(),
                        (i, Some(a)) => hands.apply(&i, a),
                        // Sin imagen no se pulsa nada, pero lo ya pulsado sí se suelta.
                        (Input::Key(dch_proto::Key { down: false, .. }) | Input::Button(dch_proto::Button { down: false, .. }), None) => hands.release_all(),
                        _ => {}
                    }
                },
                // Un flujo cerrado sin cerrar la conexión también termina aquí.
                _ => match timeout(Duration::from_millis(100), link.closed()).await {
                    Ok(c) => return (c.code.unwrap_or(CloseCode::Finished), c.by_peer, true),
                    Err(_) => return (CloseCode::Protocol, false, true),
                },
            },
            Ok(d) = link.recv_datagram() => if let Some(p) = Pointer::decode(&d)
                && newer(p.seq, last_move)
                && st.allows(Permissions::INPUT)
                && let Some(a) = view.as_ref().and_then(View::area)
            {
                last_move = p.seq;
                st.touch(Instant::now());
                hands.move_to(p.x, p.y, a);
            },
        }
    }
}

fn screen_list(all: Vec<dch_media::ScreenInfo>, selected: Option<String>) -> Vec<Screen> {
    all.into_iter()
        .map(|i| Screen {
            current: selected.as_ref().map_or(i.primary, |n| *n == i.name),
            name: i.name,
            left: i.area.left,
            top: i.area.top,
            width: i.area.width as u32,
            height: i.area.height as u32,
            primary: i.primary,
        })
        .collect()
}
