//! csvlint im Browser: Bindings zwischen `csvlint-core` und JavaScript.
//!
//! `inspect`, `check` und `report` blockieren und lesen mit `FileReaderSync`; sie
//! laufen daher nur in einem Web Worker (`www/worker.js`). Abgebrochen wird ein
//! Lauf, indem die Seite den Worker beendet. `fields` und `preview_edit` arbeiten
//! auf einer einzelnen Zeile und laufen direkt in der Seite.
//!
//! Während des Laufs erhält `on_event` Objekte der Form
//! - `{type: "progress", phase, bytes, total}`
//! - `{type: "issues", text, data}`, gepackt; `www/issues.js` liest sie

mod blob;
mod events;
mod options;

use std::io::Write;

use csvlint_core::parse::parse;
use csvlint_core::preview::{NoteLevel, edit_notes};
use csvlint_core::report::{Reporter, describe_eol, display_delimiter};
use csvlint_core::wording::fix_label;
use csvlint_core::{Control, Fix, Outcome, inspect_source, run_source};
use js_sys::{Array, Function, Object, Reflect};
use wasm_bindgen::prelude::*;
use web_sys::Blob;

use blob::{BlobSource, BlobWriter};
use events::{Events, utf16_ranges};

#[wasm_bindgen(start)]
fn start() {
    console_error_panic_hook::set_once();
}

/// Automatische Korrekturen zur Auswahl: `[{name, label}]`.
#[wasm_bindgen]
pub fn fixes() -> Array {
    Fix::ALL
        .into_iter()
        .map(|fix| {
            object(&[
                ("name", fix.name().into()),
                ("label", fix_label(fix).into()),
            ])
        })
        .collect()
}

/// Felder einer Zeile als `[[start, end]]` in UTF-16-Positionen.
#[wasm_bindgen]
pub fn fields(content: &str, delimiter: char) -> Array {
    let ranges: Vec<_> = parse(content.as_bytes(), delimiter as u8)
        .fields
        .iter()
        .map(|f| f.start..f.end)
        .collect();
    utf16_ranges(content, &ranges)
        .into_iter()
        .map(|r| Array::of2(&(r.start as f64).into(), &(r.end as f64).into()))
        .collect()
}

/// Prüft eine manuelle Korrektur (wie in `manualEdits`) während der Eingabe:
/// `{notes: [{level, text}], valid}`; `valid` = kann übernommen werden.
#[wasm_bindgen]
pub fn preview_edit(
    edit: &JsValue,
    delimiter: char,
    columns: usize,
    encoding: &str,
) -> Result<JsValue, JsValue> {
    let edit = options::manual_edit(edit)?;
    let notes: Array = edit_notes(&edit, delimiter as u8, columns, encoding)
        .into_iter()
        .map(|(level, text)| {
            let level = match level {
                NoteLevel::Ok => "ok",
                NoteLevel::Info => "hint",
                NoteLevel::Warning => "warning",
                NoteLevel::Error => "error",
            };
            object(&[("level", level.into()), ("text", text.into())])
        })
        .collect();
    Ok(object(&[
        ("notes", notes.into()),
        ("valid", edit.unencodable(encoding).is_empty().into()),
    ]))
}

/// Erkennt Kodierung, Trennzeichen und Spalten:
/// `{size, encoding, bom, delimiter, columns}`.
#[wasm_bindgen]
pub fn inspect(file: Blob, options: &JsValue, on_event: Function) -> Result<JsValue, JsValue> {
    let opts = options::parse(options)?;
    let control = Control::new();
    let events = Events::new(on_event, control.clone());
    let info =
        inspect_source(&BlobSource::new(file, &events), &opts, &control).map_err(js_error)?;
    let columns: Array = info.columns.iter().map(|c| JsValue::from_str(c)).collect();
    Ok(object(&[
        ("size", js_number(info.size)),
        ("encoding", info.encoding.into()),
        ("bom", info.bom.into()),
        ("delimiter", char::from(info.delimiter).to_string().into()),
        ("columns", columns.into()),
    ]))
}

