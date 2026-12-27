//! Lo que rayo le pide al sistema: carpeta y nombre de los procesos de una
//! pestaña (/proc) y abrir archivos/URLs con la app predeterminada (xdg-open).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Ruta del ejecutable. Se resuelve una vez al arrancar: si una actualizacion
/// lo reemplaza, /proc/self/exe pasa a decir "rayo (deleted)".
pub fn exe() -> Option<&'static Path> {
    static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok()).as_deref()
}

/// Lanza un programa suelto. Un hilo lo espera para no dejar procesos zombis.
pub fn launch(cmd: &mut Command) {
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut c) = child {
        std::thread::spawn(move || c.wait());
    }
}

/// Abre un archivo, carpeta o URL con la aplicacion predeterminada.
pub fn open(target: &OsStr) {
    launch(Command::new("xdg-open").arg(target));
}

struct Proc {
    pid: u32,
    parent: u32,
    name: String,
}

/// Linea de /proc/<pid>/stat: `pid (nombre) estado padre ...`. El nombre puede
/// traer espacios y parentesis: se corta en el ultimo ")".
fn parse_stat(s: &str) -> Option<Proc> {
    let (open, close) = (s.find('(')?, s.rfind(')')?);
    Some(Proc {
        pid: s[..open].trim().parse().ok()?,
        name: s.get(open + 1..close)?.to_string(),
        parent: s[close + 1..].split_whitespace().nth(1)?.parse().ok()?,
    })
}

fn snapshot() -> Vec<Proc> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.flatten()
        .filter(|e| e.file_name().as_encoded_bytes()[0].is_ascii_digit())
        .filter_map(|e| std::fs::read(e.path().join("stat")).ok())
        .filter_map(|b| parse_stat(&String::from_utf8_lossy(&b)))
        .collect()
}

/// Descendientes de `root`, en orden de cercania (hijos, nietos...).
fn descendants(procs: &[Proc], root: u32) -> Vec<&Proc> {
    let mut out: Vec<&Proc> = Vec::new();
    let mut frontier = vec![root];
    for _ in 0..8 {
        let next: Vec<&Proc> = procs
            .iter()
            .filter(|p| frontier.contains(&p.parent))
            .collect();
        if next.is_empty() {
            break;
        }
        frontier = next.iter().map(|p| p.pid).collect();
        out.extend(next);
    }
    out
}

/// Corre un proceso llamado `name` (ej. "claude") dentro de `root`.
pub fn runs(root: u32, name: &str) -> bool {
    descendants(&snapshot(), root)
        .iter()
        .any(|p| p.name == name)
}

/// Carpeta actual de un proceso.
pub fn process_cwd(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .filter(|p| p.is_dir())
}

/// Carpetas donde buscar rutas relativas: la del shell y la de lo que corre
/// dentro (Claude Code, un build...), sin repetir.
pub fn tree_cwds(pid: u32) -> Vec<PathBuf> {
    let procs = snapshot();
    let mut out: Vec<PathBuf> = Vec::new();
    for p in std::iter::once(pid).chain(descendants(&procs, pid).iter().map(|p| p.pid)) {
        if let Some(d) = process_cwd(p)
            && !out.contains(&d)
        {
            out.push(d);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_con_nombre_raro() {
        let p = parse_stat("42 (a (b) c) S 7 42 42 0 -1").unwrap();
        assert_eq!((p.pid, p.parent, p.name.as_str()), (42, 7, "a (b) c"));
        assert!(parse_stat("basura").is_none());
    }

    #[test]
    fn arbol_de_procesos() {
        let me = std::process::id();
        assert_eq!(process_cwd(me), std::env::current_dir().ok());
        // Hijo con otra carpeta: aparece en el arbol, por nombre y por carpeta.
        let mut child = Command::new("sleep")
            .arg("5")
            .current_dir("/")
            .spawn()
            .unwrap();
        let (cwds, hay) = (tree_cwds(me), runs(me, "sleep"));
        child.kill().ok();
        child.wait().ok();
        assert!(cwds.contains(&PathBuf::from("/")), "{cwds:?}");
        assert!(hay);
        assert!(!runs(me, "no-existe-xyz"));
    }
}
