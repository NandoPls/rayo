//! Estado de Claude Code en cada pestaña, via hooks.
//!
//! Cada pestaña recibe en su entorno `RAYO_PIPE` (pipe de esta ventana) y
//! `RAYO_TAB` (su id). Los hooks de Claude Code corren `rayo.exe --hook <estado>`,
//! que hereda ese entorno y manda "<tab> <estado>" por el pipe. Todo local:
//! el pipe rechaza clientes remotos.

use std::ffi::c_void;
use std::io::Write;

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

pub fn pipe_name() -> String {
    format!(r"\\.\pipe\rayo-{}", std::process::id())
}

/// `rayo.exe --hook <estado>`: avisa a la ventana dueña de la pestaña. Fuera de
/// rayo (sin las variables) no hace nada. Nunca falla: un hook que falla
/// molestaria en Claude Code.
pub fn hook(state: &str) {
    let (Some(pipe), Some(tab)) = (
        std::env::var_os("RAYO_PIPE"),
        std::env::var("RAYO_TAB").ok(),
    ) else {
        return;
    };
    if State::parse(state).is_none() {
        return;
    }
    send(&pipe, &format!("{tab} {state}"));
}

/// Escribe un mensaje al pipe. Tiene una sola instancia: si otro hook la esta
/// usando, reintenta un momento.
fn send(pipe: &std::ffi::OsStr, msg: &str) -> bool {
    for _ in 0..25 {
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(pipe) {
            return f.write_all(msg.as_bytes()).is_ok();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

fn parse_msg(msg: &str) -> Option<(u64, State)> {
    let (tab, st) = msg.trim().split_once(' ')?;
    Some((tab.parse().ok()?, State::parse(st)?))
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max: u32,
        out_size: u32,
        in_size: u32,
        timeout: u32,
        sa: *const c_void,
    ) -> isize;
    fn ConnectNamedPipe(h: isize, ov: *mut c_void) -> i32;
    fn DisconnectNamedPipe(h: isize) -> i32;
    fn ReadFile(h: isize, buf: *mut u8, len: u32, read: *mut u32, ov: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

/// Hilo que escucha el pipe de esta ventana y entrega cada aviso a `on_msg`.
pub fn serve(on_msg: impl Fn(u64, State) + Send + 'static) {
    const PIPE_ACCESS_INBOUND: u32 = 1;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 8;
    const ERROR_PIPE_CONNECTED: u32 = 535;
    let name: Vec<u16> = pipe_name().encode_utf16().chain([0]).collect();
    std::thread::spawn(move || {
        let h = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_INBOUND,
                PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                256,
                0,
                std::ptr::null(),
            )
        };
        if h == -1 {
            return;
        }
        loop {
            let ok = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) } != 0
                || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
            if ok {
                let mut buf = [0u8; 64];
                let mut n = 0u32;
                let mut len = 0usize;
                // El cliente escribe una sola vez y cierra.
                while len < buf.len()
                    && unsafe {
                        ReadFile(
                            h,
                            buf[len..].as_mut_ptr(),
                            (buf.len() - len) as u32,
                            &mut n,
                            std::ptr::null_mut(),
                        )
                    } != 0
                    && n > 0
                {
                    len += n as usize;
                }
                if let Some((tab, st)) = std::str::from_utf8(&buf[..len]).ok().and_then(parse_msg) {
                    on_msg(tab, st);
                }
            }
            unsafe { DisconnectNamedPipe(h) };
        }
    });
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
    fn pipe_ida_y_vuelta() {
        let (tx, rx) = std::sync::mpsc::channel();
        serve(move |t, s| {
            let _ = tx.send((t, s));
        });
        std::thread::sleep(std::time::Duration::from_millis(100));
        for (i, st) in ["working", "wait", "done"].iter().enumerate() {
            assert!(send(pipe_name().as_ref(), &format!("{i} {st}")));
            let got = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
            assert_eq!(got, (i as u64, State::parse(st).unwrap()));
        }
    }
}
