//! Panel de configuracion: cuelga del engranaje de la barra, sobre la terminal.
//! Layout unico compartido por el dibujo y el hit-test (como `bar`).

use crate::bar::{self, Theme};
use crate::font::Fonts;
use crate::render::{Canvas, mix};
use crate::themes::THEMES;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    /// Dentro del panel pero sobre nada clickeable.
    None,
    Theme(usize),
    Mic,
    SelectDelete,
    AutoUpdate,
}

/// Lo que muestra el panel.
pub struct State {
    pub theme: usize,
    pub mic: bool,
    pub select_delete: bool,
    pub auto_update: bool,
    /// Subtitulo de "Actualizar solo" (estado de la ultima actualizacion).
    pub update_note: &'static str,
    pub hover: Item,
}

const TOGGLES: [(Item, &str, &str); 3] = [
    (Item::Mic, "Micrófono", "Dictado por voz"),
    (
        Item::SelectDelete,
        "Borrar selección",
        "Con Retroceso o Supr",
    ),
    (Item::AutoUpdate, "Actualizar solo", ""),
];

pub struct Panel {
    s: f64,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    pad: i32,
    head_h: i32,
    row_h: i32,
    toggle_h: i32,
    cell_h: i32,
}

impl Panel {
    /// `gear`: (x, ancho) del boton de la barra; el panel se alinea a su borde derecho.
    pub fn new(gear: (i32, i32), top: usize, width: usize, s: f64, cell_h: usize) -> Panel {
        let px = |v: f64| (v * s).round() as i32;
        let width = width as i32;
        let cell_h = cell_h as i32;
        let w = px(300.0).min(width - px(16.0)).max(px(120.0));
        let x = (gear.0 + gear.1 - w).min(width - w - px(8.0)).max(px(8.0));
        let pad = px(8.0);
        let head_h = cell_h + px(14.0);
        let row_h = (cell_h + px(14.0)).max(px(34.0));
        let toggle_h = 2 * cell_h + px(18.0);
        let h = 2 * pad + 2 * head_h + 6 * row_h + px(9.0) + TOGGLES.len() as i32 * toggle_h;
        Panel {
            s,
            x,
            y: top as i32 + px(6.0),
            w,
            h,
            pad,
            head_h,
            row_h,
            toggle_h,
            cell_h,
        }
    }

    fn px(&self, v: f64) -> i32 {
        (v * self.s).round() as i32
    }

