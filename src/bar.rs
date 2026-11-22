//! Barra superior propia: pestañas + botones de ventana, en lugar del marco de Windows.
//! Layout unico compartido por el dibujo y el hit-test.

use unicode_width::UnicodeWidthChar;

use crate::font::Fonts;
use crate::render::{Canvas, mix};

/// Tamaño fijo del texto de la barra (no cambia con Ctrl+=).
pub const UI_PT: f32 = 10.0;
const CLOSE_RED: u32 = 0xc42b1c;

pub fn height(scale: f64) -> usize {
    (34.0 * scale).round() as usize
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    None,
    /// Zona libre: arrastra la ventana.
    Drag,
    Tab(usize),
    TabClose(usize),
    New,
    /// Dictado de Windows (Win+H).
    Mic,
    /// Panel de configuracion.
    Settings,
    Min,
    Max,
    Close,
}

pub struct Theme {
    pub bg: u32,
    pub fg: u32,
    pub dim: u32,
    pub hover: u32,
    pub active: u32,
    pub strong: u32,
    pub accent: u32,
    /// Verde y amarillo de la paleta (estado de Claude Code).
    pub ok: u32,
    pub warn: u32,
}

impl Theme {
    pub fn new(bg: u32, fg: u32, accent: u32, ok: u32, warn: u32) -> Theme {
        let m = |a| mix(bg, fg, a);
        Theme {
            bg,
            fg,
            dim: m(130),
            hover: m(14),
            active: m(26),
            strong: m(48),
            accent,
            ok,
            warn,
        }
    }
}

/// Caja de busqueda (Ctrl+Shift+F) dibujada sobre el lado derecho de la barra.
pub struct SearchView<'a> {
    pub query: &'a str,
    /// No hay coincidencias.
    pub failed: bool,
}

/// Marca antes del titulo de una pestaña.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    None,
    /// Sono la campana estando en segundo plano.
    Alert,
    /// Claude Code trabajando: anillo.
    Working,
    /// Claude Code pide permiso o respuesta: punto amarillo.
    Wait,
    /// Claude Code termino y no se vio: punto verde.
    Done,
}

pub struct TabInfo<'a> {
    pub title: &'a str,
    pub mark: Mark,
}

pub struct Layout {
    s: f64,
    h: i32,
    tabs: Vec<(i32, i32)>,
    new: (i32, i32),
    /// Boton de microfono (opcional), a la izquierda del de configuracion.
    mic: Option<(i32, i32)>,
    /// Boton de configuracion, justo a la izquierda de los de ventana.
    gear: (i32, i32),
    /// x del primer boton de ventana; cada uno mide `bw`.
    btn: i32,
    bw: i32,
    search: bool,
}

impl Layout {
    pub fn new(width: usize, h: usize, s: f64, n: usize, search: bool, mic: bool) -> Layout {
        let px = |v: f64| (v * s).round() as i32;
        let bw = px(46.0);
        let btn = width as i32 - 3 * bw;
        let icon_w = px(36.0);
        let gear = (btn - icon_w - px(4.0), icon_w);
        let mic = mic.then_some((gear.0 - icon_w, icon_w));
        let right = mic.map_or(gear.0, |m| m.0);
        let left = px(8.0);
        let new_w = px(30.0);
        // Siempre queda un hueco libre para arrastrar la ventana.
        let avail = (right - left - new_w - px(64.0)).max(0);
        let tw = if n == 0 {
            0
        } else {
            (avail / n as i32).min(px(220.0))
        };
        Layout {
            s,
            h: h as i32,
            tabs: (0..n as i32).map(|i| (left + i * tw, tw)).collect(),
            new: (left + n as i32 * tw + px(2.0), new_w),
            mic,
            gear,
            btn,
            bw,
            search,
        }
    }

    /// Caja de busqueda: (x, y, w, h).
    fn search_box(&self) -> (i32, i32, i32, i32) {
        let right = self.mic.map_or(self.gear.0, |m| m.0);
        let w = self.px(300.0).min(right - self.px(16.0)).max(0);
        let (_, y, _, h) = self.pill((0, 0));
        (right - self.px(8.0) - w, y, w, h)
    }

    /// Boton de configuracion: (x, ancho). El panel cuelga de ahi.
    pub fn gear(&self) -> (i32, i32) {
        self.gear
    }

    pub fn px(&self, v: f64) -> i32 {
        (v * self.s).round() as i32
    }

