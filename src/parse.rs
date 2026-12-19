//! Zerlegt einen Datensatz in Felder (RFC 4180, mit Fehlererkennung).
//!
//! Regeln:
//! - Ein Anführungszeichen leitet nur am Feldanfang ein maskiertes Feld ein.
//! - Im maskierten Feld steht `""` für ein Anführungszeichen; `"` gefolgt von
//!   Trennzeichen oder Zeilenende schließt das Feld.
//! - `"` gefolgt von etwas anderem ist ein Fehler (nicht maskiertes
//!   Anführungszeichen). Das Feld wird danach tolerant weitergelesen.
//! - Im nicht maskierten Feld ist `"` ein normales Zeichen.

/// Lage eines Felds im Datensatz (Byte-Bereich ohne Trennzeichen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub start: usize,
    pub end: usize,
    /// Feld beginnt mit einem Anführungszeichen.
    pub quoted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub fields: Vec<Field>,
    /// `false`, wenn ein maskiertes Feld am Ende noch offen ist
    /// (dann folgt der Rest in der nächsten physischen Zeile).
    pub complete: bool,
    /// Indizes der Felder mit fehlerhaft gesetzten Anführungszeichen.
    pub quote_errors: Vec<usize>,
}

#[derive(Clone, Copy)]
enum State {
    FieldStart,
    Unquoted,
    Quoted,
    /// im maskierten Feld wurde gerade ein `"` gelesen
    QuoteInQuoted,
}

/// Zerlegt `content` (ohne abschließenden Zeilenumbruch).
pub fn parse(content: &[u8], delimiter: u8) -> Parsed {
    let mut fields = Vec::new();
    let mut quote_errors = Vec::new();
    let mut state = State::FieldStart;
    let mut start = 0;
    let mut quoted = false;

    for (i, &b) in content.iter().enumerate() {
        state = match state {
            State::FieldStart if b == b'"' => {
                quoted = true;
                State::Quoted
            }
            State::FieldStart | State::Unquoted if b == delimiter => {
                fields.push(Field {
                    start,
                    end: i,
                    quoted,
                });
                start = i + 1;
                quoted = false;
                State::FieldStart
            }
            State::FieldStart | State::Unquoted => State::Unquoted,
            State::Quoted if b == b'"' => State::QuoteInQuoted,
            State::Quoted => State::Quoted,
            State::QuoteInQuoted if b == b'"' => State::Quoted,
            State::QuoteInQuoted if b == delimiter => {
                fields.push(Field {
                    start,
                    end: i,
                    quoted,
                });
                start = i + 1;
                quoted = false;
                State::FieldStart
            }
            State::QuoteInQuoted => {
                if quote_errors.last() != Some(&fields.len()) {
                    quote_errors.push(fields.len());
                }
                State::Unquoted
            }
        };
    }

    fields.push(Field {
        start,
        end: content.len(),
        quoted,
    });
    Parsed {
        fields,
        complete: !matches!(state, State::Quoted),
        quote_errors,
    }
}

/// Entfernt einen abschließenden Zeilenumbruch (`\n` oder `\r\n`).
pub fn strip_eol(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(s: &str) -> Vec<&str> {
        let p = parse(s.as_bytes(), b';');
        p.fields.iter().map(|f| &s[f.start..f.end]).collect()
    }

    #[test]
    fn simple_fields() {
        assert_eq!(values("a;b;c"), ["a", "b", "c"]);
        assert_eq!(values(";;"), ["", "", ""]);
        assert_eq!(values(""), [""]);
    }

    #[test]
    fn quoted_fields_keep_raw_span() {
        assert_eq!(
            values(r#""Meier; Hans";"sagt ""hallo""";x"#),
            [r#""Meier; Hans""#, r#""sagt ""hallo""""#, "x"]
        );
        let p = parse(br#""a";b"#, b';');
        assert!(p.fields[0].quoted && !p.fields[1].quoted);
        assert!(p.complete && p.quote_errors.is_empty());
    }

    #[test]
    fn open_quote_is_incomplete() {
        let p = parse(b"1;\"Text mit\nUmbruch", b';');
        assert!(!p.complete);
        let p = parse(b"1;\"Text mit\nUmbruch\";2", b';');
        assert!(p.complete);
        assert_eq!(p.fields.len(), 3);
    }

    #[test]
    fn unescaped_quote_inside_quoted_field() {
        let p = parse(br#"1;"Er sagte "nein" laut";3"#, b';');
        assert_eq!(p.quote_errors, [1]);
        assert!(p.complete);
        assert_eq!(p.fields.len(), 3);
    }

    #[test]
    fn quote_in_unquoted_field_is_literal() {
        let p = parse(br#"1;5" Zoll;3"#, b';');
        assert!(p.quote_errors.is_empty() && p.complete);
        assert_eq!(p.fields.len(), 3);
    }

    #[test]
    fn strips_line_endings() {
        assert_eq!(strip_eol(b"a\r\n"), b"a");
        assert_eq!(strip_eol(b"a\n"), b"a");
        assert_eq!(strip_eol(b"a"), b"a");
    }
}
