//! Automatische Korrekturen für eindeutige, risikoarme Fälle (opt-in).
//!
//! - `trailing`: leere Felder am Zeilenende entfernen (`1;Meier;5;` → `1;Meier;5`)
//! - `quotes`: nicht verdoppelte `"` in maskierten Feldern verdoppeln
//!   (`"er sagte "nein""` → `"er sagte ""nein"""`)
//! - `eol`: fehlendes Zeilenende in der letzten Zeile ergänzen
//! - `header`: leere und doppelte Spaltennamen eindeutig machen
//! - `encoding`: Zeilen in der jeweils anderen Kodierung (UTF-8 ↔ Windows-1252)
//!   in die Kodierung der Datei umwandeln
//! - `join`: umgebrochene Zeilen zusammenführen, wenn die Feldanzahl dann passt
//! - `cr`: einzelne Wagenrücklaufzeichen (CR) mitten in der Zeile bereinigen
//! - `unclosed`: nicht geschlossenes Anführungszeichen am Zeilenende schließen
//!   oder als normales Zeichen behandeln, je nachdem, wobei die Feldanzahl passt
//! - `fill`: fehlende Felder am Zeilenende leer auffüllen
//!
//! Alle Funktionen arbeiten auf den Originalbytes eines Datensatzes und ändern
//! nur die betroffene Stelle; der Rest bleibt byte-genau erhalten.

use std::fmt;

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};

use crate::encoding::{decode_strict, encode};
use crate::parse::{Field, Parsed, parse, strip_eol};

/// Eine Korrekturart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    Trailing,
    Quotes,
    Eol,
    Header,
    Encoding,
    Join,
    Cr,
    Unclosed,
    Fill,
}

impl Fix {
    pub const ALL: [Fix; 9] = [
        Fix::Trailing,
        Fix::Quotes,
        Fix::Eol,
        Fix::Header,
        Fix::Encoding,
        Fix::Join,
        Fix::Cr,
        Fix::Unclosed,
        Fix::Fill,
    ];

    /// Name für `--fix`.
    pub fn name(self) -> &'static str {
        match self {
            Fix::Trailing => "trailing",
            Fix::Quotes => "quotes",
            Fix::Eol => "eol",
            Fix::Header => "header",
            Fix::Encoding => "encoding",
            Fix::Join => "join",
            Fix::Cr => "cr",
            Fix::Unclosed => "unclosed",
            Fix::Fill => "fill",
        }
    }

    /// Beschreibung für Hilfe und Oberfläche.
    pub fn description(self) -> &'static str {
        match self {
            Fix::Trailing => "leere Felder am Zeilenende entfernen",
            Fix::Quotes => "nicht verdoppelte Anführungszeichen maskieren",
            Fix::Eol => "fehlendes Zeilenende am Dateiende ergänzen",
            Fix::Header => "leere und doppelte Spaltennamen eindeutig machen",
            Fix::Encoding => "Zeilen in anderer Kodierung umwandeln (UTF-8 ↔ Windows-1252)",
            Fix::Join => "umgebrochene Zeilen zusammenführen",
            Fix::Cr => "einzelne CR-Zeichen mitten in der Zeile bereinigen",
            Fix::Unclosed => "nicht geschlossene Anführungszeichen reparieren",
            Fix::Fill => "fehlende Felder am Zeilenende leer auffüllen",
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
    pub encoding: bool,
    pub join: bool,
    pub cr: bool,
    pub unclosed: bool,
    pub fill: bool,
}

impl Fixes {
    pub const ALL: Fixes = Fixes {
        trailing: true,
        quotes: true,
        eol: true,
        header: true,
        encoding: true,
        join: true,
        cr: true,
        unclosed: true,
        fill: true,
    };

