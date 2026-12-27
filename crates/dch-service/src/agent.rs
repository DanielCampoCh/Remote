//! Supervisor. Mantiene vivo «red» y abre «pantalla» en la sesión de Windows que esté a la vista.
#![forbid(unsafe_code)]
use std::{
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    Res,
    ipc::{self, FromAgent, ToAgent, kind},
    lock,
    win::{self, Account, Child, Job},
};

pub enum Mode {
    Service,
    /// Todo con la cuenta actual. Lleva los argumentos de «red».
    Trial(String),
}

enum Msg {
    Net(Vec<u8>),
    NetGone,
    Stop,
}

/// Proceso de pantalla abierto y para quién.
struct Screen {
    /// Va antes que `child`: al soltarse cierra su entrada, y así el proceso sale solo.
    queue: Sender<Vec<u8>>,
    child: Child,
    account: Account,
}

/// Bloquea hasta que se pide parar.
pub fn run(mode: &Mode, stop: &Receiver<()>) -> Res<()> {
    let job = Job::new()?;
    let mut wait = Duration::from_secs(1);
    loop {
        let born = Instant::now();
        match serve(mode, &job, stop) {
            Ok(true) => return Ok(()),
            Ok(false) => tracing::error!("el proceso de red terminó; se vuelve a abrir"),
            Err(e) => tracing::error!("no se pudo abrir el proceso de red: {e}"),
        }
        // Si falla al poco de abrir, se espera cada vez más.
        wait = if born.elapsed() > Duration::from_secs(60) {
            Duration::from_secs(1)
        } else {
            (wait * 2).min(Duration::from_secs(60))
        };
        if stop.recv_timeout(wait) != Err(RecvTimeoutError::Timeout) {
            return Ok(());
        }
    }
}

/// Qué cuenta debe tener el proceso de pantalla ahora. `None`: ninguno.
fn wanted(trial: bool, admin: bool, first: Option<u32>, active: Option<u32>) -> Option<Account> {
    let now = active?;
    if trial {
        Some(Account::Same)
    } else if admin {
        Some(Account::System(now))
    } else {
        // Quien aceptó fue el usuario de esa sesión: no vale para la de otro.
        (first == Some(now)).then_some(Account::User(now))
    }
}

/// `true` si se pidió parar; `false` si terminó «red».
fn serve(mode: &Mode, job: &Job, stop: &Receiver<()>) -> Res<bool> {
    let (args, account, trial) = match mode {
        Mode::Service => ("red".to_owned(), Account::Network, false),
        Mode::Trial(a) => (format!("red {a}"), Account::Same, true),
    };
    let mut net = win::spawn(&args, account, job)?;
    let to_net = Arc::new(Mutex::new(net.input.take().ok_or("sin entrada")?));
    let mut from_net = net.output.take().ok_or("sin salida")?;
    let (tx, rx) = channel();
    let t = tx.clone();
    thread::spawn(move || {
        while let Ok(m) = ipc::read(&mut from_net) {
            if t.send(Msg::Net(m)).is_err() {
                return;
            }
        }
        let _ = t.send(Msg::NetGone);
    });
    let tell = |m: FromAgent| {
        let raw = ipc::text(kind::AGENT, &m);
        let _ = std::io::Write::write_all(&mut *lock(&to_net), &raw);
    };

    // Sesión pedida: con permiso de administrador y en qué sesión de Windows empezó.
    let mut open: Option<(bool, Option<u32>)> = None;
    let mut screen: Option<Screen> = None;
    let mut retry = Instant::now();
    loop {
        if !matches!(stop.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
            let _ = tx.send(Msg::Stop);
        }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Msg::Stop) => return Ok(true),
            Ok(Msg::NetGone) | Err(RecvTimeoutError::Disconnected) => return Ok(false),
            Ok(Msg::Net(m)) => match m.split_first() {
                Some((&kind::AGENT, body)) => match serde_json::from_slice(body)? {
                    ToAgent::Open { admin, origin } => {
                        screen = None;
                        open = Some((admin, origin));
                        retry = Instant::now();
                    }
                    ToAgent::Close => (open, screen) = (None, None),
                    ToAgent::SwitchUser => {
                        if let (Some((true, _)), false, Some(s)) =
                            (open, trial, win::active_session())
                            && let Err(e) = win::disconnect_session(s)
                        {
                            tracing::error!("no se pudo cambiar de usuario: {e}")
                        }
                    }
                },
                _ => {
                    if let Some(s) = &screen {
                        let _ = s.queue.send(m);
                    }
                    // Con la cola llena de movimientos no hace falta mirar lo demás.
                    if Instant::now() < retry {
                        continue;
                    }
                }
            },
            Err(RecvTimeoutError::Timeout) => {}
        }
        let Some((admin, first)) = open else { continue };
        let want = wanted(trial, admin, first, win::active_session());
        let alive = screen.as_ref().is_some_and(|s| s.child.running());
        if screen.is_some() && (!alive || screen.as_ref().map(|s| s.account) != want) {
            screen = None;
            tell(FromAgent::Down);
        }
        if let (None, Some(account)) = (&screen, want)
            && Instant::now() >= retry
        {
            retry = Instant::now() + Duration::from_millis(700);
            match show(account, job, &to_net) {
                Ok(s) => {
                    tell(FromAgent::Up);
                    screen = Some(s);
                }
                Err(e) => tracing::warn!("sin proceso de pantalla para {account:?}: {e}"),
            }
        }
    }
}

fn show(account: Account, job: &Job, to_net: &Arc<Mutex<std::fs::File>>) -> Res<Screen> {
    let args = match account {
        Account::System(_) => "pantalla protegida",
        _ => "pantalla",
    };
    let mut child = win::spawn(args, account, job)?;
    let mut input = child.input.take().ok_or("sin entrada")?;
    let mut output = child.output.take().ok_or("sin salida")?;
    let (queue, orders) = channel::<Vec<u8>>();
    // Escritura aparte: una pantalla atascada no detiene al supervisor.
    thread::spawn(move || {
        while let Ok(m) = orders.recv() {
            if ipc::forward(&mut input, &m).is_err() {
                return;
            }
        }
    });
    let net = to_net.clone();
    thread::spawn(move || {
        while let Ok(m) = ipc::read(&mut output) {
            // Solo el supervisor puede hablar como tal.
            if m.first() == Some(&kind::AGENT) || ipc::forward(&mut *lock(&net), &m).is_err() {
                return;
            }
        }
    });
    Ok(Screen {
        child,
        account,
        queue,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn que_cuenta_ve_la_pantalla() {
        let w = |admin, first, active| wanted(false, admin, first, active);
        assert_eq!(w(false, Some(1), Some(1)), Some(Account::User(1)));
        assert_eq!(w(false, Some(1), Some(2)), None, "otro usuario no aceptó");
        assert_eq!(w(true, Some(1), Some(2)), Some(Account::System(2)));
        assert_eq!(w(true, Some(1), None), None, "durante el cambio");
        assert_eq!(wanted(true, true, None, Some(1)), Some(Account::Same));
    }
}
