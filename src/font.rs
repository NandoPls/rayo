//! Fuentes con ab_glyph (parseo perezoso por glifo) sobre archivos mapeados en
//! memoria: cargar Noto CJK o Noto Color Emoji no cuesta RAM hasta que se
//! usa un glifo. Fallbacks se abren solo cuando la fuente principal no tiene el caracter.

use std::collections::HashMap;
use std::env;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ab_glyph::{Font, FontRef, GlyphImageFormat, PxScale, VariableFont, point};

pub struct Glyph {
    /// Offset desde la esquina superior izquierda de la celda.
    pub left: i32,
    pub top: i32,
    pub w: usize,
    pub h: usize,
    /// Cobertura 0..255, ya con correccion gamma.
    pub data: Vec<u8>,
    /// Emoji a color: 0xRRGGBB por pixel (`data` es la opacidad).
    pub color: Option<Vec<u32>>,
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

/// Primera que exista. Las Nerd Font traen los iconos de prompts como starship.
const PRIMARY: &[&str] = &[
    "CascadiaMono.ttf",
    "MesloLGSNerdFontMono-Regular.ttf",
    "JetBrainsMono-Regular.ttf",
    "NotoSansMono-Regular.ttf",
    "DejaVuSansMono.ttf",
    "LiberationMono-Regular.ttf",
];
const FALLBACK: &[&str] = &[
    EMOJI,
    "MesloLGSNerdFontMono-Regular.ttf",
    "SymbolsNerdFontMono-Regular.ttf",
    "DejaVuSans.ttf",
    "NotoSansSymbols-Regular.ttf",
    "NotoSansSymbols2-Regular.ttf",
    "NotoSansMath-Regular.ttf",
    "NotoSans-Regular.ttf",
    "NotoSansCJK-Regular.ttc",
];
const EMOJI: &str = "NotoColorEmoji.ttf";

fn font_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(h) = env::var_os("HOME").map(PathBuf::from) {
        v.push(h.join(".local/share/fonts"));
        v.push(h.join(".fonts"));
    }
    v.push("/usr/local/share/fonts".into());
    v.push("/usr/share/fonts".into());
    v
}

/// Archivos de fuentes instalados: nombre -> ruta. Se recorre una sola vez.
fn installed() -> &'static HashMap<String, PathBuf> {
    static ALL: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut out = HashMap::new();
        let mut todo: Vec<(PathBuf, u8)> = font_dirs().into_iter().map(|d| (d, 0)).collect();
        while let Some((dir, depth)) = todo.pop() {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    if depth < 4 {
                        todo.push((p, depth + 1));
                    }
                } else if let Ok(n) = e.file_name().into_string() {
                    out.entry(n).or_insert(p);
                }
            }
        }
        out
    })
}

fn find(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    installed().get(name).cloned()
}

/// Familia ("JetBrains Mono") -> archivo, con fontconfig. fc-match siempre
/// contesta algo: solo vale si es la familia pedida.
fn find_family(name: &str) -> Option<PathBuf> {
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{file}\n%{family}", name])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (file, families) = text.split_once('\n')?;
    let generic = matches!(name, "monospace");
    (generic || families.split(',').any(|f| f.eq_ignore_ascii_case(name)))
        .then(|| PathBuf::from(file))
}

/// Negrita al lado de la normal: X-Regular.ttf -> X-Bold.ttf, X.ttf -> X-Bold.ttf.
fn bold_file(regular: &Path) -> Option<PathBuf> {
    let stem = regular.file_stem()?.to_str()?;
    let ext = regular.extension()?.to_str()?;
    let base = stem.strip_suffix("-Regular").unwrap_or(stem);
    Some(regular.with_file_name(format!("{base}-Bold.{ext}"))).filter(|p| p.is_file())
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
            .and_then(|n| find(n).or_else(|| find_family(n)))
            .into_iter()
            .chain(PRIMARY.iter().filter_map(|n| find(n)))
            .chain(std::iter::once_with(|| find_family("monospace")).flatten())
            .find_map(|p| load(&p).map(|f| (p, f)))
            .expect("no se encontro ninguna fuente monoespaciada");

        // Negrita real: eje wght de fuente variable (Cascadia) o archivo bold aparte.
        let mut bold = regular.clone();
        let bold = if bold.set_variation(b"wght", 700.0) {
            Some(bold)
        } else {
            bold_file(&path).and_then(|p| load(&p))
        };

        let fallbacks = FALLBACK
            .iter()
            .filter_map(|n| find(n))
            .filter(|p| *p != path)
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
    /// Los emoji (anchos) salen a color aunque otra fuente los tenga.
    fn pick(&mut self, c: char, wide: bool) -> Option<usize> {
        if !wide && self.regular.glyph_id(c).0 != 0 {
            return Some(0);
        }
        for (i, fb) in self.fallbacks.iter_mut().enumerate() {
            // Y los simbolos angostos (✳, ☺) en texto, si alguna los tiene.
            if !wide && fb.path.ends_with(EMOJI) {
                continue;
            }
            if let Some(font) = fb.font.get_or_insert_with(|| load(&fb.path))
                && font.glyph_id(c).0 != 0
            {
                return Some(i + 1);
            }
        }
        if wide {
            return (self.regular.glyph_id(c).0 != 0).then_some(0);
        }
        // Ultimo recurso: solo existe como emoji.
        let i = self
            .fallbacks
            .iter()
            .position(|f| f.path.ends_with(EMOJI))?;
        let fb = &mut self.fallbacks[i];
        let font = fb.font.get_or_insert_with(|| load(&fb.path)).as_ref()?;
        (font.glyph_id(c).0 != 0).then_some(i + 1)
    }

    pub fn glyph(&mut self, c: char, bold: bool, wide: bool) -> Option<&Glyph> {
        self.glyph_styled(c, bold, false, wide)
    }

    pub fn glyph_styled(
        &mut self,
        c: char,
        bold: bool,
        italic: bool,
        wide: bool,
    ) -> Option<&Glyph> {
        let key = (c, bold as u8 | (wide as u8) << 1 | (italic as u8) << 2);
        if !self.cache.contains_key(&key) {
            let g = self
                .rasterize(c, bold, wide)
                .map(|g| if italic { oblique(g, self.baseline) } else { g });
            self.cache.insert(key, g);
        }
        self.cache.get(&key).and_then(Option::as_ref)
    }

    fn rasterize(&mut self, c: char, bold: bool, wide: bool) -> Option<Glyph> {
        let idx = self.pick(c, wide)?;
        let span = self.cell_w * if wide { 2 } else { 1 };
        let (px, cell_h, baseline) = (self.px, self.cell_h, self.baseline);
        let (font, fake_bold) = match idx {
            0 => match (&self.bold, bold) {
                (Some(b), true) => (b, false),
                _ => (&self.regular, bold),
            },
            _ => (self.fallbacks[idx - 1].font.as_ref()?.as_ref()?, bold),
        };

        if let Some(g) = color_glyph(font, c, span, cell_h) {
            return Some(g);
        }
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
            color: None,
        })
    }
}

