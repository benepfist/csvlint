//! Erkennung, Dekodierung und Kodierung von Zeichensätzen.

use std::borrow::Cow;
use std::io::{self, Read};

use encoding_rs::{REPLACEMENT, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

/// Zeichenkodierung (aus `encoding_rs`), damit Anwendungen das Crate nicht
/// selbst einbinden müssen.
pub use encoding_rs::Encoding;

/// Wandelt einen Kodierungsnamen in eine Kodierung um.
///
/// Akzeptiert alle WHATWG-Bezeichner (`utf-8`, `latin1`, `windows-1252`,
/// `iso-8859-15`, `shift_jis`, …) sowie die Kurzformen `utf8`, `utf16`,
/// `utf16le`, `utf16be` und `ansi`.
pub fn parse_encoding(s: &str) -> Result<&'static Encoding, String> {
    let label = s.trim().to_ascii_lowercase();
    let enc = match label.as_str() {
        "utf16" | "utf16le" | "utf-16" => Some(UTF_16LE),
        "utf16be" => Some(UTF_16BE),
        "ansi" | "cp1252" => Some(WINDOWS_1252),
        _ => Encoding::for_label(label.as_bytes()),
    };
    match enc {
        Some(e) if e != REPLACEMENT => Ok(e),
        _ => Err(format!("unbekannte Zeichenkodierung '{s}'")),
    }
}

/// Ergebnis der Kodierungserkennung.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detected {
    /// Kodierung, mit der die Datei gelesen wird.
    pub encoding: &'static Encoding,
    /// Kodierung, die die Byte-Order-Mark am Dateianfang anzeigt (`None` = keine BOM).
    pub bom: Option<&'static Encoding>,
    /// Länge der BOM in Bytes; sie wird beim Lesen übersprungen.
    pub bom_len: usize,
}

impl Detected {
    /// Kodierung per `--encoding` vorgegeben. Eine BOM wird trotzdem erkannt und
    /// übersprungen – auch wenn sie zu einer anderen Kodierung gehört (dann
    /// ist [`Detected::bom_mismatch`] gesetzt).
    pub fn explicit(encoding: &'static Encoding, sample: &[u8]) -> Self {
        let bom = Encoding::for_bom(sample);
        Self {
            encoding,
            bom: bom.map(|(e, _)| e),
            bom_len: bom.map_or(0, |(_, len)| len),
        }
    }

    /// Die BOM gehört zu einer anderen Kodierung als der, mit der gelesen wird.
    pub fn bom_mismatch(&self) -> bool {
        self.bom.is_some_and(|b| b != self.encoding)
    }
}

/// Ermittelt die Kodierung.
///
/// Reihenfolge: BOM → UTF-16 ohne BOM (Muster von Null-Bytes) → UTF-8, wenn
/// die gesamte Datei (`rest` liefert sie ab Anfang) gültig ist oder die
/// gültigen UTF-8-Zeichen gegenüber den ungültigen Stellen überwiegen
/// (gemischte Datei, die abweichenden Zeilen meldet der Validator) →
/// sonst Windows-1252 (Obermenge von Latin-1).
pub fn detect(sample: &[u8], rest: impl Read) -> io::Result<Detected> {
    if let Some((encoding, bom_len)) = Encoding::for_bom(sample) {
        return Ok(Detected {
            encoding,
            bom: Some(encoding),
            bom_len,
        });
    }
    let encoding = match detect_utf16_without_bom(sample) {
        Some(encoding) => encoding,
        None => {
            let stats = utf8_stats(rest)?;
            if stats.invalid == 0 || stats.multibyte > stats.invalid {
                UTF_8
            } else {
                WINDOWS_1252
            }
        }
    };
    Ok(Detected {
        encoding,
        bom: None,
        bom_len: 0,
    })
}

