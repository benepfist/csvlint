//! Spaltentypen: Erkennung aus den Daten und Prüfung einzelner Werte.
//!
//! Die Typen werden in einem eigenen Durchlauf aus allen Datensätzen mit der
//! erwarteten Feldanzahl gelernt. Leere Werte zählen nicht und passen zu jedem Typ.

use std::borrow::Cow;
use std::fmt;
use std::io::{self, BufRead};

use encoding_rs::Encoding;

use crate::encoding::decode_lossy;
use crate::parse::{Field, strip_eol};
use crate::records::{Item, RecordReader};

/// Mindestanzahl passender Werte, damit einer Spalte ein Typ zugeordnet wird.
pub const MIN_SAMPLES: usize = 5;
/// Erlaubter Anteil Ausreißer in Prozent – mindestens aber ein Ausreißer, damit
/// auch in kleinen Dateien ein einzelner falscher Wert gefunden wird.
pub const MAX_OUTLIER_PERCENT: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    Text,
    /// nur Ziffern, optional mit Vorzeichen
    Integer,
    /// Ganzzahl oder Dezimalzahl, `,` oder `.` als Dezimal-/Tausendertrenner
    Number,
    /// `31.12.2024`, `2024-12-31`, `12/31/2024`, optional mit Uhrzeit
    Date,
}

impl fmt::Display for ColumnType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ColumnType::Text => "Text",
            ColumnType::Integer => "Ganzzahl",
            ColumnType::Number => "Zahl",
            ColumnType::Date => "Datum",
        })
    }
}

impl ColumnType {
    /// Typname aus `--column-type` (deutsch oder englisch, Groß-/Kleinschreibung egal).
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_lowercase().as_str() {
            "text" | "string" => Some(ColumnType::Text),
            "ganzzahl" | "integer" | "int" => Some(ColumnType::Integer),
            "zahl" | "number" | "decimal" | "dezimal" => Some(ColumnType::Number),
            "datum" | "date" | "datetime" => Some(ColumnType::Date),
            _ => None,
        }
    }

    /// Passt `value` (bereits ohne Anführungszeichen) zu diesem Typ?
    pub fn matches(self, value: &str) -> bool {
        let v = value.trim();
        v.is_empty()
            || match self {
                ColumnType::Text => true,
                ColumnType::Integer => is_integer(v),
                ColumnType::Number => is_number(v),
                ColumnType::Date => is_date(v),
            }
    }
}

/// Vorgegebener Spaltentyp aus `--column-type SPALTE=TYP`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnTypeSpec {
    /// Spaltenname aus der Kopfzeile oder Nummer ab 1
    pub column: String,
    pub ty: ColumnType,
}

/// Liest `SPALTE=TYP`. Getrennt wird am letzten `=`, damit Spaltennamen
/// selbst ein `=` enthalten dürfen.
pub fn parse_column_type_spec(s: &str) -> Result<ColumnTypeSpec, String> {
    let Some((column, ty)) = s.rsplit_once('=') else {
        return Err(format!("'{s}': erwartet SPALTE=TYP, z.B. Betrag=zahl"));
    };
    let column = column.trim();
    if column.is_empty() {
        return Err(format!("'{s}': Spalte fehlt"));
    }
    let ty = ColumnType::from_name(ty).ok_or_else(|| {
        format!("'{s}': unbekannter Typ '{ty}' (erlaubt: text, ganzzahl, zahl, datum)")
    })?;
    Ok(ColumnTypeSpec {
        column: column.to_string(),
        ty,
    })
}

/// Wert eines Felds als Text: äußere Anführungszeichen entfernt, `""` → `"`.
pub fn field_value<'a>(
    encoding: &'static Encoding,
    content: &'a [u8],
    field: &Field,
) -> Cow<'a, str> {
    let raw = &content[field.start..field.end];
    if field.quoted && raw.len() >= 2 && raw.ends_with(b"\"") {
        let inner = decode_lossy(encoding, &raw[1..raw.len() - 1]);
        Cow::Owned(inner.replace("\"\"", "\""))
    } else {
        decode_lossy(encoding, raw)
    }
}

/// Zählt pro Spalte, wie viele Werte zu welchem Typ passen.
#[derive(Debug, Default, Clone)]
struct Counts {
    non_empty: usize,
    integer: usize,
    number: usize,
    date: usize,
}

/// Lernt die Spaltentypen aus Datensätzen.
#[derive(Debug, Default)]
pub struct Profiler {
    columns: Vec<Counts>,
}

impl Profiler {
    pub fn add<S: AsRef<str>>(&mut self, values: &[S]) {
        if self.columns.len() < values.len() {
            self.columns.resize(values.len(), Counts::default());
        }
        for (c, v) in self.columns.iter_mut().zip(values) {
            let v = v.as_ref().trim();
            if v.is_empty() {
                continue;
            }
            c.non_empty += 1;
            c.integer += is_integer(v) as usize;
            c.number += is_number(v) as usize;
            c.date += is_date(v) as usize;
        }
    }