    pub fn contains(&self, fix: Fix) -> bool {
        match fix {
            Fix::Trailing => self.trailing,
            Fix::Quotes => self.quotes,
            Fix::Eol => self.eol,
            Fix::Header => self.header,
            Fix::Encoding => self.encoding,
            Fix::Join => self.join,
            Fix::Cr => self.cr,
            Fix::Unclosed => self.unclosed,
            Fix::Fill => self.fill,
        }
    }

    pub fn set(&mut self, fix: Fix, on: bool) {
        let flag = match fix {
            Fix::Trailing => &mut self.trailing,
            Fix::Quotes => &mut self.quotes,
            Fix::Eol => &mut self.eol,
            Fix::Header => &mut self.header,
            Fix::Encoding => &mut self.encoding,
            Fix::Join => &mut self.join,
            Fix::Cr => &mut self.cr,
            Fix::Unclosed => &mut self.unclosed,
            Fix::Fill => &mut self.fill,
        };
        *flag = on;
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

/// Zeile in der „anderen“ Kodierung einer gemischten Datei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignLine {
    /// vermutete Kodierung der Zeile
    pub line_encoding: &'static Encoding,
    /// Zeile in der Kodierung der Datei; `None`, wenn ein Zeichen dort nicht
    /// darstellbar ist
    pub converted: Option<Vec<u8>>,
}

/// Erkennt Zeilen, die in der jeweils anderen der beiden häufigen Kodierungen
/// vorliegen: Windows-1252 in einer UTF-8-Datei (ungültiges UTF-8) oder UTF-8
/// in einer Windows-1252-Datei (gültiges UTF-8 mit Nicht-ASCII-Zeichen).
/// `None` für passende Zeilen und für andere Kodierungen.
pub fn foreign_encoding(encoding: &'static Encoding, raw: &[u8]) -> Option<ForeignLine> {
    if encoding == UTF_8 {
        if decode_strict(UTF_8, raw).is_some() {
            return None;
        }
        let (text, _) = WINDOWS_1252.decode_without_bom_handling(raw);
        Some(ForeignLine {
            line_encoding: WINDOWS_1252,
            converted: Some(text.into_owned().into_bytes()),
        })
    } else if encoding == WINDOWS_1252 {
        if raw.is_ascii() {
            return None;
        }
        let text = std::str::from_utf8(raw).ok()?;
        Some(ForeignLine {
            line_encoding: UTF_8,
            converted: encode(WINDOWS_1252, text),
        })
    } else {
        None
    }
}

/// Enthält der Inhalt ein `\r`, das nicht zu einem `\r\n` gehört?
pub fn has_lone_cr(content: &[u8]) -> bool {
    content
        .iter()
        .enumerate()
        .any(|(i, &b)| b == b'\r' && content.get(i + 1) != Some(&b'\n'))
}

/// Bereinigt einzelne `\r` mitten in der Zeile: In maskierten Feldern werden
/// sie zum Zeilenumbruch (`\n`), sonst zu einem Leerzeichen; am Feldrand oder
/// neben einem Leerzeichen entfallen sie. `None`, wenn es keine gibt.
pub fn replace_lone_cr(raw: &[u8], parsed: &Parsed) -> Option<Vec<u8>> {
    let content = strip_eol(raw);
    if !has_lone_cr(content) {
        return None;
    }
    let mut out = Vec::with_capacity(raw.len());
    let mut pos = 0;
    for f in &parsed.fields {
        out.extend_from_slice(&content[pos..f.start]); // Trennzeichen
        let v = &content[f.start..f.end];
        for (i, &b) in v.iter().enumerate() {
            if b != b'\r' || v.get(i + 1) == Some(&b'\n') {
                out.push(b);
            } else if f.quoted {
                out.push(b'\n');
            } else if i > 0 && i + 1 < v.len() && v[i - 1] != b' ' && v[i + 1] != b' ' {
                out.push(b' ');
            }
        }
        pos = f.end;
    }
    out.extend_from_slice(&raw[pos..]); // Zeilenende
    Some(out)
}

/// Ergebnis von [`join_lines`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Join {
    /// zusammengeführter Datensatz und Index des zusammengeführten Felds
    Done(Vec<u8>, usize),
    /// noch zu wenige Felder: eine weitere Zeile anhängen
    NeedMore,
    /// nicht eindeutig möglich
    Impossible,
}

