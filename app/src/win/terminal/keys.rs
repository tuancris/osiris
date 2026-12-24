//! What the keyboard and the mouse send to the shell.

use super::screen::Screen;
use crate::win::input::Mods;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Whether the terminal takes this key before the IDE's own shortcuts ("Override IDE shortcuts").
/// Keys of the actions IDEA leaves to the IDE there (tool windows, Search, Settings…) stay out.
pub fn claims(vk: u16, m: &Mods, debugging: bool) -> bool {
    let key = VIRTUAL_KEY(vk);
    let letter = (VK_A.0..=VK_Z.0).contains(&vk);
    match (m.ctrl, m.alt, m.shift) {
        (false, false, false) if key == VK_ESCAPE => true,
        _ if !crate::state::options().terminal.override_ide_shortcuts => m.ctrl && !m.alt && matches!(key, VK_C | VK_V | VK_F | VK_INSERT),
        (true, false, false) => {
            letter && key != VK_N || matches!(key, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_BACK | VK_DELETE | VK_INSERT | VK_SPACE | VK_OEM_4 | VK_OEM_5 | VK_OEM_6 | VK_OEM_PLUS | VK_OEM_MINUS | VK_ADD | VK_SUBTRACT)
        }
        (true, false, true) => letter && !matches!(key, VK_A | VK_N | VK_F | VK_K),
        (false, true, _) => letter || matches!(key, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_BACK | VK_RETURN | VK_OEM_PERIOD),
        (false, false, _) => {
            (VK_F1.0..=VK_F12.0).contains(&vk) && !m.shift && !(debugging && matches!(key, VK_F7 | VK_F8 | VK_F9))
        }
        _ => false,
    }
}

