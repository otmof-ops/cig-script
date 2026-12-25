// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Section `written`: the file a program was lowered from, and where each
//! place of the text it runs was written in it (decision 0021).
//!
//! A program made from a CigScript script runs the script's own text, and
//! an error's place in that text is its place in the file. A program made
//! from a file in another language of the family (a medium or full
//! CigarScript file) runs the CigScript that file was lowered to. Such a
//! program carries this section, and a run-time error is shown where the
//! file was written.
//!
//! ```text
//! rows        u32, how many rows follow
//! row         12 bytes each: lowered (u32), written (u32), kind (u32)
//! the file    every byte after the rows: the file as written, UTF-8
//! ```
//!
//! Integers are little-endian and offsets are bytes. A row says where the
//! lowered text from `lowered` on, up to the next row's `lowered`, was
//! written ([`Kind`]). Lowered text before the first row has no place.
//!
//! No start reads the body: the section is one more entry of the table a
//! start reads anyway. An error about to be shown is its only reader.

use crate::diagnostics::Diagnostic;
use crate::program::{Encoding, Section, DEFLATE_FROM};
use crate::syntax::span::Span;

/// The section's id in a program's table.
pub const SECTION: &str = "written";
/// The body's version this cig writes and reads.
pub const VERSION: u16 = 1;
/// A row's length in the body.
const ROW_LEN: usize = 12;

/// Where a stretch of lowered text came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The file's own text, byte for byte (`0`): a place in it is the
    /// row's `written` plus the distance from the row's `lowered`.
    Copied,
    /// Text the lowering wrote in place of something in the file (`1`):
    /// all of it is at the row's `written`.
    Made,
    /// Text the lowering put after the file (`2`): it has no place in the
    /// file.
    Appended,
}

impl Kind {
    fn code(self) -> u32 {
        match self {
            Kind::Copied => 0,
            Kind::Made => 1,
            Kind::Appended => 2,
        }
    }

    fn from_code(code: u32) -> Option<Kind> {
        match code {
            0 => Some(Kind::Copied),
            1 => Some(Kind::Made),
            2 => Some(Kind::Appended),
            _ => None,
        }
    }
}

/// One row of the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// Where the stretch starts in the lowered text.
    pub lowered: u32,
    /// Its place in the file as written; `0` for [`Kind::Appended`].
    pub written: u32,
    /// How the two go together.
    pub kind: Kind,
}

/// A `written` section, read and held to its rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    rows: Vec<Row>,
    text: String,
}

/// The body [`Written::parse`] reads: `rows` and the file as written.
/// `Err` names the rule a reader would refuse it by.
pub fn encode(rows: &[Row], text: &str) -> Result<Vec<u8>, String> {
    let count = u32::try_from(rows.len()).map_err(|_| "more rows than a u32 counts".to_string())?;
    let mut body = Vec::with_capacity(4 + rows.len() * ROW_LEN + text.len());
    body.extend_from_slice(&count.to_le_bytes());
    for r in rows {
        body.extend_from_slice(&r.lowered.to_le_bytes());
        body.extend_from_slice(&r.written.to_le_bytes());
        body.extend_from_slice(&r.kind.code().to_le_bytes());
    }
    body.extend_from_slice(text.as_bytes());
    Written::parse(&body)?;
    Ok(body)
}

/// The section for [`crate::program::append2`]: [`encode`]'s body, not
/// required, kept DEFLATE-compressed from 4 KiB on as the script is.
pub fn section(rows: &[Row], text: &str) -> Result<Section, String> {
    Ok(section_of(encode(rows, text)?))
}

/// [`section`], of a body [`encode`] made earlier (a compiler is handed
/// the body by what lowered the file). [`crate::program::append2`] holds
/// it to the body's rules.
pub fn section_of(bytes: Vec<u8>) -> Section {
    Section {
        id: SECTION.to_string(),
        version: VERSION,
        encoding: if bytes.len() >= DEFLATE_FROM {
            Encoding::Deflate
        } else {
            Encoding::Stored
        },
        required: false,
        bytes,
    }
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("four bytes"))
}

