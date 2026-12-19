//! Liest physische Zeilen und setzt sie zu Datensätzen zusammen.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, BufRead};

use crate::encoding::UTF8_BOM;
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

impl Item {
    /// Zeilennummer (Startzeile) des Elements.
    pub fn line(&self) -> u64 {
        match self {
            Item::Empty { line } | Item::Record { line, .. } | Item::Unclosed { line, .. } => *line,
        }
    }
}

/// Ersatz für physische Zeilen (manuelle Korrektur): `lines` Zeilen ab der
/// Startzeile werden durch `segments` ersetzt. Die Segmente sind die Zeilen
/// des neuen Inhalts ohne Zeilenende, bereits in der Kodierung des Readers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    pub lines: usize,
    pub segments: Vec<Vec<u8>>,
}

/// Zeichen, an dem physische Zeilen getrennt werden.
///
/// `\n` für LF- und CRLF-Dateien. Nur wenn die Stichprobe kein einziges `\n`,
/// aber `\r` enthält (klassisches Mac OS), wird an `\r` getrennt. Ein einzelnes
/// `\r` mitten in einer LF-Zeile bleibt so normaler Inhalt.
pub fn detect_line_break(sample: &[u8]) -> u8 {
    if !sample.contains(&b'\n') && sample.contains(&b'\r') {
        b'\r'
    } else {
        b'\n'
    }
}

/// Zählung der Zeilenenden aller physischen Zeilen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EolStats {
    /// `\n` (Linux/Unix)
    pub lf: u64,
    /// `\r\n` (Windows)
    pub crlf: u64,
    /// `\r` (klassisches Mac OS)
    pub cr: u64,
    /// erste Zeile mit einem anderen Zeilenende als LF
    pub first_non_lf: Option<u64>,
}

impl EolStats {
    /// Zeilen mit einem anderen Zeilenende als LF.
    pub fn non_lf(&self) -> u64 {
        self.crlf + self.cr
    }

    /// Zeilen mit Zeilenende (die letzte Zeile darf ohne sein).
    pub fn total(&self) -> u64 {
        self.lf + self.crlf + self.cr
    }

    fn add(&mut self, line_no: u64, line: &[u8]) {
        if line.ends_with(b"\r\n") {
            self.crlf += 1;
        } else if line.ends_with(b"\n") {
            self.lf += 1;
            return;
        } else if line.ends_with(b"\r") {
            self.cr += 1;
        } else {
            return; // letzte Zeile ohne Zeilenende
        }
        self.first_non_lf.get_or_insert(line_no);
    }
}

pub struct RecordReader<R> {
    inner: R,
    delimiter: u8,
    line_break: u8,
    max_lines: usize,
    line: u64,
    pushback: VecDeque<(u64, Vec<u8>)>,
    eol: EolStats,
    strip_line_boms: bool,
    last_had_bom: bool,
    replacements: HashMap<u64, Replacement>,
    replaced: HashSet<u64>,
}

impl<R: BufRead> RecordReader<R> {
    pub fn new(inner: R, delimiter: u8, max_lines: usize) -> Self {
        Self {
            inner,
            delimiter,
            line_break: b'\n',
            max_lines: max_lines.max(1),
            line: 0,
            pushback: VecDeque::new(),
            eol: EolStats::default(),
            strip_line_boms: false,
            last_had_bom: false,
            replacements: HashMap::new(),
            replaced: HashSet::new(),
        }
    }

    /// UTF-8-BOM (U+FEFF) am Anfang eines Datensatzes entfernen, z.B. aus
    /// aneinandergehängten Dateien. Nur sinnvoll, wenn der Reader UTF-8 liefert.
    pub fn with_line_bom_stripping(mut self, yes: bool) -> Self {
        self.strip_line_boms = yes;
        self
    }

    /// Ob beim zuletzt gelieferten Element eine BOM am Zeilenanfang entfernt wurde.
    pub fn last_had_bom(&self) -> bool {
        self.last_had_bom
    }