/// The sequence for a key, or `None` when it types text (WM_CHAR brings it) or isn't the shell's.
pub fn encode(vk: u16, m: &Mods, app_cursor: bool) -> Option<String> {
    let key = VIRTUAL_KEY(vk);
    let modifier = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    let csi = |c: char| Some(match modifier {
        1 if app_cursor => format!("\x1bO{c}"),
        1 => format!("\x1b[{c}"),
        n => format!("\x1b[1;{n}{c}"),
    });
    let tilde = |n: u8| Some(if modifier == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{modifier}~") });
    let s = |s: &str| Some(s.to_owned());
    match key {
        VK_LEFT if m.alt && !m.ctrl && !m.shift => s("\x1bb"),
        VK_RIGHT if m.alt && !m.ctrl && !m.shift => s("\x1bf"),
        VK_UP => csi('A'),
        VK_DOWN => csi('B'),
        VK_RIGHT => csi('C'),
        VK_LEFT => csi('D'),
        VK_HOME => csi('H'),
        VK_END => csi('F'),
        VK_INSERT => tilde(2),
        VK_DELETE => tilde(3),
        VK_PRIOR => tilde(5),
        VK_NEXT => tilde(6),
        VK_F1 | VK_F2 | VK_F3 | VK_F4 => {
            let c = (b'P' + (vk - VK_F1.0) as u8) as char;
            Some(if modifier == 1 { format!("\x1bO{c}") } else { format!("\x1b[1;{modifier}{c}") })
        }
        k if (VK_F5.0..=VK_F12.0).contains(&k.0) => tilde([15, 17, 18, 19, 20, 21, 23, 24][(vk - VK_F5.0) as usize]),
        // A newline in Claude Code and similar programs, as Alt+Enter.
        VK_RETURN if m.shift || m.alt => s("\x1b\r"),
        VK_RETURN => s("\r"),
        VK_BACK if m.alt => s("\x17"),
        VK_BACK if m.ctrl => s("\x08"),
        VK_BACK => s("\x7f"),
        VK_TAB if m.ctrl || m.alt => None,
        VK_TAB => s(if m.shift { "\x1b[Z" } else { "\t" }),
        VK_ESCAPE => s("\x1b"),
        // AltGr is Ctrl+Alt: it types characters.
        _ if m.ctrl && m.alt => None,
        VK_SPACE if m.ctrl => s("\0"),
        VK_OEM_4 if m.ctrl => s("\x1b"),
        VK_OEM_5 if m.ctrl => s("\x1c"),
        VK_OEM_6 if m.ctrl => s("\x1d"),
        k if (VK_A.0..=VK_Z.0).contains(&k.0) => {
            if m.ctrl {
                Some(((k.0 - VK_A.0 + 1) as u8 as char).to_string())
            } else if m.alt {
                let c = k.0 as u8 as char;
                Some(format!("\x1b{}", if m.shift { c } else { c.to_ascii_lowercase() }))
            } else {
                None
            }
        }
        VK_OEM_PERIOD if m.alt => s("\x1b."),
        _ => None,
    }
}

/// Left 0, middle 1, right 2, wheel up 64 and down 65; `moved` with the button held.
pub fn mouse(s: &Screen, button: u8, (col, row): (usize, usize), press: bool, moved: bool, m: &Mods) -> Option<String> {
    match s.mouse {
        0 => return None,
        9 if !press || moved => return None,
        1000 if moved => return None,
        _ => {}
    }
    let mut b = button + if moved { 32 } else { 0 };
    if s.mouse != 9 {
        b += 4 * m.shift as u8 + 8 * m.alt as u8 + 16 * m.ctrl as u8;
    }
    if s.mouse_sgr {
        return Some(format!("\x1b[<{b};{};{}{}", col + 1, row + 1, if press { 'M' } else { 'm' }));
    }
    if !press {
        b = (b & !3) | 3;
    }
    // The old encoding is one byte a value, and UTF-8 input ends at 127.
    let at = |n: usize| char::from_u32(n as u32 + 33).filter(|c| c.is_ascii());
    Some(format!("\x1b[M{}{}{}", (b + 32) as char, at(col)?, at(row)?))
}

/// Text to paste: line ends as Enter, wrapped for programs that ask for it. Escape characters
/// go, so pasted text can't end the wrapping early and run commands.
pub fn paste(text: &str, bracketed: bool) -> String {
    let t: String = text.replace("\r\n", "\r").replace('\n', "\r").chars().filter(|c| *c != '\x1b').collect();
    if bracketed { format!("\x1b[200~{t}\x1b[201~") } else { t }
}

#[test]
fn keys_and_mouse_sequences() {
    let m = |ctrl, shift, alt| Mods { ctrl, shift, alt };
    let none = m(false, false, false);
    let k = |v: VIRTUAL_KEY, m: Mods| encode(v.0, &m, false).unwrap_or_default();
    assert_eq!(k(VK_UP, m(false, false, false)), "\x1b[A");
    assert_eq!(encode(VK_UP.0, &none, true).unwrap(), "\x1bOA");
    assert_eq!(k(VK_LEFT, m(true, false, false)), "\x1b[1;5D");
    assert_eq!(k(VK_R, m(true, false, false)), "\x12");
    assert_eq!(k(VK_B, m(false, false, true)), "\x1bb");
    assert_eq!(k(VK_TAB, m(false, true, false)), "\x1b[Z");
    assert_eq!(k(VK_F5, m(false, false, false)), "\x1b[15~");
    assert_eq!(k(VK_Q, m(true, false, true)), "", "AltGr types");
    assert_eq!(k(VK_A, m(false, false, false)), "");
    assert_eq!(paste("a\r\nb\n\x1b[201~", true), "\x1b[200~a\rb\r[201~\x1b[201~");
    let mut s = Screen::new(80, 24);
    assert_eq!(mouse(&s, 0, (1, 1), true, false, &none), None);
    s.mouse = 1002;
    s.mouse_sgr = true;
    assert_eq!(mouse(&s, 0, (4, 2), true, false, &none).unwrap(), "\x1b[<0;5;3M");
    assert_eq!(mouse(&s, 0, (4, 2), false, false, &none).unwrap(), "\x1b[<0;5;3m");
    assert_eq!(mouse(&s, 65, (0, 0), true, false, &none).unwrap(), "\x1b[<65;1;1M");
    assert!(claims(VK_R.0, &m(true, false, false), false) && !claims(VK_F12.0, &m(false, false, true), false));
    assert!(!claims(VK_2.0, &m(false, false, true), false) && !claims(VK_S.0, &m(true, false, true), false));
}
