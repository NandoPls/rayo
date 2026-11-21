//! Teclado -> bytes VT (estilo xterm).

use winit::event::KeyEvent;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

pub fn encode(ev: &KeyEvent, mods: ModifiersState, app_cursor: bool) -> Option<Vec<u8>> {
    let (shift, alt, ctrl) = (mods.shift_key(), mods.alt_key(), mods.control_key());
    let m = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
    let esc = |b: &[u8]| {
        if alt {
            [b"\x1b", b].concat()
        } else {
            b.to_vec()
        }
    };

    if let Key::Named(k) = &ev.logical_key {
        let cursor = |c: char| {
            if m > 1 {
                format!("\x1b[1;{m}{c}")
            } else if app_cursor {
                format!("\x1bO{c}")
            } else {
                format!("\x1b[{c}")
            }
            .into_bytes()
        };
        let ss3 = |c: char| {
            if m > 1 {
                format!("\x1b[1;{m}{c}")
            } else {
                format!("\x1bO{c}")
            }
            .into_bytes()
        };
        let tilde = |n: u8| {
            if m > 1 {
                format!("\x1b[{n};{m}~")
            } else {
                format!("\x1b[{n}~")
            }
            .into_bytes()
        };
        let out = match k {
            // Shift+Enter = ESC CR: Claude Code lo toma como salto de linea.
            NamedKey::Enter => {
                if shift || alt {
                    b"\x1b\r".to_vec()
                } else {
                    b"\r".to_vec()
                }
            }
            NamedKey::Tab => {
                if shift {
                    b"\x1b[Z".to_vec()
                } else {
                    esc(b"\t")
                }
            }
            NamedKey::Backspace => {
                if ctrl {
                    esc(b"\x08")
                } else {
                    esc(b"\x7f")
                }
            }
            NamedKey::Escape => b"\x1b".to_vec(),
            NamedKey::Space => {
                if ctrl {
                    esc(b"\0")
                } else {
                    esc(b" ")
                }
            }
            NamedKey::ArrowUp => cursor('A'),
            NamedKey::ArrowDown => cursor('B'),
            NamedKey::ArrowRight => cursor('C'),
            NamedKey::ArrowLeft => cursor('D'),
            NamedKey::Home => cursor('H'),
            NamedKey::End => cursor('F'),
            NamedKey::Insert => tilde(2),
            NamedKey::Delete => tilde(3),
            NamedKey::PageUp => tilde(5),
            NamedKey::PageDown => tilde(6),
            NamedKey::F1 => ss3('P'),
            NamedKey::F2 => ss3('Q'),
            NamedKey::F3 => ss3('R'),
            NamedKey::F4 => ss3('S'),
            NamedKey::F5 => tilde(15),
            NamedKey::F6 => tilde(17),
            NamedKey::F7 => tilde(18),
            NamedKey::F8 => tilde(19),
            NamedKey::F9 => tilde(20),
            NamedKey::F10 => tilde(21),
            NamedKey::F11 => tilde(23),
            NamedKey::F12 => tilde(24),
            _ => return None,
        };
        return Some(out);
    }

    let text = ev.text.as_deref().filter(|t| !t.is_empty());

    // AltGr en Windows llega como Ctrl+Alt: mandar el texto tal cual (ej. @ en teclado ES).
    if ctrl
        && alt
        && let Some(t) = text.filter(|t| !t.chars().any(char::is_control))
    {
        return Some(t.as_bytes().to_vec());
    }

    if ctrl {
        let Key::Character(s) = ev.key_without_modifiers() else {
            return None;
        };
        let c = s.chars().next()?.to_ascii_lowercase();
        let code = match c {
            'a'..='z' => c as u8 - b'a' + 1,
            '@' | '2' => 0,
            '[' | '3' => 0x1b,
            '\\' | '4' => 0x1c,
            ']' | '5' => 0x1d,
            '^' | '6' => 0x1e,
            '_' | '7' | '/' => 0x1f,
            '8' | '?' => 0x7f,
            _ => return None,
        };
        return Some(esc(&[code]));
    }

    text.map(|t| esc(t.as_bytes()))
}
