//! Prüfung der Datensätze, Reparatur nicht maskierter Trennzeichen und
//! automatische Korrekturen (`--fix`).

use std::borrow::Cow;
use std::fmt;
use std::io::{BufRead, Write};
use std::ops::Range;

use anyhow::{Context, Result, bail};
use encoding_rs::Encoding;

use crate::encoding::{decode_lossy, decode_strict, encode};
use crate::fix::{self, Fixes, Join, NameProblem, QuoteRepair};
use crate::output::OutWriter;
use crate::parse::{Parsed, parse, strip_eol};
use crate::records::{EolStats, Item, RecordReader};
use crate::types::{ColumnType, ColumnTypeSpec, field_value};

/// Einstellungen für einen Validierungslauf.
#[derive(Debug, Clone)]
pub struct Config {
    pub delimiter: u8,
    pub has_header: bool,
    /// Kodierung der Bytes, die der Reader liefert.
    pub encoding: &'static Encoding,
    /// Freitext-Spalte: Name aus der Kopfzeile oder Nummer ab 1.
    pub text_column: Option<String>,
    /// Aus den Daten erkannte Spaltentypen (`types::infer`, nur mit
    /// `--type-check`). Leer = keine Erkennung.
    pub inferred_types: Vec<ColumnType>,
    /// Vorgegebene Spaltentypen (`--column-type`); haben Vorrang.
    pub column_types: Vec<ColumnTypeSpec>,
    /// BOM am Dateianfang (bereits übersprungen), für den Bericht.
    pub file_bom: Option<FileBom>,
    /// Eingeschaltete automatische Korrekturen (`--fix`).
    pub fixes: Fixes,
    /// Die Datei trennt Zeilen mit `\r` (klassisches Mac OS); ein einzelnes
    /// `\r` ist dann Zeilenende und kein Befund.
    pub cr_line_breaks: bool,
}

/// BOM am Dateianfang.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileBom {
    /// Kodierung, die die BOM anzeigt
    pub bom: &'static str,
    /// gesetzt, wenn die Datei mit einer anderen Kodierung gelesen wird (`--encoding`)
    pub read_as: Option<&'static str>,
}

/// Spalte mit Typ, für die Zusammenfassung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnInfo {
    pub label: String,
    pub ty: ColumnType,
    /// per `--column-type` vorgegeben (sonst erkannt)
    pub explicit: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Severity::Info => "Hinweis",
            Severity::Warning => "Warnung",
            Severity::Error => "Fehler",
        })
    }
}

/// Art eines Befunds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueKind {
    /// Leere Zeile, wird übersprungen.
    EmptyLine,
    /// Anzahl der Felder weicht von der Kopfzeile bzw. ersten Zeile ab.
    FieldCount { expected: usize, found: usize },
    /// Zeile ist in der Eingabekodierung ungültig.
    InvalidEncoding { encoding: &'static str },
    /// `"` innerhalb eines maskierten Felds nicht verdoppelt.
    MalformedQuote { field: usize },
    /// Maskiertes Feld wird nicht geschlossen.
    UnclosedQuote,
    /// Überzählige Felder wurden in die Freitext-Spalte zusammengeführt.
    Repaired { column: String, merged: usize },
    /// Zu viele Felder; die Reparatur ergäbe einen Wert, der nicht zum Spaltentyp passt.
    RepairRejected {
        expected: usize,
        found: usize,
        text_column: String,
        column: String,
        value: String,
        ty: ColumnType,
    },
    /// Wert passt nicht zum erkannten Spaltentyp.
    TypeMismatch {
        column: String,
        value: String,
        ty: ColumnType,
    },
    /// Zeile lässt sich nicht in die Ausgabekodierung umwandeln.
    Unencodable { encoding: &'static str },
    /// Die Datei verwendet nicht (nur) Linux-Zeilenenden (LF). Einmal pro
    /// Datei gemeldet, an der ersten betroffenen Zeile.
    LineEndings { crlf: u64, cr: u64, total: u64 },
    /// Datei beginnt mit einer Byte-Order-Mark.
    FileBom(FileBom),
    /// BOM (U+FEFF) am Anfang einer späteren Zeile, wurde entfernt.
    StrayBom,
    /// Leere Felder am Zeilenende entfernt (`--fix trailing`).
    TrailingFieldsRemoved { removed: usize },
    /// Nicht verdoppelte Anführungszeichen maskiert (`--fix quotes`).
    QuotesEscaped,
    /// Letzte Zeile ohne Zeilenende; `added`, wenn `--fix eol` es ergänzt hat.
    FinalLineBreak { added: bool },
    /// Leerer oder doppelter Spaltenname in der Kopfzeile; `renamed` ist der
    /// neue Name, wenn `--fix header` aktiv ist.
    ColumnName {
        column: usize,
        name: String,
        problem: NameProblem,
        renamed: Option<String>,
    },
    /// Umgebrochene Zeilen zusammengeführt (`--fix join`).
    LinesJoined { column: String, lines: usize },
    /// Einzelnes CR (`\r`) mitten in der Zeile; `fixed` mit `--fix cr`.
    LoneCr { fixed: bool },
    /// Nicht geschlossenes Anführungszeichen repariert (`--fix unclosed`).
    UnclosedQuoteRepaired { how: QuoteRepair },
    /// Fehlende Felder am Zeilenende leer ergänzt (`--fix fill`).
    FieldsFilled { added: usize },
    /// Datensatz wurde manuell korrigiert (GUI); gezeigt wird der neue Inhalt.
    ManualEdit,
}

impl IssueKind {
    pub fn severity(&self) -> Severity {
        match self {
            // Formatfragen, die --out ohnehin bereinigt: beeinflussen den Exit-Code nicht
            IssueKind::EmptyLine
            | IssueKind::LineEndings { .. }
            | IssueKind::FileBom(_)
            | IssueKind::StrayBom
            | IssueKind::FinalLineBreak { .. }
            | IssueKind::ColumnName { .. }
            | IssueKind::LoneCr { .. }
            | IssueKind::ManualEdit => Severity::Info,
            // korrigierte Datensätze: Zeile bleibt, Exit-Code 1 wie bei --text-column
            IssueKind::Repaired { .. }
            | IssueKind::TrailingFieldsRemoved { .. }
            | IssueKind::QuotesEscaped
            | IssueKind::LinesJoined { .. }
            | IssueKind::UnclosedQuoteRepaired { .. }
            | IssueKind::FieldsFilled { .. }
            | IssueKind::TypeMismatch { .. } => Severity::Warning,
            _ => Severity::Error,
        }
    }
}

impl fmt::Display for IssueKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IssueKind::EmptyLine => write!(f, "leere Zeile übersprungen"),
            IssueKind::FieldCount { expected, found } if found > expected => write!(
                f,
                "erwartet {expected} Felder, gefunden {found} \
                 (evtl. nicht maskiertes Trennzeichen in einem Textfeld, siehe --text-column)"
            ),
            IssueKind::FieldCount { expected, found } => write!(
                f,
                "erwartet {expected} Felder, gefunden {found} (Korrektur: --fix fill)"
            ),
            IssueKind::InvalidEncoding { encoding } => {
                write!(f, "ungültige Zeichen für Kodierung {encoding}")
            }
            IssueKind::LinesJoined { column, lines } => write!(
                f,
                "Zeilenumbruch in Spalte {column}: {lines} Zeilen zusammengeführt"
            ),
            IssueKind::LoneCr { fixed: false } => write!(
                f,
                "einzelnes CR-Zeichen (\\r) mitten in der Zeile (Korrektur: --fix cr)"
            ),
            IssueKind::LoneCr { fixed: true } => {
                write!(
                    f,
                    "einzelnes CR-Zeichen (\\r) mitten in der Zeile bereinigt"
                )
            }
            IssueKind::MalformedQuote { field } => write!(
                f,
                "Anführungszeichen in Feld {} nicht korrekt maskiert",
                field + 1
            ),
            IssueKind::UnclosedQuote => write!(
                f,
                "Anführungszeichen wird nicht geschlossen (Korrektur: --fix unclosed)"
            ),
            IssueKind::UnclosedQuoteRepaired {
                how: QuoteRepair::Closed,
            } => write!(
                f,
                "Anführungszeichen wird nicht geschlossen; am Zeilenende geschlossen"
            ),
            IssueKind::UnclosedQuoteRepaired {
                how: QuoteRepair::Literal,
            } => write!(
                f,
                "Anführungszeichen wird nicht geschlossen; als Zeichen in den Wert übernommen"
            ),
            IssueKind::FieldsFilled { added: 1 } => write!(f, "fehlendes Feld leer ergänzt"),
            IssueKind::FieldsFilled { added } => {
                write!(f, "{added} fehlende Felder leer ergänzt")
            }
            IssueKind::Repaired { column, merged } => write!(
                f,
                "nicht maskiertes Trennzeichen in Spalte {column}: {merged} Felder zusammengeführt"
            ),
            IssueKind::RepairRejected {
                expected,
                found,
                text_column,
                column,
                value,
                ty,
            } => write!(
                f,
                "erwartet {expected} Felder, gefunden {found}; Reparatur über Spalte \
                 {text_column} verworfen, da '{value}' in Spalte {column} kein Wert vom Typ {ty} ist"
            ),
            IssueKind::TypeMismatch { column, value, ty } => {
                write!(f, "'{value}' in Spalte {column} ist kein Wert vom Typ {ty}")
            }
            IssueKind::Unencodable { encoding } => {
                write!(
                    f,
                    "enthält Zeichen, die in {encoding} nicht darstellbar sind"
                )
            }
            IssueKind::LineEndings { crlf, cr, total } => {
                let mut parts = Vec::new();
                if *crlf > 0 {
                    parts.push(format!("CRLF (Windows) in {crlf}"));
                }
                if *cr > 0 {
                    parts.push(format!("CR (klassisches Mac OS) in {cr}"));
                }
                write!(
                    f,
                    "Zeilenenden nicht im Linux-Format (LF): {} von {total} Zeilen \
                     (--out schreibt LF)",
                    parts.join(", ")
                )
            }
            IssueKind::FileBom(FileBom { bom, read_as: None }) => write!(
                f,
                "Datei beginnt mit Byte-Order-Mark (BOM, {bom}); --out schreibt ohne BOM"
            ),
            IssueKind::FileBom(FileBom {
                bom,
                read_as: Some(encoding),
            }) => write!(
                f,
                "Datei beginnt mit Byte-Order-Mark für {bom}, wird aber als {encoding} \
                 gelesen (--encoding); BOM wird übersprungen"
            ),
            IssueKind::ManualEdit => write!(f, "Zeile manuell korrigiert"),
            IssueKind::StrayBom => write!(
                f,
                "Byte-Order-Mark (U+FEFF) am Zeilenanfang entfernt \
                 (evtl. aneinandergehängte Dateien)"
            ),
            IssueKind::TrailingFieldsRemoved { removed: 1 } => {
                write!(f, "leeres Feld am Zeilenende entfernt")
            }
            IssueKind::TrailingFieldsRemoved { removed } => {
                write!(f, "{removed} leere Felder am Zeilenende entfernt")
            }
            IssueKind::QuotesEscaped => {
                write!(f, "nicht verdoppelte Anführungszeichen maskiert")
            }
            IssueKind::FinalLineBreak { added: true } => {
                write!(f, "letzte Zeile ohne Zeilenende; Zeilenende ergänzt")
            }
            IssueKind::FinalLineBreak { added: false } => {
                write!(f, "letzte Zeile ohne Zeilenende (Korrektur: --fix eol)")
            }
            IssueKind::ColumnName {
                column,
                name,
                problem,
                renamed,
            } => {
                match problem {
                    NameProblem::Empty => write!(f, "Spalte {} hat keinen Namen", column + 1)?,
                    NameProblem::Duplicate => write!(
                        f,
                        "Spaltenname '{name}' in Spalte {} kommt mehrfach vor",
                        column + 1
                    )?,
                }
                match renamed {
                    Some(new) => write!(f, "; umbenannt in '{new}'"),
                    None => write!(f, " (Korrektur: --fix header)"),
                }
            }
        }
    }
}

