//! Escritorio de Windows que recibe la entrada: el del usuario o el protegido (avisos de
//! administrador, bloqueo e inicio de sesión). Solo SYSTEM puede abrir el protegido.
use std::cell::RefCell;

use windows::{
    Win32::{Foundation::HANDLE, System::StationsAndDesktops::*},
    core::Free,
};

struct Desk(HDESK, String);
impl Desk {
    fn open() -> Option<Self> {
        // SAFETY: el búfer es local y su tamaño, el real; el identificador se cierra en `Drop`.
        unsafe {
            let access = DESKTOP_ACCESS_FLAGS(0x1000_0000); // GENERIC_ALL
            let h = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, access).ok()?;
            let mut desk = Self(h, String::new());
            let mut name = [0u16; 64];
            GetUserObjectInformationW(
                HANDLE(h.0),
                UOI_NAME,
                Some(name.as_mut_ptr().cast()),
                size_of_val(&name) as u32,
                None,
            )
            .ok()?;
            desk.1 = super::screens::text(&name);
            Some(desk)
        }
    }
}
impl Drop for Desk {
    fn drop(&mut self) {
        // SAFETY: identificador propio, cerrado una sola vez.
        unsafe { self.0.free() }
    }
}
thread_local! {
    static CURRENT: RefCell<Option<Desk>> = const { RefCell::new(None) };
}

/// Nombre del escritorio que recibe la entrada. `None` si este proceso no puede abrirlo.
pub fn input_desktop() -> Option<String> {
    Desk::open().map(|d| d.1.clone())
}

/// Lleva este hilo al escritorio que recibe la entrada. El hilo no puede tener ventanas.
pub fn follow_input_desktop() -> Option<String> {
    let new = Desk::open()?;
    CURRENT.with_borrow_mut(|c| {
        if c.as_ref().is_none_or(|d| d.1 != new.1) {
            // SAFETY: el identificador vive en `CURRENT` mientras el hilo lo use.
            unsafe { SetThreadDesktop(new.0) }.ok()?;
            *c = Some(new);
        }
        c.as_ref().map(|d| d.1.clone())
    })
}
