//! Si rayo se cae por un panic, deja el motivo en ~/.config/rayo/crash.log y
//! avisa con una notificacion (abierto desde el menu no hay consola donde verlo).

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::PathBuf;

/// Tope del log: si lo pasa, se empieza de cero.
const MAX_LOG: u64 = 64 * 1024;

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
        let _ = std::process::Command::new("notify-send")
            .args([
                "--app-name=rayo",
                "--icon=rayo",
                "--urgency=critical",
                "rayo",
            ])
            .arg(text)
            .status();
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
    // SAFETY: `tm` es un struct de C valido en cero y localtime_r lo llena.
    let t = unsafe {
        let secs = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut t);
        t
    };
    format!(
        "{}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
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