/// Ein Befund.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Zeilennummer in der Datei (1-basiert, Startzeile des Datensatzes).
    pub line: u64,
    pub kind: IssueKind,
    /// Inhalt der Zeile zur Anzeige im Bericht (Zeilenumbrüche als `⏎`,
    /// einzelne CR als `␍`).
    pub content: String,
    /// Stellen in `content`, die den Befund betreffen (Byte-Bereiche auf
    /// Zeichengrenzen, aufsteigend, ohne Überlappung), z.B. das fehlerhafte
    /// Feld. Leer, wenn sich keine Stelle angeben lässt.
    pub marks: Vec<Range<usize>>,
}

/// Zusammenfassung eines Laufs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// Anzahl Datensätze ohne Kopfzeile und ohne leere Zeilen.
    pub records: u64,
    /// fehlerfreie Datensätze (inkl. solcher mit Typ-Warnungen)
    pub valid: u64,
    pub repaired: u64,
    pub invalid: u64,
    /// gültige Datensätze mit Werten, die nicht zum Spaltentyp passen
    pub type_warnings: u64,
    pub empty_lines: u64,
    pub header_errors: u64,
    /// Zeilenenden der Datei
    pub eol: EolStats,
    /// BOM am Dateianfang (0/1)
    pub file_bom: u64,
    /// BOMs am Anfang späterer Zeilen
    pub stray_boms: u64,
    /// Spalten mit Typ; leer, wenn keine Typprüfung aktiv war
    pub columns: Vec<ColumnInfo>,
}

impl Summary {
    /// Datei ist fehlerfrei. Hinweise (leere Zeilen, Zeilenenden, BOM) zählen nicht.
    pub fn is_clean(&self) -> bool {
        self.invalid == 0
            && self.repaired == 0
            && self.type_warnings == 0
            && self.header_errors == 0
    }
}

/// Spaltenaufbau der Datei: steht fest, sobald die Kopfzeile (bzw. ohne
/// Kopfzeile der erste Datensatz) gelesen ist.
struct Schema {
    names: Vec<String>,
    expected: usize,
    text_col: Option<usize>,
    /// Typ je Spalte (`Text` = nicht geprüft)
    types: Vec<ColumnType>,
    /// Typ wurde per `--column-type` vorgegeben
    explicit: Vec<bool>,
}

impl Schema {
    fn resolve(config: &Config, names: Vec<String>, expected: usize) -> Result<Self> {
        let text_col = config
            .text_column
            .as_deref()
            .map(|spec| resolve_column("--text-column", spec, &names, expected))
            .transpose()?;
        let mut types: Vec<ColumnType> = (0..expected)
            .map(|i| {
                config
                    .inferred_types
                    .get(i)
                    .copied()
                    .unwrap_or(ColumnType::Text)
            })
            .collect();
        let mut explicit = vec![false; expected];
        for spec in &config.column_types {
            let i = resolve_column("--column-type", &spec.column, &names, expected)?;
            types[i] = spec.ty;
            explicit[i] = true;
        }
        Ok(Self {
            names,
            expected,
            text_col,
            types,
            explicit,
        })
    }

    /// `'Name'` bei Kopfzeile, sonst die Spaltennummer.
    fn label(&self, i: usize) -> String {
        match self.names.get(i) {
            Some(n) => format!("'{n}'"),
            None => format!("{}", i + 1),
        }
    }

    /// Felder, deren Wert nicht zum Spaltentyp passt: `(Spaltenindex, Wert)`.
    /// `skip` = Freitext-Spalte, die nicht geprüft wird.
    fn type_mismatches(
        &self,
        encoding: &'static Encoding,
        raw: &[u8],
        parsed: &Parsed,
        skip: Option<usize>,
    ) -> Vec<(usize, String)> {
        let content = strip_eol(raw);
        parsed
            .fields
            .iter()
            .enumerate()
            .filter(|&(i, _)| Some(i) != skip)
            .filter_map(|(i, f)| {
                let ty = *self.types.get(i)?;
                let value = field_value(encoding, content, f);
                (!ty.matches(&value)).then(|| (i, value.into_owned()))
            })
            .collect()
    }
}

/// Höchstzahl der Folgezeilen, die `--fix join` an eine Zeile anhängt.
const MAX_JOIN_LINES: usize = 10;

