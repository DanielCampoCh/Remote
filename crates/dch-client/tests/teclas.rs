//! Compara la tabla con la de Windows, sin pulsar ninguna tecla.
#![cfg(windows)]
#![allow(unsafe_code, clippy::unwrap_used, clippy::panic)]
use dch_client::keys::scan_code;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[test]
fn coincide_con_windows() {
    // Letras y signos dependen de la distribución; estas teclas, no.
    let mut cases: Vec<(String, u16)> = (1..=24).map(|n| (format!("F{n}"), 0x6F + n)).collect();
    for (code, vk) in [
        ("Escape", VK_ESCAPE),
        ("Backspace", VK_BACK),
        ("Tab", VK_TAB),
        ("Enter", VK_RETURN),
        ("Space", VK_SPACE),
        ("ControlLeft", VK_LCONTROL),
        ("ControlRight", VK_RCONTROL),
        ("ShiftLeft", VK_LSHIFT),
        ("ShiftRight", VK_RSHIFT),
        ("AltLeft", VK_LMENU),
        ("AltRight", VK_RMENU),
        ("MetaLeft", VK_LWIN),
        ("MetaRight", VK_RWIN),
        ("ContextMenu", VK_APPS),
        ("CapsLock", VK_CAPITAL),
        ("NumLock", VK_NUMLOCK),
        ("ScrollLock", VK_SCROLL),
        ("PrintScreen", VK_SNAPSHOT),
        ("NumpadMultiply", VK_MULTIPLY),
        ("NumpadDivide", VK_DIVIDE),
        ("NumpadAdd", VK_ADD),
        ("NumpadSubtract", VK_SUBTRACT),
        ("NumpadEnter", VK_RETURN),
        ("Home", VK_HOME),
        ("End", VK_END),
        ("PageUp", VK_PRIOR),
        ("PageDown", VK_NEXT),
        ("Insert", VK_INSERT),
        ("Delete", VK_DELETE),
        ("ArrowUp", VK_UP),
        ("ArrowDown", VK_DOWN),
        ("ArrowLeft", VK_LEFT),
        ("ArrowRight", VK_RIGHT),
    ] {
        cases.push((code.into(), vk.0))
    }
    let mut wrong = vec![];
    for (code, vk) in cases {
        let (scan, ext) = scan_code(&code).unwrap_or_else(|| panic!("falta {code}"));
        let sc = scan | if ext { 0xE000 } else { 0 };
        // SAFETY: consulta sin punteros.
        let got = unsafe { MapVirtualKeyW(sc, MAPVK_VSC_TO_VK_EX) } as u16;
        if got != vk {
            wrong.push(format!("{code}: {got:#x} en vez de {vk:#x}"))
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn cada_posicion_es_unica() {
    let names = "KeyA KeyB KeyC KeyD KeyE KeyF KeyG KeyH KeyI KeyJ KeyK KeyL KeyM KeyN KeyO KeyP KeyQ KeyR KeyS KeyT KeyU KeyV KeyW KeyX KeyY KeyZ Digit0 Digit1 Digit9 Minus Equal BracketLeft BracketRight Semicolon Quote Backquote Backslash Comma Period Slash IntlBackslash Numpad0 Numpad5 Numpad9 NumpadDecimal";
    let all: Vec<_> = names.split(' ').map(|n| scan_code(n).unwrap()).collect();
    let set: std::collections::HashSet<_> = all.iter().collect();
    assert_eq!(set.len(), all.len());
    // Referencias fijas del juego de códigos 1.
    for (code, scan) in [
        ("KeyA", 0x1E),
        ("KeyZ", 0x2C),
        ("Digit0", 0x0B),
        ("Slash", 0x35),
        ("Numpad5", 0x4C),
    ] {
        assert_eq!(scan_code(code), Some((scan, false)));
    }
    assert_eq!(scan_code("Pause"), None);
}