/// Führt eine Zeile mit zu wenigen Feldern mit Folgezeilen zusammen.
///
/// `first` ist der Datensatz mit `first_parsed`, `next` die folgenden
/// physischen Zeilen (inkl. Zeilenende). Das letzte Feld von `first`, die
/// mittleren Zeilen und das erste Feld der letzten Zeile werden zu einem
/// maskierten Feld; die Zeilenumbrüche bleiben darin erhalten.
///
/// Gelingt nur, wenn danach genau `expected` Felder vorliegen, keiner der
/// Teile maskiert ist und keine Folgezeile leer ist.
pub fn join_lines(
    first: &[u8],
    first_parsed: &Parsed,
    next: &[&[u8]],
    delimiter: u8,
    expected: usize,
) -> Join {
    let found = first_parsed.fields.len();
    let Some(&last) = first_parsed.fields.last() else {
        return Join::Impossible;
    };
    if found >= expected || last.quoted {
        return Join::Impossible;
    }
    let mut count = found;
    let mut tail_start = 0; // Beginn der letzten Zeile in `joined`
    let mut joined = first.to_vec();
    let mut first_field_end = 0;
    for (i, line) in next.iter().enumerate() {
        let content = strip_eol(line);
        if content.iter().all(u8::is_ascii_whitespace) {
            return Join::Impossible;
        }
        let p = parse(content, delimiter);
        if !p.complete || !p.quote_errors.is_empty() || p.fields[0].quoted {
            return Join::Impossible;
        }
        tail_start = joined.len();
        joined.extend_from_slice(line);
        count += p.fields.len() - 1;
        first_field_end = p.fields[0].end;
        if count >= expected && i + 1 < next.len() {
            return Join::Impossible; // schon vor der letzten Zeile voll
        }
    }
    if next.is_empty() || count < expected {
        return Join::NeedMore;
    }
    if count > expected {
        return Join::Impossible;
    }

    let (start, end) = (last.start, tail_start + first_field_end);
    let mut fixed = Vec::with_capacity(joined.len() + 8);
    fixed.extend_from_slice(&joined[..start]);
    fixed.push(b'"');
    for &b in &joined[start..end] {
        if b == b'"' {
            fixed.push(b'"');
        }
        fixed.push(b);
    }
    fixed.push(b'"');
    fixed.extend_from_slice(&joined[end..]);
    let check = parse(strip_eol(&fixed), delimiter);
    if check.complete && check.quote_errors.is_empty() && check.fields.len() == expected {
        Join::Done(fixed, found - 1)
    } else {
        Join::Impossible
    }
}

/// Wie ein nicht geschlossenes Anführungszeichen repariert wurde.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteRepair {
    /// am Zeilenende geschlossen: `5;"offen` → `5;"offen"`
    Closed,
    /// als normales Zeichen behandelt: `5;"offen;8` → `5;"""offen";8`
    Literal,
}

