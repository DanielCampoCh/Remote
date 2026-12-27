//! Proceso de pantalla. Recibe órdenes por su entrada y termina cuando se cierra.
//!
//! No envía ninguna imagen ni aplica ninguna entrada si su barra roja no está a la vista.
#![forbid(unsafe_code)]
use std::{
    io::{Write, stdin, stdout},
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use dch_input::Injector;
use dch_media::{Area, CaptureOptions, ScreenCapture, ScreenEvent};
use dch_proto::{Body, Input, Media, ScreenIssue};

use crate::{
    Res,
    bar::{Bar, Pressed},
    ipc::{self, BarText, FromScreen, ToScreen, kind},
};

type Out = Sender<Vec<u8>>;

enum Msg {
    Order(ToScreen),
    Input(Input),
    Closed,
}
enum Hand {
    Move(u16, u16, Area),
    Apply(Input, Area),
    Release,
}

fn say(out: &Out, m: &FromScreen) {
    let _ = out.send(ipc::text(kind::TEXT, m));
}
fn flat(a: Area) -> (i32, i32, i32, i32) {
    (a.left, a.top, a.width, a.height)
}

fn read_orders(tx: &Sender<Msg>) {
    let mut from = stdin().lock();
    while let Ok(m) = ipc::read(&mut from) {
        let m = match m.split_first() {
            Some((&kind::TEXT, b)) => serde_json::from_slice(b).ok().map(Msg::Order),
            Some((&kind::INPUT, b)) => match dch_proto::decode(&mut b.to_vec()).ok().flatten() {
                Some(Body::Input(e)) => e.input.map(Msg::Input),
                _ => None,
            },
            _ => None,
        };
        // Un mensaje que no se entiende es un fallo interno: mejor cerrar que adivinar.
        let Some(m) = m else { break };
        if tx.send(m).is_err() {
            return;
        }
    }
    let _ = tx.send(Msg::Closed);
}

/// Mouse y teclado, siempre en el escritorio que recibe la entrada.
fn hands(rx: &Receiver<Hand>, protected: bool) {
    let mut i = Injector::default();
    while let Ok(h) = rx.recv() {
        if protected {
            dch_media::follow_input_desktop();
        }
        match h {
            Hand::Move(x, y, a) => i.move_to(x.into(), y.into(), flat(a)),
            Hand::Apply(e, a) => i.apply(&e, flat(a)),
            Hand::Release => i.release_all(),
        }
    }
}

fn video(mut rx: tokio::sync::mpsc::Receiver<ScreenEvent>, out: &Out) {
    while let Some(e) = rx.blocking_recv() {
        let m = match e {
            ScreenEvent::Pointer { x, y, visible } => {
                let [a, b] = x.to_le_bytes();
                let [c, d] = y.to_le_bytes();
                ipc::frame(kind::POINTER, &[a, b, c, d, visible as u8])
            }
            ScreenEvent::Frame {
                seq,
                key,
                width,
                height,
                data,
                ..
            } => media(&Media::Frame {
                seq,
                key,
                width,
                height,
                data,
            }),
            ScreenEvent::Cursor(c) => media(&Media::Cursor(c)),
            ScreenEvent::Unavailable(i) => media(&Media::Unavailable(i)),
        };
        if out.send(m).is_err() {
            return;
        }
    }
}
fn media(m: &Media) -> Vec<u8> {
    ipc::frame(kind::MEDIA, &m.encode())
}

struct State {
    protected: bool,
    out: Out,
    text: Option<BarText>,
    bar: Option<Bar>,
    /// Escritorio de la barra.
    desk: Option<String>,
    /// Cuándo dejó de verse la barra.
    lost: Option<Instant>,
    capture: Option<ScreenCapture>,
    chosen: Option<String>,
    told_area: Option<Area>,
    screens: Vec<(String, i32, i32, i32, i32, bool)>,
    looked: Option<Instant>,
}

impl State {
    fn area(&self) -> Option<Area> {
        self.capture.as_ref().and_then(|c| c.area.get())
    }

    /// La barra sigue al usuario entre escritorios; la imagen solo existe detrás de ella.
    fn tend(&mut self) {
        let Some(text) = self.text.clone() else {
            return;
        };
        // Sin privilegios, el escritorio protegido no se puede ni nombrar: la barra se queda.
        let desk = dch_media::input_desktop();
        let moved = self.protected && desk.is_some() && desk != self.desk;
        if moved || !self.bar.as_ref().is_some_and(Bar::alive) {
            self.bar = None;
            let out = self.out.clone();
            let pressed = move |p| {
                let m = match p {
                    Pressed::End => FromScreen::End,
                    Pressed::Pause(on) => FromScreen::Pause(on),
                };
                say(&out, &m)
            };
            match Bar::open(text, pressed) {
                Ok(b) => (self.bar, self.desk) = (Some(b), desk),
                Err(e) => tracing::error!("no se pudo mostrar la barra: {e}"),
            }
        }
        if self.bar.is_some() {
            self.lost = None;
            if self.capture.is_none() {
                self.start();
            }
        } else if self.lost.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(1)
            && self.capture.take().is_some()
        {
            let _ = self
                .out
                .send(media(&Media::Unavailable(ScreenIssue::Failed)));
        }
    }

    fn start(&mut self) {
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let options = CaptureOptions {
            protected: self.protected,
            ..CaptureOptions::default()
        };
        match ScreenCapture::start(options, tx) {
            Ok(c) => {
                c.choice.set(self.chosen.clone());
                self.capture = Some(c);
                let out = self.out.clone();
                thread::spawn(move || video(rx, &out));
            }
            Err(e) => tracing::error!("no se pudo capturar: {e}"),
        }
    }

    fn report(&mut self) {
        let area = self.area();
        if area != self.told_area {
            self.told_area = area;
            say(&self.out, &FromScreen::Area(area.map(flat)));
        }
        if self
            .looked
            .is_some_and(|t| t.elapsed() < Duration::from_millis(900))
        {
            return;
        }
        self.looked = Some(Instant::now());
        let now: Vec<_> = dch_media::screens()
            .into_iter()
            .map(|s| {
                let (l, t, w, h) = flat(s.area);
                (s.name, l, t, w, h, s.primary)
            })
            .collect();
        if now != self.screens {
            self.screens.clone_from(&now);
            say(&self.out, &FromScreen::Screens(now));
        }
        if let Some(c) = &self.capture {
            let chosen = c.choice.get();
            if chosen != self.chosen {
                self.chosen.clone_from(&chosen);
                say(&self.out, &FromScreen::Selected(chosen));
            }
        }
    }
}

pub fn run(protected: bool) -> Res<()> {
    crate::win::real_pixels();
    let (out, lines) = channel::<Vec<u8>>();
    thread::spawn(move || {
        let mut to = stdout().lock();
        while let Ok(m) = lines.recv() {
            if to.write_all(&m).and_then(|()| to.flush()).is_err() {
                return;
            }
        }
    });
    let (tx, rx) = channel();
    thread::spawn(move || read_orders(&tx));
    let (hand, orders) = channel();
    let task: JoinHandle<()> = thread::spawn(move || hands(&orders, protected));
    let mut s = State {
        protected,
        out,
        text: None,
        bar: None,
        desk: None,
        lost: None,
        capture: None,
        chosen: None,
        told_area: None,
        screens: vec![],
        looked: None,
    };
    let mut tended = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Msg::Closed) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Msg::Input(i)) => {
                let _ = match (i, s.area()) {
                    (Input::ReleaseAll(_), _) | (_, None) => hand.send(Hand::Release),
                    (i, Some(a)) => hand.send(Hand::Apply(i, a)),
                };
            }
            Ok(Msg::Order(o)) => match o {
                ToScreen::Bar(t) => {
                    if let Some(b) = &s.bar {
                        b.set(t.clone())
                    }
                    let first = s.text.replace(t).is_none();
                    if first {
                        s.tend()
                    }
                }
                ToScreen::Select(n) => {
                    s.chosen.clone_from(&n);
                    if let Some(c) = &s.capture {
                        c.choice.set(n)
                    }
                }
                ToScreen::Ack(n) => {
                    if let Some(c) = &s.capture {
                        c.pace.ack(n);
                    }
                }
                ToScreen::Key => {
                    if let Some(c) = &s.capture {
                        c.pace.request_key()
                    }
                }
                ToScreen::Rtt(us) => {
                    if let Some(c) = &s.capture {
                        c.pace.set_rtt(Duration::from_micros(us.into()), 60)
                    }
                }
                ToScreen::Move(x, y) => {
                    if let Some(a) = s.area() {
                        let _ = hand.send(Hand::Move(x, y, a));
                    }
                }
            },
        }
        if tended.elapsed() >= Duration::from_millis(100) {
            tended = Instant::now();
            s.tend();
            s.report();
        }
    }
    s.capture = None;
    // Espera a que se suelten las teclas y botones que quedaran pulsados.
    drop(hand);
    let _ = task.join();
    Ok(())
}
