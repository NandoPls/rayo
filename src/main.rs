#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bar;
mod boxdraw;
mod claude;
mod config;
mod crash;
mod font;
mod input;
mod link;
mod render;
mod search;
mod session;
mod settings;
mod themes;
mod update;
mod win32;

use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as TermEvent, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop as PtyLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::tty;
use clipboard_win::formats;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::window::{CursorIcon, Icon, ResizeDirection, UserAttentionType, Window, WindowId};

use crate::bar::{Hit, Layout, Mark, SearchView, TabInfo};
use crate::config::Config;
use crate::font::Fonts;
use crate::render::{Renderer, mix};

const TITLE: &str = "rayo";
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Evento para el loop de winit, etiquetado con su pestaña.
enum Ev {
    /// De la PTY.
    Term(u64, TermEvent),
    /// Aviso de un hook de Claude Code (ver `claude`).
    Claude(u64, claude::State),
    /// Termino una actualizacion (ver `update`).
    Updated(update::Outcome),
}

/// Puente: eventos del hilo PTY -> loop de winit.
/// Los Wakeup se colapsan: como mucho uno pendiente en la cola. Sin esto, salida
/// masiva inunda la cola de mensajes y Windows nunca entrega WM_PAINT.
#[derive(Clone)]
struct Proxy {
    tx: EventLoopProxy<Ev>,
    wake: Arc<AtomicBool>,
    tab: u64,
}

impl EventListener for Proxy {
    fn send_event(&self, ev: TermEvent) {
        if matches!(ev, TermEvent::Wakeup) && self.wake.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.tx.send_event(Ev::Term(self.tab, ev));
    }
}

struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

fn font_px(pt: f32, scale: f64) -> f32 {
    pt * 96.0 / 72.0 * scale as f32
}

fn new_window() {
    if let Ok(exe) = std::env::current_exe() {
        // `--new`: ventana limpia, sin reabrir la sesion guardada.
        let _ = std::process::Command::new(exe).arg("--new").spawn();
    }
}

/// "pwsh.exe -NoLogo" -> "pwsh".
fn shell_name(shell: &str) -> String {
    let first = shell.split_whitespace().next().unwrap_or(shell);
    Path::new(first.trim_matches('"'))
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(TITLE)
        .to_string()
}