impl Written {
    /// A body, held to every rule before anything is used: it comes from
    /// a file anybody may have changed. Each rule refused names itself.
    pub fn parse(body: &[u8]) -> Result<Written, String> {
        if body.len() < 4 {
            return Err("section `written` is shorter than its row count".to_string());
        }
        let count = u32_at(body, 0) as usize;
        let rows_end = count
            .checked_mul(ROW_LEN)
            .and_then(|n| n.checked_add(4))
            .filter(|end| *end <= body.len());
        let Some(rows_end) = rows_end else {
            return Err(format!(
                "section `written` says it has {count} rows, more than it holds"
            ));
        };
        let text = std::str::from_utf8(&body[rows_end..])
            .map_err(|_| "section `written`'s file is not UTF-8 text".to_string())?;
        let mut rows = Vec::with_capacity(count);
        let mut before: Option<u32> = None;
        for (n, raw) in body[4..rows_end].chunks_exact(ROW_LEN).enumerate() {
            let (lowered, written, code) = (u32_at(raw, 0), u32_at(raw, 4), u32_at(raw, 8));
            let n = n + 1;
            let Some(kind) = Kind::from_code(code) else {
                return Err(format!(
                    "row {n} of section `written` has kind {code}; this cig reads 0, 1 and 2"
                ));
            };
            if before.is_some_and(|b| lowered <= b) {
                return Err(format!("row {n} of section `written` is out of order"));
            }
            before = Some(lowered);
            if kind != Kind::Appended {
                if written as usize > text.len() {
                    return Err(format!(
                        "row {n} of section `written` points past the end of the file"
                    ));
                }
                if !text.is_char_boundary(written as usize) {
                    return Err(format!(
                        "row {n} of section `written` points inside a character"
                    ));
                }
            }
            rows.push(Row {
                lowered,
                written,
                kind,
            });
        }
        Ok(Written {
            rows,
            text: text.to_string(),
        })
    }

    /// The file as written.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The rows, in the order of their lowered offsets.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Where offset `lowered` of the lowered text was written: the offset
    /// in the file, and whether the text there is the file's own (copied)
    /// rather than made in its place. `None` for appended text, for text
    /// before the first row, and for a copied place that runs past the
    /// file's end or lands inside a character.
    pub fn place(&self, lowered: usize) -> Option<(usize, bool)> {
        let i = self.rows.partition_point(|r| r.lowered as usize <= lowered);
        let row = self.rows.get(i.checked_sub(1)?)?;
        match row.kind {
            Kind::Appended => None,
            Kind::Made => Some((row.written as usize, false)),
            Kind::Copied => {
                let at = (row.written as usize).checked_add(lowered - row.lowered as usize)?;
                self.text.is_char_boundary(at).then_some((at, true))
            }
        }
    }

