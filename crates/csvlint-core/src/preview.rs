//! Prüfung einer manuellen Korrektur, während sie eingegeben wird.

use crate::fix::ManualEdit;
use crate::parse::parse;

/// Einstufung eines Hinweises zur Eingabe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteLevel {
    Ok,
    /// neutrale Auskunft
    Info,
    Warning,
    Error,
}

/// Prüft den neuen Inhalt einer Zeile und liefert Hinweise zur Anzeige.
///
/// * `columns` – erwartete Feldanzahl, 0 = unbekannt
/// * `encoding` – Kodierung der Datei, wie in [`crate::FileInfo::encoding`]
///
/// Nur nicht darstellbare Zeichen ([`ManualEdit::unencodable`]) verhindern die
/// Korrektur; alles andere meldet danach die Prüfung.
pub fn edit_notes(
    edit: &ManualEdit,
    delimiter: u8,
    columns: usize,
    encoding: &str,
) -> Vec<(NoteLevel, String)> {
    let mut notes = Vec::new();
    if edit.text.is_empty() {
        notes.push((
            NoteLevel::Info,
            "Leerer Inhalt: Die Zeile wird entfernt.".into(),
        ));
    } else {
        let parsed = parse(edit.text.as_bytes(), delimiter);
        let found = parsed.fields.len();
        notes.push(if !parsed.complete {
            (
                NoteLevel::Error,
                "Anführungszeichen wird nicht geschlossen".into(),
            )
        } else if columns > 0 && found != columns {
            (
                NoteLevel::Error,
                format!("{found} Felder, erwartet {columns}"),
            )
        } else {
            (NoteLevel::Ok, format!("{found} Felder"))
        });
        for field in &parsed.quote_errors {
            notes.push((
                NoteLevel::Error,
                format!(
                    "Anführungszeichen in Feld {} nicht korrekt maskiert",
                    field + 1
                ),
            ));
        }
    }
    let unencodable = edit.unencodable(encoding);
    if !unencodable.is_empty() {
        let chars: String = unencodable.iter().collect();
        notes.push((
            NoteLevel::Error,
            format!("Zeichen in {encoding} nicht darstellbar: {chars}"),
        ));
    }
    if edit.text.contains('\u{FFFD}') {
        notes.push((
            NoteLevel::Warning,
            "Enthält � (ungültige Zeichen aus der Datei) – bitte durch das richtige Zeichen ersetzen"
                .into(),
        ));
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(text: &str, encoding: &str) -> Vec<(NoteLevel, String)> {
        edit_notes(&ManualEdit::new(2, "alt", text), b';', 3, encoding)
    }

    #[test]
    fn notes_describe_the_new_content() {
        use NoteLevel::*;
        assert_eq!(notes("a;b;c", "UTF-8"), [(Ok, "3 Felder".into())]);
        assert_eq!(
            notes("a;b", "UTF-8"),
            [(Error, "2 Felder, erwartet 3".into())]
        );
        assert_eq!(notes("", "UTF-8")[0].0, Info);
        assert!(notes("a;\"b;c", "UTF-8")[0].1.contains("nicht geschlossen"));
        assert!(notes("a;\"b\"x\";c", "UTF-8")[1].1.contains("Feld 2"));
        assert_eq!(notes("a;\u{FFFD};c", "UTF-8")[1].0, Warning);

        let ansi = notes("Ł;b;Ł", "windows-1252");
        assert_eq!(ansi[1].0, Error);
        assert!(ansi[1].1.ends_with(": Ł"), "{}", ansi[1].1);
    }

    #[test]
    fn field_count_is_optional() {
        let edit = ManualEdit::new(1, "a", "a;b");
        assert_eq!(edit_notes(&edit, b';', 0, "UTF-8")[0].0, NoteLevel::Ok);
    }
}