/// Prüft die Datei: `{summary, clean, out}`. Befunde gehen an `on_event`. Mit
/// `clean` ist `out` die bereinigte Datei als Blob; erst dann werden auch Zeichen
/// gemeldet, die sich in der Ausgabekodierung nicht darstellen lassen.
#[wasm_bindgen]
pub fn check(
    file: Blob,
    options: &JsValue,
    clean: bool,
    on_event: Function,
) -> Result<JsValue, JsValue> {
    let opts = options::parse(options)?;
    let control = Control::new();
    let events = Events::new(on_event, control.clone());
    let mut out = clean.then(BlobWriter::default);
    let outcome = run_source(
        &BlobSource::new(file, &events),
        out.as_mut().map(|w| w as &mut dyn Write),
        &opts,
        &control,
        |issue| {
            events.issue(issue);
            Ok(())
        },
    )
    .map_err(js_error)?;
    events.flush();
    let out = match out {
        Some(out) => out.into_blob("text/csv")?.into(),
        None => JsValue::NULL,
    };
    Ok(object(&[
        ("summary", summary(&outcome)),
        ("clean", outcome.is_clean().into()),
        ("out", out),
    ]))
}

/// Prüft die Datei und liefert den Textbericht der Kommandozeile als Blob.
#[wasm_bindgen]
pub fn report(file: Blob, options: &JsValue, on_event: Function) -> Result<Blob, JsValue> {
    let opts = options::parse(options)?;
    let control = Control::new();
    let events = Events::new(on_event, control.clone());
    let out = BlobWriter::default();
    // Klone schreiben in denselben Puffer
    let mut reporter = Reporter::new(Box::new(out.clone()));
    run_source(
        &BlobSource::new(file, &events),
        None,
        &opts,
        &control,
        |issue| Ok(reporter.issue(issue)?),
    )
    .and_then(|outcome| {
        reporter.summary(&outcome.summary, &outcome.info)?;
        Ok(reporter.finish()?)
    })
    .map_err(js_error)?;
    out.into_blob("text/plain;charset=utf-8")
}

fn summary(outcome: &Outcome) -> JsValue {
    let (s, info) = (&outcome.summary, &outcome.info);
    let columns: Array = s
        .columns
        .iter()
        .map(|c| {
            object(&[
                ("label", c.label.as_str().into()),
                ("type", c.ty.to_string().into()),
                ("explicit", c.explicit.into()),
            ])
        })
        .collect();
    object(&[
        ("records", js_number(s.records)),
        ("valid", js_number(s.valid)),
        ("repaired", js_number(s.repaired)),
        ("invalid", js_number(s.invalid)),
        ("typeWarnings", js_number(s.type_warnings)),
        ("emptyLines", js_number(s.empty_lines)),
        ("headerErrors", js_number(s.header_errors)),
        ("eol", describe_eol(&s.eol).into()),
        ("encoding", info.encoding.into()),
        ("encodingDetected", info.encoding_detected.into()),
        ("bom", info.bom.into()),
        ("delimiter", display_delimiter(info.delimiter).into()),
        ("delimiterDetected", info.delimiter_detected.into()),
        ("typesInferred", info.types_inferred.into()),
        ("columns", columns.into()),
    ])
}

fn object(entries: &[(&str, JsValue)]) -> JsValue {
    let obj = Object::new();
    for (key, value) in entries {
        // schlägt bei einem gewöhnlichen, neuen Objekt nicht fehl
        let _ = Reflect::set(&obj, &JsValue::from_str(key), value);
    }
    obj.into()
}

/// Zahl für JavaScript; exakt bis 2^53.
fn js_number(n: u64) -> JsValue {
    JsValue::from_f64(n as f64)
}

fn js_error(err: anyhow::Error) -> JsValue {
    js_sys::Error::new(&format!("{err:#}")).into()
}