    /// Pastilla visible de una pestaña: (x, y, w, h).
    fn pill(&self, (x, w): (i32, i32)) -> (i32, i32, i32, i32) {
        let (gx, gy) = (self.px(2.0), self.px(5.0));
        (x + gx, gy, w - 2 * gx, self.h - 2 * gy)
    }

    fn close_box(&self, tab: (i32, i32)) -> Option<(i32, i32, i32)> {
        let (x, y, w, h) = self.pill(tab);
        let size = self.px(18.0);
        (w >= self.px(72.0)).then(|| (x + w - size - self.px(5.0), y + (h - size) / 2, size))
    }

    pub fn hit(&self, x: f64, y: f64) -> Hit {
        let (x, y) = (x as i32, y as i32);
        if y < 0 || y >= self.h {
            return Hit::None;
        }
        if self.search {
            let (bx, _, bw, _) = self.search_box();
            if x >= bx - self.px(6.0) && x < bx + bw {
                return Hit::None;
            }
        }
        if x >= self.btn {
            return match (x - self.btn) / self.bw.max(1) {
                0 => Hit::Min,
                1 => Hit::Max,
                _ => Hit::Close,
            };
        }
        if x >= self.gear.0 && x < self.gear.0 + self.gear.1 {
            return Hit::Settings;
        }
        if let Some((mx, mw)) = self.mic
            && x >= mx
            && x < mx + mw
        {
            return Hit::Mic;
        }
        for (i, &t) in self.tabs.iter().enumerate() {
            if x >= t.0 && x < t.0 + t.1 {
                if let Some((cx, cy, cs)) = self.close_box(t)
                    && x >= cx
                    && x < cx + cs
                    && y >= cy
                    && y < cy + cs
                {
                    return Hit::TabClose(i);
                }
                return Hit::Tab(i);
            }
        }
        let (nx, nw) = self.new;
        if x >= nx && x < nx + nw {
            return Hit::New;
        }
        Hit::Drag
    }

    pub fn width(&self) -> i32 {
        self.btn + 3 * self.bw
    }
}

/// Texto en una linea, recortado con "…" si no cabe en `max_w`.
pub fn text(cv: &mut Canvas, ui: &mut Fonts, s: &str, x: i32, y: i32, max_w: i32, c: u32) {
    let cw = ui.cell_w as i32;
    let width = |ch: char| ch.width().unwrap_or(0) as i32 * cw;
    let total: i32 = s.chars().map(width).sum();
    let limit = if total > max_w { max_w - cw } else { max_w };
    let mut cx = x;
    for ch in s.chars() {
        let w = width(ch);
        if w == 0 {
            continue;
        }
        if cx + w - x > limit {
            if let Some(g) = ui.glyph('…', false, false) {
                cv.glyph(cx + g.left, y + g.top, g, c);
            }
            return;
        }
        if let Some(g) = ui.glyph(ch, false, w > cw) {
            cv.glyph(cx + g.left, y + g.top, g, c);
        }
        cx += w;
    }
}

pub fn cross(cv: &mut Canvas, cx: i32, cy: i32, a: i32, t: f32, c: u32) {
    let (x, y, a) = (cx as f32, cy as f32, a as f32);
    cv.line(x - a, y - a, x + a, y + a, t, c);
    cv.line(x - a, y + a, x + a, y - a, t, c);
}

