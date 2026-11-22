//! Ctrl+click: URLs y rutas `archivo:linea` (como las que imprime Claude Code,
//! rustc, tsc, MSVC...). Todo local: solo se mira si el archivo existe.

use std::path::{Path, PathBuf};

pub enum Target {
    Url(String),
    File {
        path: PathBuf,
        line: Option<u32>,
        col: Option<u32>,
    },
}

/// Carpetas donde resolver rutas relativas. Se leen recien cuando aparece una
/// ruta relativa: apretar Ctrl (para Ctrl+C, Ctrl+V...) no cuesta nada.
pub struct Bases {
    pid: Option<u32>,
    dirs: Option<Vec<PathBuf>>,
}

impl Bases {
    pub fn new(pid: Option<u32>) -> Bases {
        Bases { pid, dirs: None }
    }

    #[cfg(test)]
    fn fixed(dirs: Vec<PathBuf>) -> Bases {
        Bases {
            pid: None,
            dirs: Some(dirs),
        }
    }

    fn get(&mut self) -> &[PathBuf] {
        let pid = self.pid;
        self.dirs
            .get_or_insert_with(|| pid.map(crate::win32::tree_cwds).unwrap_or_default())
    }
}

/// Link encontrado en una fila: columnas `start..=end`.
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub target: Target,
}

fn is_delim(c: char) -> bool {
    c.is_whitespace()
        || matches!(c, '"' | '\'' | '`' | '<' | '>' | '|' | '[' | ']' | '{' | '}' | '*')
        // Cajas, bloques y simbolos de interfaz (bordes de Claude Code, ●, ⎿, →...).
        || ('\u{2190}'..='\u{2BFF}').contains(&c)
}

/// Fila de pantalla para `find_wrapped`.
pub struct Row {
    /// (columna, caracter), sin las mitades de caracteres anchos.
    pub cells: Vec<(usize, char)>,
    /// La terminal la continuo en la fila siguiente (WRAPLINE).
    pub wrapped: bool,
}

/// Link que puede ocupar varias filas.
pub struct Link {
    /// (indice de fila en `rows`, col inicio, col fin).
    pub spans: Vec<(usize, usize, usize)>,
    pub target: Target,
}

/// Cuantas columnas antes del borde cuenta como "cortado en el borde".
const EDGE: usize = 3;
/// Filas de mas que se miran hacia arriba y abajo.
const MAX_JOIN: usize = 3;
/// Posicion codificada: fila * STRIDE + columna (asi `find` no cambia).
const STRIDE: usize = 1 << 16;

/// Como sigue la fila `a` en `b`: `Some(true)` = corte de la terminal (se pega
/// tal cual), `Some(false)` = corte duro de la app en el borde (Claude Code parte
/// asi URLs y rutas largas: se pegan sin la sangria), `None` = no sigue.
fn joins(a: &Row, b: &Row, cols: usize) -> Option<bool> {
    if a.wrapped {
        return Some(true);
    }
    let last = a.cells.iter().rev().find(|(_, c)| *c != ' ')?;
    let first = b.cells.iter().find(|(_, c)| *c != ' ')?;
    (last.0 + EDGE >= cols && !is_delim(last.1) && !is_delim(first.1)).then_some(false)
}

