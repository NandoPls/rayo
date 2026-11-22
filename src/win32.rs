//! Lo minimo de Win32 que winit no expone: esquinas redondeadas y color del borde
//! (Windows 11), carpeta actual de otro proceso y abrir archivos/URLs con el shell.

use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

#[link(name = "dwmapi", kind = "raw-dylib")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const c_void, size: u32) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn ReadProcessMemory(
        h: isize,
        addr: *const c_void,
        buf: *mut c_void,
        size: usize,
        read: *mut usize,
    ) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
    fn Process32FirstW(snap: isize, pe: *mut ProcessEntry) -> i32;
    fn Process32NextW(snap: isize, pe: *mut ProcessEntry) -> i32;
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        h: isize,
        class: u32,
        info: *mut c_void,
        len: u32,
        ret: *mut u32,
    ) -> i32;
}

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SendInput(n: u32, inputs: *const Input, size: i32) -> u32;
}

/// INPUT de teclado (x64: 40 bytes; la union la define MOUSEINPUT).
#[repr(C)]
struct Input {
    kind: u32,
    ki: KeybdInput,
    _pad: [u8; 8],
}

#[repr(C)]
struct KeybdInput {
    vk: u16,
    scan: u16,
    flags: u32,
    time: u32,
    extra: usize,
}

const _: () = assert!(size_of::<Input>() == 40);

/// Abre el dictado de Windows (Win+H) sobre la ventana activa: el texto
/// dictado llega como IME, igual que si se tecleara.
pub fn dictate() {
    const VK_LWIN: u16 = 0x5B;
    const VK_H: u16 = 0x48;
    const EXT: u32 = 1;
    const UP: u32 = 2;
    let key = |vk, flags| Input {
        kind: 1,
        ki: KeybdInput {
            vk,
            scan: 0,
            flags,
            time: 0,
            extra: 0,
        },
        _pad: [0; 8],
    };
    let seq = [
        key(VK_LWIN, EXT),
        key(VK_H, 0),
        key(VK_H, UP),
        key(VK_LWIN, EXT | UP),
    ];
    unsafe { SendInput(seq.len() as u32, seq.as_ptr(), size_of::<Input>() as i32) };
}

#[link(name = "shell32", kind = "raw-dylib")]
unsafe extern "system" {
    fn ShellExecuteW(
        hwnd: isize,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
}

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWCP_ROUND: u32 = 2;

fn set(hwnd: isize, attr: u32, v: u32) {
    // En Windows 10 los atributos nuevos fallan sin efecto: se ignora el error.
    unsafe { DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as *const c_void, 4) };
}

/// `border` en 0xRRGGBB.
/// Esquinas redondeadas, borde del color del tema y modo oscuro/claro de DWM.
pub fn style(window: &Window, border: u32, dark: bool) {
    let Ok(h) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(h) = h.as_raw() else {
        return;
    };
    let hwnd = h.hwnd.get();
    set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
    set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
    // COLORREF es 0x00BBGGRR.
    let bgr = (border & 0xff) << 16 | (border & 0xff00) | (border >> 16 & 0xff);
    set(hwnd, DWMWA_BORDER_COLOR, bgr);
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

/// Abre un archivo, carpeta o URL con la aplicacion predeterminada de Windows.
pub fn shell_open(target: &OsStr) {
    let (op, file) = (wide(OsStr::new("open")), wide(target));
    unsafe {
        ShellExecuteW(
            0,
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        );
    }
}

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    priority: i32,
    flags: u32,
    exe: [u16; 260],
}

/// Procesos del sistema: (pid, padre, nombre del exe).
fn snapshot() -> Vec<(u32, u32, [u16; 260])> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(2, 0); // TH32CS_SNAPPROCESS
        if snap == -1 {
            return out;
        }
        let mut pe: ProcessEntry = std::mem::zeroed();
        pe.size = size_of::<ProcessEntry>() as u32;
        let mut ok = Process32FirstW(snap, &mut pe);
        while ok != 0 {
            out.push((pe.pid, pe.parent, pe.exe));
            ok = Process32NextW(snap, &mut pe);
        }
        CloseHandle(snap);
    }
    out
}

/// Indices en `procs` de los descendientes de `root`, en orden de cercania
/// (hijos, nietos...).
fn descendants_in(procs: &[(u32, u32, [u16; 260])], root: u32) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    let mut frontier = vec![root];
    // Tope de profundidad: los PID se reciclan y podria formarse un ciclo.
    for _ in 0..8 {
        let next: Vec<usize> = (0..procs.len())
            .filter(|&i| frontier.contains(&procs[i].1) && procs[i].0 != root)
            .filter(|i| !out.contains(i))
            .collect();
        if next.is_empty() {
            break;
        }
        out.extend_from_slice(&next);
        frontier = next.iter().map(|&i| procs[i].0).collect();
    }
    out
}

