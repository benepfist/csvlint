//! Erkennung, Dekodierung und Kodierung von Zeichensätzen.

use std::borrow::Cow;
use std::io::{self, Read};

use encoding_rs::{Encoding, REPLACEMENT, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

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
    pub encoding: &'static Encoding,
    /// Länge der Byte-Order-Mark am Dateianfang (0 = keine).
    pub bom_len: usize,
}

/// Ermittelt die Kodierung.
///
/// Reihenfolge: BOM → UTF-16 ohne BOM (Muster von Null-Bytes) → gültiges
/// UTF-8 in der gesamten Datei (`rest` liefert die Datei ab Anfang) →
/// Fallback Windows-1252 (Obermenge von Latin-1).
pub fn detect(sample: &[u8], rest: impl Read) -> io::Result<Detected> {
    if let Some((encoding, bom_len)) = Encoding::for_bom(sample) {
        return Ok(Detected { encoding, bom_len });
    }
    if let Some(encoding) = detect_utf16_without_bom(sample) {
        return Ok(Detected {
            encoding,
            bom_len: 0,
        });
    }
    let encoding = if is_utf8(rest)? { UTF_8 } else { WINDOWS_1252 };
    Ok(Detected {
        encoding,
        bom_len: 0,
    })
}

/// Länge der BOM, wenn `sample` mit der BOM von `encoding` beginnt.
pub fn bom_len_for(encoding: &'static Encoding, sample: &[u8]) -> usize {
    match Encoding::for_bom(sample) {
        Some((e, len)) if e == encoding => len,
        _ => 0,
    }
}

/// Byte-Order-Mark einer Kodierung (nur Unicode-Kodierungen haben eine).
pub fn bom_of(encoding: &'static Encoding) -> &'static [u8] {
    if encoding == UTF_8 {
        b"\xEF\xBB\xBF"
    } else if encoding == UTF_16LE {
        b"\xFF\xFE"
    } else if encoding == UTF_16BE {
        b"\xFE\xFF"
    } else {
        b""
    }
}

pub fn is_utf16(encoding: &'static Encoding) -> bool {
    encoding == UTF_16LE || encoding == UTF_16BE
}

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

/// Prüft einen Datenstrom vollständig auf gültiges UTF-8.
fn is_utf8(mut r: impl Read) -> io::Result<bool> {
    let mut buf = vec![0u8; 64 * 1024];
    let mut carry = 0;
    loop {
        let n = r.read(&mut buf[carry..])?;
        if n == 0 {
            return Ok(carry == 0);
        }
        let len = carry + n;
        match std::str::from_utf8(&buf[..len]) {
            Ok(_) => carry = 0,
            Err(e) if e.error_len().is_some() => return Ok(false),
            Err(e) => {
                // unvollständiges Zeichen am Pufferende: in den nächsten Durchlauf übernehmen
                let valid = e.valid_up_to();
                buf.copy_within(valid..len, 0);
                carry = len - valid;
            }
        }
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
                bom_len: 3
            }
        );
        assert_eq!(det(b"\xFF\xFEa\0;\0").encoding, UTF_16LE);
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
        assert!(is_utf8(&data[..]).unwrap());
        data.push(0xff);
        assert!(!is_utf8(&data[..]).unwrap());
    }

    #[test]
    fn encode_reports_unmappable() {
        assert_eq!(encode(WINDOWS_1252, "Größe"), Some(b"Gr\xf6\xdfe".to_vec()));
        assert_eq!(encode(WINDOWS_1252, "日本"), None);
    }
}
