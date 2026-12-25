//! Meldungen an die Seite während eines Laufs: Fortschritt und Befunde.

use std::cell::RefCell;
use std::ops::Range;

use csvlint_core::wording::gui_wording;
use csvlint_core::{Control, Issue, Severity};
use js_sys::{Array, Function};
use wasm_bindgen::JsValue;

use crate::{js_number, object};

/// So viele Befunde werden höchstens zu einer Meldung gebündelt.
const BATCH: u32 = 1000;

pub struct Events {
    callback: Function,
    control: Control,
    issues: RefCell<Array>,
}

impl Events {
    pub fn new(callback: Function, control: Control) -> Self {
        Self {
            callback,
            control,
            issues: RefCell::default(),
        }
    }

    pub fn issue(&self, issue: &Issue) {
        let marks: Array = utf16_ranges(&issue.content, &issue.marks)
            .into_iter()
            .map(|r| Array::of2(&(r.start as f64).into(), &(r.end as f64).into()))
            .collect();
        let severity = match issue.kind.severity() {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        };
        let full = {
            let issues = self.issues.borrow();
            issues.push(&object(&[
                ("line", js_number(issue.line)),
                ("severity", severity.into()),
                ("message", gui_wording(&issue.kind.to_string()).into()),
                ("content", issue.content.as_str().into()),
                ("marks", marks.into()),
            ]));
            issues.length() >= BATCH
        };
        if full {
            self.flush();
        }
    }

    /// Gesammelte Befunde melden.
    pub fn flush(&self) {
        let issues = self.issues.take();
        if issues.length() > 0 {
            self.send(&[("type", "issues".into()), ("issues", issues.into())]);
        }
    }

    pub fn progress(&self) {
        let p = self.control.progress();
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

/// Rechnet Byte-Bereiche (UTF-8, aufsteigend, auf Zeichengrenzen) in
/// UTF-16-Positionen um, wie JavaScript sie für Zeichenketten verwendet.
fn utf16_ranges(text: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let (mut byte, mut utf16) = (0, 0);
    let mut advance = |to: usize| {
        utf16 += text[byte..to].encode_utf16().count();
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

    #[test]
    fn marks_are_converted_to_utf16() {
        // ü: 2 Bytes, 1 Einheit; 🦀: 4 Bytes, 2 Einheiten
        let text = "ü;🦀;x";
        assert_eq!(utf16_ranges(text, &[0..2, 3..7, 8..9]), [0..1, 2..4, 5..6]);
        assert!(utf16_ranges(text, &[]).is_empty());
    }
}
