//! relic: the picture the studio hands relic code for its start screen.
//!
//! `RELIC_SPLASH` names a small text file: the line `relic-splash 1`, a title
//! line, then one row of digits per picture row (0 blank, 1 bone, 2 red,
//! 3 ember). The studio writes it; without the variable there is no picture.

use crate::tui::color_support::rgb;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use std::sync::OnceLock;

const MAX_BYTES: u64 = 64 * 1024;
const MAX_ROWS: usize = 48;
const MAX_COLS: usize = 120;

struct Splash {
    rows: Vec<Vec<u8>>,
    width: usize,
}

fn parse(text: &str) -> Option<Splash> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "relic-splash 1" {
        return None;
    }
    lines.next()?; // the title, for people reading the file
    let mut rows: Vec<Vec<u8>> = Vec::new();
    for line in lines {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        if rows.len() >= MAX_ROWS || line.len() > MAX_COLS {
            return None;
        }
        let mut row = Vec::with_capacity(line.len());
        for byte in line.bytes() {
            match byte {
                b'0'..=b'3' => row.push(byte - b'0'),
                _ => return None,
            }
        }
        rows.push(row);
    }
    let width = rows.iter().map(Vec::len).max().filter(|width| *width > 0)?;
    Some(Splash { rows, width })
}

fn splash() -> Option<&'static Splash> {
    static SPLASH: OnceLock<Option<Splash>> = OnceLock::new();
    SPLASH
        .get_or_init(|| {
            let path = std::env::var_os("RELIC_SPLASH").filter(|path| !path.is_empty())?;
            if std::fs::metadata(&path).ok()?.len() > MAX_BYTES {
                return None;
            }
            parse(&std::fs::read_to_string(&path).ok()?)
        })
        .as_ref()
}

fn span(text: String, index: u8) -> Span<'static> {
    let color = match index {
        0 => return Span::raw(text),
        1 => rgb(239, 233, 223),
        2 => rgb(140, 15, 18),
        _ => rgb(255, 74, 46),
    };
    Span::styled(text, Style::default().fg(color))
}

/// The picture as header lines, or nothing when it does not fit `width`.
pub(crate) fn lines(width: u16) -> Vec<Line<'static>> {
    let Some(splash) = splash() else {
        return Vec::new();
    };
    // the header keeps one trailing cell free
    if splash.width + 1 > usize::from(width) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(splash.rows.len() + 1);
    for row in &splash.rows {
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut run = String::new();
        let mut run_index = 0u8;
        for &cell in row {
            if cell != run_index && !run.is_empty() {
                spans.push(span(std::mem::take(&mut run), run_index));
            }
            run_index = cell;
            run.push(if cell == 0 { ' ' } else { '●' });
        }
        if !run.is_empty() {
            spans.push(span(run, run_index));
        }
        out.push(Line::from(spans));
    }
    out.push(Line::from(""));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relic_a_picture_is_rows_of_digits_under_two_header_lines() {
        let splash = parse("relic-splash 1\nst jerome\n0123\n3210\n").expect("parses");
        assert_eq!(splash.width, 4);
        assert_eq!(splash.rows, vec![vec![0, 1, 2, 3], vec![3, 2, 1, 0]]);
        assert!(parse("something else\nx\n0123\n").is_none());
        assert!(parse("relic-splash 1\nx\n01a3\n").is_none());
        assert!(parse("relic-splash 1\nx\n").is_none());
    }
}
