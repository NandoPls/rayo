//! Config minima: archivo `key = value` en %APPDATA%\rayo\rayo.conf.
//! Sin serde/toml para mantener binario chico y arranque rapido.
//! Lo que se cambia desde el panel (tema, microfono, borrar seleccion) va a
//! `prefs`, al lado: rayo nunca reescribe el rayo.conf del usuario.

use std::env;
use std::path::{Path, PathBuf};

use crate::themes::THEMES;

/// Color fijado a mano en rayo.conf: gana sobre el tema.
#[derive(Clone, Copy)]
enum Slot {
    Fg,
    Bg,
    Cursor,
    Selection,
    Ansi(usize),
}

#[derive(Clone)]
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
    /// Indice en `THEMES`.
    pub theme: usize,
    /// Boton de dictado en la barra.
    pub mic: bool,
    /// Retroceso/Supr con texto marcado en la linea del cursor lo borra.
    pub select_delete: bool,
    /// Actualizarse solo desde el repo git (ver `update`).
    pub auto_update: bool,
    pub fg: u32,
    pub bg: u32,
    pub cursor: u32,
    pub selection: u32,
    pub ansi: [u32; 16],
    pub light: bool,
    overrides: Vec<(Slot, u32)>,
}

impl Default for Config {
    fn default() -> Self {
        let mut c = Self {
            font: None,
            font_size: 12.0,
            shell: default_shell(),
            cwd: None,
            editor: None,
            padding: 6.0,
            scrollback: 10_000,
            columns: 120,
            rows: 32,
            theme: 0,
            mic: true,
            select_delete: false,
            auto_update: true,
            fg: 0,
            bg: 0,
            cursor: 0,
            selection: 0,
            ansi: [0; 16],
            light: false,
            overrides: Vec::new(),
        };
        c.set_theme(0);
        c
    }
}

impl Config {
    /// Carga los colores del tema y vuelve a aplicar los fijados en rayo.conf.
    pub fn set_theme(&mut self, i: usize) {
        let t = &THEMES[i.min(THEMES.len() - 1)];
        self.theme = i.min(THEMES.len() - 1);
        self.fg = t.fg;
        self.bg = t.bg;
        self.cursor = t.cursor;
        self.selection = t.selection;
        self.ansi = t.ansi;
        self.light = t.light;
        for &(slot, v) in &self.overrides {
            match slot {
                Slot::Fg => self.fg = v,
                Slot::Bg => self.bg = v,
                Slot::Cursor => self.cursor = v,
                Slot::Selection => self.selection = v,
                Slot::Ansi(k) => self.ansi[k] = v,
            }
        }
    }

    /// Guarda lo elegido en el panel.
    pub fn save_prefs(&self) {
        let Some(p) = prefs_path() else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let text = format!(
            "# Lo escribe rayo desde el panel de configuracion.\n\
             theme = {}\nmic = {}\nselect_delete = {}\nauto_update = {}\n",
            THEMES[self.theme].id, self.mic as u8, self.select_delete as u8, self.auto_update as u8
        );
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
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

fn prefs_path() -> Option<PathBuf> {
    path().and_then(|p| p.parent().map(|d| d.join("prefs")))
}

fn parse_color(v: &str) -> Option<u32> {
    let h = v.trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    u32::from_str_radix(h, 16).ok()
}

fn color_slot(k: &str) -> Option<Slot> {
    Some(match k {
        "foreground" => Slot::Fg,
        "background" => Slot::Bg,
        "cursor" => Slot::Cursor,
        "selection" => Slot::Selection,
        _ => {
            let i: usize = k.strip_prefix("color")?.parse().ok()?;
            if i >= 16 {
                return None;
            }
            Slot::Ansi(i)
        }
    })
}

fn parse_bool(v: &str, cur: bool) -> bool {
    match v.to_ascii_lowercase().as_str() {
        "1" | "true" | "si" | "sí" | "on" | "yes" => true,
        "0" | "false" | "no" | "off" => false,
        _ => cur,
    }
}

/// Pares `key = value` de un archivo (sin comentarios ni lineas vacias).
/// El valor va sin recortar comillas: `editor` las necesita.
fn pairs(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines().filter_map(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let (k, v) = line.split_once('=')?;
        Some((k.trim(), v))
    })
}

pub fn load() -> Config {
    let mut c = Config::default();
    let mut theme = None;
    let conf = path().and_then(|p| std::fs::read_to_string(p).ok());
    for (k, raw) in conf.as_deref().map(pairs).into_iter().flatten() {
        let v = raw.trim().trim_matches('"');
        if let Some(slot) = color_slot(k) {
            if let Some(col) = parse_color(v) {
                c.overrides.push((slot, col));
            }
            continue;
        }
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
            "theme" => theme = Some(crate::themes::find(v)),
            "mic" => c.mic = parse_bool(v, c.mic),
            "select_delete" => c.select_delete = parse_bool(v, c.select_delete),
            "auto_update" => c.auto_update = parse_bool(v, c.auto_update),
            _ => {}
        }
    }
    // Lo elegido en el panel gana sobre rayo.conf.
    let prefs = prefs_path().and_then(|p| std::fs::read_to_string(p).ok());
    for (k, raw) in prefs.as_deref().map(pairs).into_iter().flatten() {
        let v = raw.trim();
        match k {
            "theme" => theme = Some(crate::themes::find(v)),
            "mic" => c.mic = parse_bool(v, c.mic),
            "select_delete" => c.select_delete = parse_bool(v, c.select_delete),
            "auto_update" => c.auto_update = parse_bool(v, c.auto_update),
            _ => {}
        }
    }
    c.set_theme(theme.unwrap_or(0));
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colores_propios_ganan_al_tema() {
        let mut c = Config::default();
        c.overrides.push((Slot::Bg, 0x123456));
        c.overrides.push((Slot::Ansi(3), 0xabcdef));
        c.set_theme(crate::themes::find("nord"));
        assert_eq!(c.bg, 0x123456);
        assert_eq!(c.ansi[3], 0xabcdef);
        assert_eq!(c.fg, THEMES[c.theme].fg);
    }

    #[test]
    fn tema_por_nombre() {
        assert_eq!(THEMES[crate::themes::find("Tokyo Night")].id, "tokyo-night");
        assert_eq!(crate::themes::find("no-existe"), 0);
    }
}
