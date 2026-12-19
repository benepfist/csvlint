//! Automatische Korrekturen für eindeutige, risikoarme Fälle (opt-in).
//!
//! - `trailing`: leere Felder am Zeilenende entfernen (`1;Meier;5;` → `1;Meier;5`)
//! - `quotes`: nicht verdoppelte `"` in maskierten Feldern verdoppeln
//!   (`"er sagte "nein""` → `"er sagte ""nein"""`)
//! - `eol`: fehlendes Zeilenende in der letzten Zeile ergänzen
//! - `header`: leere und doppelte Spaltennamen eindeutig machen
//!
//! Alle Funktionen arbeiten auf den Originalbytes eines Datensatzes und ändern
//! nur die betroffene Stelle; der Rest bleibt byte-genau erhalten.

use std::fmt;

use encoding_rs::Encoding;

use crate::encoding::encode;
use crate::parse::{Field, Parsed, parse, strip_eol};

/// Eine Korrekturart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    Trailing,
    Quotes,
    Eol,
    Header,
}

impl Fix {
    pub const ALL: [Fix; 4] = [Fix::Trailing, Fix::Quotes, Fix::Eol, Fix::Header];

    /// Name für `--fix`.
    pub fn name(self) -> &'static str {
        match self {
            Fix::Trailing => "trailing",
            Fix::Quotes => "quotes",
            Fix::Eol => "eol",
            Fix::Header => "header",
        }
    }

    /// Beschreibung für Hilfe und Oberfläche.
    pub fn description(self) -> &'static str {
        match self {
            Fix::Trailing => "leere Felder am Zeilenende entfernen",
            Fix::Quotes => "nicht verdoppelte Anführungszeichen maskieren",
            Fix::Eol => "fehlendes Zeilenende am Dateiende ergänzen",
            Fix::Header => "leere und doppelte Spaltennamen eindeutig machen",
        }
    }
}

impl fmt::Display for Fix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Eingeschaltete Korrekturen. Standard: keine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fixes {
    pub trailing: bool,
    pub quotes: bool,
    pub eol: bool,
    pub header: bool,
}

impl Fixes {
    pub const ALL: Fixes = Fixes {
        trailing: true,
        quotes: true,
        eol: true,
        header: true,
    };

    pub fn contains(&self, fix: Fix) -> bool {
        match fix {
            Fix::Trailing => self.trailing,
            Fix::Quotes => self.quotes,
            Fix::Eol => self.eol,
            Fix::Header => self.header,
        }
    }

    pub fn set(&mut self, fix: Fix, on: bool) {
        match fix {
            Fix::Trailing => self.trailing = on,
            Fix::Quotes => self.quotes = on,
            Fix::Eol => self.eol = on,
            Fix::Header => self.header = on,
        }
    }
}

/// Liest einen Wert von `--fix`: eine Korrekturart oder `all`.
pub fn parse_fixes(s: &str) -> Result<Fixes, String> {
    let name = s.trim().to_lowercase();
    if name == "all" || name == "alle" {
        return Ok(Fixes::ALL);
    }
    let fix = Fix::ALL
        .into_iter()
        .find(|f| f.name() == name)
        .ok_or_else(|| {
            let names: Vec<_> = Fix::ALL.iter().map(|f| f.name()).collect();
            format!(
                "unbekannte Korrektur '{s}' (erlaubt: {}, all)",
                names.join(", ")
            )
        })?;
    let mut fixes = Fixes::default();
    fixes.set(fix, true);
    Ok(fixes)
}

/// Fasst mehrere `--fix`-Werte zusammen.
pub fn combine(fixes: &[Fixes]) -> Fixes {
    let mut all = Fixes::default();
    for f in fixes {
        for fix in Fix::ALL {
            if f.contains(fix) {
                all.set(fix, true);
            }
        }
    }
    all
}

