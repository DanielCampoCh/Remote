//! Proceso de red: identidad, contraseñas y sesión. No tiene privilegios ni ve la pantalla.
#![forbid(unsafe_code)]
use std::{
    io::Write,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use dch_crypto::{DeviceId, Identity};
use dch_host::{Consent, ConsentRequest, Host, HostConfig, HostEvent};
use dch_proto::CloseCode;
use dch_session::{Limits, Permissions};
use dch_store::{Direction, Peer, Settings, Store, Transferred};
use dch_transport::{LOCATOR_PORT, Node, NodeOptions, Route, ServerCode, ServerState};
use tokio::sync::{mpsc, oneshot};

use crate::{
    Res,
    apps::Apps,
    ipc::{self, Ask, BarText, FromApp, Inbound, Status, ToApp, choices},
    lock,
    remote::{BarOrder, Link, Remote},
};

pub struct Options {
    pub data: PathBuf,
    pub pipe: String,
    pub trial: bool,
}
impl Options {
    pub fn real() -> Res<Self> {
        // Perfil de LocalService: Windows ya impide que otros usuarios entren.
        let root = std::env::var_os("SystemRoot").ok_or("falta SystemRoot")?;
        let data = r"ServiceProfiles\LocalService\AppData\Local\DCH Remote";
        Ok(Self {
            data: PathBuf::from(root).join(data),
            pipe: ipc::PIPE.into(),
            trial: false,
        })
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
fn logged<T>(r: Result<T, dch_store::StoreError>) -> Option<T> {
    r.inspect_err(|e| tracing::error!("historial: {e}")).ok()
}
pub fn limits(s: &Settings) -> Limits {
    let some = |n: u32, unit: u64| (n > 0).then(|| Duration::from_secs(n as u64 * unit));
    Limits {
        idle: some(s.idle_minutes, 60),
        max: some(s.max_hours, 3600),
        ..Limits::default()
    }
}
fn address(r: Route) -> String {
    match r {
        Route::Direct(a) => a.ip().to_canonical().to_string(),
        Route::Relay => "relay".into(),
        Route::Unknown => String::new(),
    }
}

struct Net {
    store: Store,
    link: Arc<Link>,
    question: Mutex<Option<(Ask, oneshot::Sender<Permissions>)>>,
    inbound: Mutex<Option<Inbound>>,
    asked: AtomicU64,
}
fn everything() -> Permissions {
    choices()
        .into_iter()
        .fold(Permissions::VIEW, |a, (_, p)| a | p)
}

struct Question(Arc<Net>);
/// Retira la pregunta aunque se cancele por plazo o desconexión.
struct Closer<'a>(&'a Net);
impl Drop for Closer<'_> {
    fn drop(&mut self) {
        *lock(&self.0.question) = None;
        self.0.link.apps.each(|_| ToApp::Ask(None));
    }
}
impl Consent for Question {
    async fn ask(&self, r: ConsentRequest) -> Option<Permissions> {
        let n = &*self.0;
        n.link.admin.store(false, SeqCst);
        *lock(&n.link.origin) = crate::win::active_session();
        let s = logged(n.store.settings()).unwrap_or_default();
        let mut ask = Ask::new(
            &r,
            everything(),
            address(r.route),
            &s,
            limits(&s).consent.as_secs(),
        );
        ask.number = n.asked.fetch_add(1, SeqCst) + 1;
        let (tx, rx) = oneshot::channel();
        *lock(&n.question) = Some((ask.clone(), tx));
        let _closer = Closer(n);
        if !n.link.apps.tell(ToApp::Ask(Some(ask))) {
            tracing::warn!("solicitud rechazada: nadie está usando el equipo para aceptarla");
            return None;
        }
        let p = rx.await.ok()? & r.requested;
        n.link.admin.store(p.contains(Permissions::ADMIN), SeqCst);
        Some(p)
    }
}

pub fn run(o: Options) -> Res<()> {
    let (to, lines) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut out = std::io::stdout().lock();
        while let Ok(m) = lines.recv() {
            if out.write_all(&m).and_then(|()| out.flush()).is_err() {
                return;
            }
        }
    });
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(work(o, to))
}

