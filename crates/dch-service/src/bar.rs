//! Barra roja de sesión activa, dibujada por el propio proceso de pantalla: así también se ve en
//! el bloqueo, en los avisos de administrador y antes de que el usuario abra la aplicación.
#![allow(unsafe_code)]
use std::{
    cell::RefCell,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc::{Sender, channel},
    },
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{Free, HSTRING, PCWSTR, w},
};

use crate::{ipc::BarText, lock};

const RED: COLORREF = COLORREF(0x2a_2a_a5);
const PAUSED: COLORREF = COLORREF(0x12_4a_5a);
const CLASS: PCWSTR = w!("DCHRemoteBarra");
const REFRESH: u32 = WM_APP + 1;
const PAUSE: usize = 1;
const END: usize = 2;
const WIDTH: i32 = 620;
const HEIGHT: i32 = 44;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressed {
    End,
    /// Pausar o reanudar.
    Pause(bool),
}

struct Shared {
    text: Mutex<BarText>,
    seen: Mutex<Instant>,
    closed: AtomicBool,
    /// Pedidos a la ventana. No basta con mensajes: no llegan a otro escritorio de Windows.
    quit: AtomicBool,
    dirty: AtomicBool,
}
struct Window {
    shared: Arc<Shared>,
    out: Box<dyn Fn(Pressed)>,
    pause: HWND,
    font: HFONT,
    brush: (HBRUSH, HBRUSH),
}
thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

pub struct Bar {
    window: isize,
    shared: Arc<Shared>,
}