/// Entfernt leere Felder (auch `""`) am Zeilenende, solange die Zeile mehr
/// als `expected` Felder hat. Bleiben danach noch zu viele Felder, kann die
/// Freitext-Reparatur den Rest übernehmen. `None`, wenn das letzte Feld einen
/// Wert hat oder es keine überzähligen Felder gibt.
pub fn trim_trailing_empty(raw: &[u8], parsed: &Parsed, expected: usize) -> Option<Vec<u8>> {
    if expected == 0 || parsed.fields.len() <= expected {
        return None;
    }
    let content = strip_eol(raw);
    let is_empty = |f: &Field| matches!(&content[f.start..f.end], b"" | b"\"\"");
    let keep = parsed.fields[expected..]
        .iter()
        .rposition(|f| !is_empty(f))
        .map_or(expected, |i| expected + i + 1);
    if keep == parsed.fields.len() {
        return None;
    }
    let cut = parsed.fields[keep - 1].end;
    let mut fixed = Vec::with_capacity(raw.len());
    fixed.extend_from_slice(&content[..cut]);
    fixed.extend_from_slice(&raw[content.len()..]); // Zeilenende
    Some(fixed)
}

/// Verdoppelt nicht maskierte Anführungszeichen in maskierten Feldern.
///
/// Ein `"` im maskierten Feld schließt es nur, wenn danach ein Trennzeichen
/// oder das Zeilenende folgt; `""` bleibt ein maskiertes Anführungszeichen,
/// außer direkt vor Trennzeichen/Zeilenende (dann: Zeichen + Feldende).
/// Jedes andere `"` gilt als Teil des Werts und wird verdoppelt.
///
/// `None`, wenn sich nichts ändert oder ein Feld danach noch offen ist.
pub fn escape_quotes(raw: &[u8], delimiter: u8) -> Option<Vec<u8>> {
    let content = strip_eol(raw);
    let ends_field = |i: usize| i >= content.len() || content[i] == delimiter;

    let mut fixed = Vec::with_capacity(raw.len() + 8);
    let mut i = 0;
    let mut at_field_start = true;
    let mut changed = false;
    while i < content.len() {
        let b = content[i];
        if at_field_start && b == b'"' {
            // maskiertes Feld bis zum schließenden Anführungszeichen
            fixed.push(b'"');
            i += 1;
            let mut closed = false;
            while i < content.len() {
                let c = content[i];
                if c != b'"' {
                    fixed.push(c);
                    i += 1;
                    continue;
                }
                if ends_field(i + 1) {
                    fixed.push(b'"');
                    i += 1;
                    closed = true;
                    break;
                }
                if content[i + 1] == b'"' && !ends_field(i + 2) {
                    // korrekt maskiert
                    fixed.extend_from_slice(b"\"\"");
                    i += 2;
                    continue;
                }
                // einzelnes Anführungszeichen im Wert
                fixed.extend_from_slice(b"\"\"");
                i += 1;
                changed = true;
            }
            if !closed {
                return None;
            }
            at_field_start = false;
            continue;
        }
        at_field_start = b == delimiter;
        fixed.push(b);
        i += 1;
    }
    if !changed {
        return None;
    }
    let check = parse(&fixed, delimiter);
    if !check.complete || !check.quote_errors.is_empty() {
        return None;
    }
    fixed.extend_from_slice(&raw[content.len()..]); // Zeilenende
    Some(fixed)
}

/// Hängt ein LF an, wenn `raw` nicht mit einem Zeilenende endet.
pub fn add_final_eol(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.is_empty() || raw.ends_with(b"\n") || raw.ends_with(b"\r") {
        return None;
    }
    let mut fixed = raw.to_vec();
    fixed.push(b'\n');
    Some(fixed)
}

/// Problem eines Spaltennamens in der Kopfzeile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    /// gleicher Name wie eine frühere Spalte (Groß-/Kleinschreibung egal)
    Duplicate,
}

