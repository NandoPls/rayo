//! Busqueda literal en pantalla + historial (Ctrl+Shift+F).
//! Hecha a mano en vez de usar el motor regex de alacritty_terminal: ese motor
//! (regex-automata + tablas Unicode) sumaba ~0.7 MB al exe por una busqueda literal.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Flags;

pub struct Query {
    needle: Vec<char>,
    /// Sin mayusculas en la consulta = ignora mayusculas (smart case).
    fold: bool,
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Query {
    pub fn new(q: &str) -> Option<Query> {
        if q.is_empty() {
            return None;
        }
        let fold = !q.chars().any(char::is_uppercase);
        let needle = q.chars().map(|c| if fold { lower(c) } else { c }).collect();
        Some(Query { needle, fold })
    }
}

/// (columna, caracter) de una linea del grid, sin las mitades de caracteres anchos.
pub fn row<T>(term: &Term<T>, line: i32, fold: bool) -> Vec<(usize, char)> {
    let r = &term.grid()[Line(line)];
    (0..term.columns())
        .filter_map(|c| {
            let cell = &r[Column(c)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                return None;
            }
            Some((c, if fold { lower(cell.c) } else { cell.c }))
        })
        .collect()
}

fn hits(row: &[(usize, char)], needle: &[char]) -> Vec<(usize, usize)> {
    let m = needle.len();
    if m == 0 || row.len() < m {
        return Vec::new();
    }
    (0..=row.len() - m)
        .filter(|&i| {
            row[i..i + m]
                .iter()
                .map(|&(_, c)| c)
                .eq(needle.iter().copied())
        })
        .map(|i| (row[i].0, row[i + m - 1].0))
        .collect()
}

/// Siguiente coincidencia desde `from` (inicio de la actual). `up` = hacia lo mas
/// antiguo. Sin `from` empieza por el final. Da la vuelta al llegar al borde.
pub fn find<T>(term: &Term<T>, q: &Query, from: Option<Point>, up: bool) -> Option<(Point, Point)> {
    let top = -(term.grid().history_size() as i32);
    let bottom = term.screen_lines() as i32 - 1;
    let n = bottom - top + 1;
    let start = from.map_or(bottom, |p| p.line.0);
    let col = from.map(|p| p.column.0);
    let wrap = |l: i32| (l - top).rem_euclid(n) + top;
    for k in 0..=n {
        // k == n: la linea de partida otra vez (lo que quedo del otro lado de `col`).
        if k == n && col.is_none() {
            break;
        }
        let line = wrap(if up { start - k } else { start + k });
        let hs = hits(&row(term, line, q.fold), &q.needle);
        let ok = |s: usize| match (col, k) {
            (Some(c), 0) => {
                if up {
                    s < c
                } else {
                    s > c
                }
            }
            (Some(c), _) if k == n => {
                if up {
                    s >= c
                } else {
                    s <= c
                }
            }
            _ => true,
        };
        let pick = if up {
            hs.into_iter().rev().find(|&(s, _)| ok(s))
        } else {
            hs.into_iter().find(|&(s, _)| ok(s))
        };
        if let Some((s, e)) = pick {
            return Some((
                Point::new(Line(line), Column(s)),
                Point::new(Line(line), Column(e)),
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::Processor;

    #[test]
    fn busca_en_historial() {
        let mut term = Term::new(Config::default(), &TermSize::new(20, 3), VoidListener);
        let mut p: Processor = Processor::new();
        p.advance(
            &mut term,
            b"uno rayo\r\ndos\r\nRAYO tres\r\ncuatro\r\ncinco rayo rayo\r\nseis",
        );
        let q = Query::new("rayo").unwrap();
        // Desde el final: la ultima de "cinco rayo rayo".
        let a = find(&term, &q, None, true).unwrap();
        assert_eq!((a.0.column.0, a.1.column.0), (11, 14));
        let b = find(&term, &q, Some(a.0), true).unwrap();
        assert_eq!((b.0.line, b.0.column.0), (a.0.line, 6));
        // Sin mayusculas en la consulta: encuentra "RAYO".
        let c = find(&term, &q, Some(b.0), true).unwrap();
        assert_eq!(c.0.column.0, 0);
        let d = find(&term, &q, Some(c.0), true).unwrap();
        assert_eq!(d.0.column.0, 4);
        // Da la vuelta: vuelve a la mas nueva.
        let e = find(&term, &q, Some(d.0), true).unwrap();
        assert_eq!(e, a);
        // Hacia abajo desde la primera.
        assert_eq!(find(&term, &q, Some(d.0), false).unwrap(), c);
        // Con mayusculas distingue.
        let up = Query::new("RAYO").unwrap();
        assert_eq!(find(&term, &up, None, true).unwrap(), c);
        assert!(find(&term, &Query::new("nada").unwrap(), None, true).is_none());
    }
}