async fn work(o: Options, to: std::sync::mpsc::Sender<Vec<u8>>) -> Res<()> {
    std::fs::create_dir_all(&o.data)?;
    let identity = Identity::load_or_create(&o.data.join("identity.bin"))?;
    let store = Store::open(&o.data.join("datos.db"))?;
    let settings = store.settings()?;
    store.expire(settings.history_days, now())?;
    let options = NodeOptions {
        advertise: settings.advertise,
        ..NodeOptions::default()
    };
    let node = Node::bind(&identity, options).await?;

    let (orders_tx, mut orders) = mpsc::unbounded_channel();
    let (bar_tx, mut bar) = mpsc::unbounded_channel();
    let apps = Apps::new(o.trial, orders_tx);
    let link = Link::new(to, apps.clone(), bar_tx, o.trial);
    let (closed_tx, mut closed) = oneshot::channel();
    let l = link.clone();
    std::thread::spawn(move || {
        let mut from = std::io::stdin().lock();
        while let Ok(m) = ipc::read(&mut from) {
            l.received(&m)
        }
        // El supervisor se fue.
        let _ = closed_tx.send(());
    });
    let net = Arc::new(Net {
        store,
        link: link.clone(),
        question: Mutex::default(),
        inbound: Mutex::default(),
        asked: AtomicU64::new(0),
    });
    let config = HostConfig {
        limits: limits(&settings),
        allowed: everything(),
        ..HostConfig::default()
    };
    let (host, mut events) =
        Host::start(node, config, Question(net.clone()), Remote(link.clone())).await?;
    host.node().set_server(server(&settings)).await;
    let mut password = host.password();
    let mut online = host.node().server_state();
    let mut pipe = tokio::spawn(apps.clone().serve(o.pipe));
    let mut last = Peer::default();
    // Cambia quien usa el equipo: su aplicación debe enterarse.
    let mut who = crate::win::active_session();
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        tokio::select! {
            _ = &mut closed => break,
            r = &mut pipe => return Err(format!("tubería de la aplicación: {r:?}").into()),
            Some(e) = events.recv() => net.event(e, &mut last),
            Some(o) = bar.recv() => match o {
                BarOrder::End => drop(host.end_session()),
                BarOrder::Pause(on) => net.pause(&host, on),
            },
            Some((id, m)) = orders.recv() => {
                if let Err(e) = net.order(&host, id, m).await {
                    tracing::warn!("orden de la aplicación: {e}")
                }
            }
            Ok(()) = password.changed() => {}
            Ok(()) = online.changed() => {}
            _ = tick.tick() => {
                let now = crate::win::active_session();
                if now == who { continue }
                who = now;
                link.refresh_clipboard();
            }
        }
        net.publish(&host);
    }
    host.end_session();
    tokio::time::sleep(Duration::from_millis(150)).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), host.node().close()).await;
    logged(net.store.finish_all("finished", now()));
    Ok(())
}

fn server(s: &Settings) -> Option<ServerCode> {
    s.server.parse().ok()
}

impl Net {
    fn publish(&self, h: &Host) {
        let n = h.node();
        let mut addresses: Vec<String> = n
            .local_addrs()
            .iter()
            .filter(|a| a.is_ipv4() && !a.ip().is_loopback())
            .map(|a| a.ip().to_string())
            .collect();
        addresses.dedup();
        let full = Status {
            id: n.id().to_string(),
            password: h.password().borrow().clone(),
            addresses,
            by_ip: n.locator().is_some_and(|a| a.port() == LOCATOR_PORT),
            server: match *n.server_state().borrow() {
                ServerState::Online => "online",
                ServerState::Connecting => "connecting",
                ServerState::Off => "off",
            }
            .into(),
            inbound: lock(&self.inbound).clone(),
            settings: logged(self.store.settings()).unwrap_or_default(),
        };
        // La contraseña solo llega a quien está delante del equipo.
        self.link.apps.each(|active| {
            ToApp::Status(if active {
                full.clone()
            } else {
                Status::default()
            })
        });
    }

    fn show_bar(&self) {
        let t = lock(&self.inbound).as_ref().map(|i| {
            let what = if i.paused {
                "En pausa: solo ven la pantalla"
            } else if i.control {
                "Están viendo y controlando este equipo"
            } else {
                "Están viendo este equipo"
            };
            let who = [format!("ID {}", i.id), i.name.clone(), i.file.clone()];
            let who: Vec<_> = who.into_iter().filter(|s| !s.is_empty()).collect();
            BarText {
                text: format!("{what}  ·  {}", who.join("  ·  ")),
                paused: i.paused,
                pausable: i.pausable,
            }
        });
        self.link.set_bar(t)
    }

    fn pause(&self, h: &Host, on: bool) {
        if h.pause(on)
            && let Some(i) = lock(&self.inbound).as_mut()
        {
            i.paused = on
        }
        self.show_bar()
    }