    pub fn finish(self) -> Vec<ColumnType> {
        self.columns
            .iter()
            .map(|c| {
                let n = c.non_empty;
                let max_outliers = (n * MAX_OUTLIER_PERCENT / 100).max(1);
                let enough = |k: usize| k >= MIN_SAMPLES && n - k <= max_outliers;
                if enough(c.date) {
                    ColumnType::Date
                } else if enough(c.integer) && c.integer == c.number {
                    // alle Zahlen sind ganzzahlig
                    ColumnType::Integer
                } else if enough(c.number) {
                    ColumnType::Number
                } else {
                    ColumnType::Text
                }
            })
            .collect()
    }
}

/// Erster Durchlauf: Spaltentypen aus allen Datensätzen mit passender Feldanzahl lernen.
pub fn infer<R: BufRead>(
    records: RecordReader<R>,
    encoding: &'static Encoding,
    has_header: bool,
) -> io::Result<Vec<ColumnType>> {
    let mut profiler = Profiler::default();
    let mut expected = None;
    let mut skip_header = has_header;
    for item in records {
        let Item::Record { raw, parsed, .. } = item? else {
            continue;
        };
        let n = parsed.fields.len();
        if std::mem::take(&mut skip_header) {
            expected = Some(n);
            continue;
        }
        if *expected.get_or_insert(n) != n || !parsed.quote_errors.is_empty() {
            continue;
        }
        let content = strip_eol(&raw);
        let values: Vec<_> = parsed
            .fields
            .iter()
            .map(|f| field_value(encoding, content, f))
            .collect();
        profiler.add(&values);
    }
    Ok(profiler.finish())
}

fn is_integer(v: &str) -> bool {
    let digits = v.strip_prefix(['+', '-']).unwrap_or(v);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Zahl mit optionalem Dezimaltrenner und Tausendergruppen:
/// `12`, `-1,5`, `.5`, `1.234,56`, `1,234,567.8`. Nicht: `01.02.2024`, `1..2`.
fn is_number(v: &str) -> bool {
    let s = v.strip_prefix(['+', '-']).unwrap_or(v);
    if s.is_empty()
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b',')
    {
        return false;
    }
    let groups: Vec<&str> = s.split(['.', ',']).collect();
    let seps: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_digit()).collect();
    if groups[1..].iter().any(|g| g.is_empty()) {
        return false; // Trenner am Ende oder doppelt
    }
    match seps.len() {
        0 | 1 => true,
        _ => {
            // Tausendergruppen: alle Trenner bis auf den letzten gleich und
            // jeweils genau 3 Ziffern; der letzte darf der Dezimaltrenner sein.
            let thousands = seps[0];
            let last = seps[seps.len() - 1];
            let middle_ok = seps[..seps.len() - 1].iter().all(|&s| s == thousands)
                && groups[1..groups.len() - 1].iter().all(|g| g.len() == 3)
                && (1..=3).contains(&groups[0].len());
            let last_ok = last != thousands || groups[groups.len() - 1].len() == 3;
            middle_ok && last_ok
        }
    }
}

/// Datum, optional gefolgt von Uhrzeit (getrennt durch Leerzeichen oder `T`).
fn is_date(v: &str) -> bool {
    let (date, time) = match v.find([' ', 'T']) {
        Some(i) => (&v[..i], Some(v[i + 1..].trim())),
        None => (v, None),
    };
    is_date_part(date) && time.is_none_or(is_time)
}

fn is_date_part(s: &str) -> bool {
    let Some(sep) = s.chars().find(|c| matches!(c, '.' | '-' | '/')) else {
        return false;
    };
    let parts: Vec<&str> = s.split(sep).collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !is_integer(p) || p.starts_with(['+', '-']))
    {
        return false;
    }
    let n: Vec<u32> = parts.iter().map(|p| p.parse().unwrap_or(0)).collect();
    let valid = |d: u32, m: u32| (1..=31).contains(&d) && (1..=12).contains(&m);
    match (parts[0].len(), parts[1].len(), parts[2].len()) {
        (4, 1..=2, 1..=2) => valid(n[2], n[1]), // J-M-T
        (1..=2, 1..=2, 2 | 4) if sep == '/' => valid(n[0], n[1]) || valid(n[1], n[0]), // T/M/J oder M/T/J
        (1..=2, 1..=2, 2 | 4) => valid(n[0], n[1]), // T.M.J, T-M-J
        _ => false,
    }
}

