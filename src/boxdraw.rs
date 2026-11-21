//! Dibujo procedural de box-drawing, bloques, braille y separadores powerline.
//! Encajan pixel-perfect en la celda (sin huecos entre lineas como con la fuente).
//! Claude Code usa mucho ╭─╮│╰╯ y bloques ▐▛███▜▌.

use crate::render::Canvas;

/// [arriba, derecha, abajo, izquierda]: 0 nada, 1 fina, 2 gruesa, 3 doble.
#[rustfmt::skip]
const BOX: [[u8; 4]; 128] = [
    [0,1,0,1],[0,2,0,2],[1,0,1,0],[2,0,2,0],[0,1,0,1],[0,2,0,2],[1,0,1,0],[2,0,2,0], // 2500
    [0,1,0,1],[0,2,0,2],[1,0,1,0],[2,0,2,0],[0,1,1,0],[0,2,1,0],[0,1,2,0],[0,2,2,0], // 2508
    [0,0,1,1],[0,0,1,2],[0,0,2,1],[0,0,2,2],[1,1,0,0],[1,2,0,0],[2,1,0,0],[2,2,0,0], // 2510
    [1,0,0,1],[1,0,0,2],[2,0,0,1],[2,0,0,2],[1,1,1,0],[1,2,1,0],[2,1,1,0],[1,1,2,0], // 2518
    [2,1,2,0],[2,2,1,0],[1,2,2,0],[2,2,2,0],[1,0,1,1],[1,0,1,2],[2,0,1,1],[1,0,2,1], // 2520
    [2,0,2,1],[2,0,1,2],[1,0,2,2],[2,0,2,2],[0,1,1,1],[0,1,1,2],[0,2,1,1],[0,2,1,2], // 2528
    [0,1,2,1],[0,1,2,2],[0,2,2,1],[0,2,2,2],[1,1,0,1],[1,1,0,2],[1,2,0,1],[1,2,0,2], // 2530
    [2,1,0,1],[2,1,0,2],[2,2,0,1],[2,2,0,2],[1,1,1,1],[1,1,1,2],[1,2,1,1],[1,2,1,2], // 2538
    [2,1,1,1],[1,1,2,1],[2,1,2,1],[2,1,1,2],[2,2,1,1],[1,1,2,2],[1,2,2,1],[2,2,1,2], // 2540
    [1,2,2,2],[2,1,2,2],[2,2,2,1],[2,2,2,2],[0,1,0,1],[0,2,0,2],[1,0,1,0],[2,0,2,0], // 2548
    [0,3,0,3],[3,0,3,0],[0,3,1,0],[0,1,3,0],[0,3,3,0],[0,0,1,3],[0,0,3,1],[0,0,3,3], // 2550
    [1,3,0,0],[3,1,0,0],[3,3,0,0],[1,0,0,3],[3,0,0,1],[3,0,0,3],[1,3,1,0],[3,1,3,0], // 2558
    [3,3,3,0],[1,0,1,3],[3,0,3,1],[3,0,3,3],[0,3,1,3],[0,1,3,1],[0,3,3,3],[1,3,0,3], // 2560
    [3,1,0,1],[3,3,0,3],[1,3,1,3],[3,1,3,1],[3,3,3,3],[0,1,1,0],[0,0,1,1],[1,0,0,1], // 2568
    [1,1,0,0],[0,0,0,0],[0,0,0,0],[0,0,0,0],[0,0,0,1],[1,0,0,0],[0,1,0,0],[0,0,1,0], // 2570
    [0,0,0,2],[2,0,0,0],[0,2,0,0],[0,0,2,0],[0,2,0,1],[1,0,2,0],[0,1,0,2],[2,0,1,0], // 2578
];

/// Devuelve true si el caracter se dibujo aqui (no hace falta la fuente).
pub fn draw(cv: &mut Canvas, c: char, x: i32, y: i32, w: i32, h: i32, color: u32) -> bool {
    let cp = c as u32;
    match cp {
        0x2500..=0x257F => lines(cv, cp, x, y, w, h, color),
        0x2580..=0x259F => {
            blocks(cv, cp, x, y, w, h, color);
            true
        }
        0x2800..=0x28FF => {
            braille(cv, cp - 0x2800, x, y, w, h, color);
            true
        }
        0xE0B0 | 0xE0B2 => {
            powerline(cv, cp == 0xE0B0, x, y, w, h, color);
            true
        }
        _ => false,
    }
}

