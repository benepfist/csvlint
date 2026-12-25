//! Einstellungen aus JavaScript.
//!
//! Alle Angaben sind optional, die Schreibweisen sind die der Kommandozeile:
//! `{delimiter: ";", encoding: "latin1", outEncoding: "utf8", textColumn: "2",
//! hasHeader: true, typeCheck: false, columnTypes: ["3=zahl"], fixes: ["quotes"]}`

use csvlint_core::CheckOptions;
use csvlint_core::delimiter::parse_delimiter;
use csvlint_core::encoding::parse_encoding;
use csvlint_core::fix::{combine, parse_fixes};
use csvlint_core::types::parse_column_type_spec;
use js_sys::{Array, Error, Reflect};
use wasm_bindgen::{JsCast, JsValue};

pub fn parse(js: &JsValue) -> Result<CheckOptions, JsValue> {
    let mut opts = CheckOptions::default();
    if js.is_null() || js.is_undefined() {
        return Ok(opts);
    }
    opts.delimiter = parsed(string(js, "delimiter")?, parse_delimiter)?;
    opts.encoding = parsed(string(js, "encoding")?, parse_encoding)?;
    opts.out_encoding = parsed(string(js, "outEncoding")?, parse_encoding)?;
    opts.text_column = string(js, "textColumn")?;
    opts.has_header = boolean(js, "hasHeader")?.unwrap_or(opts.has_header);
    opts.type_check = boolean(js, "typeCheck")?.unwrap_or(opts.type_check);
    opts.column_types = list(js, "columnTypes", parse_column_type_spec)?;
    opts.fixes = combine(&list(js, "fixes", parse_fixes)?);
    Ok(opts)
}

/// Angabe `key`; `None`, wenn sie fehlt oder `null` ist.
fn get(js: &JsValue, key: &str) -> Result<Option<JsValue>, JsValue> {
    let value = Reflect::get(js, &key.into())?;
    Ok((!value.is_null() && !value.is_undefined()).then_some(value))
}

fn string(js: &JsValue, key: &str) -> Result<Option<String>, JsValue> {
    get(js, key)?
        .map(|v| v.as_string().ok_or_else(|| invalid(key)))
        .transpose()
}

fn boolean(js: &JsValue, key: &str) -> Result<Option<bool>, JsValue> {
    get(js, key)?
        .map(|v| v.as_bool().ok_or_else(|| invalid(key)))
        .transpose()
}

fn list<T>(
    js: &JsValue,
    key: &str,
    parse: impl Fn(&str) -> Result<T, String>,
) -> Result<Vec<T>, JsValue> {
    let Some(value) = get(js, key)? else {
        return Ok(Vec::new());
    };
    let array: Array = value.dyn_into().map_err(|_| invalid(key))?;
    array
        .iter()
        .map(|v| {
            let s = v.as_string().ok_or_else(|| invalid(key))?;
            parse(&s).map_err(|e| Error::new(&e).into())
        })
        .collect()
}

fn parsed<T>(
    value: Option<String>,
    parse: impl Fn(&str) -> Result<T, String>,
) -> Result<Option<T>, JsValue> {
    value
        .map(|s| parse(&s).map_err(|e| Error::new(&e).into()))
        .transpose()
}

fn invalid(key: &str) -> JsValue {
    Error::new(&format!("ungültige Angabe für '{key}'")).into()
}
