//! Si rayo se cae por un panic, deja el motivo en %APPDATA%\rayo\crash.log
//! y avisa con un cuadro antes de cerrarse (en release no hay consola y
//! panic=abort cierra sin mensaje).

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::PathBuf;

/// Tope del log: si lo pasa, se empieza de cero.
const MAX_LOG: u64 = 64 * 1024;

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetLocalTime(t: *mut [u16; 8]);
}

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, kind: u32) -> i32;
}

pub fn path() -> Option<PathBuf> {
    crate::config::path().and_then(|p| p.parent().map(|d| d.join("crash.log")))
}

/// Instala el hook. Llamar al principio de `main`.
pub fn install() {
    std::panic::set_hook(Box::new(|info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("?");
        let at = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let entry = format!(
            "{} rayo {} [{}] {msg} @ {at}\n",
            now(),
            env!("CARGO_PKG_VERSION"),
            std::thread::current().name().unwrap_or("?"),
        );
        let saved = path().is_some_and(|p| append(&p, &entry));
        if cfg!(debug_assertions) {
            eprint!("{entry}");
            return;
        }
        let mut text = format!("rayo se cerro por un error:\n\n{msg}\n{at}");
        if saved && let Some(p) = path() {
            let _ = write!(text, "\n\nGuardado en {}", p.display());
        }
        let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // MB_ICONERROR | MB_TOPMOST
        unsafe { MessageBoxW(0, w(&text).as_ptr(), w("rayo").as_ptr(), 0x10 | 0x40000) };
    }));
}

fn append(p: &PathBuf, entry: &str) -> bool {
    if let Some(d) = p.parent() {
        let _ = fs::create_dir_all(d);
    }
    let big = fs::metadata(p).is_ok_and(|m| m.len() > MAX_LOG);
    OpenOptions::new()
        .create(true)
        .append(!big)
        .write(true)
        .truncate(big)
        .open(p)
        .and_then(|mut f| f.write_all(entry.as_bytes()))
        .is_ok()
}

/// Fecha y hora local, "2026-11-22 14:05:09".
fn now() -> String {
    let mut t = [0u16; 8];
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{}-{:02}-{:02} {:02}:{:02}:{:02}",
        t[0], t[1], t[3], t[4], t[5], t[6]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_con_tope() {
        let p = std::env::temp_dir().join(format!("rayo-crash-{}.log", std::process::id()));
        let _ = fs::remove_file(&p);
        assert!(append(&p, "a\n"));
        assert!(append(&p, "b\n"));
        assert_eq!(fs::read_to_string(&p).unwrap(), "a\nb\n");
        fs::write(&p, vec![b'x'; MAX_LOG as usize + 1]).unwrap();
        assert!(append(&p, "c\n"));
        assert_eq!(fs::read_to_string(&p).unwrap(), "c\n");
        fs::remove_file(&p).unwrap();
        assert_eq!(now().len(), 19);
    }
}
