//! Schreibt die bereinigte Datei (`--out`).
//!
//! Ohne Umkodierung werden die Originalbytes jeder gültigen Zeile übernommen
//! (inkl. Anführungszeichen). Geändert wird nur:
//! - Zeilenenden werden immer in Linux-Zeilenenden (LF) umgewandelt,
//! - die Datei wird immer ohne Byte-Order-Mark (BOM) geschrieben.

use std::borrow::Cow;
use std::io::{self, Write};

use encoding_rs::Encoding;

use crate::encoding::{decode_lossy, encode};

pub struct OutWriter<W: Write> {
    w: W,
    /// Kodierung der Bytes, die der Validator liefert.
    working: &'static Encoding,
    /// `None` = Bytes unverändert durchreichen.
    target: Option<&'static Encoding>,
    /// Einzelnes `\r` ist Zeilenende (Datei mit CR-Zeilenenden).
    cr_line_breaks: bool,
}

impl<W: Write> OutWriter<W> {
    /// * `source` – Kodierung der Eingabedatei
    /// * `working` – Kodierung der Datensatz-Bytes (UTF-8, falls die Eingabe
    ///   beim Lesen umkodiert wurde, z.B. bei UTF-16)
    /// * `target` – gewünschte Kodierung der Ausgabe (auch UTF-16 ohne BOM)
    pub fn new(
        w: W,
        source: &'static Encoding,
        working: &'static Encoding,
        target: &'static Encoding,
    ) -> Self {
        let passthrough = target == source && working == source;
        Self {
            w,
            working,
            target: (!passthrough).then_some(target),
            cr_line_breaks: false,
        }
    }

    /// Einzelne `\r` als Zeilenende behandeln und ebenfalls in LF umwandeln
    /// (für Dateien mit klassischen Mac-Zeilenenden).
    pub fn with_cr_line_breaks(mut self, yes: bool) -> Self {
        self.cr_line_breaks = yes;
        self
    }

    /// Bereitet einen Datensatz zum Schreiben vor: Zeilenenden → LF, ggf.
    /// umkodieren. `None`, wenn ein Zeichen in der Zielkodierung nicht
    /// darstellbar ist.
    pub fn prepare<'a>(&self, raw: &'a [u8]) -> Option<Cow<'a, [u8]>> {
        let raw = to_lf(raw, self.cr_line_breaks);
        match self.target {
            None => Some(raw),
            Some(target) => encode(target, &decode_lossy(self.working, &raw)).map(Cow::Owned),
        }
    }

    pub fn target_name(&self) -> Option<&'static str> {
        self.target.map(Encoding::name)
    }

    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.w.write_all(bytes)
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.w.flush()?;
        Ok(self.w)
    }
}

/// Wandelt `\r\n` in `\n` um, mit `cr_line_breaks` auch einzelne `\r`.
/// Betrifft auch Zeilenumbrüche innerhalb maskierter Felder.
fn to_lf(bytes: &[u8], cr_line_breaks: bool) -> Cow<'_, [u8]> {
    if !bytes.contains(&b'\r') {
        return Cow::Borrowed(bytes);
    }
    let mut out = Vec::with_capacity(bytes.len());
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\r' {
            if bytes.get(i + 1) == Some(&b'\n') {
                continue; // das folgende \n wird übernommen
            }
            if cr_line_breaks {
                out.push(b'\n');
                continue;
            }
        }
        out.push(b);
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{UTF_8, UTF_16LE, WINDOWS_1252};

    #[test]
    fn passthrough_keeps_bytes_without_bom() {
        let mut out = OutWriter::new(Vec::new(), UTF_8, UTF_8, UTF_8);
        let raw = b"\"a\";b\n";
        let prepared = out.prepare(raw).unwrap();
        assert!(matches!(prepared, Cow::Borrowed(_)));
        let prepared = prepared.into_owned();
        out.write(&prepared).unwrap();
        assert_eq!(out.finish().unwrap(), b"\"a\";b\n");
    }

    #[test]
    fn line_endings_are_converted_to_lf() {
        let out = OutWriter::new(Vec::new(), UTF_8, UTF_8, UTF_8);
        // CRLF auch innerhalb eines maskierten Felds; einzelnes \r bleibt
        assert_eq!(
            out.prepare(b"1;\"a\r\nb\";c\rd\r\n").unwrap().as_ref(),
            b"1;\"a\nb\";c\rd\n"
        );
        let out = out.with_cr_line_breaks(true);
        assert_eq!(
            out.prepare(b"1;\"a\rb\";c\r").unwrap().as_ref(),
            b"1;\"a\nb\";c\n"
        );
    }

    #[test]
    fn line_endings_are_converted_before_encoding() {
        let out = OutWriter::new(Vec::new(), UTF_16LE, UTF_8, UTF_16LE);
        assert_eq!(out.prepare(b"a\r\n").unwrap().as_ref(), b"a\0\n\0");
    }

    #[test]
    fn converts_latin1_to_utf8() {
        let out = OutWriter::new(Vec::new(), WINDOWS_1252, WINDOWS_1252, UTF_8);
        assert_eq!(
            out.prepare(b"Gr\xf6\xdfe\n").unwrap().as_ref(),
            "Größe\n".as_bytes()
        );
    }

    #[test]
    fn utf16_input_is_written_back_as_utf16() {
        // UTF-16-Eingabe wird intern als UTF-8 verarbeitet
        let out = OutWriter::new(Vec::new(), UTF_16LE, UTF_8, UTF_16LE);
        assert_eq!(out.prepare(b"a\n").unwrap().as_ref(), b"a\0\n\0");
        assert!(out.finish().unwrap().is_empty(), "keine BOM");
    }

    #[test]
    fn unmappable_character() {
        let out = OutWriter::new(Vec::new(), UTF_8, UTF_8, WINDOWS_1252);
        assert!(out.prepare("日本\n".as_bytes()).is_none());
    }
}
