//! Teclado completo para el visor: también Alt+Tab, la tecla Windows y lo que Windows se queda.
//!
//! Solo actúa mientras la ventana indicada está en primer plano. Nada se guarda ni se registra:
//! cada tecla va al canal y se olvida. Ctrl+Alt+Supr siempre queda en este equipo.
#![allow(unsafe_code)]
use std::{cell::RefCell, io, sync::mpsc, thread::JoinHandle};

use tokio::sync::mpsc::UnboundedSender;
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

use crate::MARK;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawKey {
    pub scan: u32,
    pub extended: bool,
    pub down: bool,
}

struct State {
    window: isize,
    out: UnboundedSender<RawKey>,
    /// Teclas pulsadas que se quitaron a Windows: su final también se quita.
    held: Vec<(u32, bool)>,
}
thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Captura mientras exista.
pub struct KeyCapture {
    thread: u32,
    task: Option<JoinHandle<()>>,
}

impl KeyCapture {
    /// `window` es el HWND de la ventana que debe estar en primer plano.
    pub fn start(window: isize, out: UnboundedSender<RawKey>) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let task = std::thread::Builder::new()
            .name("dch-teclado".into())
            .spawn(move || run(window, out, &tx))?;
        let thread = rx.recv().map_err(io::Error::other)??;
        Ok(Self {
            thread,
            task: Some(task),
        })
    }
}
impl Drop for KeyCapture {
    fn drop(&mut self) {
        // SAFETY: solo envía un mensaje a un hilo propio, cuya cola ya existe.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(t) = self.task.take() {
            let _ = t.join();
        }
    }
}

fn run(window: isize, out: UnboundedSender<RawKey>, ready: &mpsc::Sender<io::Result<u32>>) {
    STATE.set(Some(State {
        window,
        out,
        held: vec![],
    }));
    let mut m = MSG::default();
    // SAFETY: el gancho se instala, se atiende y se retira en este mismo hilo.
    unsafe {
        // Crea la cola de mensajes antes de avisar de que existe.
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        let module = GetModuleHandleW(None).unwrap_or_default();
        let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), Some(module.into()), 0) {
            Ok(h) => h,
            Err(e) => {
                let _ = ready.send(Err(e.into()));
                return;
            }
        };
        let _ = ready.send(Ok(GetCurrentThreadId()));
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {}
        let _ = UnhookWindowsHookEx(hook);
    }
}

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: con HC_ACTION, Windows garantiza que `l` apunta a esta estructura.
        let k = unsafe { *(l.0 as *const KBDLLHOOKSTRUCT) };
        // SAFETY: consulta sin parámetros.
        let front = unsafe { GetForegroundWindow() }.0 as isize;
        let taken = STATE.with_borrow_mut(|s| s.as_mut().is_some_and(|s| s.take(&k, front)));
        if taken {
            return LRESULT(1);
        }
    }
    // SAFETY: se pasa intacto lo recibido.
    unsafe { CallNextHookEx(None, code, w, l) }
}

impl State {
    /// Decide si la tecla es para el otro equipo.
    fn take(&mut self, k: &KBDLLHOOKSTRUCT, front: isize) -> bool {
        // Lo que inyecta este programa no se vuelve a enviar.
        if k.dwExtraInfo == MARK {
            return false;
        }
        let down = !k.flags.contains(LLKHF_UP);
        // AltGr llega con un Ctrl inventado; el otro equipo creará el suyo si le corresponde.
        if k.scanCode > 0xff {
            return front == self.window;
        }
        let extended = match VIRTUAL_KEY(k.vkCode as u16) {
            // Windows las marca al revés de como hay que enviarlas.
            VK_RSHIFT | VK_NUMLOCK => false,
            // No tiene un código propio que se pueda enviar.
            VK_PAUSE => return false,
            _ => k.flags.contains(LLKHF_EXTENDED),
        };
        self.press(front, down, (k.scanCode, extended))
    }

    fn press(&mut self, front: isize, down: bool, key: (u32, bool)) -> bool {
        let held = self.held.iter().position(|h| *h == key);
        match (down, held) {
            (true, None) if front == self.window => self.held.push(key),
            (true, Some(_)) if front == self.window => {}
            (false, Some(i)) => {
                self.held.swap_remove(i);
            }
            _ => return false,
        }
        let (scan, extended) = key;
        let raw = RawKey {
            scan,
            extended,
            down,
        };
        self.out.send(raw).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    fn state() -> (State, UnboundedReceiver<RawKey>) {
        let (out, rx) = unbounded_channel();
        let s = State {
            window: 7,
            out,
            held: vec![],
        };
        (s, rx)
    }
    fn key(vk: VIRTUAL_KEY, scan: u32, flags: KBDLLHOOKSTRUCT_FLAGS) -> KBDLLHOOKSTRUCT {
        KBDLLHOOKSTRUCT {
            vkCode: vk.0 as u32,
            scanCode: scan,
            flags,
            ..Default::default()
        }
    }
    const NO: KBDLLHOOKSTRUCT_FLAGS = KBDLLHOOKSTRUCT_FLAGS(0);

    #[test]
    fn solo_con_el_visor_delante() {
        let (mut s, mut rx) = state();
        assert!(!s.take(&key(VK_TAB, 15, NO), 1));
        assert!(s.take(&key(VK_LWIN, 0x5b, LLKHF_EXTENDED), 7));
        // Se soltó tras cambiar de ventana: el otro equipo también debe saberlo.
        assert!(s.take(&key(VK_LWIN, 0x5b, LLKHF_EXTENDED | LLKHF_UP), 1));
        // El final de una tecla que empezó en otra ventana le pertenece a ella.
        assert!(!s.take(&key(VK_TAB, 15, LLKHF_UP), 7));
        let mut raw = |down| {
            let want = RawKey {
                scan: 0x5b,
                extended: true,
                down,
            };
            assert_eq!(rx.try_recv(), Ok(want));
        };
        raw(true);
        raw(false);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn no_recoge_lo_inyectado_por_este_programa() {
        let (mut s, mut rx) = state();
        let k = KBDLLHOOKSTRUCT {
            dwExtraInfo: MARK,
            ..key(VK_TAB, 15, NO)
        };
        assert!(!s.take(&k, 7) && rx.try_recv().is_err());
    }
    #[test]
    fn rarezas_de_windows() {
        let (mut s, mut rx) = state();
        assert!(
            s.take(&key(VK_LCONTROL, 0x21d, NO), 7),
            "Ctrl inventado por AltGr"
        );
        assert!(rx.try_recv().is_err());
        s.take(&key(VK_RSHIFT, 0x36, LLKHF_EXTENDED), 7);
        assert_eq!(
            rx.try_recv().map(|k| (k.scan, k.extended)),
            Ok((0x36, false))
        );
    }
}
