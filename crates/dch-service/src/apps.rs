//! Aplicaciones de los usuarios conectadas al servicio. Solo cuenta la de quien usa el equipo.
#![forbid(unsafe_code)]
use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
    time::Duration,
};

use dch_files::Done;
use tokio::{
    net::windows::named_pipe::NamedPipeServer,
    sync::{mpsc, oneshot},
    time::timeout,
};

use crate::{
    ipc::{self, FromApp, ToApp},
    lock,
    win::{self, PipeAccess},
};

struct App {
    session: Option<u32>,
    tx: mpsc::UnboundedSender<ToApp>,
}
/// Operación de archivos que espera a que la aplicación la atienda.
#[derive(Default)]
struct Waiting {
    pipe: Option<oneshot::Sender<NamedPipeServer>>,
    done: Option<oneshot::Sender<Done>>,
}

pub struct Apps {
    /// En las pruebas la aplicación vale sea cual sea su sesión de Windows.
    trial: bool,
    list: Mutex<HashMap<u64, App>>,
    files: Mutex<HashMap<u64, Waiting>>,
    next: AtomicU64,
    /// Lo que piden, solo de quien usa el equipo.
    orders: mpsc::UnboundedSender<(u64, FromApp)>,
}

impl Apps {
    pub fn new(trial: bool, orders: mpsc::UnboundedSender<(u64, FromApp)>) -> Arc<Self> {
        Arc::new(Self {
            trial,
            list: Mutex::default(),
            files: Mutex::default(),
            next: AtomicU64::new(1),
            orders,
        })
    }

    fn is_active(&self, a: &App) -> bool {
        self.trial || (a.session.is_some() && a.session == win::active_session())
    }
    /// Envía a la aplicación de quien usa el equipo. Falso si no hay ninguna.
    pub fn tell(&self, m: ToApp) -> bool {
        let list = lock(&self.list);
        let last = list.iter().filter(|(_, a)| self.is_active(a));
        last.max_by_key(|(n, _)| **n)
            .is_some_and(|(_, a)| a.tx.send(m).is_ok())
    }
    pub fn reply(&self, to: u64, m: ToApp) {
        if let Some(a) = lock(&self.list).get(&to) {
            let _ = a.tx.send(m);
        }
    }
    /// A todas; `f` recibe si la usa quien está delante.
    pub fn each(&self, f: impl Fn(bool) -> ToApp) {
        for a in lock(&self.list).values() {
            let _ = a.tx.send(f(self.is_active(a)));
        }
    }

    /// Pide a la aplicación que atienda archivos: canal con ella y aviso de cómo acabó.
    pub async fn stream(
        &self,
        receive: bool,
        send: bool,
    ) -> Option<(NamedPipeServer, oneshot::Receiver<Done>)> {
        let token = self.next.fetch_add(1, SeqCst);
        let (pipe, got) = oneshot::channel();
        let (done, end) = oneshot::channel();
        let w = Waiting {
            pipe: Some(pipe),
            done: Some(done),
        };
        lock(&self.files).insert(token, w);
        if self.tell(ToApp::File {
            token,
            receive,
            send,
        }) && let Ok(Ok(p)) = timeout(Duration::from_secs(5), got).await
        {
            return Some((p, end));
        }
        lock(&self.files).remove(&token);
        None
    }

    pub async fn serve(self: Arc<Self>, name: String) -> io::Result<()> {
        let access = PipeAccess::new()?;
        // Si otro programa ya ocupa el nombre, se prefiere no funcionar a compartirlo.
        let mut next = access.create(&name, true)?;
        tracing::info!("esperando a la aplicación");
        loop {
            next.connect().await?;
            let pipe = std::mem::replace(&mut next, access.create(&name, false)?);
            tokio::spawn(self.clone().attend(pipe));
        }
    }

    async fn attend(self: Arc<Self>, mut pipe: NamedPipeServer) {
        let session = win::client_session(&pipe);
        let first = timeout(Duration::from_secs(5), ipc::recv(&mut pipe)).await;
        let id = match first {
            Ok(Ok(FromApp::Stream(token))) => {
                let w = lock(&self.files)
                    .get_mut(&token)
                    .and_then(|w| w.pipe.take());
                if let Some(w) = w {
                    let _ = w.send(pipe);
                }
                return;
            }
            Ok(Ok(FromApp::Hello)) => self.next.fetch_add(1, SeqCst),
            _ => return,
        };
        let (tx, mut out) = mpsc::unbounded_channel();
        let app = App { session, tx };
        lock(&self.list).insert(id, app);
        let _ = self.orders.send((id, FromApp::Hello));
        let (mut r, mut w) = tokio::io::split(pipe);
        let write = async {
            while let Some(m) = out.recv().await {
                if ipc::send(&mut w, &m).await.is_err() {
                    return;
                }
            }
        };
        let read = async {
            while let Ok(m) = ipc::recv(&mut r).await {
                let mine = lock(&self.list).get(&id).is_some_and(|a| self.is_active(a));
                match m {
                    FromApp::Filed {
                        token,
                        name,
                        size,
                        received,
                        ok,
                    } => {
                        let w = lock(&self.files).remove(&token).and_then(|w| w.done);
                        if let Some(w) = w {
                            let _ = w.send(Done {
                                name,
                                size,
                                received,
                                ok,
                            });
                        }
                    }
                    // Quien dejó la sesión en segundo plano no decide sobre la de otro.
                    m if mine => drop(self.orders.send((id, m))),
                    _ => {}
                }
            }
        };
        tokio::select! { () = write => {}, () = read => {} }
        lock(&self.list).remove(&id);
    }
}