/// Procesos descendientes de `root`, en orden de cercania (hijos, nietos...).
fn descendants(root: u32) -> Vec<u32> {
    let procs = snapshot();
    descendants_in(&procs, root)
        .into_iter()
        .map(|i| procs[i].0)
        .collect()
}

/// Corre `exe` (ej. "claude.exe", sin distinguir mayusculas) dentro de `root`.
pub fn runs(root: u32, exe: &str) -> bool {
    let procs = snapshot();
    descendants_in(&procs, root).into_iter().any(|i| {
        let w = &procs[i].2;
        let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..n]).eq_ignore_ascii_case(exe)
    })
}

unsafe fn read<T: Copy>(h: isize, addr: usize) -> Option<T> {
    let mut v = std::mem::MaybeUninit::<T>::uninit();
    let mut n = 0usize;
    let ok = unsafe {
        ReadProcessMemory(
            h,
            addr as *const c_void,
            v.as_mut_ptr() as *mut c_void,
            size_of::<T>(),
            &mut n,
        )
    };
    (ok != 0 && n == size_of::<T>()).then(|| unsafe { v.assume_init() })
}

/// Carpeta actual de otro proceso (64 bits), leida de su PEB.
/// Es lo que hacen Process Explorer y similares; no hay API publica para esto.
fn cwd_of(pid: u32) -> Option<PathBuf> {
    // PROCESS_QUERY_INFORMATION | PROCESS_VM_READ
    let h = unsafe { OpenProcess(0x0400 | 0x0010, 0, pid) };
    if h == 0 {
        return None;
    }
    let res = (|| unsafe {
        let mut pbi = [0usize; 6];
        let st = NtQueryInformationProcess(
            h,
            0, // ProcessBasicInformation
            pbi.as_mut_ptr() as *mut c_void,
            size_of_val(&pbi) as u32,
            std::ptr::null_mut(),
        );
        if st < 0 || pbi[1] == 0 {
            return None;
        }
        // PEB.ProcessParameters (+0x20) -> CurrentDirectory.DosPath (+0x38).
        let params: usize = read(h, pbi[1] + 0x20)?;
        let len: u16 = read(h, params + 0x38)?;
        let buf: usize = read(h, params + 0x40)?;
        if len == 0 || buf == 0 {
            return None;
        }
        let mut w = vec![0u16; len as usize / 2];
        let mut n = 0usize;
        let ok = ReadProcessMemory(
            h,
            buf as *const c_void,
            w.as_mut_ptr() as *mut c_void,
            len as usize,
            &mut n,
        );
        (ok != 0 && n == len as usize).then(|| PathBuf::from(OsString::from_wide(&w)))
    })();
    unsafe { CloseHandle(h) };
    res
}

/// Carpeta actual del shell de una pestaña.
pub fn process_cwd(pid: u32) -> Option<PathBuf> {
    cwd_of(pid).filter(|p| p.is_dir())
}

/// Carpetas donde buscar rutas relativas: la del shell y la de lo que corre
/// dentro (Claude Code, un build...), sin repetir.
pub fn tree_cwds(pid: u32) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for p in std::iter::once(pid).chain(descendants(pid)) {
        if let Some(d) = cwd_of(p)
            && !out.contains(&d)
            && d.is_dir()
        {
            out.push(d);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn cwd_de_proceso() {
        let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
        let me = std::env::current_dir().unwrap();
        let got = cwd_of(std::process::id()).unwrap();
        assert_eq!(norm(&got), norm(&me));
        // Hijo con otra carpeta: aparece en el arbol.
        let dir = std::env::temp_dir();
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 3 127.0.0.1 >nul"])
            .current_dir(&dir)
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let all = tree_cwds(std::process::id());
        child.kill().ok();
        child.wait().ok();
        assert!(all.iter().any(|p| norm(p) == norm(&dir)), "{all:?}");
    }

    #[test]
    fn detecta_exe_hijo() {
        let mut child = std::process::Command::new("ping")
            .args(["-n", "3", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let me = std::process::id();
        let hay = runs(me, "PING.EXE");
        child.kill().ok();
        child.wait().ok();
        assert!(hay);
        assert!(!runs(me, "claude.exe"));
    }
}
