#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod boxdraw;
mod config;
mod font;
mod input;
mod render;

use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as TermEvent, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop as PtyLoop, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::tty;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, UserAttentionType, Window, WindowId};

use crate::config::Config;
use crate::font::Fonts;
use crate::render::Renderer;

const TITLE: &str = "rayo";

/// Puente: eventos del hilo PTY -> loop de winit.
/// Los Wakeup se colapsan: como mucho uno pendiente en la cola. Sin esto, salida
/// masiva inunda la cola de mensajes y Windows nunca entrega WM_PAINT.
#[derive(Clone)]
struct Proxy {
    tx: EventLoopProxy<TermEvent>,
    wake: Arc<AtomicBool>,
}

impl EventListener for Proxy {
    fn send_event(&self, ev: TermEvent) {
        if matches!(ev, TermEvent::Wakeup) && self.wake.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.tx.send_event(ev);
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
        let _ = std::process::Command::new(exe).spawn();
    }
}

struct Win {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    _ctx: softbuffer::Context<Rc<Window>>,
    r: Renderer,
    term: Arc<FairMutex<Term<Proxy>>>,
    notifier: Notifier,
    wake: Arc<AtomicBool>,
    grid: (usize, usize),
    scale: f64,
    padding: f32,
    base_pt: f32,
    font_pt: f32,
    mods: ModifiersState,
    focused: bool,
    mouse: (f64, f64),
    mouse_cell: (usize, usize),
    /// Boton reportado a la app (modo mouse).
    pressed: Option<u8>,
    selecting: bool,
    last_click: Option<(Instant, (usize, usize))>,
    clicks: u8,
    scroll_acc: f64,
    frame: Duration,
    last_frame: Option<Instant>,
    redraw_at: Option<Instant>,
}

impl Win {
    fn send(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        self.notifier.notify(bytes);
    }

    fn wsize(&self) -> WindowSize {
        WindowSize {
            num_lines: self.r.rows as u16,
            num_cols: self.r.cols as u16,
            cell_width: self.r.fonts.cell_w as u16,
            cell_height: self.r.fonts.cell_h as u16,
        }
    }