struct Stroke {
    light: i32,
    heavy: i32,
    gap: i32,
    color: u32,
}

impl Stroke {
    fn thick(&self, k: u8) -> i32 {
        match k {
            0 => 0,
            2 => self.heavy,
            3 => 2 * self.gap + self.light,
            _ => self.light,
        }
    }

    fn h(&self, cv: &mut Canvas, k: u8, x0: i32, x1: i32, cy: i32) {
        if k == 0 || x1 <= x0 {
            return;
        }
        let l = self.light;
        if k == 3 {
            cv.fill(x0, cy - self.gap - l / 2, x1 - x0, l, self.color);
            cv.fill(x0, cy + self.gap - l / 2, x1 - x0, l, self.color);
        } else {
            let t = self.thick(k);
            cv.fill(x0, cy - t / 2, x1 - x0, t, self.color);
        }
    }

    fn v(&self, cv: &mut Canvas, k: u8, y0: i32, y1: i32, cx: i32) {
        if k == 0 || y1 <= y0 {
            return;
        }
        let l = self.light;
        if k == 3 {
            cv.fill(cx - self.gap - l / 2, y0, l, y1 - y0, self.color);
            cv.fill(cx + self.gap - l / 2, y0, l, y1 - y0, self.color);
        } else {
            let t = self.thick(k);
            cv.fill(cx - t / 2, y0, t, y1 - y0, self.color);
        }
    }
}

fn lines(cv: &mut Canvas, cp: u32, x: i32, y: i32, w: i32, h: i32, color: u32) -> bool {
    let [u, r, d, l] = BOX[(cp - 0x2500) as usize];
    if u | r | d | l == 0 {
        return false;
    }
    let light = (h as f32 / 18.0).round().max(1.0) as i32;
    let s = Stroke {
        light,
        heavy: light * 2,
        gap: light + 1,
        color,
    };
    let (cx, cy) = (x + w / 2, y + h / 2);

    if (0x256D..=0x2570).contains(&cp) {
        arc(cv, cp, x, y, w, h, light, color);
        return true;
    }

    // Brazos horizontales llegan al borde lejano del trazo vertical (y viceversa)
    // para que las esquinas queden rellenas.
    let tv = s.thick(u).max(s.thick(d));
    let th = s.thick(l).max(s.thick(r));
    let (vx0, vx1) = if tv > 0 {
        (cx - tv / 2, cx - tv / 2 + tv)
    } else {
        (cx, cx)
    };
    let (hy0, hy1) = if th > 0 {
        (cy - th / 2, cy - th / 2 + th)
    } else {
        (cy, cy)
    };
    s.h(cv, l, x, vx1, cy);
    s.h(cv, r, vx0, x + w, cy);
    s.v(cv, u, y, hy1, cx);
    s.v(cv, d, hy0, y + h, cx);
    true
}

