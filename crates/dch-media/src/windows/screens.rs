//! Monitores conectados.
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::HiDpi::*};

use crate::{Area, ScreenInfo};

pub fn text(raw: &[u16]) -> String {
    let end = raw.iter().position(|c| *c == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(raw.get(..end).unwrap_or_default())
}

unsafe extern "system" fn add(
    m: HMONITOR,
    _: HDC,
    _: *mut RECT,
    out: LPARAM,
) -> windows::core::BOOL {
    let mut i = MONITORINFOEXW::default();
    i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `out` es el vector de `screens`, vivo durante toda la enumeración, y la estructura
    // declara su tamaño real.
    unsafe {
        if GetMonitorInfoW(m, (&raw mut i).cast()).as_bool() {
            let r = i.monitorInfo.rcMonitor;
            (*(out.0 as *mut Vec<ScreenInfo>)).push(ScreenInfo {
                name: text(&i.szDevice),
                area: Area {
                    left: r.left,
                    top: r.top,
                    width: r.right - r.left,
                    height: r.bottom - r.top,
                },
                primary: i.monitorInfo.dwFlags & 1 != 0,
            });
        }
    }
    true.into()
}

/// De izquierda a derecha y de arriba abajo, en píxeles reales.
pub fn screens() -> Vec<ScreenInfo> {
    let mut v: Vec<ScreenInfo> = vec![];
    // SAFETY: la función de retorno solo usa `v` mientras dura la llamada; el contexto de escala
    // se restaura.
    unsafe {
        let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut v as isize));
        SetThreadDpiAwarenessContext(old);
    }
    v.sort_by_key(|s| (s.area.left, s.area.top));
    v
}