/// `cd` en PowerShell no cambia la carpeta real del proceso, que es lo que rayo
/// lee para guardar la sesion y abrir pestañas nuevas. Se envuelve el prompt
/// (despues del perfil, asi respeta prompts propios) para sincronizarla.
/// Solo si la linea del shell no trae ya su propio -Command/-File.
fn shell_cmdline(shell: &str) -> String {
    let name = shell_name(shell).to_ascii_lowercase();
    let lower = shell.to_ascii_lowercase();
    let own_cmd = ["-c ", "-command", "-file", "-f ", "-encodedcommand", "-e "]
        .iter()
        .any(|f| lower.contains(f));
    if !(name == "pwsh" || name == "powershell") || own_cmd {
        return shell.to_string();
    }
    const HOOK: &str = "$global:__rayoPrompt = $function:prompt; \
        function global:prompt { \
        if ($PWD.Provider.Name -eq 'FileSystem') { [Environment]::CurrentDirectory = $PWD.ProviderPath }; \
        & $global:__rayoPrompt }";
    let utf16: Vec<u8> = HOOK.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!("{shell} -NoExit -EncodedCommand {}", base64(&utf16))
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() {
                T[(n >> (18 - 6 * i)) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    out
}

/// PowerShell/cmd ponen la ruta completa del .exe como titulo: mostrar solo el nombre.
fn clean_title(t: String) -> String {
    let lower = t.to_ascii_lowercase();
    if lower.ends_with(".exe") && t.contains('\\') {
        return shell_name(t.rsplit('\\').next().unwrap_or(&t));
    }
    t
}

fn quote_path(p: &str) -> String {
    if p.contains(' ') {
        format!("\"{p}\"")
    } else {
        p.to_string()
    }
}

struct Tab {
    id: u64,
    /// PID del shell (para leer su carpeta actual).
    pid: Option<u32>,
    term: Arc<FairMutex<Term<Proxy>>>,
    notifier: Notifier,
    wake: Arc<AtomicBool>,
    title: Option<String>,
    /// Sono la campana estando en segundo plano.
    alert: bool,
    /// Lo que avisaron los hooks de Claude Code.
    claude: claude::State,
}

impl Tab {
    fn mark(&self) -> Mark {
        match self.claude {
            claude::State::Wait => Mark::Wait,
            claude::State::Done => Mark::Done,
            claude::State::Working => Mark::Working,
            claude::State::Off if self.alert => Mark::Alert,
            claude::State::Off => Mark::None,
        }
    }

    /// El usuario ya vio la pestaña: "termino" deja de marcarse.
    fn seen(&mut self) {
        if self.claude == claude::State::Done {
            self.claude = claude::State::Off;
        }
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}

/// Busqueda en el historial (Ctrl+Shift+F).
#[derive(Default)]
struct Search {
    query: String,
    /// Coincidencia actual: (inicio, fin).
    m: Option<(Point, Point)>,
    failed: bool,
}

struct Win {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    _ctx: softbuffer::Context<Rc<Window>>,
    r: Renderer,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    tx: EventLoopProxy<Ev>,
    shell: String,
    cwd: Option<PathBuf>,
    scrollback: usize,
    default_title: String,
    grid: (usize, usize),
    scale: f64,
    padding: f32,
    base_pt: f32,
    font_pt: f32,
    mods: ModifiersState,
    focused: bool,
    maximized: bool,
    exit: bool,
    mouse: (f64, f64),
    mouse_cell: (usize, usize),
    cursor: CursorIcon,
    /// Boton reportado a la app (modo mouse).
    pressed: Option<u8>,
    selecting: bool,
    last_click: Option<(Instant, (usize, usize))>,
    clicks: u8,
    scroll_acc: f64,
    hover: Hit,
    /// Boton de la barra presionado; actua al soltar encima.
    bar_press: Hit,
    bar_dirty: bool,
    drag_tab: Option<usize>,
    last_bar_click: Option<Instant>,
    frame: Duration,
    last_frame: Option<Instant>,
    redraw_at: Option<Instant>,
    editor: Option<String>,
    /// Link bajo el mouse con Ctrl apretado.
    link: Option<link::Link>,
    /// Celda (col, fila, offset) donde se calculo `link`.
    link_at: Option<(usize, usize, usize)>,
    /// Carpetas del arbol de procesos de la pestaña (perezosas, ver `link::Bases`).
    link_bases: Option<link::Bases>,
    search: Option<Search>,
    /// Tema y opciones del panel (se guardan en prefs).
    cfg: Config,
    /// Panel de configuracion abierto, con lo que hay bajo el mouse.
    settings: Option<settings::Item>,
    /// Resultado de la ultima actualizacion automatica.
    updated: Option<update::Outcome>,
}

impl Win {
    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn send(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        self.tab().notifier.notify(bytes);
    }

    fn wsize(&self) -> WindowSize {
        WindowSize {
            num_lines: self.r.rows as u16,
            num_cols: self.r.cols as u16,
            cell_width: self.r.fonts.cell_w as u16,
            cell_height: self.r.fonts.cell_h as u16,
        }
    }

    fn spawn_tab(&mut self, cwd: Option<PathBuf>) -> Result<(), Box<dyn std::error::Error>> {
        let id = self.next_id;
        self.next_id += 1;
        let wake = Arc::new(AtomicBool::new(false));
        let proxy = Proxy {
            tx: self.tx.clone(),
            wake: wake.clone(),
            tab: id,
        };
        let tcfg = TermConfig {
            scrolling_history: self.scrollback,
            ..TermConfig::default()
        };
        let dims = Size {
            cols: self.r.cols,
            rows: self.r.rows,
        };
        let term = Arc::new(FairMutex::new(Term::new(tcfg, &dims, proxy.clone())));
        term.lock().is_focused = self.focused;
        let opts = tty::Options {
            shell: Some(tty::Shell::new(shell_cmdline(&self.shell), Vec::new())),
            working_directory: cwd,
            drain_on_exit: false,
            env: HashMap::from([
                ("TERM_PROGRAM".to_string(), "rayo".to_string()),
                ("RAYO_PIPE".to_string(), claude::pipe_name()),
                ("RAYO_TAB".to_string(), id.to_string()),
            ]),
            escape_args: false,
        };
        let pty = tty::new(&opts, self.wsize(), id)?;
        let pid = pty.child_watcher().pid().map(|p| p.get());
        let pty_loop = PtyLoop::new(term.clone(), proxy, pty, false, false)?;
        let notifier = Notifier(pty_loop.channel());
        pty_loop.spawn();
        self.tabs.push(Tab {
            id,
            pid,
            term,
            notifier,
            wake,
            title: None,
            alert: false,
            claude: claude::State::Off,
        });
        self.select(self.tabs.len() - 1);
        Ok(())
    }

    /// Pestaña nueva en la carpeta actual del shell de la pestaña activa.
    fn new_tab(&mut self) {
        let cwd = self
            .tabs
            .get(self.active)
            .and_then(|t| t.pid)
            .and_then(win32::process_cwd)
            .or(self.cwd.clone());
        if let Err(e) = self.spawn_tab(cwd) {
            eprintln!("rayo: {e}");
        }
    }

    fn select(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.search.take().is_some()
            && let Some(t) = self.tabs.get(self.active)
        {
            t.term.lock().selection = None;
        }
        self.clear_link();
        self.link_bases = None;
        let changed = i != self.active;
        let report = |t: &Tab, on: bool| {
            let mut term = t.term.lock();
            term.is_focused = on;
            if term.mode().contains(TermMode::FOCUS_IN_OUT) {
                drop(term);
                t.notifier
                    .notify(if on { &b"\x1b[I"[..] } else { &b"\x1b[O"[..] });
            }
        };
        if changed && self.focused {
            if let Some(old) = self.tabs.get(self.active) {
                report(old, false);
            }
            report(&self.tabs[i], true);
        }
        self.active = i;
        self.tabs[i].alert = false;
        self.tabs[i].seen();
        self.selecting = false;
        self.pressed = None;
        self.r.force_full = true;
        self.bar_dirty = true;
        self.update_title();
        self.window.request_redraw();
    }

    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            session::clear();
            self.exit = true;
            return;
        }
        let next = if i < self.active {
            self.active - 1
        } else {
            self.active.min(self.tabs.len() - 1)
        };
        // Forzar `select` aunque el indice coincida: el contenido cambio.
        self.active = usize::MAX;
        self.select(next);
    }

    /// Cerrar la ventana guardando la carpeta actual de cada pestaña.
    fn quit(&mut self) {
        let dirs: Vec<PathBuf> = self
            .tabs
            .iter()
            .filter_map(|t| t.pid.and_then(win32::process_cwd).or(self.cwd.clone()))
            .collect();
        if !dirs.is_empty() {
            session::save(&dirs, self.active.min(dirs.len() - 1));
        }
        self.exit = true;
    }

    fn cycle(&mut self, d: isize) {
        let n = self.tabs.len() as isize;
        self.select(((self.active as isize + d).rem_euclid(n)) as usize);
    }

    fn update_title(&self) {
        let t = self.tab().title.as_deref().unwrap_or(&self.default_title);
        self.window.set_title(t);
    }

    /// Recalcula grilla tras cambio de ventana/fuente; avisa a las PTY solo si cambia.
    fn sync_grid(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.r.resize(size.width, size.height);
        self.bar_dirty = true;
        let g = (self.r.cols, self.r.rows);
        if g != self.grid {
            self.grid = g;
            let ws = self.wsize();
            for t in &mut self.tabs {
                t.term.lock().resize(Size {
                    cols: g.0,
                    rows: g.1,
                });
                t.notifier.on_resize(ws);
            }
        }
        self.window.request_redraw();
    }

    fn set_font(&mut self, pt: f32) {
        self.font_pt = pt.clamp(5.0, 72.0);
        self.r.fonts.set_size(font_px(self.font_pt, self.scale));
        self.sync_grid();
    }

    fn set_scale(&mut self, scale: f64) {
        self.scale = scale;
        self.r.scale = scale;
        self.r.pad = (self.padding as f64 * scale).round() as usize;
        self.r.top = bar::height(scale);
        self.r.fonts.set_size(font_px(self.font_pt, scale));
        self.r.ui.set_size(font_px(bar::UI_PT, scale));
    }

    fn scroll(&mut self, s: Scroll) {
        self.tab().term.lock().scroll_display(s);
        self.window.request_redraw();
    }

    /// Al escribir: volver al fondo y limpiar seleccion.
    fn scroll_bottom(&mut self) {
        let mut t = self.tab().term.lock();
        if t.grid().display_offset() != 0 {
            t.scroll_display(Scroll::Bottom);
        }
        t.selection = None;
    }

    fn copy(&mut self) -> bool {
        let mut term = self.tab().term.lock();
        let Some(text) = term.selection_to_string().filter(|s| !s.is_empty()) else {
            return false;
        };
        term.selection = None;
        drop(term);
        let _ = clipboard_win::set_clipboard_string(&text.replace('\n', "\r\n"));
        self.window.request_redraw();
        true
    }

    fn paste_text(&mut self, text: &str) {
        let bracketed = self
            .tab()
            .term
            .lock()
            .mode()
            .contains(TermMode::BRACKETED_PASTE);
        let body = text.replace("\r\n", "\r").replace('\n', "\r");
        let out = if bracketed {
            format!("\x1b[200~{}\x1b[201~", body.replace('\x1b', ""))
        } else {
            body
        };
        self.scroll_bottom();
        self.send(out.into_bytes());
    }

    fn paste(&mut self) {
        if let Ok(text) = clipboard_win::get_clipboard_string()
            && !text.is_empty()
        {
            return self.paste_text(&text);
        }
        // Imagen (Lightshot, recortes, navegador): Claude Code en Windows la
        // lee del portapapeles con Alt+V, no con Ctrl+V.
        if clipboard_win::is_format_avail(formats::CF_DIB)
            || clipboard_win::is_format_avail(formats::CF_BITMAP)
        {
            self.scroll_bottom();
            return self.send(&b"\x1bv"[..]);
        }
        // Archivos copiados en el Explorador: pegar sus rutas.
        if let Ok(files) = clipboard_win::get_clipboard::<Vec<String>, _>(formats::FileList)
            && !files.is_empty()
        {
            let s: Vec<String> = files.iter().map(|f| quote_path(f)).collect();
            self.paste_text(&s.join(" "));
        }
    }

    fn layout(&self) -> Layout {
        Layout::new(
            self.r.width,
            self.r.top,
            self.scale,
            self.tabs.len(),
            self.search.is_some(),
            self.cfg.mic,
        )
    }

    fn bar_hit(&self, x: f64, y: f64) -> Hit {
        self.layout().hit(x, y)
    }

    fn panel(&self) -> settings::Panel {
        settings::Panel::new(
            self.layout().gear(),
            self.r.top,
            self.r.width,
            self.scale,
            self.r.ui.cell_h,
        )
    }

    fn panel_contains(&self, x: f64, y: f64) -> bool {
        self.settings.is_some() && self.panel().contains(x, y)
    }

    fn settings_toggle(&mut self) {
        if self.settings.is_some() {
            return self.settings_close();
        }
        self.settings = Some(settings::Item::None);
        self.clear_link();
        self.r.overlay_dirty = true;
        self.bar_dirty = true;
        self.window.request_redraw();
    }

    fn settings_close(&mut self) {
        if self.settings.take().is_some() {
            self.r.overlay = None;
            self.r.force_full = true;
            self.bar_dirty = true;
            self.window.request_redraw();
        }
    }

    fn settings_hover(&mut self, it: settings::Item) {
        if self.settings.is_some_and(|h| h != it) {
            self.settings = Some(it);
            self.r.overlay_dirty = true;
            self.window.request_redraw();
        }
    }

    /// Click en el panel: aplica al instante y guarda en prefs.
    fn settings_pick(&mut self, it: settings::Item) {
        match it {
            settings::Item::None => return,
            settings::Item::Theme(i) => {
                self.cfg.set_theme(i);
                self.r.set_colors(&self.cfg);
                let c = &self.cfg;
                win32::style(&self.window, mix(c.bg, c.fg, 40), !c.light);
            }
            settings::Item::Mic => self.cfg.mic = !self.cfg.mic,
            settings::Item::SelectDelete => self.cfg.select_delete = !self.cfg.select_delete,
            settings::Item::AutoUpdate => self.cfg.auto_update = !self.cfg.auto_update,
        }
        self.cfg.save_prefs();
        self.r.force_full = true;
        self.bar_dirty = true;
        self.window.request_redraw();
    }

    /// Retroceso/Supr con texto marcado en la linea del cursor: lleva el cursor
    /// justo despues de lo marcado y manda un retroceso por caracter. El shell
    /// no deja borrar el prompt, asi que marcar de mas no rompe nada.
    /// `false` = no aplica (otra linea, vim, cursor oculto): tecla normal.
    fn delete_selection(&mut self) -> bool {
        let term = self.tab().term.lock();
        let mode = *term.mode();
        if mode.contains(TermMode::ALT_SCREEN) || !mode.contains(TermMode::SHOW_CURSOR) {
            return false;
        }
        let Some(sel) = term.selection.as_ref().and_then(|s| s.to_range(&term)) else {
            return false;
        };
        let cur = term.grid().cursor.point;
        if sel.is_block || sel.start.line != cur.line || sel.end.line != cur.line {
            return false;
        }
        let cells = search::row(&term, cur.line.0, false);
        drop(term);
        // Blancos al final de la linea no son texto: la flecha no pasa del final.
        let last = cells
            .iter()
            .rev()
            .find(|&&(_, c)| c != ' ' && c != '\0')
            .map_or(0, |&(col, _)| col)
            .max(cur.column.0.saturating_sub(1));
        let (a, b) = (sel.start.column.0, sel.end.column.0.min(last));
        if a > b {
            return false;
        }
        let n = cells
            .iter()
            .filter(|&&(col, _)| col >= a && col <= b)
            .count();
        // Movimientos en caracteres (no celdas: los anchos ocupan dos).
        let at = cells
            .iter()
            .position(|&(col, _)| col >= cur.column.0)
            .unwrap_or(cells.len());
        let to = cells
            .iter()
            .position(|&(col, _)| col > b)
            .unwrap_or(cells.len());
        let (left, right) = if mode.contains(TermMode::APP_CURSOR) {
            ("\x1bOD", "\x1bOC")
        } else {
            ("\x1b[D", "\x1b[C")
        };
        let mut out = if to >= at {
            right.repeat(to - at)
        } else {
            left.repeat(at - to)
        };
        out.push_str(&"\x7f".repeat(n));
        self.scroll_bottom();
        self.send(out.into_bytes());
        self.window.request_redraw();
        true
    }

    /// Borde para redimensionar (la ventana no tiene marco de Windows).
    fn edge(&self, x: f64, y: f64) -> Option<ResizeDirection> {
        if self.maximized {
            return None;
        }
        let b = (6.0 * self.scale).max(4.0);
        let (w, h) = (self.r.width as f64, self.r.height as f64);
        let (l, r, t, bo) = (x < b, x >= w - b, y < b, y >= h - b);
        use ResizeDirection::*;
        Some(match (l, r, t, bo) {
            (true, _, true, _) => NorthWest,
            (_, true, true, _) => NorthEast,
            (true, _, _, true) => SouthWest,
            (_, true, _, true) => SouthEast,
            (true, ..) => West,
            (_, true, ..) => East,
            (_, _, true, _) => North,
            (_, _, _, true) => South,
            _ => return None,
        })
    }

    fn set_hover(&mut self, h: Hit) {
        if h != self.hover {
            self.hover = h;
            self.bar_dirty = true;
            self.window.request_redraw();
        }
    }

    fn set_cursor(&mut self, c: CursorIcon) {
        if c != self.cursor {
            self.cursor = c;
            self.window.set_cursor(c);
        }
    }

    fn cell_at(&self, x: f64, y: f64) -> (usize, usize, Side) {
        let (cw, ch) = (self.r.fonts.cell_w as f64, self.r.fonts.cell_h as f64);
        let fx = ((x - self.r.pad as f64) / cw).max(0.0);
        let fy = ((y - (self.r.top + self.r.pad) as f64) / ch).max(0.0);
        let col = (fx as usize).min(self.r.cols - 1);
        let row = (fy as usize).min(self.r.rows - 1);
        let side = if fx as usize >= self.r.cols || fx.fract() >= 0.5 {
            Side::Right
        } else {
            Side::Left
        };
        (col, row, side)
    }

    fn grid_point(&self, col: usize, row: usize) -> Point {
        let off = self.tab().term.lock().grid().display_offset() as i32;
        Point::new(Line(row as i32 - off), Column(col))
    }

    fn mouse_report(&self, button: u8, pressed: bool, col: usize, row: usize) {
        let mods = self.mods.shift_key() as u8 * 4
            + self.mods.alt_key() as u8 * 8
            + self.mods.control_key() as u8 * 16;
        if self.tab().term.lock().mode().contains(TermMode::SGR_MOUSE) {
            let end = if pressed { 'M' } else { 'm' };
            self.send(
                format!("\x1b[<{};{};{}{}", button + mods, col + 1, row + 1, end).into_bytes(),
            );
        } else if col < 223 && row < 223 {
            let b = if pressed { button } else { 3 } + mods;
            self.send(vec![
                0x1b,
                b'[',
                b'M',
                32 + b,
                33 + col as u8,
                33 + row as u8,
            ]);
        }
    }

    /// Dibuja ya si paso un frame desde el ultimo; si no, agenda para el limite.
    /// Tope = tasa de refresco del monitor: con salida masiva no se dibuja mas de
    /// lo visible, y una tecla suelta se pinta al instante.
    fn schedule(&mut self) {
        let now = Instant::now();
        let next = self.last_frame.map_or(now, |l| l + self.frame);
        if now >= next {
            self.redraw_at = None;
            self.last_frame = Some(now);
            // Rearmar el aviso de la PTY justo antes de leer el estado: lo que
            // llegue despues genera un unico Wakeup nuevo.
            self.tab().wake.store(false, Ordering::Release);
            self.redraw();
        } else if self.redraw_at.is_none() {
            self.redraw_at = Some(next);
        }
    }

    fn redraw(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        // El contenido bajo el mouse pudo cambiar (salida nueva, scroll).
        if self.mods.control_key() {
            self.link_at = None;
            self.update_link();
        }
        let panel = self.settings.map(|hover| {
            let st = settings::State {
                theme: self.cfg.theme,
                mic: self.cfg.mic,
                select_delete: self.cfg.select_delete,
                auto_update: self.cfg.auto_update,
                update_note: self.update_note(),
                hover,
            };
            (self.panel(), st)
        });
        self.r.overlay = panel.as_ref().map(|(p, _)| p.span());
        let Ok(mut buf) = self.surface.buffer_mut() else {
            return;
        };
        if buf.width().get() as usize != self.r.width
            || buf.height().get() as usize != self.r.height
        {
            return;
        }
        let lost = buf.age() == 0;
        let bar = self.bar_dirty || lost || self.r.force_full;
        let mut rects = {
            let mut term = self.tabs[self.active].term.lock();
            self.r.draw(&mut buf, &mut term, self.focused, lost)
        };
        // Lo que tapa el panel se acaba de repintar: dibujarlo encima.
        if let Some((p, st)) = &panel
            && !rects.is_empty()
        {
            self.r.draw_panel(&mut buf, p, st);
        }
        if bar {
            self.bar_dirty = false;
            let infos: Vec<TabInfo> = self
                .tabs
                .iter()
                .map(|t| TabInfo {
                    title: t.title.as_deref().unwrap_or(&self.default_title),
                    mark: t.mark(),
                })
                .collect();
            let hover = if self.bar_press != Hit::None {
                self.bar_press
            } else {
                self.hover
            };
            let sv = self.search.as_ref().map(|s| SearchView {
                query: &s.query,
                failed: s.failed,
            });
            rects.extend(self.r.draw_bar(
                &mut buf,
                &infos,
                self.active,
                hover,
                self.maximized,
                sv.as_ref(),
                self.cfg.mic,
                self.settings.is_some(),
            ));
        }
        if !rects.is_empty() {
            let _ = buf.present_with_damage(&rects);
        }
    }

    fn on_key(&mut self, ev: KeyEvent) {
        if ev.state != ElementState::Pressed {
            return;
        }
        if self.settings.is_some() && ev.logical_key == Key::Named(NamedKey::Escape) {
            return self.settings_close();
        }
        if self.search.is_some() && self.search_key(&ev) {
            return;
        }
        // Esc interrumpe a Claude Code sin que corra el hook Stop.
        if ev.logical_key == Key::Named(NamedKey::Escape) {
            let a = self.active;
            if matches!(
                self.tabs[a].claude,
                claude::State::Working | claude::State::Wait
            ) {
                self.tabs[a].claude = claude::State::Off;
                self.bar_dirty = true;
            }
        }
        let (ctrl, shift, alt) = (
            self.mods.control_key(),
            self.mods.shift_key(),
            self.mods.alt_key(),
        );
        if ctrl && !alt {
            let code = match ev.physical_key {
                PhysicalKey::Code(c) => Some(c),
                _ => None,
            };
            if shift {
                match code {
                    Some(KeyCode::KeyC) => {
                        self.copy();
                        return;
                    }
                    Some(KeyCode::KeyV) => return self.paste(),
                    Some(KeyCode::KeyN) => return new_window(),
                    Some(KeyCode::KeyT) => return self.new_tab(),
                    Some(KeyCode::KeyD) => return self.new_tab(),
                    Some(KeyCode::KeyF) => return self.search_toggle(),
                    Some(KeyCode::KeyW) => return self.close_tab(self.active),
                    Some(KeyCode::Tab) => return self.cycle(-1),
                    _ => {}
                }
            }
            if let Key::Character(s) = ev.key_without_modifiers() {
                match s.as_str() {
                    "+" | "=" => return self.set_font(self.font_pt + 1.0),
                    "-" => return self.set_font(self.font_pt - 1.0),
                    "0" => return self.set_font(self.base_pt),
                    _ => {}
                }
            }
            if !shift {
                let digit = match code {
                    Some(KeyCode::Digit1) => Some(0),
                    Some(KeyCode::Digit2) => Some(1),
                    Some(KeyCode::Digit3) => Some(2),
                    Some(KeyCode::Digit4) => Some(3),
                    Some(KeyCode::Digit5) => Some(4),
                    Some(KeyCode::Digit6) => Some(5),
                    Some(KeyCode::Digit7) => Some(6),
                    Some(KeyCode::Digit8) => Some(7),
                    // Ctrl+9 = ultima, como en el navegador.
                    Some(KeyCode::Digit9) => Some(self.tabs.len() - 1),
                    _ => None,
                };
                if let Some(i) = digit {
                    return self.select(i);
                }
                match code {
                    Some(KeyCode::Tab) => return self.cycle(1),
                    // Ctrl+C copia si hay seleccion; si no, manda ^C.
                    Some(KeyCode::KeyC) if self.copy() => return,
                    Some(KeyCode::KeyV) => return self.paste(),
                    // Ctrl+W cierra la pestaña, como en el navegador
                    // (se pierde el ^W "borrar palabra" de bash/readline).
                    Some(KeyCode::KeyW) => return self.close_tab(self.active),
                    // Claude Code deshace con Ctrl+_; ^Z no le hace nada en Windows.
                    Some(KeyCode::KeyZ)
                        if self.tab().pid.is_some_and(|p| win32::runs(p, "claude.exe")) =>
                    {
                        self.scroll_bottom();
                        return self.send(&b""[..]);
                    }
                    _ => {}
                }
            }
        }
        if shift && !ctrl && !alt {
            match ev.logical_key {
                Key::Named(NamedKey::PageUp) => return self.scroll(Scroll::PageUp),
                Key::Named(NamedKey::PageDown) => return self.scroll(Scroll::PageDown),
                _ => {}
            }
        }
        if self.search.is_some() {
            return;
        }
        if self.cfg.select_delete
            && !ctrl
            && !alt
            && !shift
            && matches!(
                ev.logical_key,
                Key::Named(NamedKey::Backspace | NamedKey::Delete)
            )
            && self.delete_selection()
        {
            return;
        }
        let app_cursor = self.tab().term.lock().mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = input::encode(&ev, self.mods, app_cursor) {
            self.scroll_bottom();
            self.send(bytes);
        }
    }

    fn search_toggle(&mut self) {
        if self.search.is_some() {
            return self.search_close();
        }
        self.search = Some(Search::default());
        self.bar_dirty = true;
        self.window.request_redraw();
    }

    fn search_close(&mut self) {
        if self.search.take().is_some() {
            self.tab().term.lock().selection = None;
            self.bar_dirty = true;
            self.window.request_redraw();
        }
    }

    /// Teclas mientras la busqueda esta abierta. `false` = seguir con los atajos.
    fn search_key(&mut self, ev: &KeyEvent) -> bool {
        let (ctrl, alt, shift) = (
            self.mods.control_key(),
            self.mods.alt_key(),
            self.mods.shift_key(),
        );
        let Some(s) = self.search.as_mut() else {
            return false;
        };
        match &ev.logical_key {
            Key::Named(NamedKey::Escape) => self.search_close(),
            Key::Named(NamedKey::Enter) => {
                // Enter = mas arriba (mas antiguo), Shift+Enter = mas abajo.
                self.search_step(Some(!shift));
            }
            Key::Named(NamedKey::Backspace) => {
                if ctrl {
                    s.query.clear();
                } else {
                    s.query.pop();
                }
                self.search_update();
            }
            _ if ctrl && !alt && ev.physical_key == PhysicalKey::Code(KeyCode::KeyV) => {
                let clip = clipboard_win::get_clipboard_string().unwrap_or_default();
                s.query.push_str(clip.lines().next().unwrap_or(""));
                self.search_update();
            }
            _ if ctrl || alt => return false,
            Key::Named(NamedKey::PageUp | NamedKey::PageDown) if shift => return false,
            _ => {
                if let Some(t) = ev
                    .text
                    .as_ref()
                    .filter(|t| !t.chars().any(char::is_control))
                {
                    s.query.push_str(t);
                    self.search_update();
                }
            }
        }
        true
    }

    fn search_input(&mut self, text: &str) {
        if let Some(s) = self.search.as_mut() {
            s.query.push_str(text);
            self.search_update();
        }
    }

    /// La consulta cambio: buscar de nuevo desde el final del historial.
    fn search_update(&mut self) {
        if let Some(s) = self.search.as_mut() {
            s.m = None;
        }
        self.search_step(None);
    }

    /// `up`: None = desde el final; Some(true) = mas antiguo; Some(false) = mas nuevo.
    fn search_step(&mut self, up: Option<bool>) {
        let Some(s) = self.search.as_mut() else {
            return;
        };
        let mut term = self.tabs[self.active].term.lock();
        match search::Query::new(&s.query) {
            Some(q) => {
                let from = up.and(s.m.map(|m| m.0));
                s.m = search::find(&term, &q, from, up.unwrap_or(true));
                s.failed = s.m.is_none();
            }
            None => {
                s.m = None;
                s.failed = false;
            }
        }
        term.selection = s.m.map(|(a, b)| {
            let mut sel = Selection::new(SelectionType::Simple, a, Side::Left);
            sel.update(b, Side::Right);
            sel
        });
        if let Some((a, _)) = s.m {
            term.scroll_to_point(a);
        }
        drop(term);
        self.bar_dirty = true;
        self.window.request_redraw();
    }

    /// (columna, caracter) de una fila visible.
    fn clear_link(&mut self) {
        self.link = None;
        self.link_at = None;
        if !std::mem::take(&mut self.r.link).is_empty() {
            self.window.request_redraw();
        }
    }

    /// Con Ctrl apretado: subraya la URL o ruta existente bajo el mouse.
    fn update_link(&mut self) {
        let (x, y) = self.mouse;
        let over_term =
            y >= self.r.top as f64 && self.edge(x, y).is_none() && !self.panel_contains(x, y);
        if !self.mods.control_key() || !over_term || self.selecting || self.drag_tab.is_some() {
            if self.link.is_some() {
                self.clear_link();
                self.set_cursor(if over_term {
                    CursorIcon::Text
                } else {
                    CursorIcon::Default
                });
            }
            return;
        }
        let (col, row, _) = self.cell_at(x, y);
        let off = self.tab().term.lock().grid().display_offset();
        if self.link_at == Some((col, row, off)) {
            return;
        }
        self.link_at = Some((col, row, off));
        // La fila del mouse y hasta 3 vecinas por lado: el link puede seguir ahi.
        let first = row.saturating_sub(3);
        let rows: Vec<link::Row> = {
            let term = self.tab().term.lock();
            let (cols, off) = (term.columns(), off as i32);
            (first..(row + 4).min(term.screen_lines()))
                .map(|r| {
                    let line = Line(r as i32 - off);
                    link::Row {
                        cells: search::row(&term, line.0, false),
                        wrapped: term.grid()[line][Column(cols - 1)]
                            .flags
                            .contains(Flags::WRAPLINE),
                    }
                })
                .collect()
        };
        let pid = self.tab().pid;
        let bases = self.link_bases.get_or_insert_with(|| link::Bases::new(pid));
        self.link = link::find_wrapped(&rows, row - first, col, self.r.cols, bases);
        let spans: Vec<_> = self.link.as_ref().map_or(Vec::new(), |l| {
            l.spans.iter().map(|&(k, a, b)| (first + k, a, b)).collect()
        });
        if spans != self.r.link {
            self.r.link = spans;
            self.window.request_redraw();
        }
        self.set_cursor(if self.link.is_some() {
            CursorIcon::Pointer
        } else {
            CursorIcon::Text
        });
    }

    fn on_mods(&mut self, m: ModifiersState) {
        let was_ctrl = self.mods.control_key();
        self.mods = m;
        if was_ctrl && !m.control_key() {
            self.link_bases = None;
        }
        if was_ctrl != m.control_key() {
            self.link_at = None;
            self.update_link();
        }
    }

    fn on_mouse_move(&mut self, x: f64, y: f64) {
        self.mouse = (x, y);
        // Arrastrar una pestaña la reordena.
        if let Some(i) = self.drag_tab {
            if let Hit::Tab(j) | Hit::TabClose(j) = self.bar_hit(x, y)
                && j != i
            {
                self.tabs.swap(i, j);
                self.active = j;
                self.drag_tab = Some(j);
                self.bar_dirty = true;
                self.window.request_redraw();
            }
            return;
        }
        if self.selecting || self.pressed.is_some() {
            return self.term_motion(x, y);
        }
        if self.settings.is_some() {
            let p = self.panel();
            if p.contains(x, y) {
                self.settings_hover(p.hit(x, y));
                self.set_hover(Hit::None);
                self.set_cursor(CursorIcon::Default);
                return;
            }
            self.settings_hover(settings::Item::None);
        }
        if let Some(d) = self.edge(x, y) {
            self.set_hover(Hit::None);
            self.set_cursor(d.into());
        } else if y < self.r.top as f64 {
            let h = self.bar_hit(x, y);
            self.set_hover(h);
            self.set_cursor(CursorIcon::Default);
        } else {
            self.set_hover(Hit::None);
            if self.link.is_none() {
                self.set_cursor(CursorIcon::Text);
            }
            self.term_motion(x, y);
        }
        self.update_link();
    }

    fn term_motion(&mut self, x: f64, y: f64) {
        let (col, row, side) = self.cell_at(x, y);
        let moved = (col, row) != self.mouse_cell;
        self.mouse_cell = (col, row);
        if self.selecting {
            let point = self.grid_point(col, row);
            if let Some(sel) = self.tab().term.lock().selection.as_mut() {
                sel.update(point, side);
            }
            self.window.request_redraw();
            return;
        }
        if !moved || self.mods.shift_key() {
            return;
        }
        let mode = *self.tab().term.lock().mode();
        if let Some(b) = self.pressed {
            if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                self.mouse_report(b + 32, true, col, row);
            }
        } else if mode.contains(TermMode::MOUSE_MOTION) {
            self.mouse_report(3 + 32, true, col, row);
        }
    }

    fn on_bar_press(&mut self, button: MouseButton, x: f64, y: f64) {
        let hit = self.bar_hit(x, y);
        match (button, hit) {
            (MouseButton::Left, Hit::Tab(i)) => {
                self.select(i);
                self.drag_tab = Some(i);
            }
            (MouseButton::Left, Hit::Drag) => {
                let now = Instant::now();
                if self
                    .last_bar_click
                    .is_some_and(|t| now.duration_since(t) < DOUBLE_CLICK)
                {
                    self.last_bar_click = None;
                    self.window.set_maximized(!self.maximized);
                } else {
                    self.last_bar_click = Some(now);
                    let _ = self.window.drag_window();
                }
            }
            (
                MouseButton::Left,
                Hit::TabClose(_)
                | Hit::New
                | Hit::Mic
                | Hit::Settings
                | Hit::Min
                | Hit::Max
                | Hit::Close,
            ) => {
                self.bar_press = hit;
                self.bar_dirty = true;
                self.window.request_redraw();
            }
            (MouseButton::Middle, Hit::Tab(i) | Hit::TabClose(i)) => self.close_tab(i),
            (MouseButton::Middle, Hit::Drag) => self.new_tab(),
            _ => {}
        }
    }

    fn on_bar_release(&mut self, x: f64, y: f64) {
        let press = std::mem::replace(&mut self.bar_press, Hit::None);
        self.bar_dirty = true;
        self.window.request_redraw();
        if self.bar_hit(x, y) != press {
            return;
        }
        match press {
            Hit::TabClose(i) => self.close_tab(i),
            Hit::New => self.new_tab(),
            Hit::Mic => win32::dictate(),
            Hit::Settings => self.settings_toggle(),
            Hit::Min => self.window.set_minimized(true),
            Hit::Max => self.window.set_maximized(!self.maximized),
            Hit::Close => self.quit(),
            _ => {}
        }
    }

    fn on_mouse_button(&mut self, button: MouseButton, state: ElementState) {
        let code = match button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return,
        };
        let pressed = state == ElementState::Pressed;
        let (x, y) = self.mouse;
        if !pressed && button == MouseButton::Left {
            self.drag_tab = None;
            if self.bar_press != Hit::None {
                return self.on_bar_release(x, y);
            }
        }
        if pressed && !self.selecting && self.pressed.is_none() {
            if button == MouseButton::Left
                && let Some(d) = self.edge(x, y)
            {
                let _ = self.window.drag_resize_window(d);
                return;
            }
            // Panel abierto: click adentro lo usa; afuera lo cierra (en la
            // terminal ese click no hace nada mas; en la barra sigue normal).
            if self.settings.is_some() {
                let p = self.panel();
                if p.contains(x, y) {
                    if button == MouseButton::Left {
                        self.settings_pick(p.hit(x, y));
                    }
                    return;
                }
                let on_gear = y < self.r.top as f64 && self.bar_hit(x, y) == Hit::Settings;
                if !on_gear {
                    self.settings_close();
                    if y >= self.r.top as f64 {
                        return;
                    }
                }
            }
            if y < self.r.top as f64 {
                return self.on_bar_press(button, x, y);
            }
            // Ctrl+click: abrir link (antes que el modo mouse de la app).
            if button == MouseButton::Left && self.mods.control_key() {
                self.link_at = None;
                self.update_link();
                if let Some(f) = self.link.take() {
                    link::open(&f.target, self.editor.as_deref());
                    self.clear_link();
                    return;
                }
            }
        }

        let (col, row, side) = self.cell_at(x, y);
        let mode = *self.tab().term.lock().mode();
        // Shift fuerza seleccion local aunque la app pida el mouse.
        if mode.intersects(TermMode::MOUSE_MODE) && !self.mods.shift_key() {
            if !pressed && self.pressed.is_none() {
                return;
            }
            self.pressed = pressed.then_some(code);
            self.mouse_report(code, pressed, col, row);
            return;
        }
        match (button, pressed) {
            (MouseButton::Left, true) => {
                let now = Instant::now();
                self.clicks = match self.last_click {
                    Some((t, cell))
                        if cell == (col, row) && now.duration_since(t) < DOUBLE_CLICK =>
                    {
                        self.clicks % 3 + 1
                    }
                    _ => 1,
                };
                self.last_click = Some((now, (col, row)));
                let ty = match self.clicks {
                    1 => SelectionType::Simple,
                    2 => SelectionType::Semantic,
                    _ => SelectionType::Lines,
                };
                let point = self.grid_point(col, row);
                self.tab().term.lock().selection = Some(Selection::new(ty, point, side));
                self.selecting = true;
                self.window.request_redraw();
            }
            (MouseButton::Left, false) => {
                self.selecting = false;
                let mut t = self.tab().term.lock();
                if t.selection.as_ref().is_some_and(|s| s.is_empty()) {
                    t.selection = None;
                }
                drop(t);
                self.window.request_redraw();
            }
            // Click derecho: copia si hay seleccion, si no pega (como Windows Terminal).
            (MouseButton::Right, true) => {
                if !self.copy() {
                    self.paste();
                }
            }
            (MouseButton::Middle, true) => self.paste(),
            _ => {}
        }
    }

    fn on_wheel(&mut self, delta: MouseScrollDelta) {
        if self.mouse.1 < self.r.top as f64 || self.panel_contains(self.mouse.0, self.mouse.1) {
            return;
        }
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => y as f64 * 3.0,
            MouseScrollDelta::PixelDelta(p) => p.y / self.r.fonts.cell_h as f64,
        };
        self.scroll_acc += lines;
        let n = self.scroll_acc.trunc() as i32;
        if n == 0 {
            return;
        }
        self.scroll_acc -= n as f64;
        let mode = *self.tab().term.lock().mode();
        let shift = self.mods.shift_key();
        if mode.intersects(TermMode::MOUSE_MODE) && !shift {
            let (col, row, _) = self.cell_at(self.mouse.0, self.mouse.1);
            let b = if n > 0 { 64 } else { 65 };
            for _ in 0..n.unsigned_abs() {
                self.mouse_report(b, true, col, row);
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && !shift {
            // less/vim sin modo mouse: rueda = flechas.
            let seq: &[u8] = match (n > 0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            self.send(seq.repeat(n.unsigned_abs() as usize));
        } else {
            self.scroll(Scroll::Delta(n));
        }
    }

    fn on_updated(&mut self, o: update::Outcome) {
        self.updated = Some(o);
        self.r.gear_badge = o == update::Outcome::Installed;
        self.r.overlay_dirty = true;
        self.bar_dirty = true;
        self.window.request_redraw();
    }

    fn update_note(&self) -> &'static str {
        match self.updated {
            Some(update::Outcome::Installed) => "Versión nueva al reabrir",
            Some(update::Outcome::Failed) => "Falló: ver update.log",
            None if update::available() => "Desde git, cada 6 h",
            None => "Solo en la copia instalada",
        }
    }

    fn on_claude(&mut self, id: u64, st: claude::State) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.tabs[i].claude = st;
        // Termino a la vista: no hace falta marcarlo.
        if i == self.active && self.focused {
            self.tabs[i].seen();
        }
        self.bar_dirty = true;
        self.window.request_redraw();
    }

    fn on_term_event(&mut self, id: u64, ev: TermEvent) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let active = i == self.active;
        let reply = |w: &Self, s: String| w.tabs[i].notifier.notify(s.into_bytes());
        match ev {
            // Dibujar aqui y no via request_redraw: WM_PAINT es la prioridad mas
            // baja de Windows y no llega mientras haya salida continua.
            // Pestañas de fondo no dibujan; su estado se lee al activarlas.
            TermEvent::Wakeup if active => self.schedule(),
            TermEvent::Title(s) => {
                self.tabs[i].title = Some(clean_title(s));
                self.title_changed(active);
            }
            TermEvent::ResetTitle => {
                self.tabs[i].title = None;
                self.title_changed(active);
            }
            TermEvent::ClipboardStore(_, s) => {
                let _ = clipboard_win::set_clipboard_string(&s);
            }
            TermEvent::ClipboardLoad(_, f) => {
                let s = clipboard_win::get_clipboard_string().unwrap_or_default();
                reply(self, f(&s));
            }
            TermEvent::ColorRequest(c, f) => {
                let rgb = self.r.rgb(c, self.tabs[i].term.lock().colors());
                reply(self, f(rgb));
            }
            TermEvent::PtyWrite(s) => reply(self, s),
            TermEvent::TextAreaSizeRequest(f) => reply(self, f(self.wsize())),
            // BEL (ej. Claude Code termino o pide permiso): punto en la pestaña si
            // no esta a la vista, y parpadeo en la barra de tareas si no hay foco.
            TermEvent::Bell => {
                if !active {
                    self.tabs[i].alert = true;
                    self.bar_dirty = true;
                    self.window.request_redraw();
                }
                if !self.focused {
                    self.window
                        .request_user_attention(Some(UserAttentionType::Informational));
                }
            }
            TermEvent::ChildExit(_) | TermEvent::Exit => self.close_tab(i),
            _ => {}
        }
    }

    fn title_changed(&mut self, active: bool) {
        self.bar_dirty = true;
        self.window.request_redraw();
        if active {
            self.update_title();
        }
    }
}