/// Validiert alle Datensätze aus `records`.
///
/// Jeder Befund wird an `on_issue` übergeben. Ist `out` gesetzt, werden die
/// Kopfzeile und alle gültigen (ggf. reparierten) Datensätze dorthin geschrieben.
pub fn validate<R: BufRead, W: Write>(
    mut records: RecordReader<R>,
    config: &Config,
    mut out: Option<&mut OutWriter<W>>,
    mut on_issue: impl FnMut(&Issue) -> Result<()>,
) -> Result<Summary> {
    let mut summary = Summary::default();
    let mut header_pending = config.has_header;
    let mut schema: Option<Schema> = None;

    let mut report = |line: u64, kind: IssueKind, raw: &[u8]| {
        let content = display(config.encoding, raw);
        let marks = issue_marks(config, &kind, raw, &content);
        on_issue(&Issue {
            line,
            kind,
            content,
            marks,
        })
    };

    if let Some(bom) = config.file_bom {
        summary.file_bom = 1;
        report(1, IssueKind::FileBom(bom), b"")?;
    }

    while let Some(item) = records
        .next_item()
        .context("Eingabedatei konnte nicht gelesen werden")?
    {
        if records.last_had_bom() {
            summary.stray_boms += 1;
            report(item.line(), IssueKind::StrayBom, b"")?;
        }
        if records.is_replaced(item.line()) {
            let raw: &[u8] = match &item {
                Item::Empty { .. } => b"",
                Item::Record { raw, .. } | Item::Unclosed { raw, .. } => raw,
            };
            report(item.line(), IssueKind::ManualEdit, raw)?;
        }
        // Zeile mit nicht geschlossenem Anführungszeichen, per `--fix unclosed`
        // repariert: Originalzeile für den Bericht
        let mut unclosed_orig: Option<Vec<u8>> = None;
        let mut pre_fix: Option<IssueKind> = None;
        let (line, raw, parsed) = match item {
            Item::Empty { line } => {
                summary.empty_lines += 1;
                report(line, IssueKind::EmptyLine, b"")?;
                continue;
            }
            Item::Unclosed { line, raw } => {
                // Reparatur nur bei Datensätzen mit bekannter Feldanzahl
                let fixed = schema
                    .as_ref()
                    .filter(|_| config.fixes.unclosed && !header_pending)
                    .and_then(|s| fix::repair_unclosed(&raw, config.delimiter, s.expected));
                if let Some((fixed, how)) = fixed {
                    let parsed = parse(strip_eol(&fixed), config.delimiter);
                    pre_fix = Some(IssueKind::UnclosedQuoteRepaired { how });
                    unclosed_orig = Some(raw);
                    (line, fixed, parsed)
                } else {
                    if std::mem::take(&mut header_pending) {
                        summary.header_errors += 1;
                    } else {
                        summary.records += 1;
                        summary.invalid += 1;
                    }
                    report(line, IssueKind::UnclosedQuote, &raw)?;
                    continue;
                }
            }
            Item::Record { line, raw, parsed } => (line, raw, parsed),
        };

        let mut errors = Vec::new();
        if decode_strict(config.encoding, &raw).is_none() {
            errors.push(IssueKind::InvalidEncoding {
                encoding: config.encoding.name(),
            });
        }
        errors.extend(
            parsed
                .quote_errors
                .iter()
                .map(|&field| IssueKind::MalformedQuote { field }),
        );

        // Automatische Korrekturen (opt-in). `cur`/`cur_parsed` sind der ggf.
        // korrigierte Datensatz; gemeldet wird immer die Originalzeile.
        let mut cur: Cow<[u8]> = Cow::Borrowed(&raw);
        let mut cur_parsed: Cow<Parsed> = Cow::Borrowed(&parsed);
        let mut fixes: Vec<IssueKind> = pre_fix.into_iter().collect();

        if std::mem::take(&mut header_pending) {
            // Kopfzeile: legt Feldanzahl, Spaltennamen, Freitext-Spalte und Typen fest.
            let content = strip_eol(&cur);
            let mut names: Vec<String> = cur_parsed
                .fields
                .iter()
                .map(|f| field_value(config.encoding, content, f).trim().to_string())
                .collect();
            summary.header_errors += errors.len() as u64;
            for kind in errors {
                report(line, kind, &raw)?;
            }

            // leere und doppelte Spaltennamen
            let problems = fix::name_problems(&names);
            let mut renamed = false;
            if config.fixes.header
                && !problems.is_empty()
                && let Some(fixed) = fix::rename_header(
                    &cur,
                    &cur_parsed,
                    config.encoding,
                    config.delimiter,
                    &problems
                        .iter()
                        .map(|(i, _, n)| (*i, n.clone()))
                        .collect::<Vec<_>>(),
                )
            {
                cur = Cow::Owned(fixed);
                renamed = true;
            }
            let header = cur;
            for (column, problem, new_name) in problems {
                report(
                    line,
                    IssueKind::ColumnName {
                        column,
                        name: names[column].clone(),
                        problem,
                        renamed: renamed.then(|| new_name.clone()),
                    },
                    &raw,
                )?;
                if renamed {
                    names[column] = new_name;
                }
            }

            schema = Some(Schema::resolve(config, names, parsed.fields.len())?);
            let header = add_final_eol(config, line, header, &raw, &mut report)?;
            write_out(
                &mut out,
                line,
                &header,
                &mut summary.header_errors,
                &mut report,
            )?;
            continue;
        }

        summary.records += 1;
        if schema.is_none() {
            // ohne Kopfzeile legt der erste Datensatz die Feldanzahl fest
            schema = Some(Schema::resolve(config, Vec::new(), parsed.fields.len())?);
        }
        let schema = schema.as_ref().expect("Schema ist gesetzt");
        let expected = schema.expected;
        let mut repaired = None;
        let mut warnings = Vec::new();

        let encoding_ok = !errors
            .iter()
            .any(|e| matches!(e, IssueKind::InvalidEncoding { .. }));
        if config.fixes.quotes
            && encoding_ok
            && !cur_parsed.quote_errors.is_empty()
            && let Some(fixed) = fix::escape_quotes(&cur, config.delimiter)
        {
            cur_parsed = Cow::Owned(parse(strip_eol(&fixed), config.delimiter));
            cur = Cow::Owned(fixed);
            errors.retain(|e| !matches!(e, IssueKind::MalformedQuote { .. }));
            fixes.push(IssueKind::QuotesEscaped);
        }

        // einzelnes \r mitten in der Zeile
        if !config.cr_line_breaks && fix::has_lone_cr(strip_eol(&cur)) {
            match fix::replace_lone_cr(&cur, &cur_parsed).filter(|_| config.fixes.cr) {
                Some(fixed) => {
                    cur_parsed = Cow::Owned(parse(strip_eol(&fixed), config.delimiter));
                    cur = Cow::Owned(fixed);
                    fixes.push(IssueKind::LoneCr { fixed: true });
                }
                None => fixes.push(IssueKind::LoneCr { fixed: false }),
            }
        }

        // umgebrochene Zeile: Folgezeilen anhängen, bis die Feldanzahl passt
        let mut joined_orig: Option<Vec<u8>> = None;
        if config.fixes.join && errors.is_empty() && cur_parsed.fields.len() < expected {
            let mut taken: Vec<(u64, Vec<u8>)> = Vec::new();
            loop {
                let result = {
                    let next: Vec<&[u8]> = taken.iter().map(|(_, l)| l.as_slice()).collect();
                    fix::join_lines(&cur, &cur_parsed, &next, config.delimiter, expected)
                };
                match result {
                    Join::NeedMore if taken.len() < MAX_JOIN_LINES => {
                        let Some(next) = records
                            .next_physical_line()
                            .context("Eingabedatei konnte nicht gelesen werden")?
                        else {
                            break;
                        };
                        let valid = decode_strict(config.encoding, &next.1).is_some();
                        taken.push(next);
                        if !valid {
                            break;
                        }
                    }
                    Join::Done(fixed, col) => {
                        // nur übernehmen, wenn danach alle Spaltentypen passen
                        let reparsed = parse(strip_eol(&fixed), config.delimiter);
                        if schema
                            .type_mismatches(config.encoding, &fixed, &reparsed, Some(col))
                            .is_empty()
                        {
                            let mut orig = raw.clone();
                            for (_, l) in &taken {
                                orig.extend_from_slice(l);
                            }
                            fixes.push(IssueKind::LinesJoined {
                                column: schema.label(col),
                                lines: taken.len() + 1,
                            });
                            joined_orig = Some(orig);
                            cur_parsed = Cow::Owned(reparsed);
                            cur = Cow::Owned(fixed);
                            taken.clear();
                        }
                        break;
                    }
                    _ => break,
                }
            }
            // nicht verwendete Zeilen normal weiterverarbeiten
            records.unread_lines(taken);
        }
        // fehlende Felder leer auffüllen (nach `join`, das genauer ist)
        if config.fixes.fill
            && errors.is_empty()
            && let Some(fixed) = fix::fill_fields(&cur, &cur_parsed, config.delimiter, expected)
        {
            fixes.push(IssueKind::FieldsFilled {
                added: expected - cur_parsed.fields.len(),
            });
            cur_parsed = Cow::Owned(parse(strip_eol(&fixed), config.delimiter));
            cur = Cow::Owned(fixed);
        }

        let raw: &[u8] = joined_orig
            .as_deref()
            .or(unclosed_orig.as_deref())
            .unwrap_or(&raw);

        if config.fixes.trailing
            && errors.is_empty()
            && cur_parsed.fields.len() > expected
            && let Some(fixed) = fix::trim_trailing_empty(&cur, &cur_parsed, expected)
        {
            let trimmed = parse(strip_eol(&fixed), config.delimiter);
            fixes.push(IssueKind::TrailingFieldsRemoved {
                removed: cur_parsed.fields.len() - trimmed.fields.len(),
            });
            cur_parsed = Cow::Owned(trimmed);
            cur = Cow::Owned(fixed);
        }
        let found = cur_parsed.fields.len();
        // Meldungen nennen die Feldanzahl der Originalzeile
        let found_orig = parsed.fields.len();

        if found == expected {
            for (i, value) in schema.type_mismatches(config.encoding, &cur, &cur_parsed, None) {
                warnings.push(IssueKind::TypeMismatch {
                    column: schema.label(i),
                    value,
                    ty: schema.types[i],
                });
            }
        } else if let Some(col) = schema
            .text_col
            .filter(|_| found > expected && errors.is_empty())
            && let Some(fixed) = repair(&cur, &cur_parsed, col, expected)
        {
            // Reparatur nur übernehmen, wenn danach alle Spaltentypen passen.
            let reparsed = parse(strip_eol(&fixed), config.delimiter);
            match schema
                .type_mismatches(config.encoding, &fixed, &reparsed, Some(col))
                .into_iter()
                .next()
            {
                None => {
                    warnings.push(IssueKind::Repaired {
                        column: schema.label(col),
                        merged: found - expected + 1,
                    });
                    repaired = Some(fixed);
                }
                Some((i, value)) => errors.push(IssueKind::RepairRejected {
                    expected,
                    found: found_orig,
                    text_column: schema.label(col),
                    column: schema.label(i),
                    value,
                    ty: schema.types[i],
                }),
            }
        } else {
            errors.push(IssueKind::FieldCount {
                expected,
                found: found_orig,
            });
        }

        if !errors.is_empty() {
            summary.invalid += 1;
            for kind in errors {
                report(line, kind, raw)?;
            }
            continue;
        }

        let has_type_warning = warnings
            .iter()
            .any(|w| matches!(w, IssueKind::TypeMismatch { .. }));
        // Korrekturen erst melden, wenn der Datensatz übernommen wird
        let is_repaired =
            repaired.is_some() || fixes.iter().any(|k| k.severity() == Severity::Warning);
        for kind in fixes.into_iter().chain(warnings) {
            report(line, kind, raw)?;
        }

        let record = match repaired {
            Some(fixed) => Cow::Owned(fixed),
            None => cur,
        };
        let record = add_final_eol(config, line, record, raw, &mut report)?;
        let mut failed = 0;
        write_out(&mut out, line, &record, &mut failed, &mut report)?;
        if failed > 0 {
            summary.invalid += 1;
        } else if is_repaired {
            summary.repaired += 1;
        } else {
            summary.valid += 1;
            summary.type_warnings += has_type_warning as u64;
        }
    }

    // Zeilenenden: eine Warnung für die ganze Datei statt einer pro Zeile.
    summary.eol = records.eol_stats();
    if let Some(first) = summary.eol.first_non_lf {
        let eol = summary.eol;
        report(
            first,
            IssueKind::LineEndings {
                crlf: eol.crlf,
                cr: eol.cr,
                total: eol.total(),
            },
            b"",
        )?;
    }

    // Spaltentypen nur aufführen, wenn die Typprüfung aktiv war.
    let type_check = !config.inferred_types.is_empty() || !config.column_types.is_empty();
    if let Some(schema) = schema.filter(|_| type_check) {
        summary.columns = (0..schema.expected)
            .map(|i| ColumnInfo {
                label: schema.label(i),
                ty: schema.types[i],
                explicit: schema.explicit[i],
            })
            .collect();
    }
    Ok(summary)
}