/// Repariert eine Zeile mit nicht geschlossenem Anführungszeichen. Versucht
/// zuerst, das Feld am Zeilenende zu schließen, dann, das öffnende `"` als
/// normales Zeichen zu behandeln. Übernommen wird die erste Variante, nach der
/// die Zeile fehlerfrei genau `expected` Felder hat.
pub fn repair_unclosed(
    raw: &[u8],
    delimiter: u8,
    expected: usize,
) -> Option<(Vec<u8>, QuoteRepair)> {
    let content = strip_eol(raw);
    let eol = &raw[content.len()..];
    let parsed = parse(content, delimiter);
    if parsed.complete {
        return None;
    }
    let fits = |bytes: &[u8]| {
        let p = parse(bytes, delimiter);
        p.complete && p.quote_errors.is_empty() && p.fields.len() == expected
    };

    // a) am Zeilenende schließen
    let mut closed = content.to_vec();
    closed.push(b'"');
    if fits(&closed) {
        closed.extend_from_slice(eol);
        return Some((closed, QuoteRepair::Closed));
    }

    // b) das öffnende Anführungszeichen ist Teil des Werts
    let open = parsed.fields.last()?;
    let rest = &content[open.start + 1..];
    let rest_parsed = parse(rest, delimiter);
    let first = rest_parsed.fields[0];
    if !rest_parsed.complete || first.quoted {
        return None;
    }
    let mut fixed = content[..open.start].to_vec();
    fixed.extend_from_slice(b"\"\"\""); // Feld öffnen + maskiertes "
    for &b in &rest[first.start..first.end] {
        if b == b'"' {
            fixed.push(b'"');
        }
        fixed.push(b);
    }
    fixed.push(b'"');
    fixed.extend_from_slice(&rest[first.end..]);
    if !fits(&fixed) {
        return None;
    }
    fixed.extend_from_slice(eol);
    Some((fixed, QuoteRepair::Literal))
}