/// UTF-8-Kodierung von U+FEFF (BOM bzw. „zero width no-break space“).
pub const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// UTF-16 ohne BOM: Text aus überwiegend ASCII hat dann an jeder zweiten
/// Stelle ein Null-Byte.
fn detect_utf16_without_bom(sample: &[u8]) -> Option<&'static Encoding> {
    let pairs = sample.len() / 2;
    if pairs < 2 {
        return None;
    }
    let even = sample.iter().step_by(2).filter(|&&b| b == 0).count();
    let odd = sample
        .iter()
        .skip(1)
        .step_by(2)
        .filter(|&&b| b == 0)
        .count();
    let threshold = pairs * 3 / 10;
    if odd > threshold && even == 0 {
        Some(UTF_16LE)
    } else if even > threshold && odd == 0 {
        Some(UTF_16BE)
    } else {
        None
    }
}

/// Zählung über einen Datenstrom.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Utf8Stats {
    /// gültige Mehrbyte-Zeichen (Nicht-ASCII)
    multibyte: u64,
    /// ungültige Stellen
    invalid: u64,
}

/// Zählt gültige UTF-8-Mehrbytezeichen und ungültige Stellen.
fn utf8_stats(mut r: impl Read) -> io::Result<Utf8Stats> {
    fn leads(bytes: &[u8]) -> u64 {
        bytes.iter().filter(|&&b| b >= 0xC0).count() as u64
    }
    let mut stats = Utf8Stats::default();
    let mut buf = vec![0u8; 64 * 1024];
    let mut carry = 0;
    loop {
        let n = r.read(&mut buf[carry..])?;
        let len = carry + n;
        let eof = n == 0;
        let mut pos = 0;
        while pos < len {
            match std::str::from_utf8(&buf[pos..len]) {
                Ok(s) => {
                    stats.multibyte += leads(s.as_bytes());
                    pos = len;
                }
                Err(e) => {
                    let valid = pos + e.valid_up_to();
                    stats.multibyte += leads(&buf[pos..valid]);
                    match e.error_len() {
                        Some(bad) => {
                            stats.invalid += 1;
                            pos = valid + bad;
                        }
                        // unvollständiges Zeichen am Ende
                        None if eof => {
                            stats.invalid += 1;
                            pos = len;
                        }
                        // am Pufferende: in den nächsten Durchlauf übernehmen
                        None => {
                            pos = valid;
                            break;
                        }
                    }
                }
            }
        }
        if eof {
            return Ok(stats);
        }
        buf.copy_within(pos..len, 0);
        carry = len - pos;
    }
}

/// Dekodiert Bytes; `None`, wenn sie in dieser Kodierung ungültig sind.
pub fn decode_strict<'a>(encoding: &'static Encoding, bytes: &'a [u8]) -> Option<Cow<'a, str>> {
    encoding.decode_without_bom_handling_and_without_replacement(bytes)
}

/// Dekodiert Bytes und ersetzt ungültige Sequenzen (für die Anzeige).
pub fn decode_lossy<'a>(encoding: &'static Encoding, bytes: &'a [u8]) -> Cow<'a, str> {
    encoding.decode_without_bom_handling(bytes).0
}