/// Letzte Zeile ohne Zeilenende: als Hinweis melden und mit `--fix eol` ein
/// LF anhängen. Nur der letzte Datensatz einer Datei kann ohne Zeilenende sein.
fn add_final_eol<'a>(
    config: &Config,
    line: u64,
    record: Cow<'a, [u8]>,
    raw: &[u8],
    report: &mut impl FnMut(u64, IssueKind, &[u8]) -> Result<()>,
) -> Result<Cow<'a, [u8]>> {
    let Some(fixed) = fix::add_final_eol(&record) else {
        return Ok(record);
    };
    report(
        line,
        IssueKind::FinalLineBreak {
            added: config.fixes.eol,
        },
        raw,
    )?;
    Ok(if config.fixes.eol {
        Cow::Owned(fixed)
    } else {
        record
    })
}

/// Schreibt einen Datensatz in die Ausgabedatei, falls gewünscht. Ist er in der
/// Zielkodierung nicht darstellbar, wird er gemeldet und `failed` erhöht.
fn write_out<W: Write>(
    out: &mut Option<&mut OutWriter<W>>,
    line: u64,
    raw: &[u8],
    failed: &mut u64,
    report: &mut impl FnMut(u64, IssueKind, &[u8]) -> Result<()>,
) -> Result<()> {
    let Some(out) = out else { return Ok(()) };
    match out.prepare(raw) {
        Some(bytes) => out
            .write(&bytes)
            .context("Ausgabedatei konnte nicht geschrieben werden"),
        None => {
            *failed += 1;
            let encoding = out.target_name().unwrap_or("?");
            report(line, IssueKind::Unencodable { encoding }, raw)
        }
    }
}

/// Führt die überzähligen Felder ab Spalte `col` zu einem maskierten Feld
/// zusammen. Alle anderen Bytes bleiben unverändert. `None`, wenn das nicht
/// eindeutig möglich ist (Spalte außerhalb oder Teile bereits maskiert).
pub fn repair(raw: &[u8], parsed: &Parsed, col: usize, expected: usize) -> Option<Vec<u8>> {
    let extra = parsed.fields.len().checked_sub(expected)?;
    if col >= expected || extra == 0 {
        return None;
    }
    let merged = &parsed.fields[col..=col + extra];
    if merged.iter().any(|f| f.quoted) {
        return None;
    }
    let content = strip_eol(raw);
    let (start, end) = (merged[0].start, merged[extra].end);

    let mut fixed = Vec::with_capacity(raw.len() + 8);
    fixed.extend_from_slice(&content[..start]);
    fixed.push(b'"');
    for &b in &content[start..end] {
        if b == b'"' {
            fixed.push(b'"');
        }
        fixed.push(b);
    }
    fixed.push(b'"');
    fixed.extend_from_slice(&raw[end..]); // Rest inkl. Zeilenende
    Some(fixed)
}

/// Spaltennummer (ab 1) → Index.
fn column_number(spec: &str) -> Option<usize> {
    spec.trim().parse::<usize>().ok()?.checked_sub(1)
}

/// Bestimmt den Index einer Spalte aus Name oder Nummer ab 1.
fn resolve_column(option: &str, spec: &str, names: &[String], count: usize) -> Result<usize> {
    if let Some(i) = column_number(spec) {
        if i >= count {
            bail!("{option} {spec}: die Datei hat nur {count} Spalten");
        }
        return Ok(i);
    }
    if names.is_empty() {
        bail!("{option} '{spec}': ohne Kopfzeile nur als Spaltennummer möglich");
    }
    names
        .iter()
        .position(|n| n.eq_ignore_ascii_case(spec.trim()))
        .with_context(|| {
            format!(
                "{option} '{spec}' nicht in der Kopfzeile gefunden (Spalten: {})",
                names.join(", ")
            )
        })
}

fn display(encoding: &'static Encoding, raw: &[u8]) -> String {
    display_text(encoding, strip_eol(raw))
}

