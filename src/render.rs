//! Render por CPU a un framebuffer propio. Solo redibuja filas dañadas
//! (damage tracking de alacritty_terminal) y presenta solo esos rectangulos.

use std::num::NonZeroU32;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::index::{Column, Point};
use alacritty_terminal::selection::SelectionRange;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Term, TermDamage, point_to_viewport};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use softbuffer::Rect;

use crate::bar::{self, Hit, Layout, SearchView, TabInfo, Theme};
use crate::boxdraw;
use crate::config::Config;
use crate::font::{Fonts, Glyph};
use crate::settings::{Panel, State};

/// Vista mutable del framebuffer con rectangulo de recorte.
pub struct Canvas<'a> {
    px: &'a mut [u32],
    stride: usize,
    clip: (i32, i32, i32, i32),
}

#[inline]
pub fn mix(d: u32, s: u32, a: u32) -> u32 {
    let ia = 255 - a;
    let ch = |sh: u32| ((((s >> sh) & 255) * a + ((d >> sh) & 255) * ia + 127) / 255) << sh;
    ch(16) | ch(8) | ch(0)
}

impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut [u32], w: usize, h: usize) -> Self {
        Canvas {
            px,
            stride: w,
            clip: (0, 0, w as i32, h as i32),
        }
    }

    /// Recorta a las filas [y0, y1) sin salirse nunca del buffer: durante un
    /// resize la grilla puede tener mas filas de las que entran en el buffer.
    pub fn set_clip_rows(&mut self, y0: i32, y1: i32) {
        let h = (self.px.len() / self.stride.max(1)) as i32;
        self.clip.1 = y0.max(0);
        self.clip.3 = y1.min(h);
    }

    fn full_clip(&mut self) {
        let h = (self.px.len() / self.stride.max(1)) as i32;
        self.clip = (0, 0, self.stride as i32, h);
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        let (x0, y0, x1, y1) = (x.max(cx0), y.max(cy0), (x + w).min(cx1), (y + h).min(cy1));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for yy in y0..y1 {
            let row = yy as usize * self.stride;
            self.px[row + x0 as usize..row + x1 as usize].fill(c);
        }
    }

    pub fn fill_alpha(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32, a: u8) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.blend(xx, yy, c, a);
            }
        }
    }

    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, c: u32, a: u8) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        if a == 0 || x < cx0 || y < cy0 || x >= cx1 || y >= cy1 {
            return;
        }
        let i = y as usize * self.stride + x as usize;
        self.px[i] = if a == 255 {
            c
        } else {
            mix(self.px[i], c, a as u32)
        };
    }

    /// Rectangulo con esquinas redondeadas y antialias.
    pub fn round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: f32, c: u32) {
        self.round_rect_alpha(x, y, w, h, r, c, 255);
    }

    /// `round_rect` translucido (opacidad `a`, 0-255).
    #[allow(clippy::too_many_arguments)]
    pub fn round_rect_alpha(&mut self, x: i32, y: i32, w: i32, h: i32, r: f32, c: u32, a: u8) {
        let r = r.min(w as f32 / 2.0).min(h as f32 / 2.0);
        let (x0, y0) = (x as f32 + r, y as f32 + r);
        let (x1, y1) = ((x + w) as f32 - r, (y + h) as f32 - r);
        for py in y..y + h {
            let fy = py as f32 + 0.5;
            let dy = (y0 - fy).max(fy - y1).max(0.0);
            for px in x..x + w {
                let fx = px as f32 + 0.5;
                let dx = (x0 - fx).max(fx - x1).max(0.0);
                let cov = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                self.blend(px, py, c, (cov * a as f32) as u8);
            }
        }
    }

    /// Segmento con antialias, grosor `w`.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, w: f32, c: u32) {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len2 = dx * dx + dy * dy;
        let r = w / 2.0;
        let (bx0, bx1) = (x0.min(x1) - r - 1.0, x0.max(x1) + r + 1.0);
        let (by0, by1) = (y0.min(y1) - r - 1.0, y0.max(y1) + r + 1.0);
        for py in by0.floor() as i32..=by1.ceil() as i32 {
            for px in bx0.floor() as i32..=bx1.ceil() as i32 {
                let (qx, qy) = (px as f32 + 0.5 - x0, py as f32 + 0.5 - y0);
                let t = if len2 > 0.0 {
                    ((qx * dx + qy * dy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (ex, ey) = (qx - t * dx, qy - t * dy);
                let cov = (r + 0.5 - (ex * ex + ey * ey).sqrt()).clamp(0.0, 1.0);
                self.blend(px, py, c, (cov * 255.0) as u8);
            }
        }
    }

    pub fn glyph(&mut self, x: i32, y: i32, g: &Glyph, c: u32) {
        for row in 0..g.h {
            let yy = y + row as i32;
            if yy < self.clip.1 || yy >= self.clip.3 {
                continue;
            }
            let span = row * g.w..(row + 1) * g.w;
            let rgb = g.color.as_ref().map(|v| &v[span.clone()]);
            for (col, &a) in g.data[span].iter().enumerate() {
                if a != 0 {
                    let c = rgb.map_or(c, |v| v[col]);
                    self.blend(x + col as i32, yy, c, a);
                }
            }
        }
    }
}

#[inline]
fn pack(c: Rgb) -> u32 {
    (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32
}

#[inline]
fn scale(c: u32, f: u32) -> u32 {
    let ch = |sh: u32| (((c >> sh) & 255) * f / 100) << sh;
    ch(16) | ch(8) | ch(0)
}

pub fn build_palette(cfg: &Config) -> [u32; 269] {
    let mut p = [0u32; 269];
    p[..16].copy_from_slice(&cfg.ansi);
    let lv = [0u32, 95, 135, 175, 215, 255];
    for i in 0..216 {
        p[16 + i] = lv[i / 36] << 16 | lv[(i / 6) % 6] << 8 | lv[i % 6];
    }
    for i in 0..24 {
        let g = 8 + 10 * i as u32;
        p[232 + i] = g << 16 | g << 8 | g;
    }
    p[NamedColor::Foreground as usize] = cfg.fg;
    p[NamedColor::Background as usize] = cfg.bg;
    p[NamedColor::Cursor as usize] = cfg.cursor;
    for i in 0..8 {
        p[NamedColor::DimBlack as usize + i] = scale(cfg.ansi[i], 66);
    }
    p[NamedColor::BrightForeground as usize] = cfg.fg;
    p[NamedColor::DimForeground as usize] = scale(cfg.fg, 66);
    p
}

pub struct Renderer {
    pub fonts: Fonts,
    /// Fuente de la barra de pestañas (tamaño fijo).
    pub ui: Fonts,
    pub pad: usize,
    /// Alto de la barra superior; la grilla empieza debajo.
    pub top: usize,
    pub scale: f64,
    theme: Theme,
    pub width: usize,
    pub height: usize,
    pub cols: usize,
    pub rows: usize,
    pub palette: [u32; 269],
    pub selection_bg: u32,
    pub force_full: bool,
    /// Link bajo el mouse con Ctrl: (fila en pantalla, col inicio, col fin).
    pub link: Vec<(usize, usize, usize)>,
    last_link: Vec<(usize, usize, usize)>,
    last_sel: Option<SelectionRange>,
    dirty: Vec<bool>,
    /// Filas de pantalla (y0, y1) tapadas por el panel de configuracion: se
    /// repintan siempre que se dibuja algo, para pintar el panel encima limpio.
    pub overlay: Option<(i32, i32)>,
    /// El panel cambio: repintar lo que tapa aunque la terminal no cambie.
    pub overlay_dirty: bool,
    /// Punto en el boton de ajustes (hay una version nueva instalada).
    pub gear_badge: bool,
}

impl Renderer {
    pub fn new(fonts: Fonts, ui: Fonts, cfg: &Config) -> Self {
        Renderer {
            fonts,
            ui,
            pad: 0,
            top: 0,
            scale: 1.0,
            theme: Theme::new(cfg.bg, cfg.fg, cfg.cursor, cfg.ansi[2], cfg.ansi[3]),
            width: 0,
            height: 0,
            cols: 2,
            rows: 1,
            palette: build_palette(cfg),
            selection_bg: cfg.selection,
            force_full: true,
            link: Vec::new(),
            last_link: Vec::new(),
            last_sel: None,
            dirty: Vec::new(),
            overlay: None,
            overlay_dirty: false,
            gear_badge: false,
        }
    }

    /// Cambio de tema en vivo.
    pub fn set_colors(&mut self, cfg: &Config) {
        self.theme = Theme::new(cfg.bg, cfg.fg, cfg.cursor, cfg.ansi[2], cfg.ansi[3]);
        self.palette = build_palette(cfg);
        self.selection_bg = cfg.selection;
        self.force_full = true;
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        self.width = w as usize;
        self.height = h as usize;
        self.cols = (self.width.saturating_sub(2 * self.pad) / self.fonts.cell_w).max(2);
        self.rows =
            (self.height.saturating_sub(self.top + 2 * self.pad) / self.fonts.cell_h).max(1);
        self.force_full = true;
    }

    fn resolve(&self, c: Color, colors: &Colors) -> u32 {
        match c {
            Color::Spec(rgb) => pack(rgb),
            Color::Named(n) => colors[n].map(pack).unwrap_or(self.palette[n as usize]),
            Color::Indexed(i) => colors[i as usize]
                .map(pack)
                .unwrap_or(self.palette[i as usize]),
        }
    }

    pub fn rgb(&self, idx: usize, colors: &Colors) -> Rgb {
        colors[idx].unwrap_or_else(|| {
            let c = self.palette[idx.min(268)];
            Rgb {
                r: (c >> 16) as u8,
                g: (c >> 8) as u8,
                b: c as u8,
            }
        })
    }

    fn cell_colors(&self, cell: &Cell, colors: &Colors) -> (u32, u32) {
        let mut fg = self.resolve(cell.fg, colors);
        let mut bg = self.resolve(cell.bg, colors);
        if cell.flags.contains(Flags::DIM) {
            fg = scale(fg, 66);
        }
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if cell.flags.contains(Flags::HIDDEN) {
            fg = bg;
        }
        (fg, bg)
    }

    /// Dibuja lo dañado. Devuelve rectangulos a presentar (vacio = nada cambio).
    pub fn draw<T: EventListener>(
        &mut self,
        buf: &mut [u32],
        term: &mut Term<T>,
        focused: bool,
        buffer_lost: bool,
    ) -> Vec<Rect> {
        let mut full = self.force_full || buffer_lost;
        self.force_full = false;
        self.dirty.clear();
        self.dirty.resize(self.rows, false);
        match term.damage() {
            TermDamage::Full => full = true,
            TermDamage::Partial(it) => {
                for d in it {
                    if d.line < self.rows {
                        self.dirty[d.line] = true;
                    }
                }
            }
        }
        term.reset_damage();

        let content = term.renderable_content();
        if content.selection != self.last_sel {
            self.last_sel = content.selection;
            full = true;
        }
        if self.link != self.last_link {
            for &(row, ..) in self.link.iter().chain(&self.last_link) {
                if let Some(d) = self.dirty.get_mut(row) {
                    *d = true;
                }
            }
            self.last_link.clone_from(&self.link);
        }
        if let Some((y0, y1)) = self.overlay
            && (full || std::mem::take(&mut self.overlay_dirty) || self.dirty.iter().any(|&d| d))
        {
            let (ch, base) = (self.fonts.cell_h as i32, (self.top + self.pad) as i32);
            if y0 < base || y1 > base + self.rows as i32 * ch {
                // Toca el margen, que solo se pinta en un repintado completo.
                full = true;
            } else {
                let (r0, r1) = ((y0 - base) / ch, (y1 - base + ch - 1) / ch);
                for r in r0.max(0) as usize..(r1.max(0) as usize).min(self.rows) {
                    self.dirty[r] = true;
                }
            }
        }
        if full {
            self.dirty.iter_mut().for_each(|d| *d = true);
        }
        if !self.dirty.iter().any(|&d| d) {
            return Vec::new();
        }

        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        let pad = self.pad;
        let top = self.top;
        let colors = content.colors;
        let default_bg = self.resolve(Color::Named(NamedColor::Background), colors);
        let cursor_color = self.resolve(Color::Named(NamedColor::Cursor), colors);
        let cursor = content.cursor;
        let cursor_vp = point_to_viewport(content.display_offset, cursor.point);
        let thin = (ch / 18).max(1) as i32;

        let mut cv = Canvas::new(buf, self.width, self.height);
        if full {
            cv.fill(
                0,
                top as i32,
                self.width as i32,
                self.height as i32 - top as i32,
                default_bg,
            );
        } else {
            for (row, _) in self.dirty.iter().enumerate().filter(|(_, d)| **d) {
                cv.fill(
                    0,
                    (top + pad + row * ch) as i32,
                    self.width as i32,
                    ch as i32,
                    default_bg,
                );
            }
        }

        let off = content.display_offset as i32;
        for indexed in content.display_iter {
            let row = indexed.point.line.0 + off;
            if row < 0 || row as usize >= self.rows || !self.dirty[row as usize] {
                continue;
            }
            let row = row as usize;
            let col = indexed.point.column.0;
            let cell = indexed.cell;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) || col >= self.cols {
                continue;
            }
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let span = if wide { 2 } else { 1 };
            let (mut fg, mut bg) = self.cell_colors(cell, colors);

            if let Some(sel) = content.selection
                && sel.contains_cell(&indexed, cursor.point, cursor.shape)
            {
                bg = self.selection_bg;
            }
            let is_cursor = cursor.shape != CursorShape::Hidden
                && cursor_vp == Some(Point::new(row, Column(col)));
            let block = is_cursor && focused && cursor.shape == CursorShape::Block;
            if block {
                fg = bg;
                bg = cursor_color;
            }

            let (x, y, w) = (
                (pad + col * cw) as i32,
                (top + pad + row * ch) as i32,
                (cw * span) as i32,
            );
            cv.set_clip_rows(y, y + ch as i32);
            if bg != default_bg {
                cv.fill(x, y, w, ch as i32, bg);
            }

            let c = cell.c;
            if c != ' '
                && c != '\t'
                && !cell.flags.contains(Flags::HIDDEN)
                && !boxdraw::draw(&mut cv, c, x, y, w, ch as i32, fg)
            {
                let bold = cell.flags.contains(Flags::BOLD);
                let italic = cell.flags.contains(Flags::ITALIC);
                if let Some(g) = self.fonts.glyph_styled(c, bold, italic, wide) {
                    cv.glyph(x + g.left, y + g.top, g, fg);
                }
            }

            if cell.flags.intersects(Flags::ALL_UNDERLINES) {
                let uc = cell
                    .underline_color()
                    .map(|c| self.resolve(c, colors))
                    .unwrap_or(fg);
                let uy = y + (self.fonts.baseline + 1 + thin / 2).min(ch as i32 - thin);
                cv.fill(x, uy, w, thin, uc);
                if cell.flags.contains(Flags::DOUBLE_UNDERLINE) {
                    cv.fill(x, uy - 2 * thin, w, thin, uc);
                }
            }
            if cell.flags.contains(Flags::STRIKEOUT) {
                let sy = y + (self.fonts.baseline as f32 * 0.62) as i32;
                cv.fill(x, sy, w, thin, fg);
            }

            if is_cursor && !block {
                let chi = ch as i32;
                match cursor.shape {
                    CursorShape::Beam => cv.fill(x, y, (cw as i32 / 8).max(2), chi, cursor_color),
                    CursorShape::Underline => {
                        let t = (chi / 10).max(2);
                        cv.fill(x, y + chi - t, w, t, cursor_color)
                    }
                    _ => {
                        cv.fill(x, y, w, 1, cursor_color);
                        cv.fill(x, y + chi - 1, w, 1, cursor_color);
                        cv.fill(x, y, 1, chi, cursor_color);
                        cv.fill(x + w - 1, y, 1, chi, cursor_color);
                    }
                }
            }
        }
        for &(row, c0, c1) in &self.link {
            if !self.dirty.get(row).copied().unwrap_or(false) || c0 > c1 {
                continue;
            }
            let y = (top + pad + row * ch) as i32;
            cv.set_clip_rows(y, y + ch as i32);
            let uy = y + (self.fonts.baseline + 1 + thin / 2).min(ch as i32 - thin);
            let x = (pad + c0 * cw) as i32;
            cv.fill(x, uy, ((c1 - c0 + 1) * cw) as i32, thin, self.theme.accent);
        }
        cv.full_clip();

        let w = NonZeroU32::new(self.width as u32).unwrap();
        if full {
            return NonZeroU32::new(self.height.saturating_sub(top) as u32)
                .map(|height| Rect {
                    x: 0,
                    y: top as u32,
                    width: w,
                    height,
                })
                .into_iter()
                .collect();
        }
        // Fusiona filas contiguas en un rect cada una.
        let mut rects = Vec::new();
        let mut r = 0;
        while r < self.rows {
            if !self.dirty[r] {
                r += 1;
                continue;
            }
            let start = r;
            while r < self.rows && self.dirty[r] {
                r += 1;
            }
            rects.push(Rect {
                x: 0,
                y: (top + pad + start * ch) as u32,
                width: w,
                height: NonZeroU32::new(((r - start) * ch) as u32).unwrap(),
            });
        }
        let hmax = self.height as u32;
        rects.retain_mut(|r| {
            let end = (r.y + r.height.get()).min(hmax);
            match NonZeroU32::new(end.saturating_sub(r.y)) {
                Some(h) => {
                    r.height = h;
                    true
                }
                None => false,
            }
        });
        rects
    }

    /// Panel de configuracion encima de lo ya dibujado.
    pub fn draw_panel(&mut self, buf: &mut [u32], p: &Panel, st: &State) {
        let mut cv = Canvas::new(buf, self.width, self.height);
        p.draw(&mut cv, &mut self.ui, &self.theme, st);
    }

    /// Dibuja la barra de pestañas completa. Devuelve su rectangulo.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_bar(
        &mut self,
        buf: &mut [u32],
        tabs: &[TabInfo],
        active: usize,
        hover: Hit,
        maximized: bool,
        search: Option<&SearchView>,
        settings_open: bool,
    ) -> Option<Rect> {
        let h = self.top.min(self.height);
        let (w, hh) = (
            NonZeroU32::new(self.width as u32)?,
            NonZeroU32::new(h as u32)?,
        );
        let layout = Layout::new(
            self.width,
            self.top,
            self.scale,
            tabs.len(),
            search.is_some(),
        );
        let mut cv = Canvas::new(buf, self.width, self.height);
        cv.set_clip_rows(0, h as i32);
        bar::draw(
            &mut cv,
            &layout,
            &mut self.ui,
            &self.theme,
            tabs,
            active,
            hover,
            maximized,
            search,
            settings_open,
            self.gear_badge,
        );
        Some(Rect {
            x: 0,
            y: 0,
            width: w,
            height: hh,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::Processor;

    /// Regresion: al achicar la ventana la grilla aun tiene filas que caen
    /// bajo el buffer; dibujar ahi crasheaba (index out of bounds en blend).
    #[test]
    fn clip_no_sale_del_buffer() {
        let (w, h) = (10, 8);
        let mut px = vec![0u32; w * h];
        let mut cv = Canvas::new(&mut px, w, h);
        let g = crate::font::Glyph {
            left: 0,
            top: 0,
            w: 4,
            h: 6,
            data: vec![200; 24],
            color: None,
        };
        cv.set_clip_rows(6, 12);
        cv.glyph(2, 6, &g, 0xffffff);
        cv.fill(0, 6, 10, 6, 0xffffff);
        cv.set_clip_rows(-4, 2);
        cv.glyph(2, -4, &g, 0xffffff);
    }

    /// Vuelca un frame a un .ppm para revisarlo a ojo:
    /// `RAYO_DUMP=frame.ppm cargo test -- --ignored volcar_frame`
    #[test]
    #[ignore]
    fn volcar_frame() {
        let Some(out) = std::env::var_os("RAYO_DUMP") else {
            return;
        };
        let mut cfg = Config::default();
        if let Some(t) = std::env::var_os("RAYO_DUMP_THEME") {
            cfg.set_theme(crate::themes::find(&t.to_string_lossy()));
        }
        let fonts = Fonts::new(None, 20.0);
        let ui = fonts.derive(15.0);
        let mut r = Renderer::new(fonts, ui, &cfg);
        r.pad = 8;
        r.top = bar::height(1.0);
        let (w, h) = (900usize, 560usize);
        r.resize(w as u32, h as u32);
        let mut term = Term::new(
            alacritty_terminal::term::Config::default(),
            &TermSize::new(r.cols, r.rows),
            VoidListener,
        );
        let mut p: Processor = Processor::new();
        p.advance(
            &mut term,
            "normal \x1b[3mitálica con g y j\x1b[0m \x1b[1;3mnegrita itálica\x1b[0m\r\n  ⎿  src/main.rs:120:5 abre en VS Code\r\n● Update(src/link.rs)\r\nemoji 🚀✅😀 漢字 ⚡ \u{e0b0}\u{f09b} → ✳ ⏺\r\n"
                .as_bytes(),
        );
        r.link = vec![(1, 5, 21)];
        let mut buf = vec![0u32; w * h];
        r.draw(&mut buf, &mut term, true, true);
        let tabs = [
            TabInfo {
                title: "fish",
                mark: bar::Mark::Working,
            },
            TabInfo {
                title: "✳ Claude Code",
                mark: bar::Mark::Alert,
            },
            TabInfo {
                title: "permiso",
                mark: bar::Mark::Wait,
            },
            TabInfo {
                title: "listo",
                mark: bar::Mark::Done,
            },
        ];
        let sv = SearchView {
            query: "rayo",
            failed: false,
        };
        let search = std::env::var_os("RAYO_DUMP_SEARCH").map(|_| &sv);
        r.gear_badge = true;
        r.draw_bar(&mut buf, &tabs, 0, Hit::None, false, search, true);
        let l = bar::Layout::new(w, r.top, 1.0, tabs.len(), false);
        let p = crate::settings::Panel::new(l.gear(), r.top, w, 1.0, r.ui.cell_h);
        let st = crate::settings::State {
            theme: cfg.theme,
            select_delete: false,
            auto_update: true,
            update_note: "Versión nueva al reabrir",
            hover: crate::settings::Item::Theme(2),
        };
        r.draw_panel(&mut buf, &p, &st);
        let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
        for px in buf {
            ppm.extend_from_slice(&[(px >> 16) as u8, (px >> 8) as u8, px as u8]);
        }
        std::fs::write(out, ppm).unwrap();
    }
}