fn outline(cv: &mut Canvas, x: i32, y: i32, w: i32, h: i32, t: i32, c: u32) {
    cv.fill(x, y, w, t, c);
    cv.fill(x, y + h - t, w, t, c);
    cv.fill(x, y, t, h, c);
    cv.fill(x + w - t, y, t, h, c);
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    cv: &mut Canvas,
    l: &Layout,
    ui: &mut Fonts,
    th: &Theme,
    tabs: &[TabInfo],
    active: usize,
    hover: Hit,
    maximized: bool,
    search: Option<&SearchView>,
    settings_open: bool,
    gear_badge: bool,
) {
    cv.fill(0, 0, l.width(), l.h, th.bg);
    let r = l.px(6.0) as f32;
    let t = (l.s as f32).max(1.0);
    let ti = t.round() as i32;

    for (i, (&tab, info)) in l.tabs.iter().zip(tabs).enumerate() {
        let is_active = i == active;
        let hovered = matches!(hover, Hit::Tab(j) | Hit::TabClose(j) if j == i);
        let (x, y, w, h) = l.pill(tab);
        if w <= 0 {
            continue;
        }
        if is_active {
            cv.round_rect(x, y, w, h, r, th.active);
        } else if hovered {
            cv.round_rect(x, y, w, h, r, th.hover);
        }
        let mut tx = x + l.px(10.0);
        let mut tw = w - l.px(20.0);
        if info.mark != Mark::None {
            let d = l.px(7.0);
            let (dx, dy, rd) = (tx, y + (h - d) / 2, d as f32 / 2.0);
            match info.mark {
                Mark::Working => {
                    // Anillo: punto de acento con el centro del color de la pestaña.
                    let bg = if is_active {
                        th.active
                    } else if hovered {
                        th.hover
                    } else {
                        th.bg
                    };
                    let b = (ti + 1).max(2);
                    cv.round_rect(dx, dy, d, d, rd, th.accent);
                    cv.round_rect(dx + b, dy + b, d - 2 * b, d - 2 * b, rd - b as f32, bg);
                }
                Mark::Wait => cv.round_rect(dx, dy, d, d, rd, th.warn),
                Mark::Done => cv.round_rect(dx, dy, d, d, rd, th.ok),
                _ => cv.round_rect(dx, dy, d, d, rd, th.accent),
            }
            tx += d + l.px(6.0);
            tw -= d + l.px(6.0);
        }
        if let Some((cx, cy, cs)) = l.close_box(tab).filter(|_| is_active || hovered) {
            if hover == Hit::TabClose(i) {
                cv.round_rect(cx, cy, cs, cs, r * 0.7, th.strong);
            }
            let ic = if is_active { th.fg } else { th.dim };
            cross(cv, cx + cs / 2, cy + cs / 2, l.px(4.0), t, ic);
            tw = cx - tx - l.px(4.0);
        }
        let ty = y + (h - ui.cell_h as i32) / 2;
        let tc = if is_active { th.fg } else { th.dim };
        text(cv, ui, info.title, tx, ty, tw, tc);
    }

    // Boton "+".
    let (nx, ny, nw, nh) = l.pill(l.new);
    if hover == Hit::New {
        cv.round_rect(nx, ny, nw, nh, r, th.hover);
    }
    let (cx, cy, a) = (nx + nw / 2, ny + nh / 2, l.px(5.0));
    let pc = if hover == Hit::New { th.fg } else { th.dim };
    cv.fill(cx - a, cy - ti / 2, 2 * a + 1, ti, pc);
    cv.fill(cx - ti / 2, cy - a, ti, 2 * a + 1, pc);

    // Engranaje: anillo + 8 dientes. Queda resaltado con el panel abierto.
    let (gx, gy, gw, gh) = l.pill(l.gear);
    let ghov = hover == Hit::Settings;
    let gbg = if settings_open {
        th.active
    } else if ghov {
        th.hover
    } else {
        th.bg
    };
    if gbg != th.bg {
        cv.round_rect(gx, gy, gw, gh, r, gbg);
    }
    // Icono de ajustes: tres deslizadores con su perilla en distinto lugar.
    let gc = if ghov || settings_open { th.fg } else { th.dim };
    let (cx, cy) = (gx + gw / 2, gy + gh / 2);
    let (half, gap) = (l.px(7.0), l.px(5.0));
    let kd = l.px(5.0) | 1;
    for (k, pos) in [(-1, 0.3f32), (0, 0.72), (1, 0.45)] {
        let y = cy + k * gap;
        cv.fill(cx - half, y - ti / 2, 2 * half, ti, gc);
        let kx = cx - half + (2.0 * half as f32 * pos) as i32 - kd / 2;
        cv.round_rect(
            kx - 1,
            y - kd / 2 - 1,
            kd + 2,
            kd + 2,
            (kd + 2) as f32 / 2.0,
            gbg,
        );
        cv.round_rect(kx, y - kd / 2, kd, kd, kd as f32 / 2.0, gc);
    }
    if gear_badge {
        let d = l.px(6.0);
        cv.round_rect(
            gx + gw - d - l.px(4.0),
            gy + l.px(4.0),
            d,
            d,
            d as f32 / 2.0,
            th.ok,
        );
    }

    if let Some(mic) = l.mic {
        draw_mic(cv, l, th, mic, hover == Hit::Mic);
    }

    draw_window_buttons(cv, l, th, hover, maximized);

    if let Some(sv) = search {
        draw_search(cv, l, ui, th, sv);
    }
}