/// Kodiert Text; `None`, wenn ein Zeichen in der Zielkodierung nicht darstellbar ist.
pub fn encode(encoding: &'static Encoding, text: &str) -> Option<Vec<u8>> {
    if encoding == UTF_16LE {
        return Some(text.encode_utf16().flat_map(u16::to_le_bytes).collect());
    }
    if encoding == UTF_16BE {
        return Some(text.encode_utf16().flat_map(u16::to_be_bytes).collect());
    }
    let (bytes, _, had_errors) = encoding.encode(text);
    (!had_errors).then(|| bytes.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_labels() {
        assert_eq!(parse_encoding("utf8"), Ok(UTF_8));
        assert_eq!(parse_encoding("UTF-8"), Ok(UTF_8));
        assert_eq!(parse_encoding("latin1"), Ok(WINDOWS_1252));
        assert_eq!(parse_encoding("utf16"), Ok(UTF_16LE));
        assert_eq!(parse_encoding("utf16be"), Ok(UTF_16BE));
        assert!(parse_encoding("klingonisch").is_err());
    }

    fn det(data: &[u8]) -> Detected {
        detect(&data[..data.len().min(1024)], data).unwrap()
    }

    #[test]
    fn detects_bom() {
        assert_eq!(
            det(b"\xEF\xBB\xBFa;b\n"),
            Detected {
                encoding: UTF_8,
                bom: Some(UTF_8),
                bom_len: 3
            }
        );
        assert_eq!(det(b"\xFF\xFEa\0;\0").encoding, UTF_16LE);
        assert_eq!(det(b"a;b\n").bom, None);
    }

    #[test]
    fn explicit_encoding_still_finds_bom() {
        let d = Detected::explicit(UTF_8, b"\xEF\xBB\xBFa;b");
        assert_eq!(
            (d.bom, d.bom_len, d.bom_mismatch()),
            (Some(UTF_8), 3, false)
        );
        // UTF-8-BOM, aber als Latin-1 gelesen: BOM wird übersprungen und gemeldet
        let d = Detected::explicit(WINDOWS_1252, b"\xEF\xBB\xBFa;b");
        assert_eq!((d.bom, d.bom_len, d.bom_mismatch()), (Some(UTF_8), 3, true));
        let d = Detected::explicit(WINDOWS_1252, b"a;b");
        assert_eq!((d.bom, d.bom_len, d.bom_mismatch()), (None, 0, false));
    }

    #[test]
    fn detects_utf16_without_bom() {
        let le: Vec<u8> = "a;b\n1;2\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(det(&le).encoding, UTF_16LE);
        let be: Vec<u8> = "a;b\n1;2\n"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        assert_eq!(det(&be).encoding, UTF_16BE);
    }

    #[test]
    fn utf8_vs_latin1() {
        assert_eq!(det("Größe;Maß\n".as_bytes()).encoding, UTF_8);
        assert_eq!(det(b"Gr\xf6\xdfe;Ma\xdf\n").encoding, WINDOWS_1252);
    }

    #[test]
    fn utf8_check_across_buffer_boundary() {
        // 'ä' (2 Bytes) genau über der 64-KiB-Grenze
        let mut data = vec![b'a'; 64 * 1024 - 1];
        data.extend_from_slice("ä".as_bytes());
        let s = utf8_stats(&data[..]).unwrap();
        assert_eq!((s.multibyte, s.invalid), (1, 0));
        data.push(0xff);
        assert_eq!(utf8_stats(&data[..]).unwrap().invalid, 1);
        // abgeschnittenes Zeichen am Dateiende
        assert_eq!(utf8_stats(&"ä".as_bytes()[..1]).unwrap().invalid, 1);
    }

    #[test]
    fn mixed_files_follow_the_majority() {
        // überwiegend UTF-8, eine Zeile Windows-1252
        let data = "Größe;Maß\nÄpfel;Öl\n"
            .as_bytes()
            .iter()
            .chain(b"M\xfcller;x\n");
        let data: Vec<u8> = data.copied().collect();
        assert_eq!(det(&data).encoding, UTF_8);
        // überwiegend Windows-1252, eine Zeile UTF-8
        let mut data = b"Gr\xf6\xdfe;Ma\xdf\n\xc4pfel;\xd6l\n".to_vec();
        data.extend_from_slice("Müller;x\n".as_bytes());
        assert_eq!(det(&data).encoding, WINDOWS_1252);
    }

    #[test]
    fn encode_reports_unmappable() {
        assert_eq!(encode(WINDOWS_1252, "Größe"), Some(b"Gr\xf6\xdfe".to_vec()));
        assert_eq!(encode(WINDOWS_1252, "日本"), None);
    }
}