    async fn order(&self, h: &Host, from: u64, m: FromApp) -> Res<()> {
        match m {
            FromApp::Hello => {
                self.link.refresh_clipboard();
                let open = lock(&self.question).as_ref().map(|q| q.0.clone());
                if let Some(a) = open {
                    self.link.apps.tell(ToApp::Ask(Some(a)));
                }
            }
            FromApp::Answer(number, a) => {
                let mut q = lock(&self.question);
                if q.as_ref().is_some_and(|q| q.0.number == number)
                    && let Some((_, tx)) = q.take()
                    && let Some(bits) = a
                {
                    let _ = tx.send(Permissions::from_bits(bits) | Permissions::VIEW);
                }
            }
            FromApp::NewPassword => h.new_password().await?,
            FromApp::End => drop(h.end_session()),
            FromApp::Pause(on) => self.pause(h, on),
            FromApp::Clip(t) => self.link.copied(t),
            FromApp::Save(s) => {
                let old = self.store.settings()?;
                let s = self.store.save_settings(s)?;
                self.store.expire(s.history_days, now())?;
                h.set_limits(limits(&s));
                h.node().set_advertise(s.advertise);
                if s.server != old.server {
                    h.node().set_server(server(&s)).await;
                }
            }
            FromApp::History(before) => {
                let rows = self.store.history(before, 50)?;
                self.link.apps.reply(from, ToApp::History(rows))
            }
            FromApp::ClearHistory => self.store.clear()?,
            FromApp::Stream(_) | FromApp::Filed { .. } => {}
        }
        Ok(())
    }

    /// Lleva las sesiones a la barra, a la aplicación y al historial.
    fn event(&self, e: HostEvent, last: &mut Peer) {
        let id = |k| DeviceId::derive(k, 0).to_string();
        match e {
            HostEvent::SessionStarted { peer, granted } => {
                let p = Peer {
                    id: Some(peer.id.to_string()),
                    name: peer.claimed_name.clone(),
                    address: address(peer.route),
                };
                let started = now();
                let what = granted.to_string();
                let row = logged(self.store.start(Direction::In, &p, &what, started));
                *lock(&self.inbound) = Some(Inbound {
                    id: peer.id.to_string(),
                    name: peer.claimed_name,
                    permissions: what,
                    control: granted.contains(Permissions::INPUT),
                    pausable: granted != Permissions::VIEW,
                    file: String::new(),
                    paused: false,
                    started,
                    row,
                });
                self.show_bar();
            }
            HostEvent::SessionEnded {
                key,
                code,
                by_peer,
                started,
            } => {
                let result = outcome(code, by_peer);
                let row = lock(&self.inbound).take().and_then(|i| i.row);
                if let Some(row) = row {
                    logged(self.store.finish(row, result, now()));
                } else if !started {
                    let p = if last.id.as_ref() == Some(&id(&key)) {
                        std::mem::take(last)
                    } else {
                        Peer {
                            id: Some(id(&key)),
                            ..Peer::default()
                        }
                    };
                    let result = match result {
                        "peer_finished" => "cancelled",
                        r => r,
                    };
                    logged(self.store.attempt(Direction::In, &p, result, now()));
                }
                self.show_bar();
            }
            HostEvent::File(d) => {
                let f = Transferred {
                    name: d.name,
                    size: d.size,
                    received: d.received,
                    ok: d.ok,
                };
                if let Some(i) = lock(&self.inbound).as_mut() {
                    if f.ok {
                        let what = if f.received { "Recibido" } else { "Enviado" };
                        i.file = format!("{what}: {}", f.name);
                    }
                    if let Some(row) = i.row {
                        logged(self.store.add_file(row, &f));
                    }
                }
                self.show_bar();
            }
            HostEvent::Asking(r) => {
                *last = Peer {
                    id: Some(r.id.to_string()),
                    name: r.claimed_name,
                    address: address(r.route),
                }
            }
            HostEvent::AttemptFailed { ip, key, code } => {
                let p = Peer {
                    id: key.as_ref().map(id),
                    name: String::new(),
                    address: ip.map(|i| i.to_string()).unwrap_or_default(),
                };
                logged(
                    self.store
                        .attempt(Direction::In, &p, outcome(code, true), now()),
                );
            }
        }
    }
}

/// Clave con la que se guarda un final. La interfaz la traduce.
pub fn outcome(c: CloseCode, by_peer: bool) -> &'static str {
    match c {
        CloseCode::Finished if by_peer => "peer_finished",
        CloseCode::Finished => "finished",
        CloseCode::Denied => "denied",
        CloseCode::ConsentTimeout => "consent_timeout",
        CloseCode::WrongPassword => "wrong_password",
        CloseCode::RateLimited => "rate_limited",
        CloseCode::Busy => "busy",
        CloseCode::Idle => "idle",
        CloseCode::MaxDuration => "max_duration",
        CloseCode::Incompatible => "incompatible",
        _ => "error",
    }
}