struct App {
    cfg: Config,
    proxy: EventLoopProxy<Ev>,
    win: Option<Win>,
    /// Pestañas a reabrir (sesion anterior).
    restore: Option<session::Session>,
}

impl App {
    fn create(&self, el: &ActiveEventLoop) -> Result<Win, Box<dyn std::error::Error>> {
        let cfg = &self.cfg;
        let mut scale = el
            .primary_monitor()
            .map(|m| m.scale_factor())
            .unwrap_or(1.0);
        let fonts = Fonts::new(cfg.font.as_deref(), font_px(cfg.font_size, scale));
        let ui = fonts.derive(font_px(bar::UI_PT, scale));
        let r = Renderer::new(fonts, ui, cfg);
        let pad = (cfg.padding as f64 * scale).round() as usize;
        let size = PhysicalSize::new(
            (r.fonts.cell_w * cfg.columns + 2 * pad) as u32,
            (r.fonts.cell_h * cfg.rows + 2 * pad + bar::height(scale)) as u32,
        );
        let attrs = Window::default_attributes()
            .with_title(TITLE)
            .with_inner_size(size)
            .with_min_inner_size(LogicalSize::new(360.0, 160.0))
            .with_decorations(false)
            .with_undecorated_shadow(true)
            // Icono embebido en el exe (assets/rayo.rc, ordinal 1): barra de tareas y Alt+Tab.
            .with_window_icon(Icon::from_resource(1, None).ok())
            .with_taskbar_icon(Icon::from_resource(1, None).ok())
            .with_visible(false);
        let window = Rc::new(el.create_window(attrs)?);
        scale = window.scale_factor();
        win32::style(&window, mix(cfg.bg, cfg.fg, 40), !cfg.light);
        window.set_ime_allowed(true);

        let ctx = softbuffer::Context::new(window.clone())?;
        let mut surface = softbuffer::Surface::new(&ctx, window.clone())?;
        let inner = window.inner_size();
        let (iw, ih) = (inner.width.max(1), inner.height.max(1));
        surface.resize(NonZeroU32::new(iw).unwrap(), NonZeroU32::new(ih).unwrap())?;

        let frame = window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .map(|mhz| Duration::from_micros(1_000_000_000 / mhz.max(1) as u64))
            .unwrap_or(Duration::from_micros(16_667));

        tty::setup_env();
        let mut w = Win {
            maximized: window.is_maximized(),
            window,
            surface,
            _ctx: ctx,
            r,
            tabs: Vec::new(),
            active: 0,
            next_id: 0,
            tx: self.proxy.clone(),
            shell: cfg.shell.clone(),
            cwd: cfg.cwd.clone(),
            scrollback: cfg.scrollback,
            default_title: shell_name(&cfg.shell),
            grid: (0, 0),
            scale,
            padding: cfg.padding,
            base_pt: cfg.font_size,
            font_pt: cfg.font_size,
            mods: ModifiersState::empty(),
            focused: false,
            exit: false,
            mouse: (0.0, 0.0),
            mouse_cell: (0, 0),
            cursor: CursorIcon::Default,
            pressed: None,
            selecting: false,
            last_click: None,
            clicks: 0,
            scroll_acc: 0.0,
            hover: Hit::None,
            bar_press: Hit::None,
            bar_dirty: true,
            drag_tab: None,
            last_bar_click: None,
            frame,
            last_frame: None,
            redraw_at: None,
            editor: cfg.editor.clone(),
            link: None,
            link_at: None,
            link_bases: None,
            search: None,
            cfg: cfg.clone(),
            settings: None,
            updated: None,
        };
        w.set_scale(scale);
        w.r.resize(iw, ih);
        w.grid = (w.r.cols, w.r.rows);
        match &self.restore {
            Some(s) => {
                for d in &s.dirs {
                    w.spawn_tab(Some(d.clone()))?;
                }
                w.select(s.active);
            }
            None => w.spawn_tab(cfg.cwd.clone())?,
        }
        // Primer frame antes de mostrar: sin destello blanco.
        w.redraw();
        w.window.set_visible(true);
        w.focused = w.window.has_focus();
        w.tab().term.lock().is_focused = w.focused;
        w.r.force_full = true;
        w.window.request_redraw();
        Ok(w)
    }
}