    /// Recalcula grilla tras cambio de ventana/fuente; avisa a la PTY solo si cambia.
    fn sync_grid(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.r.resize(size.width, size.height);
        let g = (self.r.cols, self.r.rows);
        if g != self.grid {
            self.grid = g;
            self.term.lock().resize(Size {
                cols: g.0,
                rows: g.1,
            });
            let ws = self.wsize();
            self.notifier.on_resize(ws);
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
        self.r.pad = (self.padding as f64 * scale).round() as usize;
        self.r.fonts.set_size(font_px(self.font_pt, scale));
    }

    fn scroll(&mut self, s: Scroll) {
        self.term.lock().scroll_display(s);
        self.window.request_redraw();
    }

    /// Al escribir: volver al fondo y limpiar seleccion.
    fn scroll_bottom(&mut self) {
        let mut t = self.term.lock();
        if t.grid().display_offset() != 0 {
            t.scroll_display(Scroll::Bottom);
        }
        t.selection = None;
    }

    fn copy(&mut self) -> bool {
        let mut term = self.term.lock();
        let Some(text) = term.selection_to_string().filter(|s| !s.is_empty()) else {
            return false;
        };
        term.selection = None;
        drop(term);
        let _ = clipboard_win::set_clipboard_string(&text.replace('\n', "\r\n"));
        self.window.request_redraw();
        true
    }

    fn paste(&mut self) {
        match clipboard_win::get_clipboard_string() {
            Ok(text) if !text.is_empty() => {
                let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
                let body = text.replace("\r\n", "\r").replace('\n', "\r");
                let out = if bracketed {
                    format!("\x1b[200~{}\x1b[201~", body.replace('\x1b', ""))
                } else {
                    body
                };
                self.scroll_bottom();
                self.send(out.into_bytes());
            }
            // Sin texto (ej. imagen copiada): Ctrl+V crudo, la app lee el portapapeles.
            _ => self.send(&b"\x16"[..]),
        }
    }

    fn cell_at(&self, x: f64, y: f64) -> (usize, usize, Side) {
        let (cw, ch) = (self.r.fonts.cell_w as f64, self.r.fonts.cell_h as f64);
        let fx = ((x - self.r.pad as f64) / cw).max(0.0);
        let fy = ((y - self.r.pad as f64) / ch).max(0.0);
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
        let off = self.term.lock().grid().display_offset() as i32;
        Point::new(Line(row as i32 - off), Column(col))
    }

    fn mouse_report(&self, button: u8, pressed: bool, col: usize, row: usize) {
        let mods = self.mods.shift_key() as u8 * 4
            + self.mods.alt_key() as u8 * 8
            + self.mods.control_key() as u8 * 16;
        if self.term.lock().mode().contains(TermMode::SGR_MOUSE) {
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
            self.wake.store(false, Ordering::Release);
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
        let Ok(mut buf) = self.surface.buffer_mut() else {
            return;
        };
        if buf.width().get() as usize != self.r.width
            || buf.height().get() as usize != self.r.height
        {
            return;
        }
        let lost = buf.age() == 0;
        let rects = {
            let mut term = self.term.lock();
            self.r.draw(&mut buf, &mut term, self.focused, lost)
        };
        if !rects.is_empty() {
            let _ = buf.present_with_damage(&rects);
        }
    }

    fn on_key(&mut self, ev: KeyEvent) {
        if ev.state != ElementState::Pressed {
            return;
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
                match code {
                    // Ctrl+C copia si hay seleccion; si no, manda ^C.
                    Some(KeyCode::KeyC) if self.copy() => return,
                    Some(KeyCode::KeyV) => return self.paste(),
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
        let app_cursor = self.term.lock().mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = input::encode(&ev, self.mods, app_cursor) {
            self.scroll_bottom();
            self.send(bytes);
        }
    }

    fn on_mouse_move(&mut self, x: f64, y: f64) {
        self.mouse = (x, y);
        let (col, row, side) = self.cell_at(x, y);
        let moved = (col, row) != self.mouse_cell;
        self.mouse_cell = (col, row);
        if self.selecting {
            let point = self.grid_point(col, row);
            if let Some(sel) = self.term.lock().selection.as_mut() {
                sel.update(point, side);
            }
            self.window.request_redraw();
            return;
        }
        if !moved || self.mods.shift_key() {
            return;
        }
        let mode = *self.term.lock().mode();
        if let Some(b) = self.pressed {
            if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                self.mouse_report(b + 32, true, col, row);
            }
        } else if mode.contains(TermMode::MOUSE_MOTION) {
            self.mouse_report(3 + 32, true, col, row);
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
        let (col, row, side) = self.cell_at(self.mouse.0, self.mouse.1);
        let mode = *self.term.lock().mode();
        // Shift fuerza seleccion local aunque la app pida el mouse.
        if mode.intersects(TermMode::MOUSE_MODE) && !self.mods.shift_key() {
            self.pressed = pressed.then_some(code);
            self.mouse_report(code, pressed, col, row);
            return;
        }
        match (button, pressed) {
            (MouseButton::Left, true) => {
                let now = Instant::now();
                self.clicks = match self.last_click {
                    Some((t, cell))
                        if cell == (col, row)
                            && now.duration_since(t) < Duration::from_millis(400) =>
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
                self.term.lock().selection = Some(Selection::new(ty, point, side));
                self.selecting = true;
                self.window.request_redraw();
            }
            (MouseButton::Left, false) => {
                self.selecting = false;
                let mut t = self.term.lock();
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
        let mode = *self.term.lock().mode();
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
}

struct App {
    cfg: Config,
    proxy: EventLoopProxy<TermEvent>,
    win: Option<Win>,
}

impl App {
    fn create(&self, el: &ActiveEventLoop) -> Result<Win, Box<dyn std::error::Error>> {
        let cfg = &self.cfg;
        let mut scale = el
            .primary_monitor()
            .map(|m| m.scale_factor())
            .unwrap_or(1.0);
        let mut fonts = Fonts::new(cfg.font.as_deref(), font_px(cfg.font_size, scale));
        let mut pad = (cfg.padding as f64 * scale).round() as usize;
        let size = PhysicalSize::new(
            (fonts.cell_w * cfg.columns + 2 * pad) as u32,
            (fonts.cell_h * cfg.rows + 2 * pad) as u32,
        );
        let attrs = Window::default_attributes()
            .with_title(TITLE)
            .with_inner_size(size)
            .with_visible(false);
        let window = Rc::new(el.create_window(attrs)?);
        if (window.scale_factor() - scale).abs() > f64::EPSILON {
            scale = window.scale_factor();
            fonts.set_size(font_px(cfg.font_size, scale));
            pad = (cfg.padding as f64 * scale).round() as usize;
        }
        window.set_ime_allowed(true);
        window.set_cursor(CursorIcon::Text);

        let ctx = softbuffer::Context::new(window.clone())?;
        let mut surface = softbuffer::Surface::new(&ctx, window.clone())?;
        let inner = window.inner_size();
        let (iw, ih) = (inner.width.max(1), inner.height.max(1));
        surface.resize(NonZeroU32::new(iw).unwrap(), NonZeroU32::new(ih).unwrap())?;
        let r = Renderer::new(fonts, pad, cfg, iw, ih);

        let tcfg = TermConfig {
            scrolling_history: cfg.scrollback,
            ..TermConfig::default()
        };
        let dims = Size {
            cols: r.cols,
            rows: r.rows,
        };
        let wake = Arc::new(AtomicBool::new(false));
        let proxy = Proxy {
            tx: self.proxy.clone(),
            wake: wake.clone(),
        };
        let term = Arc::new(FairMutex::new(Term::new(tcfg, &dims, proxy.clone())));

        tty::setup_env();
        let opts = tty::Options {
            shell: Some(tty::Shell::new(cfg.shell.clone(), Vec::new())),
            working_directory: cfg.cwd.clone(),
            drain_on_exit: false,
            env: HashMap::from([("TERM_PROGRAM".to_string(), "rayo".to_string())]),
            escape_args: false,
        };
        let ws = WindowSize {
            num_lines: r.rows as u16,
            num_cols: r.cols as u16,
            cell_width: r.fonts.cell_w as u16,
            cell_height: r.fonts.cell_h as u16,
        };
        let pty = tty::new(&opts, ws, 0)?;
        let pty_loop = PtyLoop::new(term.clone(), proxy, pty, false, false)?;
        let notifier = Notifier(pty_loop.channel());
        pty_loop.spawn();

        let frame = window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .map(|mhz| Duration::from_micros(1_000_000_000 / mhz.max(1) as u64))
            .unwrap_or(Duration::from_micros(16_667));

        let mut w = Win {
            window,
            surface,
            _ctx: ctx,
            grid: (r.cols, r.rows),
            r,
            term,
            notifier,
            wake,
            scale,
            padding: cfg.padding,
            base_pt: cfg.font_size,
            font_pt: cfg.font_size,
            mods: ModifiersState::empty(),
            focused: false,
            mouse: (0.0, 0.0),
            mouse_cell: (0, 0),
            pressed: None,
            selecting: false,
            last_click: None,
            clicks: 0,
            scroll_acc: 0.0,
            frame,
            last_frame: None,
            redraw_at: None,
        };
        // Primer frame antes de mostrar: sin destello blanco.
        w.redraw();
        w.window.set_visible(true);
        w.focused = w.window.has_focus();
        w.term.lock().is_focused = w.focused;
        w.r.force_full = true;
        w.window.request_redraw();
        Ok(w)
    }
}

impl ApplicationHandler<TermEvent> for App {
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

    fn user_event(&mut self, el: &ActiveEventLoop, ev: TermEvent) {
        let Some(w) = self.win.as_mut() else { return };
        match ev {
            // Dibujar aqui y no via request_redraw: WM_PAINT es la prioridad mas
            // baja de Windows y no llega mientras haya salida continua.
            TermEvent::Wakeup => w.schedule(),
            TermEvent::Title(t) => w.window.set_title(&t),
            TermEvent::ResetTitle => w.window.set_title(TITLE),
            TermEvent::ClipboardStore(_, s) => {
                let _ = clipboard_win::set_clipboard_string(&s);
            }
            TermEvent::ClipboardLoad(_, f) => {
                let s = clipboard_win::get_clipboard_string().unwrap_or_default();
                w.send(f(&s).into_bytes());
            }
            TermEvent::ColorRequest(i, f) => {
                let rgb = w.r.rgb(i, w.term.lock().colors());
                w.send(f(rgb).into_bytes());
            }
            TermEvent::PtyWrite(s) => w.send(s.into_bytes()),
            TermEvent::TextAreaSizeRequest(f) => {
                let ws = w.wsize();
                w.send(f(ws).into_bytes());
            }
            // BEL sin foco (ej. Claude Code esperando input/permiso) -> parpadeo en barra de tareas.
            TermEvent::Bell => {
                if !w.focused {
                    w.window
                        .request_user_attention(Some(UserAttentionType::Informational));
                }
            }
            TermEvent::ChildExit(_) | TermEvent::Exit => el.exit(),
            _ => {}
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(w) = self.win.as_mut() else { return };
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => w.schedule(),
            WindowEvent::Resized(size) => {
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
                let mut t = w.term.lock();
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
            WindowEvent::ModifiersChanged(m) => w.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } => w.on_key(event),
            WindowEvent::Ime(Ime::Commit(text)) => {
                w.scroll_bottom();
                w.send(text.into_bytes());
            }
            WindowEvent::CursorMoved { position, .. } => w.on_mouse_move(position.x, position.y),
            WindowEvent::MouseInput { state, button, .. } => w.on_mouse_button(button, state),
            WindowEvent::MouseWheel { delta, .. } => w.on_wheel(delta),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(w) = self.win.as_mut() else { return };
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
    let cfg = config::load();
    let el = EventLoop::<TermEvent>::with_user_event()
        .build()
        .expect("event loop");
    let proxy = el.create_proxy();
    let mut app = App {
        cfg,
        proxy,
        win: None,
    };
    let _ = el.run_app(&mut app);
}
