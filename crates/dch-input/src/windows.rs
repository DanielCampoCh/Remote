//! `SendInput`. Único módulo con `unsafe` del crate.
#![allow(unsafe_code)]
use std::collections::BTreeSet;

use dch_proto::{Button, Input, Key, Wheel};
use windows::Win32::UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

use crate::{MARK, absolute, pixel};

/// Monitor de destino: (izquierda, arriba, ancho, alto).
pub type Rect = (i32, i32, i32, i32);

/// Recuerda lo que mantiene pulsado para poder soltarlo siempre, también al destruirse.
#[derive(Default)]
pub struct Injector {
    keys: BTreeSet<(u16, bool)>,
    buttons: BTreeSet<u32>,
}

fn metric(i: SYSTEM_METRICS_INDEX) -> i32 {
    // SAFETY: consulta sin punteros.
    unsafe { GetSystemMetrics(i) }
}

/// Coordenadas en píxeles reales, sea cual sea la configuración del proceso.
fn physical<T>(f: impl FnOnce() -> T) -> T {
    // SAFETY: cambia y restaura el contexto de este hilo.
    unsafe {
        let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let r = f();
        SetThreadDpiAwarenessContext(old);
        r
    }
}

fn send(inputs: &[INPUT]) {
    // SAFETY: estructuras completas y tamaño correcto.
    // Durante un escritorio seguro Windows la rechaza; no hay nada que reparar.
    let _ = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32, at: Option<(i32, i32)>) -> INPUT {
    let (dx, dy) = at.unwrap_or_default();
    let place = if at.is_some() {
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK
    } else {
        MOUSE_EVENT_FLAGS(0)
    };
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags | place,
                dwExtraInfo: MARK,
                ..Default::default()
            },
        },
    }
}

fn key(scan: u16, extended: bool, down: bool) -> INPUT {
    let mut f = KEYEVENTF_SCANCODE;
    if extended {
        f |= KEYEVENTF_EXTENDEDKEY
    }
    if !down {
        f |= KEYEVENTF_KEYUP
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wScan: scan,
                dwFlags: f,
                dwExtraInfo: MARK,
                ..Default::default()
            },
        },
    }
}

fn target(x: u32, y: u32, r: Rect) -> (i32, i32) {
    let (vx, vw) = (metric(SM_XVIRTUALSCREEN), metric(SM_CXVIRTUALSCREEN));
    let (vy, vh) = (metric(SM_YVIRTUALSCREEN), metric(SM_CYVIRTUALSCREEN));
    (
        absolute(pixel(x, r.0, r.2), vx, vw),
        absolute(pixel(y, r.1, r.3), vy, vh),
    )
}

fn button_input(b: u32, down: bool, at: Option<(i32, i32)>) -> Option<INPUT> {
    // `SendInput` habla de botones físicos: si el usuario los tiene invertidos, se compensa.
    let b = match b {
        0 | 1 if metric(SM_SWAPBUTTON) != 0 => 1 - b,
        b => b,
    };
    let (flag, data) = match (b, down) {
        (0, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (0, false) => (MOUSEEVENTF_LEFTUP, 0),
        (1, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (1, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (2, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (2, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (3 | 4, true) => (MOUSEEVENTF_XDOWN, b as i32 - 2),
        (3 | 4, false) => (MOUSEEVENTF_XUP, b as i32 - 2),
        _ => return None,
    };
    Some(mouse(flag, data, at))
}

impl Injector {
    pub fn move_to(&mut self, x: u32, y: u32, r: Rect) {
        physical(|| send(&[mouse(MOUSEEVENTF_MOVE, 0, Some(target(x, y, r)))]))
    }

    pub fn apply(&mut self, i: &Input, r: Rect) {
        match *i {
            Input::Key(Key {
                scan,
                extended,
                down,
            }) => {
                // Los códigos del juego 1 ocupan 7 bits; lo demás no es una tecla.
                let Some(scan) = u16::try_from(scan).ok().filter(|s| (1..=0x7F).contains(s)) else {
                    return;
                };
                if down {
                    self.keys.insert((scan, extended));
                } else if !self.keys.remove(&(scan, extended)) {
                    // No soltar algo que mantiene pulsado el usuario local.
                    return;
                }
                send(&[key(scan, extended, down)]);
            }
            Input::Button(Button {
                button, down, x, y, ..
            }) => physical(|| {
                let Some(input) = button_input(button, down, Some(target(x, y, r))) else {
                    return;
                };
                if down {
                    self.buttons.insert(button);
                } else if !self.buttons.remove(&button) {
                    return;
                }
                send(&[input]);
            }),
            Input::Wheel(Wheel { dx, dy, x, y, .. }) => physical(|| {
                let at = Some(target(x, y, r));
                let limit = |v: i32| v.clamp(-1200, 1200);
                if dy != 0 {
                    send(&[mouse(MOUSEEVENTF_WHEEL, limit(dy), at)]);
                }
                if dx != 0 {
                    send(&[mouse(MOUSEEVENTF_HWHEEL, limit(dx), at)]);
                }
            }),
            Input::ReleaseAll(_) => self.release_all(),
        }
    }

    pub fn release_all(&mut self) {
        let keys = std::mem::take(&mut self.keys);
        let buttons = std::mem::take(&mut self.buttons);
        let up: Vec<INPUT> = keys
            .into_iter()
            .map(|(s, e)| key(s, e, false))
            .chain(
                buttons
                    .into_iter()
                    .filter_map(|b| button_input(b, false, None)),
            )
            .collect();
        if !up.is_empty() {
            send(&up)
        }
    }
}
impl Drop for Injector {
    fn drop(&mut self) {
        self.release_all()
    }
}