/// Leere und doppelte Spaltennamen: `(Index, Problem, eindeutiger Ersatzname)`.
///
/// Leere Namen werden zu `Spalte_N`, doppelte zu `Name_2`, `Name_3` …; dabei
/// werden auch keine Namen erzeugt, die es schon gibt.
pub fn name_problems(names: &[String]) -> Vec<(usize, NameProblem, String)> {
    let key = |s: &str| s.to_lowercase();
    let mut taken: Vec<String> = names.iter().map(|n| key(n)).collect();
    let mut seen: Vec<String> = Vec::new();
    let mut problems = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let problem = if name.is_empty() {
            Some(NameProblem::Empty)
        } else if seen.contains(&key(name)) {
            Some(NameProblem::Duplicate)
        } else {
            None
        };
        seen.push(key(name));
        let Some(problem) = problem else { continue };
        let base = match problem {
            NameProblem::Empty => format!("Spalte_{}", i + 1),
            NameProblem::Duplicate => name.clone(),
        };
        let mut candidate = match problem {
            NameProblem::Empty => base.clone(),
            NameProblem::Duplicate => format!("{base}_2"),
        };
        let mut n = 2;
        while taken.contains(&key(&candidate)) {
            n += 1;
            candidate = format!("{base}_{n}");
        }
        taken.push(key(&candidate));
        problems.push((i, problem, candidate));
    }
    problems
}

