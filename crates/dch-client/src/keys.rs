//! Teclas físicas: del nombre estándar (`KeyboardEvent.code`) al código de exploración.
//!
//! Se envía la posición de la tecla, no el carácter: manda la distribución del otro equipo.

/// (código, extendida). `None` si no se puede enviar.
pub fn scan_code(code: &str) -> Option<(u32, bool)> {
    const ROWS: [(u32, &[&str]); 12] = [
        (0x01, &["Escape"]),
        (
            0x02,
            &[
                "Digit1",
                "Digit2",
                "Digit3",
                "Digit4",
                "Digit5",
                "Digit6",
                "Digit7",
                "Digit8",
                "Digit9",
                "Digit0",
                "Minus",
                "Equal",
                "Backspace",
                "Tab",
            ],
        ),
        (
            0x10,
            &[
                "KeyQ",
                "KeyW",
                "KeyE",
                "KeyR",
                "KeyT",
                "KeyY",
                "KeyU",
                "KeyI",
                "KeyO",
                "KeyP",
                "BracketLeft",
                "BracketRight",
                "Enter",
                "ControlLeft",
            ],
        ),
        (
            0x1E,
            &[
                "KeyA",
                "KeyS",
                "KeyD",
                "KeyF",
                "KeyG",
                "KeyH",
                "KeyJ",
                "KeyK",
                "KeyL",
                "Semicolon",
                "Quote",
                "Backquote",
                "ShiftLeft",
                "Backslash",
            ],
        ),
        (
            0x2C,
            &[
                "KeyZ",
                "KeyX",
                "KeyC",
                "KeyV",
                "KeyB",
                "KeyN",
                "KeyM",
                "Comma",
                "Period",
                "Slash",
                "ShiftRight",
                "NumpadMultiply",
                "AltLeft",
                "Space",
                "CapsLock",
            ],
        ),
        (
            0x3B,
            &["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10"],
        ),
        (
            0x45,
            &[
                "NumLock",
                "ScrollLock",
                "Numpad7",
                "Numpad8",
                "Numpad9",
                "NumpadSubtract",
                "Numpad4",
                "Numpad5",
                "Numpad6",
                "NumpadAdd",
                "Numpad1",
                "Numpad2",
                "Numpad3",
                "Numpad0",
                "NumpadDecimal",
            ],
        ),
        (0x56, &["IntlBackslash", "F11", "F12"]),
        (
            0x64,
            &[
                "F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23",
            ],
        ),
        (0x73, &["IntlRo"]),
        (0x76, &["F24"]),
        (0x7D, &["IntlYen"]),
    ];
    const EXTENDED: [(&str, u32); 18] = [
        ("NumpadEnter", 0x1C),
        ("ControlRight", 0x1D),
        ("NumpadDivide", 0x35),
        ("PrintScreen", 0x37),
        ("AltRight", 0x38),
        ("Home", 0x47),
        ("ArrowUp", 0x48),
        ("PageUp", 0x49),
        ("ArrowLeft", 0x4B),
        ("ArrowRight", 0x4D),
        ("End", 0x4F),
        ("ArrowDown", 0x50),
        ("PageDown", 0x51),
        ("Insert", 0x52),
        ("Delete", 0x53),
        ("MetaLeft", 0x5B),
        ("MetaRight", 0x5C),
        ("ContextMenu", 0x5D),
    ];
    if let Some((_, s)) = EXTENDED.iter().find(|(n, _)| *n == code) {
        return Some((*s, true));
    }
    ROWS.iter().find_map(|(first, names)| {
        let i = names.iter().position(|n| *n == code)?;
        Some((first + i as u32, false))
    })
}
