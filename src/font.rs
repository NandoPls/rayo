//! Fuentes con ab_glyph (parseo perezoso por glifo) sobre archivos mapeados en
//! memoria: cargar Microsoft YaHei o Segoe UI Emoji no cuesta RAM hasta que se
//! usa un glifo. Fallbacks se abren solo cuando la fuente principal no tiene el caracter.

use std::collections::HashMap;
use std::env;
use std::fs::File;
use std::path::{Path, PathBuf};

use ab_glyph::{Font, FontRef, PxScale, VariableFont, point};

pub struct Glyph {
    /// Offset desde la esquina superior izquierda de la celda.
    pub left: i32,
    pub top: i32,
    pub w: usize,
    pub h: usize,
    /// Cobertura 0..255, ya con correccion gamma.
    pub data: Vec<u8>,
}

struct Fallback {
    path: PathBuf,
    /// None = no intentado; Some(None) = fallo al cargar.
    font: Option<Option<FontRef<'static>>>,
}

pub struct Fonts {
    regular: FontRef<'static>,
    bold: Option<FontRef<'static>>,
    fallbacks: Vec<Fallback>,
    px: f32,
    pub cell_w: usize,
    pub cell_h: usize,
    pub baseline: i32,
    cache: HashMap<(char, u8), Option<Glyph>>,
    lut: [u8; 256],
}

const PRIMARY: &[&str] = &["CascadiaMono.ttf", "consola.ttf", "cour.ttf"];
const BOLD_FILES: &[(&str, &str)] = &[("consola.ttf", "consolab.ttf"), ("cour.ttf", "courbd.ttf")];
const FALLBACK: &[&str] = &[
    "seguisym.ttf",
    "seguiemj.ttf",
    "segoeui.ttf",
    "msyh.ttc",
    "msgothic.ttc",
    "malgun.ttf",
];

fn font_dirs() -> Vec<PathBuf> {
    let win = env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into());
    let mut v = vec![win.join("Fonts")];
    if let Some(la) = env::var_os("LOCALAPPDATA") {
        v.push(PathBuf::from(la).join("Microsoft\\Windows\\Fonts"));
    }
    v
}

fn find(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    font_dirs()
        .into_iter()
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Mapea el archivo y lo deja vivo todo el proceso (las fuentes nunca se liberan).
fn load(path: &Path) -> Option<FontRef<'static>> {
    let file = File::open(path).ok()?;
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    let data: &'static [u8] = Box::leak(Box::new(map));
    FontRef::try_from_slice_and_index(data, 0).ok()
}

struct Raster {
    w: usize,
    h: usize,
    left: i32,
    top: i32,
    adv: f32,
    data: Vec<u8>,
}

