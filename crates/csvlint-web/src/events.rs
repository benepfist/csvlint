//! Meldungen an die Seite während eines Laufs: Fortschritt und Befunde.

use std::cell::RefCell;
use std::ops::Range;

use csvlint_core::wording::gui_wording;
use csvlint_core::{Control, Issue, Phase, Severity};
use js_sys::{Float64Array, Function};
use wasm_bindgen::JsValue;

use crate::{js_number, object};

/// Ab dieser Textlänge (Bytes) werden gesammelte Befunde gemeldet.
const BATCH: usize = 256 * 1024;

/// Gesammelte Befunde, gepackt statt als einzelne Objekte: Bei Hunderttausenden
/// Befunden ist sonst die Übergabe an JavaScript langsamer als die Prüfung.
/// Gegenstück ist `www/issues.js`.
#[derive(Default)]
struct Batch {
    /// Meldung und Inhalt aller Befunde hintereinander.
    text: String,
    /// Je Befund: Schwere (0 Fehler, 1 Warnung, 2 Hinweis), Zeile, Länge der
    /// Meldung, Länge des Inhalts, Anzahl Markierungen, dann Start und Ende
    /// jeder Markierung im Inhalt. Längen und Positionen in UTF-16-Einheiten.
    data: Vec<f64>,
}

impl Batch {
    fn push(&mut self, issue: &Issue) {
        let message = gui_wording(&issue.kind.to_string());
        let severity = match issue.kind.severity() {
            Severity::Error => 0.0,
            Severity::Warning => 1.0,
            Severity::Info => 2.0,
        };
        self.data.extend([
            severity,
            issue.line as f64,
            utf16_len(&message) as f64,
            utf16_len(&issue.content) as f64,
            issue.marks.len() as f64,
        ]);
        for mark in utf16_ranges(&issue.content, &issue.marks) {
            self.data.extend([mark.start as f64, mark.end as f64]);
        }
        self.text.push_str(&message);
        self.text.push_str(&issue.content);
    }
}

pub struct Events {
    callback: Function,
    control: Control,
    batch: RefCell<Batch>,
}

impl Events {
    pub fn new(callback: Function, control: Control) -> Self {
        Self {
            callback,
            control,
            batch: RefCell::default(),
        }
    }

    pub fn issue(&self, issue: &Issue) {
        let full = {
            let mut batch = self.batch.borrow_mut();
            batch.push(issue);
            batch.text.len() >= BATCH
        };
        if full {
            self.flush();
        }
    }

    /// Gesammelte Befunde melden.
    pub fn flush(&self) {
        let batch = self.batch.take();
        if !batch.data.is_empty() {
            self.send(&[
                ("type", "issues".into()),
                ("text", batch.text.into()),
                ("data", Float64Array::from(batch.data.as_slice()).into()),
            ]);
        }
    }

    pub fn progress(&self) {
        let p = self.control.progress();
        if p.phase == Phase::Idle {
            return; // Stichprobe vor dem ersten Abschnitt
        }
        self.send(&[
            ("type", "progress".into()),
            ("phase", p.phase.to_string().into()),
            ("bytes", js_number(p.bytes_read)),
            ("total", js_number(p.total_bytes)),
        ]);
    }

    fn send(&self, entries: &[(&str, JsValue)]) {
        // Fehler im Callback betreffen nur die Anzeige, nicht die Prüfung
        let _ = self.callback.call1(&JsValue::NULL, &object(entries));
    }
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Rechnet Byte-Bereiche (UTF-8, aufsteigend, auf Zeichengrenzen) in
/// UTF-16-Positionen um, wie JavaScript sie für Zeichenketten verwendet.
pub fn utf16_ranges(text: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let (mut byte, mut utf16) = (0, 0);
    let mut advance = |to: usize| {
        utf16 += utf16_len(&text[byte..to]);
        byte = to;
        utf16
    };
    ranges
        .iter()
        .map(|r| advance(r.start)..advance(r.end))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use csvlint_core::IssueKind;

    #[test]
    fn marks_are_converted_to_utf16() {
        // ü: 2 Bytes, 1 Einheit; 🦀: 4 Bytes, 2 Einheiten
        let text = "ü;🦀;x";
        assert_eq!(utf16_ranges(text, &[0..2, 3..7, 8..9]), [0..1, 2..4, 5..6]);
        assert!(utf16_ranges(text, &[]).is_empty());
    }

    #[test]
    fn issues_are_packed() {
        let mut batch = Batch::default();
        batch.push(&Issue {
            line: 7,
            kind: IssueKind::EmptyLine,
            content: "ü;🦀".into(),
            marks: vec![Range { start: 3, end: 7 }],
        });
        assert_eq!(batch.text, "leere Zeile übersprungenü;🦀");
        assert_eq!(batch.data, [2.0, 7.0, 24.0, 4.0, 1.0, 2.0, 4.0]);
    }
}