    /// The line that holds offset `at`: its number from 1, where it
    /// starts, and its text without its line end.
    fn line_at(&self, at: usize) -> (u32, usize, &str) {
        let before = &self.text.as_bytes()[..at];
        let line = before.iter().filter(|b| **b == b'\n').count() + 1;
        let from = before
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |i| i + 1);
        let rest = &self.text[from..];
        let line_text = rest[..rest.find('\n').unwrap_or(rest.len())].trim_end_matches('\r');
        (u32::try_from(line).unwrap_or(u32::MAX), from, line_text)
    }

    /// `d`, an error with its place in the lowered text, with its place in
    /// the file as written: to be rendered against [`Written::text`].
    /// `None` when it has no place in the file (no span, appended text),
    /// and it is then shown as it is, in the lowered text.
    ///
    /// The span that comes back starts at the place's offset in the file,
    /// and its length is the caret's width in characters, which is what a
    /// rendering reads of it.
    ///
    /// - In copied text the caret runs from the span's start to its end,
    ///   both as written, and stops at the line's end.
    /// - In made text the caret is under the whole line the text was made
    ///   for, from its first character that is not blank to its last.
    pub fn shown(&self, d: &Diagnostic) -> Option<Diagnostic> {
        let span = d.span?;
        let (at, own) = self.place(span.start)?;
        let (line, from, line_text) = self.line_at(at);
        let (col0, width) = if own {
            let len = span.end.saturating_sub(span.start).max(1);
            let line_end = from + line_text.len();
            let mut end = match self.place(span.start.saturating_add(len)) {
                Some((end, _)) if end > at => end,
                _ => at.saturating_add(len),
            }
            .min(line_end);
            while !self.text.is_char_boundary(end) {
                end -= 1;
            }
            let width = self.text.get(at..end).map_or(0, |t| t.chars().count());
            // A place past the line's own text (in its line end) is at
            // the text's end.
            let before = self.text[from..at.min(line_end).max(from)].chars().count();
            (before, width)
        } else {
            let blank = line_text.chars().take_while(|c| c.is_whitespace()).count();
            (blank, line_text.trim().chars().count())
        };
        let col = u32::try_from(col0 + 1).unwrap_or(u32::MAX);
        Some(
            d.clone()
                .at(Span::new(at, at.saturating_add(width.max(1)), line, col)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::runtime;

    fn row(lowered: u32, written: u32, kind: Kind) -> Row {
        Row {
            lowered,
            written,
            kind,
        }
    }

    fn at(src: &str, needle: &str) -> Span {
        let start = src.find(needle).expect("the needle is in the text");
        let line = src[..start].matches('\n').count() as u32 + 1;
        let from = src[..start].rfind('\n').map_or(0, |i| i + 1);
        let col = src[from..start].chars().count() as u32 + 1;
        Span::new(start, start + needle.len(), line, col)
    }

    /// A file of two statements, the second lowered to a call of a helper
    /// with a declaration appended after the file.
    fn sample() -> (String, String, Written) {
        let written = "stick a = 1\nexhale a / zero\n".to_string();
        let lowered = "stick a = 1\nexhale _cg_div(a, zero)\npull _cg_div(x, y) { snuff x / y }\n"
            .to_string();
        let exhale = written.find("a / zero").unwrap() as u32;
        let made = lowered.find("_cg_div(a").unwrap() as u32;
        let tail = lowered.find("\npull _cg_div").unwrap() as u32;
        let rows = [
            row(0, 0, Kind::Copied),
            row(made, exhale, Kind::Made),
            row(made + "_cg_div(".len() as u32, exhale, Kind::Copied),
            row(
                made + "_cg_div(a".len() as u32,
                exhale + "a".len() as u32,
                Kind::Made,
            ),
            row(
                made + "_cg_div(a, ".len() as u32,
                exhale + "a / ".len() as u32,
                Kind::Copied,
            ),
            row(
                made + "_cg_div(a, zero".len() as u32,
                exhale + "a / zero".len() as u32,
                Kind::Made,
            ),
            row(tail, written.len() as u32 - 1, Kind::Copied),
            row(tail + 1, 0, Kind::Appended),
        ];
        let w = Written::parse(&encode(&rows, &written).unwrap()).unwrap();
        (written, lowered, w)
    }

    #[test]
    fn a_body_reads_back_as_it_was_written() {
        let (written, _, w) = sample();
        assert_eq!(w.text(), written);
        assert_eq!(w.rows().len(), 8);
        assert_eq!(w.rows()[1].kind, Kind::Made);
        let again = encode(w.rows(), w.text()).unwrap();
        assert_eq!(Written::parse(&again).unwrap(), w);
        // The same rows and file give the same bytes.
        assert_eq!(again, encode(w.rows(), w.text()).unwrap());
    }

    /// A place in copied text is shown where it was written: the line, the
    /// column and a caret as long as the thing is in the file.
    #[test]
    fn copied_text_is_shown_where_it_was_written() {
        let (written, lowered, w) = sample();
        let d = runtime("division by zero").at(at(&lowered, "zero)"));
        let mut d = d;
        // The span of `zero` alone, as the lowered text has it.
        d.span = d
            .span
            .map(|s| Span::new(s.start, s.start + 4, s.line, s.col));
        let shown = w.shown(&d).unwrap();
        let want = at(&written, "zero");
        assert_eq!((shown.line, shown.col), (Some(2), Some(want.col)));
        assert_eq!(
            shown.render(Some("x.cigar"), Some(w.text())),
            "error[E500 runtime]: division by zero\n  --> x.cigar:2:12\n  |\n2 | exhale a / zero\n  |            ^^^^\n  = explain: cig explain E500\n"
        );
        // The first line is the file's own from its first byte.
        let first = w.shown(&runtime("x").at(at(&lowered, "a = 1"))).unwrap();
        assert_eq!((first.line, first.col), (Some(1), Some(7)));
        assert_eq!(first.span.map(|s| s.end - s.start), Some(5));
    }

    /// A place in text the lowering made is shown as the whole line it
    /// was made for.
    #[test]
    fn made_text_is_shown_as_its_whole_line() {
        let (_, lowered, w) = sample();
        let d = runtime("division by zero").at(at(&lowered, "_cg_div(a, zero)"));
        let shown = w.shown(&d).unwrap();
        assert_eq!(
            shown.render(Some("x.cigar"), Some(w.text())),
            "error[E500 runtime]: division by zero\n  --> x.cigar:2:1\n  |\n2 | exhale a / zero\n  | ^^^^^^^^^^^^^^^\n  = explain: cig explain E500\n"
        );
        // An indented line is marked from its first character that is
        // not blank to its last.
        let written = "if x {\n\t  boom()  \n}\n";
        let rows = [row(0, 0, Kind::Copied), row(7, 7, Kind::Made)];
        let w = Written::parse(&encode(&rows, written).unwrap()).unwrap();
        let shown = w.shown(&runtime("x").at(Span::new(9, 12, 2, 3))).unwrap();
        assert_eq!((shown.line, shown.col), (Some(2), Some(4)));
        assert_eq!(shown.span.map(|s| s.end - s.start), Some("boom()".len()));
    }

    /// Appended text, text before the first row and an error without a
    /// span have no place in the file.
    #[test]
    fn appended_text_has_no_place() {
        let (_, lowered, w) = sample();
        assert!(w
            .shown(&runtime("x").at(at(&lowered, "snuff x / y")))
            .is_none());
        assert!(w.shown(&runtime("no place")).is_none());
        let rows = [row(4, 0, Kind::Copied)];
        let w = Written::parse(&encode(&rows, "abcdef").unwrap()).unwrap();
        assert_eq!(w.place(3), None);
        assert_eq!(w.place(4), Some((0, true)));
        // No rows at all: nothing has a place.
        let w = Written::parse(&encode(&[], "abc").unwrap()).unwrap();
        assert_eq!(w.place(0), None);
    }

    /// A caret stops at its line's end, is one character at least, and a
    /// span whose end was made is as long as the lowered one.
    #[test]
    fn a_caret_stays_on_its_line() {
        let written = "ab\ncd\n";
        let w = Written::parse(&encode(&[row(0, 0, Kind::Copied)], written).unwrap()).unwrap();
        // Two lines' worth of span.
        let shown = w.shown(&runtime("x").at(Span::new(1, 5, 1, 2))).unwrap();
        assert_eq!(shown.span.map(|s| (s.start, s.end)), Some((1, 2)));
        // An empty span.
        let shown = w.shown(&runtime("x").at(Span::new(3, 3, 2, 1))).unwrap();
        assert_eq!(shown.span.map(|s| (s.start, s.end)), Some((3, 4)));
        // At the very end of the file: a place, and a caret of one.
        let shown = w.shown(&runtime("x").at(Span::new(6, 6, 3, 1))).unwrap();
        assert_eq!((shown.line, shown.col), (Some(3), Some(1)));
        // The span ends in made text that was written before its start:
        // the caret is as long as the lowered span, up to the line's end.
        let rows = [row(0, 3, Kind::Copied), row(1, 0, Kind::Made)];
        let w = Written::parse(&encode(&rows, written).unwrap()).unwrap();
        let shown = w.shown(&runtime("x").at(Span::new(0, 1, 1, 1))).unwrap();
        assert_eq!((shown.line, shown.col), (Some(2), Some(1)));
        assert_eq!(shown.span.map(|s| s.end - s.start), Some(1));
    }

    /// Tabs, CRLF line ends and characters of several bytes: columns and
    /// carets count characters, and a quoted line has no line end.
    #[test]
    fn tabs_crlf_and_long_characters_are_counted_as_characters() {
        let written = "stick é = 1\r\n\texhale \"ñandú\" + naïve\r\nlast\r\n";
        // The lowering wrote a longer name for `é` on the first line, so
        // every later offset is moved by four bytes.
        let lowered = "stick _cg_e = 1\r\n\texhale \"ñandú\" + naïve\r\nlast\r\n";
        let e = written.find('é').unwrap() as u32;
        let rows = [
            row(0, 0, Kind::Copied),
            row(e, e, Kind::Made),
            row(
                e + "_cg_e".len() as u32,
                e + 'é'.len_utf8() as u32,
                Kind::Copied,
            ),
        ];
        let w = Written::parse(&encode(&rows, written).unwrap()).unwrap();
        let shown = w.shown(&runtime("x").at(at(lowered, "naïve"))).unwrap();
        // A tab, `exhale`, a space, seven characters of string, ` + `.
        assert_eq!((shown.line, shown.col), (Some(2), Some(19)));
        assert_eq!(
            shown.render(Some("x.cigar"), Some(w.text())),
            "error[E500 runtime]: x\n  --> x.cigar:2:19\n  |\n2 | \texhale \"ñandú\" + naïve\n  |                   ^^^^^\n  = explain: cig explain E500\n"
        );
        // The string itself: seven characters, nine bytes.
        let shown = w.shown(&runtime("x").at(at(lowered, "\"ñandú\""))).unwrap();
        assert_eq!(shown.col, Some(9));
        assert_eq!(shown.span.map(|s| s.end - s.start), Some(7));
        // The made name on the first line marks the whole line, without
        // its carriage return.
        let shown = w.shown(&runtime("x").at(at(lowered, "_cg_e"))).unwrap();
        assert_eq!((shown.line, shown.col), (Some(1), Some(1)));
        assert_eq!(
            shown.span.map(|s| s.end - s.start),
            Some("stick é = 1".chars().count())
        );
        // The last line, after two CRLF line ends.
        let shown = w.shown(&runtime("x").at(at(lowered, "last"))).unwrap();
        assert_eq!((shown.line, shown.col), (Some(3), Some(1)));
        // A place in a line end is at the end of the line's text.
        let cr = lowered.find("\r\n\t").unwrap();
        let shown = w
            .shown(&runtime("x").at(Span::new(cr + 1, cr + 2, 1, 17)))
            .unwrap();
        assert_eq!((shown.line, shown.col), (Some(1), Some(12)));
    }

    /// A copied place that lands inside a character or past the file's
    /// end is no place.
    #[test]
    fn a_place_inside_a_character_or_past_the_end_is_none() {
        let w = Written::parse(&encode(&[row(0, 0, Kind::Copied)], "é!").unwrap()).unwrap();
        assert_eq!(w.place(0), Some((0, true)));
        assert_eq!(w.place(1), None);
        assert_eq!(w.place(2), Some((2, true)));
        assert_eq!(w.place(3), Some((3, true)));
        assert_eq!(w.place(4), None);
        assert_eq!(w.place(usize::MAX), None);
        assert!(w.shown(&runtime("x").at(Span::new(1, 2, 1, 2))).is_none());
        assert!(w.shown(&runtime("x").at(Span::new(9, 10, 1, 9))).is_none());
        // A span that starts in the file and ends past it.
        let shown = w.shown(&runtime("x").at(Span::new(2, 4_000_000_000, 1, 2)));
        assert_eq!(shown.unwrap().span.map(|s| (s.start, s.end)), Some((2, 3)));
    }

    /// Every rule of the body, each refused by name.
    #[test]
    fn a_body_that_breaks_a_rule_is_refused() {
        let good = encode(&[row(0, 0, Kind::Copied), row(3, 1, Kind::Made)], "abc").unwrap();
        assert!(Written::parse(&good).is_ok());
        let said = |body: &[u8]| Written::parse(body).unwrap_err();
        assert!(said(&[]).contains("shorter than its row count"));
        assert!(said(&[1, 0, 0]).contains("shorter than its row count"));
        // More rows than the body holds, and a count that overflows.
        let mut b = good.clone();
        b[0] = 3;
        assert!(said(&b).contains("says it has 3 rows"), "{}", said(&b));
        b[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(said(&b).contains("more than it holds"));
        // An unknown kind.
        let mut b = good.clone();
        b[4 + 8] = 3;
        assert!(said(&b).contains("row 1 of section `written` has kind 3"));
        // Rows out of order, and a row repeated.
        let mut b = good.clone();
        b[4 + ROW_LEN] = 0;
        assert!(said(&b).contains("row 2 of section `written` is out of order"));
        let swapped = [row(3, 1, Kind::Made), row(0, 0, Kind::Copied)];
        assert!(encode(&swapped, "abc")
            .unwrap_err()
            .contains("out of order"));
        // A row past the end of the file, copied and made.
        for kind in [Kind::Copied, Kind::Made] {
            let e = encode(&[row(0, 4, kind)], "abc").unwrap_err();
            assert!(
                e.contains("row 1 of section `written` points past the end"),
                "{e}"
            );
        }
        assert!(encode(&[row(0, 3, Kind::Copied)], "abc").is_ok());
        // An appended row's place is not read.
        assert!(encode(&[row(0, 99, Kind::Appended)], "abc").is_ok());
        // A row inside a character.
        let e = encode(&[row(0, 1, Kind::Made)], "é").unwrap_err();
        assert!(e.contains("points inside a character"), "{e}");
        // A file that is not UTF-8.
        let mut b = good.clone();
        *b.last_mut().unwrap() = 0xff;
        assert!(said(&b).contains("is not UTF-8 text"));
    }

    #[test]
    fn the_section_is_not_required_and_deflated_when_long() {
        let s = section(&[row(0, 0, Kind::Copied)], "abc").unwrap();
        assert_eq!(
            (s.id.as_str(), s.version, s.required),
            (SECTION, VERSION, false)
        );
        assert_eq!(s.encoding, Encoding::Stored);
        let long = "exhale 1\n".repeat(600);
        let s = section(&[row(0, 0, Kind::Copied)], &long).unwrap();
        assert_eq!(s.encoding, Encoding::Deflate);
        assert!(section(&[row(0, 9, Kind::Copied)], "abc").is_err());
    }
}
