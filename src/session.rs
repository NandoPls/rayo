//! Pestañas abiertas al cerrar la ventana, para reabrirlas igual.
//! Archivo de texto junto a rayo.conf: primera linea = pestaña activa,
//! despues una carpeta por linea.

use std::fs;
use std::path::PathBuf;

fn path() -> Option<PathBuf> {
    crate::config::path().and_then(|p| p.parent().map(|d| d.join("session")))
}

pub struct Session {
    pub dirs: Vec<PathBuf>,
    pub active: usize,
}

fn parse(text: &str) -> Option<Session> {
    let mut lines = text.lines();
    let active: usize = lines.next()?.trim().parse().ok()?;
    let mut dirs = Vec::new();
    let mut new_active = 0;
    for (i, l) in lines.enumerate() {
        let p = PathBuf::from(l.trim_end());
        // Carpetas borradas desde la ultima vez: se saltan.
        if l.is_empty() || !p.is_dir() {
            continue;
        }
        if i <= active {
            new_active = dirs.len();
        }
        dirs.push(p);
    }
    (!dirs.is_empty()).then_some(Session {
        dirs,
        active: new_active,
    })
}

fn format(dirs: &[PathBuf], active: usize) -> String {
    let mut s = format!("{active}\n");
    for d in dirs {
        s.push_str(&d.to_string_lossy());
        s.push('\n');
    }
    s
}

pub fn load() -> Option<Session> {
    parse(&fs::read_to_string(path()?).ok()?)
}

pub fn save(dirs: &[PathBuf], active: usize) {
    let Some(p) = path() else { return };
    if let Some(d) = p.parent() {
        let _ = fs::create_dir_all(d);
    }
    // Escribir aparte y renombrar: un corte a mitad no deja el archivo roto.
    let tmp = p.with_extension("tmp");
    if fs::write(&tmp, format(dirs, active)).is_ok() {
        let _ = fs::rename(&tmp, &p);
    }
}

/// Se cerro la ultima pestaña a mano: no hay nada que reabrir.
pub fn clear() {
    if let Some(p) = path() {
        let _ = fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ida_y_vuelta() {
        let tmp = std::env::temp_dir();
        let cur = std::env::current_dir().unwrap();
        let s = parse(&format(&[tmp.clone(), cur.clone()], 1)).unwrap();
        assert_eq!(s.dirs, vec![tmp, cur]);
        assert_eq!(s.active, 1);
    }

    #[test]
    fn salta_carpetas_que_ya_no_existen() {
        let tmp = std::env::temp_dir();
        let gone = tmp.join("rayo-no-existe-xyz");
        let s = parse(&format(&[gone.clone(), tmp.clone(), gone], 2)).unwrap();
        assert_eq!(s.dirs, vec![tmp]);
        assert_eq!(s.active, 0);
        assert!(parse(&format(&[PathBuf::from("Z:\\nada\\xyz")], 0)).is_none());
        assert!(parse("").is_none());
    }
}
