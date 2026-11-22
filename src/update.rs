//! Autoupdate desde git. `install.ps1` graba en el exe la carpeta del repo
//! (`RAYO_SRC`) y el commit compilado (`RAYO_COMMIT`). Al abrir, como mucho cada
//! 6 horas: `git fetch`; si hay commits nuevos (locales o del remoto), corre
//! `install.ps1 -Update` escondido y con prioridad baja (pull + build + instalar).
//! La version nueva se usa al volver a abrir rayo: nunca se cierran pestañas.
//! Un exe sin esas variables (build de desarrollo, release publicado) no hace nada.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

const SRC: Option<&str> = option_env!("RAYO_SRC");
const COMMIT: Option<&str> = option_env!("RAYO_COMMIT");

/// Cada cuanto se mira el repo.
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// Espera tras abrir, para no competir con el arranque.
const DELAY: Duration = Duration::from_secs(20);
/// Un lock mas viejo que esto es de una actualizacion que murio a medias.
const STALE_LOCK: Duration = Duration::from_secs(30 * 60);

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Version nueva instalada: se usa al reabrir.
    Installed,
    Failed,
}

/// Este exe sabe actualizarse: compilado por install.ps1 y corriendo desde la
/// carpeta de instalacion (no un build de desarrollo).
pub fn available() -> bool {
    let (Some(src), Some(_)) = (SRC, COMMIT) else {
        return false;
    };
    let installed =
        std::env::var_os("LOCALAPPDATA").map(|d| Path::new(&d).join("Programs").join("rayo"));
    let here = std::env::current_exe().ok();
    let same = match (installed, here.as_deref().and_then(Path::parent)) {
        (Some(a), Some(b)) => a
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy()),
        _ => false,
    };
    same && Path::new(src).join("install.ps1").is_file()
}

fn git(src: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(src)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Commits en `to` que el exe no tiene.
fn ahead(src: &str, built: &str, to: &str) -> usize {
    git(src, &["rev-list", "--count", &format!("{built}..{to}")])
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// Hay algo nuevo para compilar: commits locales, o del remoto que entran con
/// un pull fast-forward (arbol limpio y sin divergir).
fn pending(src: &str, built: &str) -> bool {
    // Commit desconocido (historia reescrita, otro repo): no adivinar.
    if git(src, &["cat-file", "-e", &format!("{built}^{{commit}}")]).is_none() {
        return false;
    }
    if ahead(src, built, "HEAD") > 0 {
        return true;
    }
    let clean =
        git(src, &["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| s.is_empty());
    clean
        && git(src, &["merge-base", "--is-ancestor", "HEAD", "@{u}"]).is_some()
        && ahead(src, built, "@{u}") > 0
}

fn older_than(p: &Path, d: Duration) -> bool {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_none_or(|age| age >= d)
}

fn dir() -> Option<PathBuf> {
    crate::config::path().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Revisa (y si hace falta actualiza) en un hilo. `on_done` solo se llama si
/// se intento instalar.
pub fn spawn(on_done: impl FnOnce(Outcome) + Send + 'static) {
    let (Some(src), Some(built)) = (SRC, COMMIT) else {
        return;
    };
    let Some(dir) = dir() else { return };
    std::thread::spawn(move || {
        std::thread::sleep(DELAY);
        let _ = std::fs::create_dir_all(&dir);
        let stamp = dir.join("update-check");
        if !older_than(&stamp, EVERY) {
            return;
        }
        // Varias ventanas abiertas: solo una actualiza.
        let lock = dir.join("update.lock");
        if lock.exists() && !older_than(&lock, STALE_LOCK) {
            return;
        }
        if std::fs::write(&lock, std::process::id().to_string()).is_err() {
            return;
        }
        let _ = std::fs::write(&stamp, "");
        // Sin red no pasa nada: se compara con lo que ya hay.
        let _ = git(src, &["fetch", "--quiet"]);
        let result = pending(src, built).then(|| install(src));
        let _ = std::fs::remove_file(&lock);
        if let Some(ok) = result {
            on_done(if ok {
                Outcome::Installed
            } else {
                Outcome::Failed
            });
        }
    });
}

fn install(src: &str) -> bool {
    let script = Path::new(src).join("install.ps1");
    let log = dir().map(|d| d.join("update.log"));
    let out = log
        .as_ref()
        .and_then(|l| std::fs::File::create(l).ok())
        .map_or_else(Stdio::null, Stdio::from);
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script)
        .arg("-Update")
        .current_dir(src)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pendiente_segun_git() {
        let src = env!("CARGO_MANIFEST_DIR");
        let Some(head) = git(src, &["rev-parse", "HEAD"]) else {
            return; // sin git: nada que probar
        };
        let parent = git(src, &["rev-parse", "HEAD~1"]).unwrap();
        assert!(pending(src, &parent));
        assert_eq!(ahead(src, &head, "HEAD"), 0);
        assert!(!pending(src, "0000000000000000000000000000000000000000"));
    }

    #[test]
    fn edad_de_archivos() {
        let p = std::env::temp_dir().join(format!("rayo-upd-{}", std::process::id()));
        assert!(older_than(&p, EVERY));
        std::fs::write(&p, "").unwrap();
        assert!(!older_than(&p, EVERY));
        assert!(older_than(&p, Duration::ZERO));
        std::fs::remove_file(&p).unwrap();
    }
}