/// Füllt fehlende Felder am Zeilenende mit leeren Feldern auf.
/// `None`, wenn die Zeile nicht zu wenige Felder hat.
pub fn fill_fields(raw: &[u8], parsed: &Parsed, delimiter: u8, expected: usize) -> Option<Vec<u8>> {
    let missing = expected
        .checked_sub(parsed.fields.len())
        .filter(|&n| n > 0)?;
    let content = strip_eol(raw);
    let mut fixed = Vec::with_capacity(raw.len() + missing);
    fixed.extend_from_slice(content);
    fixed.extend(std::iter::repeat_n(delimiter, missing));
    fixed.extend_from_slice(&raw[content.len()..]);
    Some(fixed)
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

    #[test]
    fn foreign_lines_in_mixed_files() {
        // Windows-1252 in einer UTF-8-Datei
        let f = foreign_encoding(UTF_8, b"1;M\xfcller\n").unwrap();
        assert_eq!(f.line_encoding, WINDOWS_1252);
        assert_eq!(f.converted.as_deref(), Some("1;Müller\n".as_bytes()));
        assert_eq!(foreign_encoding(UTF_8, "1;Müller\n".as_bytes()), None);

        // UTF-8 in einer Windows-1252-Datei
        let f = foreign_encoding(WINDOWS_1252, "1;Müller\n".as_bytes()).unwrap();
        assert_eq!(f.line_encoding, UTF_8);
        assert_eq!(f.converted.as_deref(), Some(&b"1;M\xfcller\n"[..]));
        assert_eq!(foreign_encoding(WINDOWS_1252, b"1;M\xfcller\n"), None);
        assert_eq!(foreign_encoding(WINDOWS_1252, b"1;Meier\n"), None);
        // nicht in Windows-1252 darstellbar
        let f = foreign_encoding(WINDOWS_1252, "1;Łódź\n".as_bytes()).unwrap();
        assert_eq!(f.converted, None);
        // andere Kodierungen werden nicht angefasst
        assert_eq!(foreign_encoding(encoding_rs::ISO_8859_2, b"1;\xb3\n"), None);
    }

    fn cr(s: &str) -> Option<String> {
        let p = parse(strip_eol(s.as_bytes()), b';');
        replace_lone_cr(s.as_bytes(), &p).map(|v| String::from_utf8(v).unwrap())
    }

    #[test]
    fn lone_cr_is_cleaned() {
        assert!(has_lone_cr(b"a\rb"));
        assert!(!has_lone_cr(b"a\r\nb"));
        // im maskierten Feld: Zeilenumbruch; sonst Leerzeichen bzw. entfernt
        assert_eq!(cr("1;\"a\rb\";c\r\n").as_deref(), Some("1;\"a\nb\";c\r\n"));
        assert_eq!(cr("1;a\rb;c\n").as_deref(), Some("1;a b;c\n"));
        assert_eq!(cr("1;a \rb;\rc\r;d\n").as_deref(), Some("1;a b;c;d\n"));
        assert_eq!(cr("1;a;b\r\n"), None);
    }

    fn join(first: &str, next: &[&str], expected: usize) -> Join {
        let p = parse(strip_eol(first.as_bytes()), b';');
        let next: Vec<&[u8]> = next.iter().map(|s| s.as_bytes()).collect();
        join_lines(first.as_bytes(), &p, &next, b';', expected)
    }

    #[test]
    fn wrapped_lines_are_joined() {
        assert_eq!(
            join("4;Text mit\n", &["Umbruch;5\n"], 3),
            Join::Done(b"4;\"Text mit\nUmbruch\";5\n".to_vec(), 1)
        );
        // über drei Zeilen, Anführungszeichen im Text werden verdoppelt
        assert_eq!(
            join("4;a\r\n", &["5\" Zoll\r\n", "c;5\r\n"], 3),
            Join::Done(b"4;\"a\r\n5\"\" Zoll\r\nc\";5\r\n".to_vec(), 1)
        );
        assert_eq!(join("4;a\n", &[], 3), Join::NeedMore);
        assert_eq!(join("4;a\n", &["b\n"], 3), Join::NeedMore);
    }

    #[test]
    fn unclear_joins_are_refused() {
        // zu viele Felder nach dem Zusammenführen
        assert_eq!(join("4;a\n", &["b;5;6\n"], 3), Join::Impossible);
        // leere Folgezeile, maskierte Teile
        assert_eq!(join("4;a\n", &["\n"], 3), Join::Impossible);
        assert_eq!(join("4;\"a\"\n", &["b;5\n"], 3), Join::Impossible);
        assert_eq!(join("4;a\n", &["\"b\";5\n"], 3), Join::Impossible);
        // Zeile hat schon genug Felder
        assert_eq!(join("4;a;5\n", &["b\n"], 3), Join::Impossible);
    }

    fn unclosed(s: &str, expected: usize) -> Option<(String, QuoteRepair)> {
        repair_unclosed(s.as_bytes(), b';', expected)
            .map(|(v, r)| (String::from_utf8(v).unwrap(), r))
    }

    #[test]
    fn unclosed_quotes_are_repaired_where_field_count_fits() {
        // schließen am Zeilenende
        assert_eq!(
            unclosed("5;\"offen;8\n", 2),
            Some(("5;\"offen;8\"\n".into(), QuoteRepair::Closed))
        );
        // als Zeichen behandeln
        assert_eq!(
            unclosed("5;\"offen;8\r\n", 3),
            Some(("5;\"\"\"offen\";8\r\n".into(), QuoteRepair::Literal))
        );
        assert_eq!(
            unclosed("5;\"12 Zoll;8", 3),
            Some(("5;\"\"\"12 Zoll\";8".into(), QuoteRepair::Literal))
        );
        // passt in keiner Variante, oder ist gar nicht offen
        assert_eq!(unclosed("5;\"offen;8\n", 4), None);
        assert_eq!(unclosed("5;\"zu\";8\n", 3), None);
    }

    #[test]
    fn missing_fields_are_filled() {
        let fill = |s: &str, n| {
            let p = parse(strip_eol(s.as_bytes()), b';');
            fill_fields(s.as_bytes(), &p, b';', n).map(|v| String::from_utf8(v).unwrap())
        };
        assert_eq!(fill("1;a\r\n", 4).as_deref(), Some("1;a;;\r\n"));
        assert_eq!(fill("1", 2).as_deref(), Some("1;"));
        assert_eq!(fill("1;a;b\n", 3), None);
        assert_eq!(fill("1;a;b;c\n", 3), None);
    }
}