/// Microfono: capsula + soporte en U + pie.
fn draw_mic(cv: &mut Canvas, l: &Layout, th: &Theme, mic: (i32, i32), mhov: bool) {
    let r = l.px(6.0) as f32;
    let t = (l.s as f32).max(1.0);
    let ti = t.round() as i32;
    let (mx, my, mw, mh) = l.pill(mic);
    if mhov {
        cv.round_rect(mx, my, mw, mh, r, th.hover);
    }
    let mc = if mhov { th.fg } else { th.dim };
    let (cx, cy) = (mx + mw / 2, my + mh / 2 - l.px(2.0));
    let (bw, bh) = (l.px(6.0), l.px(9.0));
    cv.round_rect(
        cx - bw / 2,
        cy - bh + l.px(2.0),
        bw,
        bh,
        bw as f32 / 2.0,
        mc,
    );
    let ra = l.px(5.0) as f32;
    let (fx, fy) = (cx as f32, cy as f32);
    let pts: Vec<(f32, f32)> = (0..=6)
        .map(|k| {
            let a = std::f32::consts::PI * k as f32 / 6.0;
            (fx + ra * a.cos(), fy + ra * a.sin())
        })
        .collect();
    for w in pts.windows(2) {
        cv.line(w[0].0, w[0].1, w[1].0, w[1].1, t, mc);
    }
    let stem = cy + ra as i32;
    cv.fill(cx - ti / 2, stem, ti, l.px(3.0), mc);
    cv.fill(cx - l.px(3.0), stem + l.px(3.0), l.px(6.0) + 1, ti, mc);
}

/// Minimizar / maximizar / cerrar (estilo Windows 11, lineas finas).
fn draw_window_buttons(cv: &mut Canvas, l: &Layout, th: &Theme, hover: Hit, maximized: bool) {
    let t = (l.s as f32).max(1.0);
    let ti = t.round() as i32;
    for (k, hit) in [Hit::Min, Hit::Max, Hit::Close].into_iter().enumerate() {
        let bx = l.btn + k as i32 * l.bw;
        let hov = hover == hit;
        if hov {
            let c = if hit == Hit::Close {
                CLOSE_RED
            } else {
                th.hover
            };
            cv.fill(bx, 0, l.bw, l.h, c);
        }
        let c = match (hov, hit) {
            (true, Hit::Close) => 0xffffff,
            (true, _) => th.fg,
            _ => th.dim,
        };
        let (cx, cy, a) = (bx + l.bw / 2, l.h / 2, l.px(5.0));
        match hit {
            Hit::Min => cv.fill(cx - a, cy, 2 * a, ti, c),
            Hit::Max if maximized => {
                let o = l.px(2.0);
                outline(cv, cx - a, cy - a + o, 2 * a - o, 2 * a - o, ti, c);
                cv.fill(cx - a + o, cy - a, 2 * a - o, ti, c);
                cv.fill(cx + a - ti, cy - a, ti, 2 * a - o, c);
            }
            Hit::Max => outline(cv, cx - a, cy - a, 2 * a, 2 * a, ti, c),
            _ => cross(cv, cx, cy, a, t, c),
        }
    }
}

fn draw_search(cv: &mut Canvas, l: &Layout, ui: &mut Fonts, th: &Theme, sv: &SearchView) {
    let r = l.px(6.0) as f32;
    let ti = (l.s as f32).max(1.0).round() as i32;
    {
        let (x, y, w, h) = l.search_box();
        // Tapa pestañas que queden debajo.
        cv.fill(x - l.px(6.0), 0, w + l.px(6.0), l.h, th.bg);
        cv.round_rect(x, y, w, h, r, th.active);
        cv.round_rect(x, y + h - ti.max(2), w, ti.max(2), 1.0, th.accent);
        let ty = y + (h - ui.cell_h as i32) / 2;
        let cw = ui.cell_w as i32;
        let label = "Buscar ";
        let lx = x + l.px(10.0);
        text(cv, ui, label, lx, ty, w, th.dim);
        let qx = lx + label.chars().count() as i32 * cw;
        let max_q = (x + w - l.px(10.0) - qx).max(0);
        let qc = if sv.failed { 0xe06c75 } else { th.fg };
        // Si no cabe, mostrar el final de lo escrito.
        let fit = (max_q / cw.max(1) - 1).max(0) as usize;
        let n = sv.query.chars().count();
        let shown: String = sv.query.chars().skip(n.saturating_sub(fit)).collect();
        text(cv, ui, &shown, qx, ty, max_q, qc);
        let caret_x = qx
            + shown
                .chars()
                .map(|c| c.width().unwrap_or(0) as i32)
                .sum::<i32>()
                * cw;
        cv.fill(caret_x, ty, ti.max(1), ui.cell_h as i32, th.accent);
    }
}
