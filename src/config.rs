//! Config minima: archivo `key = value` en %APPDATA%\rayo\rayo.conf.
//! Sin serde/toml para mantener binario chico y arranque rapido.

use std::env;
use std::path::{Path, PathBuf};

pub struct Config {
    /// Archivo de fuente (nombre en C:\Windows\Fonts o ruta absoluta).
    pub font: Option<String>,
    /// Tamano en puntos (como Windows Terminal).
    pub font_size: f32,
    /// Linea de comando completa del shell.
    pub shell: String,
    pub cwd: Option<PathBuf>,
    /// Editor para Ctrl+click en rutas: plantilla con {file}, {line}, {col}.
    pub editor: Option<String>,
    /// Padding en px logicos.
    pub padding: f32,
    pub scrollback: usize,
    pub columns: usize,
    pub rows: usize,
    pub fg: u32,
    pub bg: u32,
    pub cursor: u32,
    pub selection: u32,
    pub ansi: [u32; 16],
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font: None,
            font_size: 12.0,
            shell: default_shell(),
            cwd: None,
            editor: None,
            padding: 6.0,
            scrollback: 10_000,
            columns: 120,
            rows: 32,
            fg: 0xd6d9e0,
            bg: 0x0f1115,
            cursor: 0xd97757,
            selection: 0x2c3a52,
            ansi: [
                0x1b1e24, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8ccd4,
                0x5c6370, 0xef7f88, 0xb5e08f, 0xf0d197, 0x7cc2ff, 0xd79bef, 0x74d0db, 0xf2f4f8,
            ],
        }
    }
}

/// pwsh si esta en PATH, si no Windows PowerShell.
fn default_shell() -> String {
    let has_pwsh = env::var_os("PATH")
        .map(|p| env::split_paths(&p).any(|d| d.join("pwsh.exe").is_file()))
        .unwrap_or(false);
    if has_pwsh {
        "pwsh.exe -NoLogo".into()
    } else {
        "powershell.exe -NoLogo".into()
    }
}

pub fn path() -> Option<PathBuf> {
    if let Some(p) = env::var_os("RAYO_CONFIG") {
        return Some(PathBuf::from(p));
    }
    env::var_os("APPDATA").map(|a| Path::new(&a).join("rayo").join("rayo.conf"))
}

fn parse_color(v: &str) -> Option<u32> {
    let h = v.trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    u32::from_str_radix(h, 16).ok()
}

pub fn load() -> Config {
    let mut c = Config::default();
    let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) else {
        return c;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let raw = v;
        let (k, v) = (k.trim(), v.trim().trim_matches('"'));
        match k {
            "font" => c.font = Some(v.to_string()),
            "font_size" => c.font_size = v.parse().unwrap_or(c.font_size).clamp(4.0, 72.0),
            "shell" => c.shell = v.to_string(),
            "cwd" => c.cwd = Some(PathBuf::from(v)),
            // Sin quitar comillas: la plantilla las usa para rutas con espacios.
            "editor" => c.editor = Some(raw.trim().to_string()).filter(|s| !s.is_empty()),
            "padding" => c.padding = v.parse().unwrap_or(c.padding),
            "scrollback" => c.scrollback = v.parse().unwrap_or(c.scrollback),
            "columns" => c.columns = v.parse().unwrap_or(c.columns).max(10),
            "rows" => c.rows = v.parse().unwrap_or(c.rows).max(3),
            "foreground" => c.fg = parse_color(v).unwrap_or(c.fg),
            "background" => c.bg = parse_color(v).unwrap_or(c.bg),
            "cursor" => c.cursor = parse_color(v).unwrap_or(c.cursor),
            "selection" => c.selection = parse_color(v).unwrap_or(c.selection),
            _ => {
                if let Some(i) = k
                    .strip_prefix("color")
                    .and_then(|n| n.parse::<usize>().ok())
                    && i < 16
                {
                    c.ansi[i] = parse_color(v).unwrap_or(c.ansi[i]);
                }
            }
        }
    }
    c
}