    /// Zeilen beim Lesen ersetzen (manuelle Korrekturen), Schlüssel ist die
    /// Startzeile.
    pub fn with_replacements(mut self, replacements: HashMap<u64, Replacement>) -> Self {
        self.replacements = replacements;
        self
    }

    /// Ob ab dieser Zeile ein Ersatz eingesetzt wurde.
    pub fn is_replaced(&self, line: u64) -> bool {
        self.replaced.contains(&line)
    }

    /// Trennzeichen für physische Zeilen setzen (siehe [`detect_line_break`]).
    pub fn with_line_break(mut self, line_break: u8) -> Self {
        self.line_break = line_break;
        self
    }

    /// Zeilenenden der bisher gelesenen Zeilen.
    pub fn eol_stats(&self) -> EolStats {
        self.eol
    }

    fn next_line(&mut self) -> io::Result<Option<(u64, Vec<u8>)>> {
        if let Some(l) = self.pushback.pop_front() {
            return Ok(Some(l));
        }
        let Some(buf) = self.read_fresh()? else {
            return Ok(None);
        };
        let line = self.line;
        match self.replacements.remove(&line) {
            Some(rep) => self.replace(line, buf, rep).map(Some),
            None => Ok(Some((line, buf))),
        }
    }

    /// Liest die nächste Zeile aus der Datei (ohne Zurückgelegtes).
    fn read_fresh(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut buf = Vec::new();
        if self.inner.read_until(self.line_break, &mut buf)? == 0 {
            return Ok(None);
        }
        self.line += 1;
        // nur frisch gelesene Zeilen zählen, nicht zurückgelegte
        self.eol.add(self.line, &buf);
        Ok(Some(buf))
    }

    /// Ersetzt `rep.lines` Zeilen ab `first` (bereits gelesen) durch die
    /// Segmente. Zeilenumbrüche im neuen Inhalt erhalten das Zeilenende der
    /// ersten Originalzeile, die letzte Zeile das der letzten.
    fn replace(
        &mut self,
        line: u64,
        first: Vec<u8>,
        rep: Replacement,
    ) -> io::Result<(u64, Vec<u8>)> {
        let inner_eol = first[strip_eol(&first).len()..].to_vec();
        let mut last_eol = inner_eol.clone();
        for _ in 1..rep.lines {
            match self.read_fresh()? {
                Some(l) => last_eol = l[strip_eol(&l).len()..].to_vec(),
                None => break,
            }
        }
        self.replaced.insert(line);
        let count = rep.segments.len().max(1);
        let mut lines: VecDeque<(u64, Vec<u8>)> = rep
            .segments
            .into_iter()
            .chain(std::iter::once(Vec::new()))
            .take(count)
            .enumerate()
            .map(|(i, mut seg)| {
                seg.extend_from_slice(if i + 1 < count { &inner_eol } else { &last_eol });
                // Folgezeilen tragen die Nummern der ersetzten Originalzeilen
                (line + i.min(rep.lines.saturating_sub(1)) as u64, seg)
            })
            .collect();
        let first = lines.pop_front().expect("mindestens eine Zeile");
        for l in lines.into_iter().rev() {
            self.pushback.push_front(l);
        }
        Ok(first)
    }

    /// Nächste physische Zeile, z.B. um eine umgebrochene Zeile anzuhängen.
    pub fn next_physical_line(&mut self) -> io::Result<Option<(u64, Vec<u8>)>> {
        self.next_line()
    }

    /// Legt mit [`Self::next_physical_line`] gelesene Zeilen zurück; sie werden
    /// danach in derselben Reihenfolge erneut geliefert.
    pub fn unread_lines(&mut self, lines: Vec<(u64, Vec<u8>)>) {
        for l in lines.into_iter().rev() {
            self.pushback.push_front(l);
        }
    }