/// Emoji de mapa de bits (PNG dentro de la fuente), reducido a la celda.
fn color_glyph(font: &FontRef<'static>, c: char, span: usize, cell_h: usize) -> Option<Glyph> {
    let img = font.glyph_raster_image2(font.glyph_id(c), u16::MAX)?;
    if !matches!(img.format, GlyphImageFormat::Png) {
        return None;
    }
    let mut dec = png::Decoder::new(std::io::Cursor::new(img.data));
    dec.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut rd = dec.read_info().ok()?;
    let mut px = vec![0u8; rd.output_buffer_size()?];
    let info = rd.next_frame(&mut px).ok()?;
    if info.color_type != png::ColorType::Rgba || info.width == 0 || info.height == 0 {
        return None;
    }
    let (sw, sh) = (info.width as usize, info.height as usize);
    let k = (span as f32 / sw as f32).min(cell_h as f32 / sh as f32);
    let w = ((sw as f32 * k) as usize).max(1);
    let h = ((sh as f32 * k) as usize).max(1);
    let (mut data, mut color) = (Vec::with_capacity(w * h), Vec::with_capacity(w * h));
    for y in 0..h {
        for x in 0..w {
            // Promedio de los pixeles de origen, pesado por su opacidad.
            let (x0, y0) = (x * sw / w, y * sh / h);
            let (x1, y1) = (
                ((x + 1) * sw / w).max(x0 + 1),
                ((y + 1) * sh / h).max(y0 + 1),
            );
            let (mut sum, mut alpha) = ([0u32; 3], 0u32);
            for sy in y0..y1.min(sh) {
                for sx in x0..x1.min(sw) {
                    let p = &px[(sy * sw + sx) * 4..][..4];
                    for i in 0..3 {
                        sum[i] += p[i] as u32 * p[3] as u32;
                    }
                    alpha += p[3] as u32;
                }
            }
            let ch = |i: usize| sum[i].checked_div(alpha).unwrap_or(0);
            color.push(ch(0) << 16 | ch(1) << 8 | ch(2));
            data.push((alpha / ((x1 - x0) * (y1 - y0)) as u32) as u8);
        }
    }
    Some(Glyph {
        left: ((span - w) / 2) as i32,
        top: ((cell_h - h) / 2) as i32,
        w,
        h,
        data,
        color: Some(color),
    })
}

/// Itálica sintetica: inclina el glifo ~11° respecto de la linea base, con
/// desplazamiento subpixel por fila. Sin fuente itálica aparte (sin RAM extra).
fn oblique(g: Glyph, baseline: i32) -> Glyph {
    const K: f32 = 0.2;
    if g.w == 0 || g.h == 0 || g.color.is_some() {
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
        color: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuentes_del_sistema() {
        let mut f = Fonts::new(None, 20.0);
        assert!(f.glyph('a', false, false).is_some());
        assert!(f.glyph('a', true, false).is_some());
        // Familia inexistente: cae a la de siempre.
        assert!(find_family("No Existe Esta Fuente").is_none());
        Fonts::new(Some("No Existe Esta Fuente"), 20.0);
        if find(EMOJI).is_some() {
            let (w, h) = (f.cell_w * 2, f.cell_h);
            let g = f.glyph('🚀', false, true).unwrap();
            assert!(g.color.is_some() && g.w <= w && g.h <= h);
        }
    }
}