/// `HH:MM`, `HH:MM:SS`, `HH:MM:SS.fff`, optional mit `Z` oder `+01:00`.
fn is_time(s: &str) -> bool {
    let s = s.strip_suffix('Z').unwrap_or(s);
    let s = match s.rfind(['+', '-']) {
        Some(i) if i > 0 => &s[..i],
        _ => s,
    };
    let (hms, frac) = s.split_once('.').unwrap_or((s, "0"));
    let parts: Vec<&str> = hms.split(':').collect();
    (2..=3).contains(&parts.len())
        && parts.iter().all(|p| p.len() == 2 && is_integer(p))
        && parts[0].parse::<u32>().is_ok_and(|h| h < 24)
        && parts[1].parse::<u32>().is_ok_and(|m| m < 60)
        && parts
            .get(2)
            .is_none_or(|s| s.parse::<u32>().is_ok_and(|s| s < 61))
        && !frac.is_empty()
        && frac.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ColumnType::*;

    #[test]
    fn integers() {
        for v in ["0", "42", "-7", "+3", "007"] {
            assert!(is_integer(v), "{v}");
        }
        for v in ["", "-", "1.0", "1 000", "abc"] {
            assert!(!is_integer(v), "{v}");
        }
    }

    #[test]
    fn numbers() {
        for v in [
            "12",
            "-1,5",
            "0.25",
            ".5",
            "1.234,56",
            "1,234,567.8",
            "1.234.567",
            "10,50",
        ] {
            assert!(is_number(v), "{v}");
        }
        for v in [
            "01.02.2024",
            "1..2",
            "1,",
            "1.2.3",
            "12,34,56",
            "viele",
            "1e5",
            "1.23,4.5",
        ] {
            assert!(!is_number(v), "{v}");
        }
    }

    #[test]
    fn dates() {
        for v in [
            "31.12.2024",
            "1.2.24",
            "2024-12-31",
            "2024-12-31T23:59:59",
            "2024-12-31T23:59:59.123Z",
            "2024-12-31 08:00",
            "12/31/2024",
            "31/12/2024",
            "2024-01-01T10:00:00+01:00",
        ] {
            assert!(is_date(v), "{v}");
        }
        for v in [
            "32.12.2024",
            "2024-13-01",
            "1.2",
            "12.5",
            "heute",
            "2024-12-31 25:00",
            "1.234.567",
        ] {
            assert!(!is_date(v), "{v}");
        }
    }

    #[test]
    fn inference() {
        let mut p = Profiler::default();
        for row in [
            ["1", "Apfel", "1,50", "01.01.2024", ""],
            ["2", "Birne", "2", "02.01.2024", "x"],
            ["3", "Kiwi", "0,99", "03.01.2024", ""],
            ["4", "Mango", "1.234,00", "04.01.2024", ""],
            ["5", "Pflaume", "", "05.01.2024", ""],
            ["6", "7", "3,10", "", ""],
        ] {
            p.add(&row);
        }
        assert_eq!(p.finish(), [Integer, Text, Number, Date, Text]);
    }

    #[test]
    fn outliers_are_tolerated_only_up_to_the_ratio() {
        let mut p = Profiler::default();
        for i in 0..19 {
            p.add(&[format!("{i},5")]);
        }
        p.add(&["n/a"]);
        assert_eq!(p.finish(), [Number]); // 1 von 20 Ausreißern
        p = Profiler::default();
        for i in 0..18 {
            p.add(&[format!("{i},5")]);
        }
        p.add(&["n/a"]);
        p.add(&["?"]);
        assert_eq!(p.finish(), [Text]); // 2 von 20 > 5 %
    }

    #[test]
    fn one_outlier_is_tolerated_in_small_files() {
        let mut p = Profiler::default();
        for row in [
            ["1", "1,5", "01.01.2026"],
            ["2", "2", "02.01.2026"],
            ["3", "3", "03.01.2026"],
            ["4", "4", "gestern"],
            ["5", "5", "05.01.2026"],
            ["x", "x", "06.01.2026"],
        ] {
            p.add(&row);
        }
        assert_eq!(p.finish(), [Integer, Number, Date]);
        // zu wenige passende Werte
        let mut p = Profiler::default();
        for v in ["1", "2", "3", "4", "x"] {
            p.add(&[v]);
        }
        assert_eq!(p.finish(), [Text]);
    }

    #[test]
    fn column_type_specs() {
        assert_eq!(
            parse_column_type_spec("Betrag=zahl"),
            Ok(ColumnTypeSpec {
                column: "Betrag".into(),
                ty: Number
            })
        );
        assert_eq!(parse_column_type_spec("3=DATE").unwrap().ty, Date);
        assert_eq!(parse_column_type_spec("a=b=int").unwrap().column, "a=b");
        assert!(parse_column_type_spec("Betrag").is_err());
        assert!(parse_column_type_spec("=zahl").is_err());
        assert!(parse_column_type_spec("Betrag=geld").is_err());
    }

    #[test]
    fn empty_matches_every_type() {
        assert!(Number.matches(""));
        assert!(Date.matches("  "));
        assert!(!Number.matches("viele"));
    }

    #[test]
    fn unquoting() {
        let content = br#"a;"x ""y""";z"#;
        let p = crate::parse::parse(content, b';');
        let v: Vec<_> = p
            .fields
            .iter()
            .map(|f| field_value(encoding_rs::UTF_8, content, f).into_owned())
            .collect();
        assert_eq!(v, ["a", "x \"y\"", "z"]);
    }
}