    /// Filas de pantalla (y0, y1) que tapa el panel, sombra incluida.
    pub fn span(&self) -> (i32, i32) {
        (self.y, self.y + self.h + self.px(8.0))
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        let (x, y) = (x as i32, y as i32);
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn inner_x(&self) -> (i32, i32) {
        (self.x + self.pad, self.w - 2 * self.pad)
    }

    fn theme_row(&self, i: usize) -> (i32, i32, i32, i32) {
        let (x, w) = self.inner_x();
        let y = self.y + self.pad + self.head_h + i as i32 * self.row_h;
        (x, y, w, self.row_h)
    }

    fn divider_y(&self) -> i32 {
        self.y + self.pad + self.head_h + 6 * self.row_h + self.px(4.0)
    }

    fn options_head_y(&self) -> i32 {
        self.divider_y() + self.px(5.0)
    }

    fn toggle_row(&self, k: usize) -> (i32, i32, i32, i32) {
        let (x, w) = self.inner_x();
        let y = self.options_head_y() + self.head_h + k as i32 * self.toggle_h;
        (x, y, w, self.toggle_h)
    }

    pub fn hit(&self, x: f64, y: f64) -> Item {
        if !self.contains(x, y) {
            return Item::None;
        }
        let (x, y) = (x as i32, y as i32);
        let inside = |(rx, ry, rw, rh): (i32, i32, i32, i32)| {
            x >= rx && x < rx + rw && y >= ry && y < ry + rh
        };
        if let Some(i) = (0..THEMES.len()).find(|&i| inside(self.theme_row(i))) {
            return Item::Theme(i);
        }
        TOGGLES
            .iter()
            .enumerate()
            .find(|(k, _)| inside(self.toggle_row(*k)))
            .map_or(Item::None, |(_, t)| t.0)
    }

    pub fn draw(&self, cv: &mut Canvas, ui: &mut Fonts, th: &Theme, st: &State) {
        let (x, y, w, h) = (self.x, self.y, self.w, self.h);
        let r = self.px(10.0) as f32;
        let fg = th.fg;
        let bg = mix(th.bg, fg, 10);
        let hover_bg = mix(bg, fg, 14);
        let line_c = mix(bg, fg, 30);
        let t = (self.s as f32).max(1.0);

        // Sombra suave hacia abajo (sin tocar la barra de arriba).
        for k in 1..=6 {
            cv.round_rect_alpha(x - k, y + 2, w + 2 * k, h + k, r + k as f32, 0, 10);
        }
        cv.round_rect(x, y, w, h, r, mix(th.bg, fg, 40));
        cv.round_rect(x + 1, y + 1, w - 2, h - 2, r - 1.0, bg);

        let text_x = |rx: i32| rx + self.px(10.0);
        let mid = |ry: i32, rh: i32| ry + (rh - self.cell_h) / 2;

        // Temas.
        let (hx, hw) = self.inner_x();
        let hy = y + self.pad;
        bar::text(cv, ui, "Tema", text_x(hx), mid(hy, self.head_h), hw, th.dim);
        for (i, pal) in THEMES.iter().enumerate() {
            let (rx, ry, rw, rh) = self.theme_row(i);
            let selected = i == st.theme;
            if st.hover == Item::Theme(i) || selected {
                let c = if selected { mix(bg, fg, 20) } else { hover_bg };
                cv.round_rect(rx, ry + 1, rw, rh - 2, self.px(6.0) as f32, c);
            }
            // Muestra: fondo del tema con cuatro puntos de sus colores.
            let (sw, sh) = (self.px(46.0), self.px(20.0));
            let (sx, sy) = (text_x(rx), ry + (rh - sh) / 2);
            let sr = self.px(5.0) as f32;
            cv.round_rect(sx, sy, sw, sh, sr, line_c);
            cv.round_rect(sx + 1, sy + 1, sw - 2, sh - 2, sr - 1.0, pal.bg);
            let d = self.px(6.0);
            for (k, c) in [pal.cursor, pal.ansi[1], pal.ansi[2], pal.ansi[4]]
                .into_iter()
                .enumerate()
            {
                let dx = sx + self.px(7.0) + k as i32 * self.px(9.0);
                cv.round_rect(dx, sy + (sh - d) / 2, d, d, d as f32 / 2.0, c);
            }
            let nx = sx + sw + self.px(12.0);
            let check_w = self.px(28.0);
            bar::text(
                cv,
                ui,
                pal.label,
                nx,
                mid(ry, rh),
                rx + rw - nx - check_w,
                fg,
            );
            if selected {
                // Tilde en el color de acento.
                let (cx, cy) = ((rx + rw - self.px(14.0)) as f32, (ry + rh / 2) as f32);
                let u = self.s as f32;
                let tw = 1.8 * t;
                cv.line(cx - 9.0 * u, cy, cx - 5.0 * u, cy + 4.0 * u, tw, th.accent);
                cv.line(
                    cx - 5.0 * u,
                    cy + 4.0 * u,
                    cx + 3.0 * u,
                    cy - 5.0 * u,
                    tw,
                    th.accent,
                );
            }
        }

        // Separador + opciones.
        let dy = self.divider_y();
        cv.fill(
            text_x(hx),
            dy,
            hw - self.px(20.0),
            t.round() as i32,
            mix(bg, fg, 22),
        );
        let oy = self.options_head_y();
        bar::text(
            cv,
            ui,
            "Opciones",
            text_x(hx),
            mid(oy, self.head_h),
            hw,
            th.dim,
        );
        for (k, &(item, title, sub)) in TOGGLES.iter().enumerate() {
            let (rx, ry, rw, rh) = self.toggle_row(k);
            if st.hover == item {
                cv.round_rect(rx, ry + 1, rw, rh - 2, self.px(6.0) as f32, hover_bg);
            }
            let on = match item {
                Item::Mic => st.mic,
                Item::AutoUpdate => st.auto_update,
                _ => st.select_delete,
            };
            let sub = if item == Item::AutoUpdate {
                st.update_note
            } else {
                sub
            };
            // Interruptor a la derecha.
            let (tw, thh) = (self.px(34.0), self.px(18.0));
            let (tx, ty) = (rx + rw - tw - self.px(10.0), ry + (rh - thh) / 2);
            let track = if on { th.accent } else { mix(bg, fg, 45) };
            cv.round_rect(tx, ty, tw, thh, thh as f32 / 2.0, track);
            let kd = thh - self.px(6.0);
            let kx = if on {
                tx + tw - kd - self.px(3.0)
            } else {
                tx + self.px(3.0)
            };
            let knob = if on { 0xffffff } else { mix(bg, fg, 150) };
            cv.round_rect(kx, ty + (thh - kd) / 2, kd, kd, kd as f32 / 2.0, knob);

            let lx = text_x(rx);
            let max_w = tx - lx - self.px(8.0);
            let ly = ry + (rh - 2 * self.cell_h) / 2;
            bar::text(cv, ui, title, lx, ly, max_w, fg);
            bar::text(cv, ui, sub, lx, ly + self.cell_h, max_w, th.dim);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_test_coincide_con_filas() {
        let p = Panel::new((900, 36), 34, 1200, 1.0, 16);
        let (x, y, w, h) = p.theme_row(2);
        let c = |(x, y, w, h): (i32, i32, i32, i32)| ((x + w / 2) as f64, (y + h / 2) as f64);
        assert_eq!(p.hit(c((x, y, w, h)).0, c((x, y, w, h)).1), Item::Theme(2));
        let (cx, cy) = c(p.toggle_row(1));
        assert_eq!(p.hit(cx, cy), Item::SelectDelete);
        assert_eq!(p.hit(0.0, 0.0), Item::None);
        assert!(!p.contains(0.0, 0.0));
        // Todo el contenido cabe dentro del panel.
        let (cx, cy) = c(p.toggle_row(2));
        assert_eq!(p.hit(cx, cy), Item::AutoUpdate);
        let (_, ty, _, th) = p.toggle_row(2);
        assert!(ty + th <= p.y + p.h);
        // Alineado al borde derecho del engranaje.
        assert_eq!(p.x + p.w, 936);
    }
}