/// Como `find`, pero un link puede seguir en las filas vecinas. `rows[mid]` es
/// la fila del mouse. Si lo juntado no da link, prueba con la fila sola.
pub fn find_wrapped(
    rows: &[Row],
    mid: usize,
    col: usize,
    cols: usize,
    bases: &mut Bases,
) -> Option<Link> {
    // Ventana a medio redimensionar: la fila del mouse puede no existir aun.
    rows.get(mid)?;
    let mut lo = mid;
    while lo > 0 && mid - lo < MAX_JOIN && joins(&rows[lo - 1], &rows[lo], cols).is_some() {
        lo -= 1;
    }
    let mut hi = mid;
    while hi + 1 < rows.len()
        && hi - mid < MAX_JOIN
        && joins(&rows[hi], &rows[hi + 1], cols).is_some()
    {
        hi += 1;
    }
    if lo < hi {
        let mut cells = Vec::new();
        for k in lo..=hi {
            let mut row: &[(usize, char)] = &rows[k].cells;
            if k > lo && joins(&rows[k - 1], &rows[k], cols) == Some(false) {
                let n = row.iter().take_while(|(_, c)| *c == ' ').count();
                row = &row[n..];
            }
            if k < hi && joins(&rows[k], &rows[k + 1], cols) == Some(false) {
                let n = row.iter().rev().take_while(|(_, c)| *c == ' ').count();
                row = &row[..row.len() - n];
            }
            cells.extend(row.iter().map(|&(c, ch)| (k * STRIDE + c, ch)));
        }
        if let Some(f) = find(&cells, mid * STRIDE + col, bases) {
            let spans = (f.start / STRIDE..=f.end / STRIDE)
                .map(|k| {
                    let in_row = cells.iter().filter(|(p, _)| p / STRIDE == k);
                    let c0 = in_row.clone().map(|(p, _)| p).find(|&&p| p >= f.start);
                    let c1 = in_row.map(|(p, _)| p).rfind(|&&p| p <= f.end);
                    (
                        k,
                        c0.map_or(0, |p| p % STRIDE),
                        c1.map_or(0, |p| p % STRIDE),
                    )
                })
                .collect();
            return Some(Link {
                spans,
                target: f.target,
            });
        }
    }
    let f = find(&rows[mid].cells, col, bases)?;
    Some(Link {
        spans: vec![(mid, f.start, f.end)],
        target: f.target,
    })
}

/// `cells`: (columna, caracter) de la fila, sin las mitades de caracteres anchos.
pub fn find(cells: &[(usize, char)], col: usize, bases: &mut Bases) -> Option<Found> {
    let i = cells.iter().rposition(|&(c, _)| c <= col)?;
    if is_delim(cells[i].1) {
        return None;
    }
    let mut a = i;
    while a > 0 && !is_delim(cells[a - 1].1) {
        a -= 1;
    }
    let mut b = i;
    while b + 1 < cells.len() && !is_delim(cells[b + 1].1) {
        b += 1;
    }
    let tok: Vec<char> = cells[a..=b].iter().map(|&(_, c)| c).collect();
    if let Some((s, e, target)) = url(&tok) {
        return (i >= a + s && i <= a + e).then(|| Found {
            start: cells[a + s].0,
            end: cells[a + e].0,
            target,
        });
    }
    // Token entero, o lo que sigue a un "(" o "=" antes del mouse:
    // "Update(src/x.rs)" de Claude Code, "--out=dist/a.js".
    let starts = std::iter::once(0).chain(
        (0..i - a)
            .rev()
            .filter(|&p| matches!(tok[p], '(' | '='))
            .map(|p| p + 1),
    );
    for off in starts {
        if let Some((s, e, target)) = file(&tok[off..], bases) {
            let (s, e) = (a + off + s, a + off + e);
            // El mouse tiene que estar sobre la parte que es link.
            if i >= s && i <= e {
                return Some(Found {
                    start: cells[s].0,
                    end: cells[e].0,
                    target,
                });
            }
        }
    }
    None
}

fn url(tok: &[char]) -> Option<(usize, usize, Target)> {
    let s: String = tok.iter().collect();
    let start = ["https://", "http://", "file://"]
        .iter()
        .filter_map(|p| s.find(p))
        .min()?;
    let start = s[..start].chars().count();
    let mut end = tok.len() - 1;
    loop {
        let c = tok[end];
        let unbalanced = |open: char, close: char| {
            c == close
                && tok[start..=end].iter().filter(|&&x| x == open).count()
                    < tok[start..=end].iter().filter(|&&x| x == close).count()
        };
        if matches!(c, '.' | ',' | ';' | ':' | '!' | '?') || unbalanced('(', ')') {
            end -= 1;
        } else {
            break;
        }
    }
    if end < start + 8 {
        return None;
    }
    Some((start, end, Target::Url(tok[start..=end].iter().collect())))
}

/// Numero al inicio de `s` ("12", "12-20" -> 12).
fn num(s: &str) -> Option<u32> {
    let d: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if d.is_empty() || d.len() != s.len() && !s[d.len()..].starts_with('-') {
        return None;
    }
    d.parse().ok()
}