impl ApplicationHandler<Ev> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_none() {
            match self.create(el) {
                Ok(w) => self.win = Some(w),
                Err(e) => {
                    eprintln!("rayo: {e}");
                    el.exit();
                }
            }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: Ev) {
        let Some(w) = self.win.as_mut().filter(|w| !w.exit) else {
            return;
        };
        match ev {
            Ev::Term(tab, ev) => w.on_term_event(tab, ev),
            Ev::Claude(tab, st) => w.on_claude(tab, st),
            Ev::Updated(o) => w.on_updated(o),
        }
        if w.exit {
            el.exit();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(w) = self.win.as_mut().filter(|w| !w.exit) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => w.quit(),
            WindowEvent::RedrawRequested => w.schedule(),
            WindowEvent::Resized(size) => {
                w.maximized = w.window.is_maximized();
                if let (Some(sw), Some(sh)) =
                    (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                {
                    let _ = w.surface.resize(sw, sh);
                    w.sync_grid();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                w.set_scale(scale_factor);
                w.sync_grid();
            }
            WindowEvent::Focused(f) => {
                w.focused = f;
                if f {
                    let a = w.active;
                    w.tabs[a].seen();
                    w.bar_dirty = true;
                }
                let mut t = w.tab().term.lock();
                t.is_focused = f;
                let report = t.mode().contains(TermMode::FOCUS_IN_OUT);
                drop(t);
                if report {
                    w.send(if f { &b"\x1b[I"[..] } else { &b"\x1b[O"[..] });
                }
                w.r.force_full = true;
                w.window.request_redraw();
            }
            WindowEvent::Occluded(false) => {
                w.r.force_full = true;
                w.window.request_redraw();
            }
            WindowEvent::ModifiersChanged(m) => w.on_mods(m.state()),
            WindowEvent::KeyboardInput { event, .. } => w.on_key(event),
            WindowEvent::Ime(Ime::Commit(text)) if w.search.is_some() => w.search_input(&text),
            WindowEvent::Ime(Ime::Commit(text)) => {
                w.scroll_bottom();
                w.send(text.into_bytes());
            }
            WindowEvent::CursorMoved { position, .. } => w.on_mouse_move(position.x, position.y),
            WindowEvent::CursorLeft { .. } => {
                w.set_hover(Hit::None);
                w.clear_link();
                w.cursor = CursorIcon::Default;
            }
            WindowEvent::MouseInput { state, button, .. } => w.on_mouse_button(button, state),
            WindowEvent::MouseWheel { delta, .. } => w.on_wheel(delta),
            // Arrastrar archivos a la ventana pega su ruta (Claude Code lee imagenes asi).
            WindowEvent::DroppedFile(path) => {
                let p = quote_path(&path.to_string_lossy());
                w.paste_text(&format!("{p} "));
            }
            _ => {}
        }
        if w.exit {
            el.exit();
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(w) = self.win.as_mut().filter(|w| !w.exit) else {
            return;
        };
        if w.redraw_at.is_some_and(|t| Instant::now() >= t) {
            w.schedule();
        }
        match w.redraw_at {
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn main() {
    crash::install();
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--hook") {
        return claude::hook(&args.next().unwrap_or_default());
    }
    let mut cfg = config::load();
    let fresh = std::env::args_os().skip(1).any(|a| a == "--new");
    let mut asked_dir = false;
    // `rayo.exe <carpeta>`: abrir ahi (menu contextual del Explorador).
    // `"C:\"` llega como `C:"` (la \ escapa la comilla): se limpia y se vuelve a
    // `C:\` (`C:` solo es "la carpeta actual de C:", no la raiz).
    if let Some(dir) = std::env::args_os()
        .skip(1)
        .map(|a| {
            let s = a.to_string_lossy();
            let s = s.trim_end_matches(|c: char| c == '"' || c.is_whitespace());
            PathBuf::from(if s.ends_with(':') {
                format!("{s}\\")
            } else {
                s.to_string()
            })
        })
        .find(|p| p.is_dir())
    {
        cfg.cwd = Some(dir);
        asked_dir = true;
    }
    // Sin carpeta pedida ni `--new`: reabrir las pestañas de la ultima vez.
    let restore = (!fresh && !asked_dir).then(session::load).flatten();
    let el = EventLoop::<Ev>::with_user_event()
        .build()
        .expect("event loop");
    let proxy = el.create_proxy();
    let tx = proxy.clone();
    claude::serve(move |tab, st| {
        let _ = tx.send_event(Ev::Claude(tab, st));
    });
    if cfg.auto_update && update::available() {
        let tx = proxy.clone();
        update::spawn(move |o| {
            let _ = tx.send_event(Ev::Updated(o));
        });
    }
    let mut app = App {
        cfg,
        proxy,
        win: None,
        restore,
    };
    let _ = el.run_app(&mut app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn hook_solo_en_powershell() {
        assert!(shell_cmdline("pwsh.exe -NoLogo").contains("-EncodedCommand"));
        assert!(shell_cmdline("powershell.exe").contains("-EncodedCommand"));
        assert_eq!(shell_cmdline("cmd.exe"), "cmd.exe");
        assert_eq!(shell_cmdline("pwsh -Command x"), "pwsh -Command x");
    }
}
