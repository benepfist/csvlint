//! Texte für grafische Oberflächen (Desktop und Browser).

use crate::fix::Fix;

/// Die Meldungen aus dem Core nennen CLI-Optionen; in der GUI heißen die
/// Bedienelemente anders.
pub fn gui_wording(text: &str) -> String {
    let mut text = text.to_string();
    if !text.contains("--") {
        return text;
    }
    if text.contains("(Korrektur: --fix ") {
        for fix in Fix::ALL {
            text = text.replace(
                &format!("(Korrektur: --fix {fix})"),
                &format!("(Korrektur: „{}“)", fix_label(fix)),
            );
        }
    }
    text.replace("siehe --text-column", "Freitext-Spalte festlegen")
        .replace("(--out schreibt LF)", "(bereinigte Datei erhält LF)")
        .replace("--out schreibt ohne BOM", "bereinigte Datei ohne BOM")
        .replace(" (--encoding)", "")
}

/// Kurze Beschriftung einer Korrektur für Bedienelemente.
pub fn fix_label(fix: Fix) -> &'static str {
    match fix {
        Fix::Trailing => "Leere Felder am Ende entfernen",
        Fix::Quotes => "Anführungszeichen maskieren",
        Fix::Eol => "Zeilenende am Dateiende ergänzen",
        Fix::Header => "Spaltennamen eindeutig machen",
        Fix::Join => "Umgebrochene Zeilen zusammenführen",
        Fix::Cr => "Einzelne CR-Zeichen bereinigen",
        Fix::Unclosed => "Offene Anführungszeichen reparieren",
        Fix::Fill => "Fehlende Felder auffüllen",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validator::{FileBom, IssueKind};

    /// Schlägt fehl, wenn sich die Meldungen ändern und die Ersetzung
    /// nicht mehr greift.
    #[test]
    fn gui_wording_removes_cli_options() {
        let kinds = [
            IssueKind::FieldCount {
                expected: 2,
                found: 3,
            },
            IssueKind::LineEndings {
                crlf: 1,
                cr: 0,
                total: 1,
            },
            IssueKind::FileBom(FileBom {
                bom: "UTF-8",
                read_as: None,
            }),
            IssueKind::FileBom(FileBom {
                bom: "UTF-16LE",
                read_as: Some("UTF-8"),
            }),
            IssueKind::FinalLineBreak { added: false },
            IssueKind::LoneCr { fixed: false },
            IssueKind::UnclosedQuote,
            IssueKind::FieldCount {
                expected: 3,
                found: 2,
            },
            IssueKind::ColumnName {
                column: 1,
                name: String::new(),
                problem: crate::fix::NameProblem::Empty,
                renamed: None,
            },
        ];
        for kind in kinds {
            let text = gui_wording(&kind.to_string());
            assert!(!text.contains("--"), "{text}");
        }
    }
}