    pub fn next_item(&mut self) -> io::Result<Option<Item>> {
        self.last_had_bom = false;
        let Some((line, mut first)) = self.next_line()? else {
            return Ok(None);
        };
        if self.strip_line_boms && first.starts_with(UTF8_BOM) {
            first.drain(..UTF8_BOM.len());
            self.last_had_bom = true;
        }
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

    fn eol(data: &str, line_break: u8) -> EolStats {
        let mut r = RecordReader::new(data.as_bytes(), b';', 100).with_line_break(line_break);
        while r.next_item().unwrap().is_some() {}
        r.eol_stats()
    }

    #[test]
    fn line_break_detection() {
        assert_eq!(detect_line_break(b"a\r\nb\r\n"), b'\n');
        assert_eq!(detect_line_break(b"a\nb"), b'\n');
        assert_eq!(detect_line_break(b"a\rb\r"), b'\r');
        assert_eq!(detect_line_break(b"abc"), b'\n');
    }

    #[test]
    fn counts_line_endings() {
        assert_eq!(
            eol("a\nb\nc", b'\n'),
            EolStats {
                lf: 2,
                ..Default::default()
            }
        );
        assert_eq!(
            eol("a\nb\r\n\r\nc\n", b'\n'),
            EolStats {
                lf: 2,
                crlf: 2,
                cr: 0,
                first_non_lf: Some(2)
            }
        );
    }

    #[test]
    fn classic_mac_line_endings_are_split_at_cr() {
        let mut r =
            RecordReader::new(&b"a;b\r1;\"x\ry\"\r2;3"[..], b';', 100).with_line_break(b'\r');
        let mut lines = Vec::new();
        while let Some(item) = r.next_item().unwrap() {
            if let Item::Record { line, raw, .. } = item {
                lines.push((line, raw));
            }
        }
        assert_eq!(
            lines,
            [
                (1, b"a;b\r".to_vec()),
                (2, b"1;\"x\ry\"\r".to_vec()), // mehrzeiliges Feld
                (4, b"2;3".to_vec()),
            ]
        );
        assert_eq!(r.eol_stats().cr, 3);
        assert_eq!(r.eol_stats().first_non_lf, Some(1));
    }

    #[test]
    fn pushed_back_lines_are_not_counted_twice() {
        // offenes " → Zeilen 2 und 3 werden zurückgelegt und erneut gelesen
        let s = eol("1;\"offen\r\n2;b\r\n3;c\r\n", b'\n');
        assert_eq!(s.crlf, 3);
    }

    #[test]
    fn strips_bom_at_record_start() {
        let data = "a;b\n\u{feff}1;2\n\u{feff}\n3;\"x\n\u{feff}y\"\n";
        let mut r = RecordReader::new(data.as_bytes(), b';', 100).with_line_bom_stripping(true);
        let mut got = Vec::new();
        while let Some(item) = r.next_item().unwrap() {
            let raw = match item {
                Item::Record { raw, .. } => String::from_utf8(raw).unwrap(),
                Item::Empty { .. } => String::new(),
                Item::Unclosed { raw, .. } => String::from_utf8(raw).unwrap(),
            };
            got.push((raw, r.last_had_bom()));
        }
        assert_eq!(
            got,
            [
                ("a;b\n".to_string(), false),
                ("1;2\n".to_string(), true),
                (String::new(), true), // Zeile nur aus BOM → leer
                ("3;\"x\n\u{feff}y\"\n".to_string(), false), // im Feld bleibt sie
            ]
        );

        // ohne Option bleibt die BOM Inhalt
        let mut r = RecordReader::new("\u{feff}1;2\n".as_bytes(), b';', 100);
        assert!(
            matches!(r.next_item().unwrap(), Some(Item::Record { raw, .. }) if raw.starts_with(UTF8_BOM))
        );
        assert!(!r.last_had_bom());
    }
}