fn raster(font: &FontRef<'static>, c: char, em_px: f32) -> Option<Raster> {
    let upem = font.units_per_em().unwrap_or(1000.0);
    let id = font.glyph_id(c);
    let scale = PxScale::from(em_px * font.height_unscaled() / upem);
    let og = font.outline_glyph(id.with_scale_and_position(scale, point(0.0, 0.0)))?;
    let b = og.px_bounds();
    let (w, h) = (b.width() as usize, b.height() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let mut data = vec![0u8; w * h];
    og.draw(|x, y, cov| {
        if let Some(px) = data.get_mut(y as usize * w + x as usize) {
            *px = (cov.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    });
    let adv = font.h_advance_unscaled(id) * em_px / upem;
    Some(Raster {
        w,
        h,
        left: b.min.x as i32,
        top: b.min.y as i32,
        adv,
        data,
    })
}

impl Fonts {
    pub fn new(name: Option<&str>, px: f32) -> Fonts {
        let (path, regular) = name
            .into_iter()
            .chain(PRIMARY.iter().copied())
            .filter_map(find)
            .find_map(|p| load(&p).map(|f| (p, f)))
            .expect("no se encontro ninguna fuente monoespaciada");

        // Negrita real: eje wght de fuente variable (Cascadia) o archivo bold aparte.
        let mut bold = regular.clone();
        let bold = if bold.set_variation(b"wght", 700.0) {
            Some(bold)
        } else {
            let file = path
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            BOLD_FILES
                .iter()
                .find(|(r, _)| *r == file)
                .and_then(|(_, b)| find(b))
                .and_then(|p| load(&p))
        };

        let fallbacks = FALLBACK
            .iter()
            .filter_map(|n| find(n))
            .map(|path| Fallback { path, font: None })
            .collect();
        // gamma < 1 engruesa un poco el texto claro sobre fondo oscuro.
        let mut lut = [0u8; 256];
        for (i, v) in lut.iter_mut().enumerate() {
            *v = (255.0 * (i as f32 / 255.0).powf(0.8)).round() as u8;
        }
        let mut f = Fonts {
            regular,
            bold,
            fallbacks,
            px: 0.0,
            cell_w: 1,
            cell_h: 1,
            baseline: 0,
            cache: HashMap::new(),
            lut,
        };
        f.set_size(px);
        f
    }

    /// Misma fuente a otro tamaño (para la barra de pestañas), sin re-leer archivos.
    pub fn derive(&self, px: f32) -> Fonts {
        let mut f = Fonts {
            regular: self.regular.clone(),
            bold: self.bold.clone(),
            fallbacks: self
                .fallbacks
                .iter()
                .map(|fb| Fallback {
                    path: fb.path.clone(),
                    font: fb.font.clone(),
                })
                .collect(),
            px: 0.0,
            cell_w: 1,
            cell_h: 1,
            baseline: 0,
            cache: HashMap::new(),
            lut: self.lut,
        };
        f.set_size(px);
        f
    }

    pub fn set_size(&mut self, px: f32) {
        self.px = px.max(4.0);
        let k = self.px / self.regular.units_per_em().unwrap_or(1000.0);
        let ascent = self.regular.ascent_unscaled() * k;
        let descent = self.regular.descent_unscaled() * k;
        let adv = self.regular.h_advance_unscaled(self.regular.glyph_id('M')) * k;
        self.cell_w = adv.round().max(1.0) as usize;
        self.cell_h = (ascent - descent).ceil().max(1.0) as usize;
        self.baseline = ascent.round() as i32;
        self.cache.clear();
    }

    /// 0 = principal, i+1 = fallback i. Carga perezosa.
    fn pick(&mut self, c: char) -> Option<usize> {
        if self.regular.glyph_id(c).0 != 0 {
            return Some(0);
        }
        for (i, fb) in self.fallbacks.iter_mut().enumerate() {
            if let Some(font) = fb.font.get_or_insert_with(|| load(&fb.path))
                && font.glyph_id(c).0 != 0
            {
                return Some(i + 1);
            }
        }
        None
    }

    pub fn glyph(&mut self, c: char, bold: bool, wide: bool) -> Option<&Glyph> {
        self.glyph_styled(c, bold, false, wide)
    }

    pub fn glyph_styled(&mut self, c: char, bold: bool, italic: bool, wide: bool) -> Option<&Glyph> {
        let key = (c, bold as u8 | (wide as u8) << 1 | (italic as u8) << 2);
        if !self.cache.contains_key(&key) {
            let g = self.rasterize(c, bold, wide).map(|g| {
                if italic {
                    oblique(g, self.baseline)
                } else {
                    g
                }
            });
            self.cache.insert(key, g);
        }
        self.cache.get(&key).and_then(Option::as_ref)
    }

    fn rasterize(&mut self, c: char, bold: bool, wide: bool) -> Option<Glyph> {
        let idx = self.pick(c)?;
        let span = self.cell_w * if wide { 2 } else { 1 };
        let (px, cell_h, baseline) = (self.px, self.cell_h, self.baseline);
        let (font, fake_bold) = match idx {
            0 => match (&self.bold, bold) {
                (Some(b), true) => (b, false),
                _ => (&self.regular, bold),
            },
            _ => (self.fallbacks[idx - 1].font.as_ref()?.as_ref()?, bold),
        };

        let mut r = raster(font, c, px)?;
        // Fallbacks (emoji, simbolos) que no caben: escalar y centrar.
        let scaled = idx != 0 && (r.w > span || r.h > cell_h);
        if scaled {
            let s = (span as f32 / r.w as f32).min(cell_h as f32 / r.h as f32) * 0.95;
            r = raster(font, c, px * s)?;
        }
        let (left, top) = if scaled {
            (
                (span.saturating_sub(r.w) / 2) as i32,
                (cell_h.saturating_sub(r.h) / 2) as i32,
            )
        } else if idx != 0 {
            (
                ((span as f32 - r.adv) / 2.0).round() as i32 + r.left,
                baseline + r.top,
            )
        } else {
            (r.left, baseline + r.top)
        };

        let (w, h) = (r.w, r.h);
        let mut data = if fake_bold {
            // Negrita sintetica: max del glifo y su copia desplazada 1px.
            let bw = w + 1;
            let mut out = vec![0u8; bw * h];
            for row in 0..h {
                for col in 0..bw {
                    let a = if col < w { r.data[row * w + col] } else { 0 };
                    let b = if col > 0 {
                        r.data[row * w + col - 1]
                    } else {
                        0
                    };
                    out[row * bw + col] = a.max(b);
                }
            }
            out
        } else {
            r.data
        };
        for v in &mut data {
            *v = self.lut[*v as usize];
        }
        let w = if fake_bold { w + 1 } else { w };
        Some(Glyph {
            left,
            top,
            w,
            h,
            data,
        })
    }
}

/// Itálica sintetica: inclina el glifo ~11° respecto de la linea base, con
/// desplazamiento subpixel por fila. Sin fuente itálica aparte (sin RAM extra).
fn oblique(g: Glyph, baseline: i32) -> Glyph {
    const K: f32 = 0.2;
    if g.w == 0 || g.h == 0 {
        return g;
    }
    let shift = |row: usize| (baseline - (g.top + row as i32)) as f32 * K - 0.5 * K;
    let lo = (0..g.h).map(shift).fold(f32::MAX, f32::min).floor();
    let hi = (0..g.h).map(shift).fold(f32::MIN, f32::max);
    let w = g.w + (hi - lo).ceil() as usize + 1;
    let mut data = vec![0u8; w * g.h];
    for row in 0..g.h {
        let s = shift(row) - lo;
        let (si, f) = (s.floor() as usize, s.fract());
        let src = &g.data[row * g.w..(row + 1) * g.w];
        let dst = &mut data[row * w..(row + 1) * w];
        for (x, &a) in src.iter().enumerate() {
            if a == 0 {
                continue;
            }
            let a = a as f32;
            let p = &mut dst[x + si];
            *p = (*p as f32 + a * (1.0 - f)).min(255.0) as u8;
            let q = &mut dst[x + si + 1];
            *q = (*q as f32 + a * f).min(255.0) as u8;
        }
    }
    Glyph {
        left: g.left + lo as i32,
        top: g.top,
        w,
        h: g.h,
        data,
    }
}
