//! Kommandozeilen-Definition.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::Parser;
use encoding_rs::Encoding;

use crate::encoding::parse_encoding;
use crate::types::{ColumnTypeSpec, parse_column_type_spec};

/// Validiert eine CSV-Datei und meldet fehlerhafte Zeilen.
#[derive(Parser, Debug)]
#[command(name = "csvlint", version, about)]
pub struct Cli {
    /// Zu prüfende CSV-Datei
    pub input: PathBuf,

    /// Trennzeichen (z.B. ',' ';' '|' oder 'tab'). Ohne Angabe wird es automatisch erkannt.
    #[arg(short = 'd', long, value_parser = parse_delimiter)]
    pub delimiter: Option<u8>,

    /// Zeichenkodierung der Eingabe (z.B. utf8, latin1, windows-1252, utf16).
    /// Ohne Angabe wird sie automatisch erkannt.
    #[arg(short = 'e', long, value_name = "KODIERUNG", value_parser = parse_encoding)]
    pub encoding: Option<&'static Encoding>,

    /// Schreibt eine bereinigte Datei ohne fehlerhafte Zeilen.
    /// Gültige Zeilen werden byte-genau übernommen, nur mit LF-Zeilenenden und ohne BOM.
    #[arg(short = 'o', long, value_name = "DATEI")]
    pub out: Option<PathBuf>,

    /// Zeichenkodierung der --out-Datei (Standard: wie die Eingabe)
    #[arg(long, value_name = "KODIERUNG", value_parser = parse_encoding, requires = "out")]
    pub out_encoding: Option<&'static Encoding>,

    /// Schreibt den Bericht in eine Datei statt nach stdout
    #[arg(short = 'r', long, value_name = "DATEI")]
    pub report: Option<PathBuf>,

    /// Freitext-Spalte (Name oder Nummer ab 1), in der nicht maskierte
    /// Trennzeichen vorkommen können. Zeilen mit zu vielen Feldern werden
    /// repariert, indem die überzähligen Felder in diese Spalte zusammengeführt werden.
    #[arg(short = 't', long, value_name = "SPALTE")]
    pub text_column: Option<String>,

    /// Die erste Zeile ist keine Kopfzeile
    #[arg(long)]
    pub no_header: bool,

    /// Spaltentypen aus den Daten erkennen und prüfen (zusätzlicher Durchlauf).
    /// Werte, die nicht zum Typ passen, werden als Warnung gemeldet; Reparaturen
    /// über --text-column werden nur übernommen, wenn die Typen danach passen.
    #[arg(long)]
    pub type_check: bool,

    /// Typ einer Spalte vorgeben: SPALTE=TYP mit TYP = text, ganzzahl, zahl oder
    /// datum; SPALTE als Name oder Nummer ab 1. Mehrfach angebbar oder durch
    /// Komma getrennt. Aktiviert die Typprüfung für diese Spalten; zusammen mit
    /// --type-check hat die Vorgabe Vorrang vor dem erkannten Typ.
    #[arg(
        short = 'c',
        long,
        value_name = "SPALTE=TYP",
        value_delimiter = ',',
        value_parser = parse_column_type_spec
    )]
    pub column_type: Vec<ColumnTypeSpec>,

    /// Maximale Anzahl physischer Zeilen eines Datensatzes (mehrzeilige Felder in
    /// Anführungszeichen). Wird sie überschritten, gilt das Anführungszeichen als
    /// nicht geschlossen und die Prüfung setzt in der nächsten Zeile wieder auf.
    #[arg(long, value_name = "N", default_value_t = 100)]
    pub max_record_lines: usize,
}

/// Wandelt den Parameter für das Trennzeichen in ein Byte um.
pub fn parse_delimiter(s: &str) -> Result<u8, String> {
    match s {
        "tab" | "\\t" | "\t" => Ok(b'\t'),
        _ => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii() && c != '"' && c != '\r' && c != '\n' => {
                    Ok(c as u8)
                }
                _ => Err(format!(
                    "ungültiges Trennzeichen '{s}': erwartet wird genau ein ASCII-Zeichen oder 'tab'"
                )),
            }
        }
    }
}

/// Erlaubt die Schreibweise mit einem Bindestrich (`-out`, `-report`, ...).
///
/// clap würde `-out` sonst als Kurzoption `-o` mit dem Wert `ut` lesen.
pub fn normalize_args<I: IntoIterator<Item = OsString>>(args: I) -> Vec<OsString> {
    const LONG: [&str; 10] = [
        "out",
        "report",
        "delimiter",
        "encoding",
        "out-encoding",
        "text-column",
        "no-header",
        "type-check",
        "column-type",
        "max-record-lines",
    ];
    args.into_iter()
        .map(|arg| {
            if let Some(s) = arg.to_str()
                && let Some(rest) = s.strip_prefix('-')
                && !rest.starts_with('-')
            {
                let name = rest.split('=').next().unwrap_or(rest);
                if LONG.contains(&name) {
                    return OsString::from(format!("-{s}"));
                }
            }
            arg
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delimiter_parsing() {
        assert_eq!(parse_delimiter(";"), Ok(b';'));
        assert_eq!(parse_delimiter("tab"), Ok(b'\t'));
        assert!(parse_delimiter(";;").is_err());
        assert!(parse_delimiter("").is_err());
        assert!(parse_delimiter("\"").is_err());
    }

    #[test]
    fn single_dash_long_options() {
        let args = [
            "csvlint",
            "-out",
            "a.csv",
            "-report=r.txt",
            "-encoding",
            "latin1",
            "-o",
            "x",
            "in.csv",
        ]
        .map(OsString::from);
        let norm = normalize_args(args);
        let norm: Vec<_> = norm.iter().map(|s| s.to_str().unwrap()).collect();
        assert_eq!(
            norm,
            [
                "csvlint",
                "--out",
                "a.csv",
                "--report=r.txt",
                "--encoding",
                "latin1",
                "-o",
                "x",
                "in.csv"
            ]
        );
    }
}
