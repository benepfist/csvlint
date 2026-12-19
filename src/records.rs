//! Liest physische Zeilen und setzt sie zu Datensätzen zusammen.

use std::collections::VecDeque;
use std::io::{self, BufRead};

use crate::parse::{Parsed, parse, strip_eol};

/// Ein Element aus der Datei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// Leere oder nur aus Leerraum bestehende Zeile.
    Empty { line: u64 },
    /// Vollständiger Datensatz. `raw` sind die Originalbytes inkl. Zeilenumbruch.
    Record {
        line: u64,
        raw: Vec<u8>,
        parsed: Parsed,
    },
    /// Ein Anführungszeichen wurde nicht geschlossen (bis Dateiende oder
    /// `max_lines`). Gemeldet wird nur die erste Zeile; das Lesen setzt in der
    /// folgenden Zeile wieder auf.
    Unclosed { line: u64, raw: Vec<u8> },
}

pub struct RecordReader<R> {
    inner: R,
    delimiter: u8,
    max_lines: usize,
    line: u64,
    pushback: VecDeque<(u64, Vec<u8>)>,
}

impl<R: BufRead> RecordReader<R> {
    pub fn new(inner: R, delimiter: u8, max_lines: usize) -> Self {
        Self {
            inner,
            delimiter,
            max_lines: max_lines.max(1),
            line: 0,
            pushback: VecDeque::new(),
        }
    }

    fn next_line(&mut self) -> io::Result<Option<(u64, Vec<u8>)>> {
        if let Some(l) = self.pushback.pop_front() {
            return Ok(Some(l));
        }
        let mut buf = Vec::new();
        if self.inner.read_until(b'\n', &mut buf)? == 0 {
            return Ok(None);
        }
        self.line += 1;
        Ok(Some((self.line, buf)))
    }

    pub fn next_item(&mut self) -> io::Result<Option<Item>> {
        let Some((line, first)) = self.next_line()? else {
            return Ok(None);
        };
        if strip_eol(&first).iter().all(u8::is_ascii_whitespace) {
            return Ok(Some(Item::Empty { line }));
        }

        let mut lines = vec![first];
        let mut raw = lines[0].clone();
        loop {
            let parsed = parse(strip_eol(&raw), self.delimiter);
            if parsed.complete {
                return Ok(Some(Item::Record { line, raw, parsed }));
            }
            let next = if lines.len() < self.max_lines {
                self.next_line()?
            } else {
                None
            };
            match next {
                Some((_, l)) => {
                    raw.extend_from_slice(&l);
                    lines.push(l);
                }
                None => {
                    // Wiederaufsetzen: Folgezeilen zurücklegen, nur die erste melden.
                    // Physische Zeilen sind fortlaufend nummeriert.
                    let first = lines.remove(0);
                    for (i, l) in lines.into_iter().enumerate().rev() {
                        self.pushback.push_front((line + 1 + i as u64, l));
                    }
                    return Ok(Some(Item::Unclosed { line, raw: first }));
                }
            }
        }
    }
}

impl<R: BufRead> Iterator for RecordReader<R> {
    type Item = io::Result<Item>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_item().transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(data: &str, max_lines: usize) -> Vec<(char, u64, String)> {
        RecordReader::new(data.as_bytes(), b';', max_lines)
            .map(|i| match i.unwrap() {
                Item::Empty { line } => ('E', line, String::new()),
                Item::Record { line, raw, .. } => ('R', line, String::from_utf8(raw).unwrap()),
                Item::Unclosed { line, raw } => ('U', line, String::from_utf8(raw).unwrap()),
            })
            .collect()
    }

    #[test]
    fn keeps_raw_lines_and_skips_empty() {
        assert_eq!(
            items("a;b\r\n\r\n  \n1;2", 100),
            [
                ('R', 1, "a;b\r\n".into()),
                ('E', 2, String::new()),
                ('E', 3, String::new()),
                ('R', 4, "1;2".into()),
            ]
        );
    }

    #[test]
    fn multiline_field() {
        assert_eq!(
            items("1;\"zwei\n\nZeilen\";3\n4;5\n", 100),
            [
                ('R', 1, "1;\"zwei\n\nZeilen\";3\n".into()),
                ('R', 4, "4;5\n".into()),
            ]
        );
    }

    #[test]
    fn unclosed_quote_resyncs_at_next_line() {
        assert_eq!(
            items("1;\"offen\n2;b\n3;c\n", 100),
            [
                ('U', 1, "1;\"offen\n".into()),
                ('R', 2, "2;b\n".into()),
                ('R', 3, "3;c\n".into()),
            ]
        );
    }

    #[test]
    fn unclosed_quote_limited_by_max_lines() {
        // Das zweite " schließt erst in Zeile 4 – bei max 2 Zeilen wird aufgesetzt.
        let got = items("1;\"a\n2;b\n3;c\n4;d\"\n", 2);
        assert_eq!(got[0], ('U', 1, "1;\"a\n".into()));
        assert_eq!(got[1], ('R', 2, "2;b\n".into()));
    }
}
