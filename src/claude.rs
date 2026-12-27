//! Estado de Claude Code en cada pestaña, via hooks.
//!
//! Cada pestaña recibe en su entorno `RAYO_SOCK` (socket de esta ventana) y
//! `RAYO_TAB` (su id). Los hooks de Claude Code corren `rayo --hook <estado>`,
//! que hereda ese entorno y manda "<tab> <estado>" por el socket. Todo local.

use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Sin marca (sesion terminada o estado leido).
    Off,
    /// Trabajando (prompt enviado, herramienta corriendo).
    Working,
    /// Pide permiso o una respuesta.
    Wait,
    /// Termino su turno.
    Done,
}

impl State {
    fn parse(s: &str) -> Option<State> {
        Some(match s {
            "off" => State::Off,
            "working" => State::Working,
            "wait" => State::Wait,
            "done" => State::Done,
            _ => return None,
        })
    }
}

/// Socket de esta ventana, en la carpeta privada del usuario (/run/user/UID).
pub fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join(format!("rayo-{}.sock", std::process::id()))
}

/// `rayo --hook <estado>`: avisa a la ventana dueña de la pestaña. Fuera de
/// rayo (sin las variables) no hace nada. Nunca falla: un hook que falla
/// molestaria en Claude Code.
pub fn hook(state: &str) {
    let (Some(sock), Some(tab)) = (
        std::env::var_os("RAYO_SOCK"),
        std::env::var("RAYO_TAB").ok(),
    ) else {
        return;
    };
    if State::parse(state).is_some() {
        send(Path::new(&sock), &format!("{tab} {state}"));
    }
}

fn send(sock: &Path, msg: &str) -> bool {
    UnixDatagram::unbound().is_ok_and(|s| {
        // Ventana colgada con la cola llena: no trabar a Claude Code.
        let _ = s.set_write_timeout(Some(Duration::from_millis(500)));
        s.send_to(msg.as_bytes(), sock).is_ok()
    })
}

fn parse_msg(msg: &str) -> Option<(u64, State)> {
    let (tab, st) = msg.trim().split_once(' ')?;
    Some((tab.parse().ok()?, State::parse(st)?))
}

/// Hilo que escucha el socket de esta ventana y entrega cada aviso a `on_msg`.
pub fn serve(on_msg: impl Fn(u64, State) + Send + 'static) {
    let path = socket_path();
    // Resto de un proceso muerto que tuvo este mismo PID.
    let _ = std::fs::remove_file(&path);
    let Ok(sock) = UnixDatagram::bind(&path) else {
        return;
    };
    std::thread::spawn(move || {
        let mut buf = [0u8; 64];
        while let Ok(n) = sock.recv(&mut buf) {
            if let Some((tab, st)) = std::str::from_utf8(&buf[..n]).ok().and_then(parse_msg) {
                on_msg(tab, st);
            }
        }
    });
}

/// Borra el socket al cerrar.
pub fn cleanup() {
    let _ = std::fs::remove_file(socket_path());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mensajes() {
        assert_eq!(parse_msg("3 working\n"), Some((3, State::Working)));
        assert_eq!(parse_msg("12 done"), Some((12, State::Done)));
        assert_eq!(parse_msg("x done"), None);
        assert_eq!(parse_msg("1 nada"), None);
    }

    #[test]
    fn socket_ida_y_vuelta() {
        let (tx, rx) = std::sync::mpsc::channel();
        serve(move |t, s| {
            let _ = tx.send((t, s));
        });
        for (i, st) in ["working", "wait", "done"].iter().enumerate() {
            assert!(send(&socket_path(), &format!("{i} {st}")));
            let got = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
            assert_eq!(got, (i as u64, State::parse(st).unwrap()));
        }
        cleanup();
        assert!(!socket_path().exists());
    }
}