/// Esquinas redondeadas ╭╮╯╰ con antialias.
#[allow(clippy::too_many_arguments)]
fn arc(cv: &mut Canvas, cp: u32, x: i32, y: i32, w: i32, h: i32, light: i32, color: u32) {
    let (sx, sy): (f32, f32) = match cp {
        0x256D => (1.0, 1.0),
        0x256E => (-1.0, 1.0),
        0x256F => (-1.0, -1.0),
        _ => (1.0, -1.0),
    };
    let t = light as f32;
    let (cx, cy) = (x + w / 2, y + h / 2);
    let lcx = (cx - light / 2) as f32 + t / 2.0;
    let lcy = (cy - light / 2) as f32 + t / 2.0;
    let r = (lcx - x as f32)
        .min((x + w) as f32 - lcx)
        .min(h as f32 / 2.0)
        .max(1.0);
    let (ax, ay) = (lcx + sx * r, lcy + sy * r);

    let hy = cy - light / 2;
    let axr = ax.round() as i32;
    if sx > 0.0 {
        cv.fill(axr, hy, x + w - axr, light, color);
    } else {
        cv.fill(x, hy, axr - x, light, color);
    }
    let vx = cx - light / 2;
    let ayr = ay.round() as i32;
    if sy > 0.0 {
        cv.fill(vx, ayr, light, y + h - ayr, color);
    } else {
        cv.fill(vx, y, light, ayr - y, color);
    }

    let (bx0, bx1) = (lcx.min(ax) - t, lcx.max(ax) + t);
    let (by0, by1) = (lcy.min(ay) - t, lcy.max(ay) + t);
    for py in by0.floor() as i32..by1.ceil() as i32 {
        for px in bx0.floor() as i32..bx1.ceil() as i32 {
            let dx = px as f32 + 0.5 - ax;
            let dy = py as f32 + 0.5 - ay;
            if dx * sx > 0.0 || dy * sy > 0.0 {
                continue;
            }
            let dist = ((dx * dx + dy * dy).sqrt() - r).abs();
            let cov = (t / 2.0 + 0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                cv.blend(px, py, color, (cov * 255.0) as u8);
            }
        }
    }
}

fn blocks(cv: &mut Canvas, cp: u32, x: i32, y: i32, w: i32, h: i32, color: u32) {
    let fy = |k: i32| (h * k + 4) / 8;
    let fx = |k: i32| (w * k + 4) / 8;
    match cp {
        0x2580 => cv.fill(x, y, w, fy(4), color),
        0x2581..=0x2587 => {
            let k = fy((cp - 0x2580) as i32);
            cv.fill(x, y + h - k, w, k, color)
        }
        0x2588 => cv.fill(x, y, w, h, color),
        0x2589..=0x258F => cv.fill(x, y, fx(8 - (cp - 0x2588) as i32), h, color),
        0x2590 => {
            let k = fx(4);
            cv.fill(x + k, y, w - k, h, color)
        }
        0x2591..=0x2593 => cv.fill_alpha(x, y, w, h, color, [64, 128, 192][(cp - 0x2591) as usize]),
        0x2594 => cv.fill(x, y, w, fy(1), color),
        0x2595 => {
            let k = fx(1);
            cv.fill(x + w - k, y, k, h, color)
        }
        _ => {
            // Cuadrantes 2596..259F. Bits: 1=sup-izq 2=sup-der 4=inf-izq 8=inf-der.
            const Q: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];
            let m = Q[(cp - 0x2596) as usize];
            let (hw, hh) = (fx(4), fy(4));
            if m & 1 != 0 {
                cv.fill(x, y, hw, hh, color)
            }
            if m & 2 != 0 {
                cv.fill(x + hw, y, w - hw, hh, color)
            }
            if m & 4 != 0 {
                cv.fill(x, y + hh, hw, h - hh, color)
            }
            if m & 8 != 0 {
                cv.fill(x + hw, y + hh, w - hw, h - hh, color)
            }
        }
    }
}

fn braille(cv: &mut Canvas, bits: u32, x: i32, y: i32, w: i32, h: i32, color: u32) {
    const POS: [(i32, i32); 8] = [
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 0),
        (1, 1),
        (1, 2),
        (0, 3),
        (1, 3),
    ];
    let d = (w / 4).max(1);
    for (i, (c, r)) in POS.iter().enumerate() {
        if bits & (1 << i) != 0 {
            let px = x + w * (2 * c + 1) / 4 - d / 2;
            let py = y + h * (2 * r + 1) / 8 - d / 2;
            cv.fill(px, py, d, d, color);
        }
    }
}

fn powerline(cv: &mut Canvas, right: bool, x: i32, y: i32, w: i32, h: i32, color: u32) {
    let half = h as f32 / 2.0;
    for row in 0..h {
        let span = w as f32 * (1.0 - (row as f32 + 0.5 - half).abs() / half);
        let full = span.floor() as i32;
        let frac = ((span - full as f32) * 255.0) as u8;
        if right {
            cv.fill(x, y + row, full, 1, color);
            cv.blend(x + full, y + row, color, frac);
        } else {
            cv.fill(x + w - full, y + row, full, 1, color);
            cv.blend(x + w - full - 1, y + row, color, frac);
        }
    }
}