/// Anzeigetext ohne Entfernen des Zeilenendes.
fn display_text(encoding: &'static Encoding, bytes: &[u8]) -> String {
    let text = decode_lossy(encoding, bytes);
    text.replace("\r\n", "⏎")
        .replace('\n', "⏎")
        .replace('\r', "␍")
}

/// Stellen im angezeigten Inhalt `content`, die zum Befund gehören.
fn issue_marks(config: &Config, kind: &IssueKind, raw: &[u8], content: &str) -> Vec<Range<usize>> {
    if content.is_empty() {
        return Vec::new();
    }
    let encoding = config.encoding;
    let bytes = strip_eol(raw);
    // Byte-Bereich der Zeile → Bereich im angezeigten Inhalt. Feldgrenzen
    // liegen an ASCII-Zeichen, daher passen beide Darstellungen zusammen.
    let span = |start: usize, end: usize| {
        display_text(encoding, &bytes[..start]).len()..display_text(encoding, &bytes[..end]).len()
    };
    let fields = || parse(bytes, config.delimiter);
    let chars = |pick: &dyn Fn(char) -> bool| -> Vec<Range<usize>> {
        content
            .char_indices()
            .filter(|&(_, c)| pick(c))
            .map(|(i, c)| i..i + c.len_utf8())
            .collect()
    };

    match kind {
        // überzählige Felder samt Trennzeichen davor
        IssueKind::FieldCount { expected, found } if found > expected => fields()
            .fields
            .get(*expected)
            .map(|f| vec![span(f.start - 1, bytes.len())])
            .unwrap_or_default(),
        IssueKind::TrailingFieldsRemoved { removed } => {
            let p = fields();
            let n = p.fields.len();
            if *removed < n {
                vec![span(p.fields[n - removed].start - 1, bytes.len())]
            } else {
                Vec::new()
            }
        }
        IssueKind::MalformedQuote { field } => fields()
            .fields
            .get(*field)
            .map(|f| vec![span(f.start, f.end)])
            .unwrap_or_default(),
        IssueKind::QuotesEscaped => {
            let p = fields();
            p.quote_errors
                .iter()
                .filter_map(|&i| p.fields.get(i))
                .map(|f| span(f.start, f.end))
                .collect()
        }
        // vom öffnenden Anführungszeichen bis zum Zeilenende
        IssueKind::UnclosedQuote | IssueKind::UnclosedQuoteRepaired { .. } => fields()
            .fields
            .last()
            .map(|f| vec![span(f.start, bytes.len())])
            .unwrap_or_default(),
        // Felder mit dem beanstandeten Wert
        IssueKind::TypeMismatch { value, .. } | IssueKind::RepairRejected { value, .. } => fields()
            .fields
            .iter()
            .filter(|f| field_value(encoding, bytes, f) == value.as_str())
            .map(|f| span(f.start, f.end))
            .collect(),
        IssueKind::ColumnName { column, .. } => fields()
            .fields
            .get(*column)
            .map(|f| vec![span(f.start, f.end)])
            .unwrap_or_default(),
        IssueKind::InvalidEncoding { .. } => chars(&|c| c == '\u{FFFD}'),
        IssueKind::LoneCr { .. } => chars(&|c| c == '␍'),
        IssueKind::LinesJoined { .. } => chars(&|c| c == '⏎'),
        IssueKind::Unencodable { encoding: target } => {
            match Encoding::for_label(target.as_bytes()) {
                Some(target) => chars(&|c| encode(target, c.encode_utf8(&mut [0; 4])).is_none()),
                None => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{UTF_8, WINDOWS_1252};

    struct Run {
        summary: Summary,
        issues: Vec<Issue>,
        out: Vec<u8>,
    }

    fn run_with(data: &[u8], config: Config) -> Result<Run> {
        let reader = RecordReader::new(data, config.delimiter, 100)
            .with_line_bom_stripping(config.encoding == UTF_8);
        let mut out = OutWriter::new(
            Vec::new(),
            config.encoding,
            config.encoding,
            config.encoding,
        );
        let mut issues = Vec::new();
        let summary = validate(reader, &config, Some(&mut out), |i| {
            issues.push(i.clone());
            Ok(())
        })?;
        Ok(Run {
            summary,
            issues,
            out: out.finish()?,
        })
    }

    fn config() -> Config {
        Config {
            delimiter: b';',
            has_header: true,
            encoding: UTF_8,
            text_column: None,
            inferred_types: Vec::new(),
            column_types: Vec::new(),
            file_bom: None,
            fixes: Fixes::default(),
            cr_line_breaks: false,
        }
    }

    fn run(data: &str) -> Run {
        run_with(data.as_bytes(), config()).unwrap()
    }

    fn kinds(r: &Run) -> Vec<(u64, IssueKind)> {
        r.issues.iter().map(|i| (i.line, i.kind.clone())).collect()
    }

    #[test]
    fn valid_lf_file_is_copied_byte_for_byte() {
        let data = "a;b\n\"x\";\"y \"\"z\"\"\"\n1;2";
        let r = run(data);
        assert!(r.summary.is_clean());
        assert_eq!(r.summary.records, 2);
        assert_eq!(r.summary.eol.lf, 2);
        assert_eq!(r.out, data.as_bytes());
    }

    #[test]
    fn crlf_file_gets_one_note_and_lf_output() {
        let r = run("a;b\r\n\"x\r\ny\";2\r\n\r\n1;2\r\n");
        assert_eq!(r.summary.valid, 2);
        assert!(r.summary.is_clean(), "Hinweise zählen nicht");
        assert_eq!(
            kinds(&r),
            [
                (4, IssueKind::EmptyLine),
                (
                    1,
                    IssueKind::LineEndings {
                        crlf: 5,
                        cr: 0,
                        total: 5
                    }
                ),
            ]
        );
        assert_eq!(r.issues[1].kind.severity(), Severity::Info);
        // auch der Umbruch im maskierten Feld wird LF
        assert_eq!(r.out, b"a;b\n\"x\ny\";2\n1;2\n");
    }

    #[test]
    fn mixed_line_endings_start_at_first_non_lf_line() {
        let r = run("a;b\n1;2\n3;4\r\n5;6\n");
        assert_eq!(
            kinds(&r),
            [(
                3,
                IssueKind::LineEndings {
                    crlf: 1,
                    cr: 0,
                    total: 4
                }
            )]
        );
        assert_eq!(r.out, b"a;b\n1;2\n3;4\n5;6\n");
    }

    #[test]
    fn wrong_field_count_is_reported_and_dropped() {
        let r = run("a;b\n1;2\n3;4;5\n6\n7;8\n");
        assert_eq!(r.summary.invalid, 2);
        assert_eq!(r.summary.valid, 2);
        assert_eq!(
            kinds(&r),
            [
                (
                    3,
                    IssueKind::FieldCount {
                        expected: 2,
                        found: 3
                    }
                ),
                (
                    4,
                    IssueKind::FieldCount {
                        expected: 2,
                        found: 1
                    }
                ),
            ]
        );
        assert_eq!(r.out, b"a;b\n1;2\n7;8\n");
    }

    #[test]
    fn empty_lines_are_skipped_and_noted() {
        let r = run("a;b\n\n1;2\n   \n");
        assert!(r.summary.is_clean());
        assert_eq!(r.summary.empty_lines, 2);
        assert_eq!(
            kinds(&r),
            [(2, IssueKind::EmptyLine), (4, IssueKind::EmptyLine)]
        );
        assert_eq!(r.out, b"a;b\n1;2\n");
    }

    #[test]
    fn quote_errors() {
        let r = run("a;b\n1;\"er sagte \"nein\"\"\n2;\"offen\n3;x\n");
        assert_eq!(
            kinds(&r),
            [
                (2, IssueKind::MalformedQuote { field: 1 }),
                (3, IssueKind::UnclosedQuote),
            ]
        );
        assert_eq!(r.out, b"a;b\n3;x\n");
    }

    #[test]
    fn invalid_utf8_is_reported() {
        let r = run_with(b"a;b\n1;\xff\n", config()).unwrap();
        assert_eq!(r.summary.invalid, 1);
        assert_eq!(
            r.issues[0].kind,
            IssueKind::InvalidEncoding { encoding: "UTF-8" }
        );
    }

    #[test]
    fn latin1_is_passed_through_unchanged() {
        let data = b"name;ort\nM\xfcller;K\xf6ln\n";
        let cfg = Config {
            encoding: WINDOWS_1252,
            ..config()
        };
        let r = run_with(data, cfg).unwrap();
        assert!(r.summary.is_clean());
        assert_eq!(r.out, data);
    }

    #[test]
    fn repairs_unescaped_delimiter_in_text_column() {
        let cfg = Config {
            text_column: Some("Beschreibung".into()),
            ..config()
        };
        let data = "id;Beschreibung;preis\r\n\
                    1;Schraube;0,10\r\n\
                    2;Mutter; verzinkt; M8;0,05\r\n\
                    3;5\" Rohr; lang;9,90\r\n";
        let r = run_with(data.as_bytes(), cfg).unwrap();
        assert_eq!(r.summary.repaired, 2);
        assert_eq!(r.summary.valid, 1);
        assert_eq!(
            kinds(&r),
            [
                (
                    3,
                    IssueKind::Repaired {
                        column: "'Beschreibung'".into(),
                        merged: 3
                    }
                ),
                (
                    4,
                    IssueKind::Repaired {
                        column: "'Beschreibung'".into(),
                        merged: 2
                    }
                ),
                (
                    1,
                    IssueKind::LineEndings {
                        crlf: 4,
                        cr: 0,
                        total: 4
                    }
                ),
            ]
        );
        // repariert und mit LF geschrieben
        assert_eq!(
            String::from_utf8(r.out).unwrap(),
            "id;Beschreibung;preis\n\
             1;Schraube;0,10\n\
             2;\"Mutter; verzinkt; M8\";0,05\n\
             3;\"5\"\" Rohr; lang\";9,90\n"
        );
    }

    #[test]
    fn text_column_by_number_and_unknown_name() {
        let cfg = Config {
            text_column: Some("2".into()),
            ..config()
        };
        let r = run_with(b"a;b;c\n1;x;y;2\n", cfg).unwrap();
        assert_eq!(r.out, b"a;b;c\n1;\"x;y\";2\n");

        let cfg = Config {
            text_column: Some("gibtsnicht".into()),
            ..config()
        };
        assert!(run_with(b"a;b\n", cfg).is_err());
    }

    #[test]
    fn too_few_fields_are_not_repaired() {
        let cfg = Config {
            text_column: Some("b".into()),
            ..config()
        };
        let r = run_with(b"a;b;c\n1;2\n", cfg).unwrap();
        assert_eq!(r.summary.invalid, 1);
    }

    use ColumnType::{Integer, Number, Text};

    fn typed(text_column: &str) -> Config {
        Config {
            text_column: Some(text_column.into()),
            inferred_types: vec![Integer, Text, Number],
            ..config()
        }
    }

    #[test]
    fn repair_accepted_when_types_fit() {
        let r = run_with(b"id;Text;Betrag\n1;a; b;1,50\n", typed("Text")).unwrap();
        assert_eq!(r.summary.repaired, 1);
        assert_eq!(r.out, b"id;Text;Betrag\n1;\"a; b\";1,50\n");
    }

    #[test]
    fn repair_rejected_when_types_do_not_fit() {
        // "zu;viele" wäre als Betrag "viele" – keine Zahl
        let r = run_with(b"id;Text;Betrag\n3;Fehler;zu;viele\n", typed("Text")).unwrap();
        assert_eq!(r.summary.invalid, 1);
        assert_eq!(r.summary.repaired, 0);
        assert_eq!(
            r.issues[0].kind,
            IssueKind::RepairRejected {
                expected: 3,
                found: 4,
                text_column: "'Text'".into(),
                column: "'Betrag'".into(),
                value: "viele".into(),
                ty: Number,
            }
        );
        assert_eq!(r.out, b"id;Text;Betrag\n");
    }

    #[test]
    fn type_mismatch_in_regular_row_is_a_warning() {
        let r = run_with(b"id;Text;Betrag\nx;a;1\n2;b;\"\"\n", typed("Text")).unwrap();
        assert_eq!(r.summary.valid, 2);
        assert_eq!(r.summary.type_warnings, 1);
        assert!(!r.summary.is_clean());
        assert_eq!(
            r.issues[0].kind,
            IssueKind::TypeMismatch {
                column: "'id'".into(),
                value: "x".into(),
                ty: Integer,
            }
        );
        assert_eq!(r.issues[0].kind.severity(), Severity::Warning);
        // Zeile bleibt in der Ausgabe, leere Werte sind erlaubt
        assert_eq!(r.out, b"id;Text;Betrag\nx;a;1\n2;b;\"\"\n");
    }

    #[test]
    fn summary_lists_column_types() {
        let cfg = Config {
            column_types: vec![spec("Text=datum")],
            ..typed("Text")
        };
        let r = run_with(b"id;Text;Betrag\n1;a;2\n", cfg).unwrap();
        let info = |label: &str, ty, explicit| ColumnInfo {
            label: label.into(),
            ty,
            explicit,
        };
        assert_eq!(
            r.summary.columns,
            [
                info("'id'", Integer, false),
                info("'Text'", ColumnType::Date, true),
                info("'Betrag'", Number, false),
            ]
        );
    }

    fn spec(s: &str) -> ColumnTypeSpec {
        crate::types::parse_column_type_spec(s).unwrap()
    }

    #[test]
    fn without_type_options_nothing_is_type_checked() {
        let r = run("id;Betrag\nx;abc\n");
        assert!(r.summary.is_clean());
        assert!(r.summary.columns.is_empty());
    }

    #[test]
    fn explicit_types_without_inference() {
        let cfg = Config {
            column_types: vec![spec("Betrag=zahl")],
            ..config()
        };
        let r = run_with(b"id;Betrag\nx;1,5\n2;abc\n", cfg).unwrap();
        // nur die vorgegebene Spalte wird geprüft, 'x' in id nicht
        assert_eq!(
            kinds(&r),
            [(
                3,
                IssueKind::TypeMismatch {
                    column: "'Betrag'".into(),
                    value: "abc".into(),
                    ty: Number,
                }
            )]
        );
        assert_eq!(r.summary.columns[0].ty, Text);
        assert!(r.summary.columns[1].explicit);
    }

    #[test]
    fn explicit_types_override_inferred_ones() {
        // erkannt: Betrag = Zahl, id = Ganzzahl; vorgegeben: Betrag = Text, Spalte 1 = Zahl
        let cfg = Config {
            column_types: vec![spec("betrag=text"), spec("1=zahl")],
            ..typed("Text")
        };
        let r = run_with(b"id;Text;Betrag\n1,5;a;offen\n", cfg).unwrap();
        assert!(r.summary.is_clean(), "{:?}", r.issues);
    }

    #[test]
    fn explicit_types_guard_repairs() {
        let cfg = Config {
            text_column: Some("Text".into()),
            column_types: vec![spec("Betrag=zahl")],
            ..config()
        };
        let r = run_with(b"id;Text;Betrag\n1;a;b;2\n2;c;3\n3;x;y;z\n", cfg).unwrap();
        assert_eq!(r.summary.repaired, 1);
        assert_eq!(r.summary.invalid, 1);
        assert!(matches!(
            r.issues.last().unwrap().kind,
            IssueKind::RepairRejected { .. }
        ));
    }

    #[test]
    fn column_type_resolution_errors() {
        let unknown = Config {
            column_types: vec![spec("Preis=zahl")],
            ..config()
        };
        let err = run_with(b"id;Betrag\n1;2\n", unknown).err().unwrap();
        assert!(
            err.to_string()
                .contains("--column-type 'Preis' nicht in der Kopfzeile")
        );

        let too_far = Config {
            column_types: vec![spec("5=zahl")],
            ..config()
        };
        assert!(run_with(b"id;Betrag\n1;2\n", too_far).is_err());

        // ohne Kopfzeile nur Nummern
        let by_name = Config {
            has_header: false,
            column_types: vec![spec("Betrag=zahl")],
            ..config()
        };
        assert!(run_with(b"1;2\n", by_name).is_err());
        let by_number = Config {
            has_header: false,
            column_types: vec![spec("2=zahl")],
            ..config()
        };
        let r = run_with(b"1;2\n3;x\n", by_number).unwrap();
        assert_eq!(r.summary.type_warnings, 1);
        assert_eq!(r.summary.columns[1].label, "2");
    }

    #[test]
    fn inferred_types_drive_repair_end_to_end() {
        let data = "id;Beschreibung;Betrag\n\
                    1;Apfel;1,50\n2;Birne;2,00\n3;Kiwi;0,99\n4;Mango;3\n5;Pflaume;1.234,56\n\
                    6;Schraube; verzinkt;0,10\n\
                    7;Fehler;zu;viele\n";
        let types = crate::types::infer(RecordReader::new(data.as_bytes(), b';', 100), UTF_8, true)
            .unwrap();
        assert_eq!(types, [Integer, Text, Number]);
        let cfg = Config {
            text_column: Some("Beschreibung".into()),
            inferred_types: types,
            ..config()
        };
        let r = run_with(data.as_bytes(), cfg).unwrap();
        assert_eq!(r.summary.repaired, 1);
        assert_eq!(r.summary.invalid, 1);
        assert!(
            String::from_utf8(r.out)
                .unwrap()
                .contains("6;\"Schraube; verzinkt\";0,10\n")
        );
    }

    #[test]
    fn file_bom_is_noted_once() {
        let cfg = Config {
            file_bom: Some(FileBom {
                bom: "UTF-8",
                read_as: None,
            }),
            ..config()
        };
        let r = run_with(b"a;b\n1;2\n", cfg).unwrap();
        assert_eq!(
            kinds(&r),
            [(
                1,
                IssueKind::FileBom(FileBom {
                    bom: "UTF-8",
                    read_as: None
                })
            )]
        );
        assert_eq!(r.issues[0].kind.severity(), Severity::Info);
        assert_eq!(r.summary.file_bom, 1);
        assert!(r.summary.is_clean());
        assert_eq!(r.out, b"a;b\n1;2\n");
    }

    #[test]
    fn stray_boms_are_reported_and_removed() {
        // zwei aneinandergehängte Dateien, die zweite mit eigener BOM und Kopfzeile
        let data = "a;b\n1;2\n\u{feff}a;b\n3;4\n";
        let r = run(data);
        assert_eq!(r.summary.stray_boms, 1);
        assert_eq!(kinds(&r), [(3, IssueKind::StrayBom)]);
        assert_eq!(r.issues[0].kind.severity(), Severity::Info);
        assert!(r.summary.is_clean());
        // BOM ist weg; die doppelte Kopfzeile ist hier ein normaler Datensatz
        assert_eq!(r.out, b"a;b\n1;2\na;b\n3;4\n");
    }

    #[test]
    fn bom_in_header_does_not_break_column_names() {
        // doppelte BOM am Dateianfang: die zweite steht vor dem ersten Spaltennamen
        let cfg = Config {
            column_types: vec![spec("id=ganzzahl")],
            ..config()
        };
        let r = run_with("\u{feff}id;b\n1;2\n".as_bytes(), cfg).unwrap();
        assert_eq!(kinds(&r), [(1, IssueKind::StrayBom)]);
        assert_eq!(r.summary.columns[0].label, "'id'");
    }

    fn run_fixing(data: &str, fixes: Fixes) -> Run {
        run_with(data.as_bytes(), Config { fixes, ..config() }).unwrap()
    }

    #[test]
    fn fixes_are_off_by_default() {
        let r = run("id;;id\n1;2;3;\n4;\"a \"b\" c\";6");
        assert_eq!(r.summary.invalid, 2);
        assert_eq!(r.out, b"id;;id\n");
        let k = kinds(&r);
        assert!(k.contains(&(
            1,
            IssueKind::ColumnName {
                column: 1,
                name: String::new(),
                problem: NameProblem::Empty,
                renamed: None
            }
        )));
        assert!(k.contains(&(
            2,
            IssueKind::FieldCount {
                expected: 3,
                found: 4
            }
        )));
    }

    #[test]
    fn trailing_empty_fields_are_removed() {
        let fixes = Fixes {
            trailing: true,
            ..Fixes::default()
        };
        let r = run_fixing("a;b\n1;2;\n3;4;;\"\"\r\n5;6;x\n", fixes);
        assert_eq!(r.summary.repaired, 2);
        assert_eq!(r.summary.invalid, 1);
        assert!(!r.summary.is_clean());
        assert_eq!(
            kinds(&r)[..2],
            [
                (2, IssueKind::TrailingFieldsRemoved { removed: 1 }),
                (3, IssueKind::TrailingFieldsRemoved { removed: 2 }),
            ]
        );
        assert_eq!(r.issues[0].kind.severity(), Severity::Warning);
        // Bericht zeigt die Originalzeile
        assert_eq!(r.issues[0].content, "1;2;");
        assert_eq!(r.out, b"a;b\n1;2\n3;4\n");
    }

    #[test]
    fn unescaped_quotes_are_doubled() {
        let fixes = Fixes {
            quotes: true,
            ..Fixes::default()
        };
        let r = run_fixing("a;b\n1;\"er sagte \"nein\"\"\n2;\"offen \"x;y\n", fixes);
        assert_eq!(r.summary.repaired, 1);
        assert_eq!(r.summary.invalid, 1);
        assert_eq!(kinds(&r)[0], (2, IssueKind::QuotesEscaped));
        assert!(matches!(kinds(&r)[1].1, IssueKind::MalformedQuote { .. }));
        assert_eq!(r.out, b"a;b\n1;\"er sagte \"\"nein\"\"\"\n");
    }

    #[test]
    fn fixes_combine_with_text_column_repair() {
        let cfg = Config {
            text_column: Some("2".into()),
            fixes: Fixes::ALL,
            ..config()
        };
        let r = run_with(b"a;b;c\n1;x;y;3;;\n", cfg).unwrap();
        assert_eq!(r.summary.repaired, 1);
        assert_eq!(r.out, b"a;b;c\n1;\"x;y\";3\n");
    }

    #[test]
    fn final_line_break_is_reported_and_added() {
        let r = run("a;b\n1;2");
        assert_eq!(kinds(&r), [(2, IssueKind::FinalLineBreak { added: false })]);
        assert!(r.summary.is_clean(), "nur ein Hinweis");
        assert_eq!(r.out, b"a;b\n1;2");

        let fixes = Fixes {
            eol: true,
            ..Fixes::default()
        };
        let r = run_fixing("a;b\n1;2", fixes);
        assert_eq!(kinds(&r), [(2, IssueKind::FinalLineBreak { added: true })]);
        assert_eq!(r.summary.valid, 1);
        assert_eq!(r.out, b"a;b\n1;2\n");
        // auch eine Datei, die nur aus der Kopfzeile besteht
        assert_eq!(run_fixing("a;b", fixes).out, b"a;b\n");
        // fehlerhafte letzte Zeile: kein Hinweis, sie entfällt ohnehin
        let r = run_fixing("a;b\n1", fixes);
        assert_eq!(r.out, b"a;b\n");
        assert_eq!(r.issues.len(), 1);
    }

    #[test]
    fn column_names_are_made_unique() {
        let fixes = Fixes {
            header: true,
            ..Fixes::default()
        };
        let cfg = Config {
            text_column: Some("id_2".into()),
            fixes,
            ..config()
        };
        let r = run_with(b"id;;ID\r\n1;x;y;z\r\n", cfg).unwrap();
        assert_eq!(
            kinds(&r)[..2],
            [
                (
                    1,
                    IssueKind::ColumnName {
                        column: 1,
                        name: String::new(),
                        problem: NameProblem::Empty,
                        renamed: Some("Spalte_2".into())
                    }
                ),
                (
                    1,
                    IssueKind::ColumnName {
                        column: 2,
                        name: "ID".into(),
                        problem: NameProblem::Duplicate,
                        renamed: Some("ID_2".into())
                    }
                ),
            ]
        );
        assert_eq!(r.issues[0].kind.severity(), Severity::Info);
        // die neuen Namen sind für --text-column nutzbar
        assert_eq!(r.out, b"id;Spalte_2;ID_2\n1;x;\"y;z\"\n");
    }

    fn fix_only(fix: crate::fix::Fix) -> Fixes {
        let mut f = Fixes::default();
        f.set(fix, true);
        f
    }

    #[test]
    fn wrapped_lines_are_joined() {
        let data =
            "id;Text;Betrag\n1;Text mit\nUmbruch;5\n2;a;6\n3;über\r\ndrei\nZeilen;7\n4;kurz\n";
        // ohne Korrektur: jede Teilzeile ist ein Fehler
        let r = run(data);
        assert_eq!(r.summary.invalid, 6);

        let r = run_fixing(data, fix_only(crate::fix::Fix::Join));
        assert_eq!(r.summary.records, 4);
        assert_eq!(r.summary.repaired, 2);
        assert_eq!(r.summary.invalid, 1);
        assert_eq!(
            kinds(&r)[..2],
            [
                (
                    2,
                    IssueKind::LinesJoined {
                        column: "'Text'".into(),
                        lines: 2
                    }
                ),
                (
                    5,
                    IssueKind::LinesJoined {
                        column: "'Text'".into(),
                        lines: 3
                    }
                ),
            ]
        );
        // Bericht zeigt alle Originalzeilen
        assert_eq!(r.issues[0].content, "1;Text mit⏎Umbruch;5");
        // letzte Zeile bleibt fehlerhaft (keine Folgezeile)
        assert_eq!(
            kinds(&r)[2],
            (
                8,
                IssueKind::FieldCount {
                    expected: 3,
                    found: 2
                }
            )
        );
        assert_eq!(
            r.out,
            "id;Text;Betrag\n1;\"Text mit\nUmbruch\";5\n2;a;6\n3;\"über\ndrei\nZeilen\";7\n"
                .as_bytes()
        );
    }

    #[test]
    fn failed_join_keeps_following_lines() {
        // zwei unvollständige Zeilen, die zusammen zu viele Felder hätten
        let r = run_fixing(
            "a;b;c\n1;x\n2;y;z\n3;4;5\n",
            fix_only(crate::fix::Fix::Join),
        );
        assert_eq!(r.summary.records, 3);
        assert_eq!(r.summary.valid, 2);
        assert_eq!(r.out, b"a;b;c\n2;y;z\n3;4;5\n");
        // Typen passen nach dem Zusammenführen nicht: kein Zusammenführen
        let cfg = Config {
            fixes: fix_only(crate::fix::Fix::Join),
            column_types: vec![ColumnTypeSpec {
                column: "c".into(),
                ty: ColumnType::Integer,
            }],
            ..config()
        };
        let r = run_with(b"a;b;c\n1;x\ny;z\n", cfg).unwrap();
        assert_eq!(r.summary.invalid, 2);
    }

    #[test]
    fn lone_cr_is_noted_and_cleaned() {
        let data = "a;b\n1;x\ry\n2;\"p\rq\"\n";
        let r = run(data);
        assert_eq!(
            kinds(&r),
            [
                (2, IssueKind::LoneCr { fixed: false }),
                (3, IssueKind::LoneCr { fixed: false }),
            ]
        );
        assert!(r.summary.is_clean(), "nur Hinweise");
        assert_eq!(r.out, data.as_bytes());

        let r = run_fixing(data, fix_only(crate::fix::Fix::Cr));
        assert_eq!(r.issues[0].kind, IssueKind::LoneCr { fixed: true });
        assert_eq!(r.issues[0].content, "1;x␍y");
        assert_eq!(r.summary.valid, 2);
        assert_eq!(r.out, b"a;b\n1;x y\n2;\"p\nq\"\n");

        // CRLF ist kein einzelnes CR; bei CR-Zeilenenden kein Befund
        assert!(
            run("a;b\r\n1;2\r\n")
                .issues
                .iter()
                .all(|i| !matches!(i.kind, IssueKind::LoneCr { .. }))
        );
        let cfg = Config {
            cr_line_breaks: true,
            ..config()
        };
        let r = run_with(b"a;b\n1;x\ry\n", cfg).unwrap();
        assert!(r.issues.is_empty());
    }

    #[test]
    fn unclosed_quotes_are_repaired() {
        let data = "a;b;c\n1;\"offen;8\n3;x;y\n";
        let r = run(data);
        assert_eq!(r.summary.invalid, 1);
        assert!(r.issues[0].kind.to_string().contains("--fix unclosed"));

        let r = run_fixing(data, fix_only(crate::fix::Fix::Unclosed));
        assert_eq!(r.summary.records, 2);
        assert_eq!(r.summary.repaired, 1);
        assert_eq!(
            kinds(&r),
            [(
                2,
                IssueKind::UnclosedQuoteRepaired {
                    how: QuoteRepair::Literal
                }
            )]
        );
        // Bericht zeigt die Originalzeile
        assert_eq!(r.issues[0].content, "1;\"offen;8");
        assert_eq!(r.out, b"a;b;c\n1;\"\"\"offen\";8\n3;x;y\n");

        // schließen am Zeilenende, wenn das die Feldanzahl ergibt
        let r = run_fixing("a;b\n1;\"x;y\n", fix_only(crate::fix::Fix::Unclosed));
        assert_eq!(
            kinds(&r),
            [(
                2,
                IssueKind::UnclosedQuoteRepaired {
                    how: QuoteRepair::Closed
                }
            )]
        );
        assert_eq!(r.out, b"a;b\n1;\"x;y\"\n");

        // passt in keiner Variante: bleibt ein Fehler
        let r = run_fixing("a;b;c;d\n1;\"x;y\n", fix_only(crate::fix::Fix::Unclosed));
        assert_eq!(kinds(&r), [(2, IssueKind::UnclosedQuote)]);
    }

    #[test]
    fn missing_fields_are_filled() {
        let data = "a;b;c\n1;x\n2\n3;y;z\n";
        let r = run(data);
        assert!(r.issues[0].kind.to_string().contains("--fix fill"));

        let r = run_fixing(data, fix_only(crate::fix::Fix::Fill));
        assert_eq!(r.summary.repaired, 2);
        assert_eq!(
            kinds(&r),
            [
                (2, IssueKind::FieldsFilled { added: 1 }),
                (3, IssueKind::FieldsFilled { added: 2 }),
            ]
        );
        assert_eq!(r.out, b"a;b;c\n1;x;\n2;;\n3;y;z\n");
    }

    #[test]
    fn join_takes_precedence_over_fill() {
        let fixes = Fixes {
            join: true,
            fill: true,
            ..Fixes::default()
        };
        let r = run_fixing("a;b;c\n1;Text mit\nUmbruch;5\n2;kurz\n", fixes);
        assert_eq!(
            kinds(&r),
            [
                (
                    2,
                    IssueKind::LinesJoined {
                        column: "'b'".into(),
                        lines: 2
                    }
                ),
                (4, IssueKind::FieldsFilled { added: 1 }),
            ]
        );
        assert_eq!(r.out, b"a;b;c\n1;\"Text mit\nUmbruch\";5\n2;kurz;\n");
    }

    /// Markierte Texte eines Befunds.
    fn marked(issue: &Issue) -> Vec<&str> {
        issue
            .marks
            .iter()
            .map(|r| &issue.content[r.clone()])
            .collect()
    }

    #[test]
    fn marks_point_to_the_problem() {
        let r = run("a;b\n1;2;x;y\n\"ö\";\"er sagte \"nein\"\"\nü;\"offen\n");
        assert_eq!(marked(&r.issues[0]), [";x;y"]); // überzählige Felder
        assert_eq!(marked(&r.issues[1]), ["\"er sagte \"nein\"\""]); // Feld mit Quote-Fehler
        assert_eq!(marked(&r.issues[2]), ["\"offen"]); // offenes Anführungszeichen

        // Typ-Abweichung: der Wert, auch hinter Umlauten und mehrzeiligen Feldern
        let cfg = Config {
            column_types: vec![ColumnTypeSpec {
                column: "b".into(),
                ty: ColumnType::Number,
            }],
            ..config()
        };
        let r = run_with("a;b\n\"ä\nö\";viel\n".as_bytes(), cfg).unwrap();
        assert_eq!(r.issues[0].content, "\"ä⏎ö\";viel");
        assert_eq!(marked(&r.issues[0]), ["viel"]);
    }

    #[test]
    fn marks_for_encoding_and_special_characters() {
        let r = run_with(b"a;b\n1;M\xfcller\n", config()).unwrap();
        assert_eq!(marked(&r.issues[0]), ["\u{FFFD}"]);

        let r = run("a;b\n1;x\ry\r\n");
        let cr = r
            .issues
            .iter()
            .find(|i| matches!(i.kind, IssueKind::LoneCr { .. }))
            .unwrap();
        assert_eq!(marked(cr), ["␍"]);

        let r = run_fixing("a;b;c\n1;x\ny;2\n", fix_only(crate::fix::Fix::Join));
        assert_eq!(marked(&r.issues[0]), ["⏎"]);

        let r = run("id;;Name;name\n1;2;3;4\n");
        assert_eq!(marked(&r.issues[0]), [""]); // leerer Name: leerer Bereich
        assert_eq!(marked(&r.issues[1]), ["name"]);

        // Befunde ohne Zeileninhalt haben keine Markierung
        let r = run("a;b\n\n1;2\n");
        assert!(r.issues[0].marks.is_empty());
    }
}