fn file(tok: &[char], bases: &mut Bases) -> Option<(usize, usize, Target)> {
    if tok.is_empty() {
        return None;
    }
    let (mut s, mut e) = (0, tok.len() - 1);
    while s < e && matches!(tok[s], '(' | '\'' | '"') {
        s += 1;
    }
    let text = |s: usize, e: usize| tok[s..=e].iter().collect::<String>();
    // MSVC/dotnet: archivo(12) o archivo(12,5).
    let mut line = None;
    let mut col = None;
    let mut path_end;
    let trailing = |c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | '\'' | '"');
    loop {
        let t = text(s, e);
        if let Some(open) = t.rfind('(')
            && t.ends_with(')')
        {
            let inner = &t[open + 1..t.len() - 1];
            let mut it = inner.split(',');
            if let Some(l) = it.next().and_then(num) {
                line = Some(l);
                col = it.next().and_then(|c| num(c.trim()));
                path_end = s + t[..open].chars().count() - 1;
                break;
            }
        }
        if e > s && trailing(tok[e]) {
            e -= 1;
            continue;
        }
        path_end = e;
        // archivo:12 o archivo:12:5 (sin confundir el C: de la unidad).
        let mut parts: Vec<&str> = t.rsplitn(3, ':').collect();
        parts.reverse();
        let nums: Vec<Option<u32>> = parts.iter().skip(1).map(|p| num(p)).collect();
        let keep = |k: usize| -> usize {
            let tail: usize = parts[parts.len() - k..]
                .iter()
                .map(|p| p.chars().count() + 1)
                .sum();
            e - tail
        };
        match nums.as_slice() {
            [Some(l), Some(c)] if parts[0].len() > 1 => {
                line = Some(*l);
                col = Some(*c);
                path_end = keep(2);
            }
            [_, Some(l)] => {
                line = Some(*l);
                path_end = keep(1);
            }
            [Some(l)] if parts[0].len() > 1 => {
                line = Some(*l);
                path_end = keep(1);
            }
            _ => {}
        }
        break;
    }
    if path_end < s {
        return None;
    }
    let raw = text(s, path_end);
    if !looks_like_path(&raw) {
        return None;
    }
    let path = resolve(&raw, bases)?;
    Some((s, e, Target::File { path, line, col }))
}

fn looks_like_path(p: &str) -> bool {
    if p.starts_with('-') || p.len() < 2 {
        return false;
    }
    if p.contains('/') || p.contains('\\') {
        return true;
    }
    // Sin separador: nombre.extension con letras (descarta "1.5", "v2.0").
    p.rsplit_once('.').is_some_and(|(name, ext)| {
        !name.is_empty()
            && ext.len() <= 10
            && ext.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
    })
}

fn resolve(raw: &str, bases: &mut Bases) -> Option<PathBuf> {
    let raw = raw.strip_prefix("file:///").unwrap_or(raw);
    let p = if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        PathBuf::from(std::env::var_os("USERPROFILE")?).join(rest)
    } else {
        PathBuf::from(raw)
    };
    if p.is_absolute() {
        return p.exists().then_some(p);
    }
    bases.get().iter().map(|b| b.join(&p)).find(|c| c.exists())
}

const SHELL_EXT: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "pdf", "mp4", "mov", "webm", "mp3",
    "wav", "html", "htm", "docx", "xlsx", "pptx", "zip",
];

/// VS Code si esta instalado (`code.cmd` en PATH).
fn code_cmd() -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join("code.cmd"))
        .find(|p| p.is_file())
}

fn spawn(prog: &Path, args: &[String]) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new(prog)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// `editor` de la config: plantilla con {file}, {line}, {col}.
fn run_editor(tpl: &str, path: &Path, line: u32, col: u32) {
    let mut parts = split_args(tpl).into_iter();
    let Some(prog) = parts.next() else { return };
    let file = path.to_string_lossy();
    let args: Vec<String> = parts
        .map(|a| {
            a.replace("{file}", &file)
                .replace("{line}", &line.to_string())
                .replace("{col}", &col.to_string())
        })
        .collect();
    spawn(Path::new(&prog), &args);
}

fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn open(t: &Target, editor: Option<&str>) {
    match t {
        Target::Url(u) => crate::win32::shell_open(u.as_ref()),
        Target::File { path, line, col } => {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if path.is_dir() || SHELL_EXT.contains(&ext.as_str()) {
                return crate::win32::shell_open(path.as_os_str());
            }
            let (l, c) = (line.unwrap_or(1), col.unwrap_or(1));
            if let Some(tpl) = editor {
                return run_editor(tpl, path, l, c);
            }
            match code_cmd() {
                Some(code) => spawn(&code, &["-g".into(), format!("{}:{l}:{c}", path.display())]),
                None => crate::win32::shell_open(path.as_os_str()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(s: &str) -> Vec<(usize, char)> {
        s.chars().enumerate().collect()
    }

    fn at(s: &str, needle: &str, bases: &[PathBuf]) -> Option<(String, Option<u32>, Option<u32>)> {
        let col = s.find(needle)?;
        let col = s[..col].chars().count();
        let f = find(&cells(s), col, &mut Bases::fixed(bases.to_vec()))?;
        let span: String = s.chars().skip(f.start).take(f.end - f.start + 1).collect();
        match f.target {
            Target::Url(u) => Some((u, None, None)),
            Target::File { line, col, .. } => Some((span, line, col)),
        }
    }

    fn rows(lines: &[(&str, bool)]) -> Vec<Row> {
        lines
            .iter()
            .map(|&(s, wrapped)| Row {
                cells: cells(s),
                wrapped,
            })
            .collect()
    }

    #[test]
    fn partido_en_filas() {
        let b = [PathBuf::from(env!("CARGO_MANIFEST_DIR"))];
        let mut bases = Bases::fixed(b.to_vec());
        // Soft wrap de la terminal (10 columnas).
        let r = rows(&[("ver https:", true), ("//a.com/xy", true), ("z fin", false)]);
        for (mid, col) in [(0, 6), (1, 3), (2, 0)] {
            let l = find_wrapped(&r, mid, col, 10, &mut bases).unwrap();
            assert!(matches!(&l.target, Target::Url(u) if u == "https://a.com/xyz"));
            assert_eq!(l.spans, [(0, 4, 9), (1, 0, 9), (2, 0, 0)]);
        }
        // Corte duro en el borde con sangria (Claude Code), 16 columnas.
        let r = rows(&[("  ⎿  src/main.r", false), ("     s:12 algo", false)]);
        let l = find_wrapped(&r, 1, 6, 16, &mut bases).unwrap();
        assert!(matches!(l.target, Target::File { line: Some(12), .. }));
        assert_eq!(l.spans, [(0, 5, 14), (1, 5, 8)]);
        // Lejos del borde: no se junta; la fila sola sigue funcionando.
        let r = rows(&[("src/main.rs", false), ("algo", false)]);
        let l = find_wrapped(&r, 0, 2, 40, &mut bases).unwrap();
        assert_eq!(l.spans, [(0, 0, 10)]);
        // Juntar da algo que no existe: cae a la fila sola.
        let r = rows(&[("x src/main.rs", false), ("algo", false)]);
        let l = find_wrapped(&r, 0, 4, 13, &mut bases).unwrap();
        assert_eq!(l.spans, [(0, 2, 12)]);
    }

    #[test]
    fn plantilla_editor() {
        assert_eq!(
            split_args(r#""C:\Program Files\Notepad++\notepad++.exe" -n{line} "{file}""#),
            [
                "C:\\Program Files\\Notepad++\\notepad++.exe",
                "-n{line}",
                "{file}"
            ]
        );
    }

    #[test]
    fn urls() {
        let b = [];
        assert_eq!(
            at("ver https://a.com/x).", "https", &b).unwrap().0,
            "https://a.com/x"
        );
        assert_eq!(
            at("(https://es.wikipedia.org/wiki/Rayo_(fen))", "https", &b)
                .unwrap()
                .0,
            "https://es.wikipedia.org/wiki/Rayo_(fen)"
        );
        assert!(at("nada aqui", "aqui", &b).is_none());
    }

    #[test]
    fn files() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let b = [root.clone()];
        assert_eq!(
            at("  ⎿  src/main.rs:120:5 algo", "src", &b),
            Some(("src/main.rs:120:5".into(), Some(120), Some(5)))
        );
        assert_eq!(
            at("Update(src/link.rs)", "src", &b),
            Some(("src/link.rs".into(), None, None))
        );
        assert_eq!(
            at("error en src\\font.rs(33,7): x", "src", &b),
            Some(("src\\font.rs(33,7)".into(), Some(33), Some(7)))
        );
        assert_eq!(
            at("ver Cargo.toml:12-20.", "Cargo", &b),
            Some(("Cargo.toml:12-20".into(), Some(12), None))
        );
        let abs = format!("{}\\README.md:3", root.display());
        assert_eq!(
            at(&format!("x {abs} y"), "README", &[]).map(|r| r.1),
            Some(Some(3))
        );
        // No existe: no es link.
        assert!(at("src/nope.rs:1", "src", &b).is_none());
        assert!(at("version 1.5 ok", "1.5", &b).is_none());
    }
}