impl Bar {
    /// La abre en el escritorio que recibe la entrada ahora mismo.
    pub fn open(text: BarText, out: impl Fn(Pressed) + Send + 'static) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            text: Mutex::new(text),
            seen: Mutex::new(Instant::now()),
            closed: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
        });
        let (tx, rx) = channel();
        let s = shared.clone();
        std::thread::Builder::new()
            .name("dch-barra".into())
            .spawn(move || run(s, Box::new(out), &tx))?;
        let window = rx.recv().map_err(io::Error::other)??;
        Ok(Self { window, shared })
    }
    fn hwnd(&self) -> HWND {
        HWND(self.window as *mut _)
    }
    pub fn set(&self, t: BarText) {
        *lock(&self.shared.text) = t;
        self.shared.dirty.store(true, SeqCst);
        // SAFETY: mensaje sin punteros; si la ventana ya no existe, falla sin más.
        let _ = unsafe { PostMessageW(Some(self.hwnd()), REFRESH, WPARAM(0), LPARAM(0)) };
    }
    /// Se ve y responde.
    pub fn alive(&self) -> bool {
        // `seen` solo avanza mientras la ventana está visible.
        !self.shared.closed.load(SeqCst)
            && lock(&self.shared.seen).elapsed() < Duration::from_secs(2)
    }
}
impl Drop for Bar {
    fn drop(&mut self) {
        self.shared.quit.store(true, SeqCst);
        // SAFETY: mensaje sin punteros.
        let _ = unsafe { PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

fn run(shared: Arc<Shared>, out: Box<dyn Fn(Pressed)>, ready: &Sender<io::Result<isize>>) {
    dch_media::follow_input_desktop();
    // SAFETY: ventana, fuente y pinceles se crean, usan y destruyen en este hilo.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        match open(shared.clone(), out) {
            Ok(h) => {
                let _ = ready.send(Ok(h.0 as isize));
            }
            Err(e) => {
                let _ = ready.send(Err(e.into()));
                return;
            }
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if let Some(mut w) = WINDOW.take() {
            w.font.free();
            w.brush.0.free();
            w.brush.1.free();
        }
    }
    shared.closed.store(true, SeqCst);
}

unsafe fn open(shared: Arc<Shared>, out: Box<dyn Fn(Pressed)>) -> windows::core::Result<HWND> {
    // SAFETY: llamadas con textos constantes y estructuras locales.
    unsafe {
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(procedure),
            hInstance: module,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        // Al abrir la segunda ya está registrada.
        RegisterClassExW(&class);
        let dpi = GetDpiForSystem() as i32;
        let px = |v: i32| v * dpi / 96;
        let (width, height) = (px(WIDTH), px(HEIGHT));
        let left = (GetSystemMetrics(SM_CXSCREEN) - width) / 2;
        let bar = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_CONTROLPARENT,
            CLASS,
            w!("DCH Remote: sesión activa"),
            WS_POPUP | WS_CLIPCHILDREN,
            left,
            0,
            width,
            height,
            None,
            None,
            Some(module),
            None,
        )?;
        let button = |id: usize, x: i32, text: PCWSTR| {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                text,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                px(x),
                px(7),
                px(96),
                px(30),
                Some(bar),
                Some(HMENU(id as *mut _)),
                Some(module),
                None,
            )
        };
        let pause = button(PAUSE, WIDTH - 212, w!("Pausar"))?;
        let end = button(END, WIDTH - 106, w!("Finalizar"))?;
        let font = CreateFontW(
            -px(13),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        for b in [pause, end] {
            SendMessageW(
                b,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
        WINDOW.set(Some(Window {
            shared,
            out,
            pause,
            font,
            brush: (CreateSolidBrush(RED), CreateSolidBrush(PAUSED)),
        }));
        SetTimer(Some(bar), 1, 200, None);
        refresh(bar);
        let _ = ShowWindow(bar, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(bar);
        Ok(bar)
    }
}

fn state() -> Option<BarText> {
    WINDOW.with_borrow(|w| w.as_ref().map(|w| lock(&w.shared.text).clone()))
}

unsafe fn refresh(bar: HWND) {
    let Some(t) = state() else { return };
    let pause = WINDOW.with_borrow(|w| w.as_ref().map(|w| w.pause));
    // SAFETY: ventanas de este hilo.
    unsafe {
        if let Some(p) = pause {
            let _ = SetWindowTextW(
                p,
                if t.paused {
                    w!("Reanudar")
                } else {
                    w!("Pausar")
                },
            );
            let _ = ShowWindow(p, if t.pausable { SW_SHOWNA } else { SW_HIDE });
        }
        // Es lo que leen los lectores de pantalla.
        let _ = SetWindowTextW(bar, &HSTRING::from(format!("DCH Remote: {}", t.text)));
        let _ = InvalidateRect(Some(bar), None, true);
    }
}

unsafe fn paint(bar: HWND) {
    let Some(t) = state() else { return };
    let tools = WINDOW.with_borrow(|w| w.as_ref().map(|w| (w.font, w.brush)));
    let Some((font, brush)) = tools else { return };
    // SAFETY: pintado emparejado con su cierre; texto y rectángulos locales.
    unsafe {
        let mut p = PAINTSTRUCT::default();
        let dc = BeginPaint(bar, &mut p);
        let mut r = RECT::default();
        let _ = GetClientRect(bar, &mut r);
        FillRect(dc, &r, if t.paused { brush.1 } else { brush.0 });
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0xff_ff_ff));
        let unit = r.bottom / 4;
        r.left = unit;
        // Hasta el primer botón visible.
        let buttons = if t.pausable { 220 } else { 114 };
        r.right -= r.right * buttons / WIDTH;
        let mut text: Vec<u16> = t.text.encode_utf16().collect();
        let format = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
        DrawTextW(dc, &mut text, &mut r, format);
        SelectObject(dc, old);
        let _ = EndPaint(bar, &p);
    }
}

unsafe extern "system" fn procedure(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: Windows llama aquí con la ventana de este hilo.
    unsafe {
        match m {
            WM_PAINT => paint(h),
            REFRESH => refresh(h),
            WM_TIMER => {
                let shared = WINDOW.with_borrow(|w| w.as_ref().map(|w| w.shared.clone()));
                let Some(s) = shared else { return LRESULT(0) };
                if s.quit.load(SeqCst) {
                    let _ = DestroyWindow(h);
                    return LRESULT(0);
                }
                if IsWindowVisible(h).as_bool() {
                    *lock(&s.seen) = Instant::now()
                }
                if s.dirty.swap(false, SeqCst) {
                    refresh(h)
                }
                // Siempre encima, aunque otra ventana también lo pida.
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            }
            WM_COMMAND => {
                let paused = state().is_some_and(|t| t.paused);
                WINDOW.with_borrow(|win| {
                    let Some(win) = win else { return };
                    match w.0 & 0xffff {
                        PAUSE => (win.out)(Pressed::Pause(!paused)),
                        END => (win.out)(Pressed::End),
                        _ => {}
                    }
                });
            }
            // Se arrastra desde cualquier punto que no sea un botón.
            WM_NCHITTEST => return LRESULT(HTCAPTION as isize),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w, l),
        }
    }
    LRESULT(0)
}