/// Schreibt die Kopfzeile mit neuen Namen für die angegebenen Spalten. Andere
/// Felder, Trennzeichen und Zeilenende bleiben byte-genau erhalten. `None`,
/// wenn ein Name in der Kodierung nicht darstellbar ist.
pub fn rename_header(
    raw: &[u8],
    parsed: &Parsed,
    encoding: &'static Encoding,
    delimiter: u8,
    renames: &[(usize, String)],
) -> Option<Vec<u8>> {
    let content = strip_eol(raw);
    let mut fixed = Vec::with_capacity(raw.len() + 16);
    let mut pos = 0;
    for (i, field) in parsed.fields.iter().enumerate() {
        fixed.extend_from_slice(&content[pos..field.start]);
        match renames.iter().find(|(c, _)| *c == i) {
            Some((_, name)) => {
                let bytes = encode(encoding, name)?;
                let needs_quotes = field.quoted
                    || bytes
                        .iter()
                        .any(|&b| b == delimiter || b == b'"' || b == b'\n' || b == b'\r');
                if needs_quotes {
                    fixed.push(b'"');
                    for &b in &bytes {
                        if b == b'"' {
                            fixed.push(b'"');
                        }
                        fixed.push(b);
                    }
                    fixed.push(b'"');
                } else {
                    fixed.extend_from_slice(&bytes);
                }
            }
            None => fixed.extend_from_slice(&content[field.start..field.end]),
        }
        pos = field.end;
    }
    fixed.extend_from_slice(&raw[pos..]); // Rest inkl. Zeilenende
    Some(fixed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{UTF_8, WINDOWS_1252};

    fn trim(s: &str, expected: usize) -> Option<String> {
        let p = parse(strip_eol(s.as_bytes()), b';');
        trim_trailing_empty(s.as_bytes(), &p, expected).map(|v| String::from_utf8(v).unwrap())
    }

    #[test]
    fn trailing_empty_fields_are_removed() {
        assert_eq!(trim("1;Meier;5;\n", 3).as_deref(), Some("1;Meier;5\n"));
        assert_eq!(
            trim("1;Meier;5;;\"\"\r\n", 3).as_deref(),
            Some("1;Meier;5\r\n")
        );
        assert_eq!(trim("1;Meier;;", 3).as_deref(), Some("1;Meier;"));
        // Wert in einem überzähligen Feld: keine Korrektur
        assert_eq!(trim("1;Meier;5;x\n", 3), None);
        // nur so weit wie möglich: Rest übernimmt ggf. die Freitext-Reparatur
        assert_eq!(trim("1;a;b;5;;\n", 3).as_deref(), Some("1;a;b;5\n"));
        assert_eq!(trim("1;Meier;5\n", 3), None);
    }

    fn esc(s: &str) -> Option<String> {
        escape_quotes(s.as_bytes(), b';').map(|v| String::from_utf8(v).unwrap())
    }

    #[test]
    fn unescaped_quotes_are_doubled() {
        assert_eq!(
            esc("4;\"er sagte \"nein\"\";7\n").as_deref(),
            Some("4;\"er sagte \"\"nein\"\"\";7\n")
        );
        assert_eq!(
            esc("1;\"5\" Zoll\";2").as_deref(),
            Some("1;\"5\"\" Zoll\";2")
        );
        // am Zeilenende
        assert_eq!(
            esc("1;\"a \"b\" c\"\r\n").as_deref(),
            Some("1;\"a \"\"b\"\" c\"\r\n")
        );
    }

    #[test]
    fn correct_or_unfixable_quotes_are_left_alone() {
        // korrekt maskiert: nichts zu tun
        assert_eq!(esc("1;\"sagt \"\"hallo\"\"\";\"\";\"\"\"\"\n"), None);
        // Anführungszeichen im nicht maskierten Feld sind erlaubt
        assert_eq!(esc("1;5\" Zoll;2\n"), None);
        // bleibt offen
        assert_eq!(esc("1;\"offen \"x;2\n"), None);
    }

    #[test]
    fn escaped_result_parses_cleanly() {
        let fixed = esc("a;\"x \"y\" z\";\"q\"\"\";b").unwrap();
        let p = parse(fixed.as_bytes(), b';');
        assert!(p.complete && p.quote_errors.is_empty());
        assert_eq!(p.fields.len(), 4);
    }

    #[test]
    fn final_eol_is_added_once() {
        assert_eq!(add_final_eol(b"1;2").as_deref(), Some(&b"1;2\n"[..]));
        assert_eq!(add_final_eol(b"1;2\n"), None);
        assert_eq!(add_final_eol(b"1;2\r"), None);
        assert_eq!(add_final_eol(b""), None);
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn empty_and_duplicate_names_get_unique_replacements() {
        let p = name_problems(&names(&["id", "", "Name", "name", "Name", "Name_2", ""]));
        assert_eq!(
            p,
            [
                (1, NameProblem::Empty, "Spalte_2".into()),
                (3, NameProblem::Duplicate, "name_3".into()),
                (4, NameProblem::Duplicate, "Name_4".into()),
                (6, NameProblem::Empty, "Spalte_7".into()),
            ]
        );
        assert!(name_problems(&names(&["a", "b"])).is_empty());
    }

    #[test]
    fn header_is_rewritten_only_where_renamed() {
        let raw = b"id;;\"Name\";Name;x\r\n";
        let p = parse(strip_eol(raw), b';');
        let fixed = rename_header(
            raw,
            &p,
            UTF_8,
            b';',
            &[(1, "Spalte_2".into()), (3, "Name_2".into())],
        )
        .unwrap();
        assert_eq!(fixed, b"id;Spalte_2;\"Name\";Name_2;x\r\n");

        // maskierte Felder bleiben maskiert, Sonderzeichen werden maskiert
        let latin: Vec<u8> = encode(WINDOWS_1252, "\"Maß\";\"Maß\"").unwrap();
        let p = parse(&latin, b';');
        let fixed = rename_header(&latin, &p, WINDOWS_1252, b';', &[(1, "Maß;2".into())]).unwrap();
        assert_eq!(fixed, encode(WINDOWS_1252, "\"Maß\";\"Maß;2\"").unwrap());
    }

    #[test]
    fn fix_names_parse() {
        assert_eq!(parse_fixes("all"), Ok(Fixes::ALL));
        assert!(parse_fixes("Trailing").unwrap().trailing);
        assert!(parse_fixes("bla").is_err());
        let all = combine(&[parse_fixes("eol").unwrap(), parse_fixes("header").unwrap()]);
        assert!(all.eol && all.header && !all.trailing && !all.quotes);
    }
}
