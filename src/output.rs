//! Schreibt die bereinigte Datei (`--out`).
//!
//! Ohne Umkodierung werden die Originalbytes jeder gültigen Zeile unverändert
//! übernommen (inkl. Anführungszeichen, Zeilenende und BOM).

use std::borrow::Cow;
use std::io::{self, Write};

use encoding_rs::Encoding;

use crate::encoding::{bom_of, decode_lossy, encode, is_utf16};

pub struct OutWriter<W: Write> {
    w: W,
    /// Kodierung der Bytes, die der Validator liefert.
    working: &'static Encoding,
    /// `None` = Bytes unverändert durchreichen.
    target: Option<&'static Encoding>,
}

impl<W: Write> OutWriter<W> {
    /// * `source` – Kodierung der Eingabedatei, `had_bom` ob sie eine BOM hatte
    /// * `working` – Kodierung der Datensatz-Bytes (UTF-8, falls die Eingabe
    ///   beim Lesen umkodiert wurde, z.B. bei UTF-16)
    /// * `target` – gewünschte Kodierung der Ausgabe
    pub fn new(
        mut w: W,
        source: &'static Encoding,
        had_bom: bool,
        working: &'static Encoding,
        target: &'static Encoding,
    ) -> io::Result<Self> {
        let passthrough = target == source && working == source;
        if had_bom || is_utf16(target) {
            w.write_all(bom_of(target))?;
        }
        Ok(Self {
            w,
            working,
            target: (!passthrough).then_some(target),
        })
    }

    /// Bereitet einen Datensatz zum Schreiben vor. `None`, wenn ein Zeichen in
    /// der Zielkodierung nicht darstellbar ist.
    pub fn prepare<'a>(&self, raw: &'a [u8]) -> Option<Cow<'a, [u8]>> {
        match self.target {
            None => Some(Cow::Borrowed(raw)),
            Some(target) => encode(target, &decode_lossy(self.working, raw)).map(Cow::Owned),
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

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{UTF_8, UTF_16LE, WINDOWS_1252};

    #[test]
    fn passthrough_keeps_bytes_and_bom() {
        let mut out = OutWriter::new(Vec::new(), UTF_8, true, UTF_8, UTF_8).unwrap();
        let raw = b"\"a\";b\r\n";
        assert!(matches!(out.prepare(raw), Some(Cow::Borrowed(_))));
        out.write(raw).unwrap();
        assert_eq!(out.finish().unwrap(), b"\xEF\xBB\xBF\"a\";b\r\n");
    }

    #[test]
    fn converts_latin1_to_utf8() {
        let out = OutWriter::new(Vec::new(), WINDOWS_1252, false, WINDOWS_1252, UTF_8).unwrap();
        assert_eq!(
            out.prepare(b"Gr\xf6\xdfe\n").unwrap().as_ref(),
            "Größe\n".as_bytes()
        );
    }

    #[test]
    fn utf16_input_is_written_back_as_utf16() {
        // UTF-16-Eingabe wird intern als UTF-8 verarbeitet
        let out = OutWriter::new(Vec::new(), UTF_16LE, true, UTF_8, UTF_16LE).unwrap();
        assert_eq!(out.prepare(b"a\n").unwrap().as_ref(), b"a\0\n\0");
        assert_eq!(out.finish().unwrap(), b"\xFF\xFE");
    }

    #[test]
    fn unmappable_character() {
        let out = OutWriter::new(Vec::new(), UTF_8, false, UTF_8, WINDOWS_1252).unwrap();
        assert!(out.prepare("日本\n".as_bytes()).is_none());
    }
}
