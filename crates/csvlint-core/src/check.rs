//! Ein kompletter Prüflauf für eine Datei – die gemeinsame Schnittstelle für
//! Kommandozeile und GUI.
//!
//! [`run`] erkennt Kodierung, Trennzeichen und Zeilenenden, lernt bei Bedarf die
//! Spaltentypen, prüft alle Datensätze und schreibt optional die bereinigte
//! Datei. Befunde werden schon während des Laufs an einen Callback übergeben.
//!
//! [`run`] und [`inspect`] arbeiten mit Dateipfaden. [`run_source`] und
//! [`inspect_source`] tun dasselbe für eine beliebige [`Source`], z.B. Daten im
//! Speicher oder eine Datei im Browser.
//!
//! Fortschritt und Abbruch laufen über [`Control`]. Es lässt sich klonen und
//! zwischen Threads teilen: Die Prüfung läuft z.B. im Hintergrund, die
//! Oberfläche fragt regelmäßig [`Control::progress`] ab und kann jederzeit
//! [`Control::cancel`] aufrufen.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

use anyhow::{Context, Result, anyhow};
use encoding_rs::{Encoding, UTF_8};
use encoding_rs_io::DecodeReaderBytesBuilder;

use crate::delimiter;
use crate::encoding::{self, Detected, decode_lossy, encode};
use crate::fix::{Fixes, ManualEdit};
use crate::output::OutWriter;
use crate::records::{self, Item, RecordReader, Replacement};
use crate::types::{self, ColumnTypeSpec};
use crate::validator::{self, FileBom, Issue, Summary};

/// Standardwert für [`CheckOptions::max_record_lines`].
pub const DEFAULT_MAX_RECORD_LINES: usize = 100;

/// Größe der Stichprobe für die Erkennung von Kodierung und Trennzeichen.
const SAMPLE_SIZE: u64 = 64 * 1024;

/// Prüflauf für eine Datei: Pfade und Einstellungen.
#[derive(Debug, Clone)]
pub struct Options {
    /// Zu prüfende CSV-Datei.
    pub input: PathBuf,
    /// Bereinigte Datei ohne fehlerhafte Zeilen schreiben.
    pub out: Option<PathBuf>,
    /// Was und wie geprüft wird.
    pub check: CheckOptions,
}

impl Options {
    /// Standardeinstellungen, siehe [`CheckOptions::default`].
    pub fn new(input: impl Into<PathBuf>) -> Self {
        Self {
            input: input.into(),
            out: None,
            check: CheckOptions::default(),
        }
    }
}

/// Einstellungen eines Prüflaufs, unabhängig von Ein- und Ausgabe. `None`
/// bedeutet jeweils: automatisch erkennen.
#[derive(Debug, Clone)]
pub struct CheckOptions {
    /// Trennzeichen; `None` = automatisch erkennen.
    pub delimiter: Option<u8>,
    /// Kodierung der Eingabe; `None` = automatisch erkennen.
    pub encoding: Option<&'static Encoding>,
    /// Kodierung der bereinigten Datei; `None` = wie die Eingabe.
    pub out_encoding: Option<&'static Encoding>,
    /// Freitext-Spalte (Name oder Nummer ab 1) für die Reparatur nicht
    /// maskierter Trennzeichen.
    pub text_column: Option<String>,
    /// Die erste Zeile ist eine Kopfzeile.
    pub has_header: bool,
    /// Spaltentypen aus den Daten lernen und prüfen (zusätzlicher Durchlauf).
    pub type_check: bool,
    /// Vorgegebene Spaltentypen; haben Vorrang vor den erkannten.
    pub column_types: Vec<ColumnTypeSpec>,
    /// Automatische Korrekturen (opt-in).
    pub fixes: Fixes,
    /// Maximale Anzahl physischer Zeilen eines Datensatzes.
    pub max_record_lines: usize,
    /// Manuelle Korrekturen: ersetzen Datensätze beim Lesen (GUI).
    pub manual_edits: Vec<ManualEdit>,
}

impl Default for CheckOptions {
    /// Standardeinstellungen: alles automatisch, mit Kopfzeile, ohne Typprüfung.
    fn default() -> Self {
        Self {
            delimiter: None,
            encoding: None,
            out_encoding: None,
            text_column: None,
            has_header: true,
            type_check: false,
            column_types: Vec::new(),
            fixes: Fixes::default(),
            max_record_lines: DEFAULT_MAX_RECORD_LINES,
            manual_edits: Vec::new(),
        }
    }
}

/// Eingabe eines Prüflaufs. Wird je Durchlauf neu geöffnet (Erkennung,
/// Spaltentypen, Prüfung) und muss jedes Mal dieselben Daten ab Anfang liefern.
pub trait Source {
    fn open(&self) -> Result<Box<dyn ReadSeek + '_>>;
}

/// Lesbarer Datenstrom mit wahlfreiem Zugriff.
pub trait ReadSeek: Read + Seek {}

impl<T: Read + Seek> ReadSeek for T {}

/// Datei im Dateisystem.
impl Source for Path {
    fn open(&self) -> Result<Box<dyn ReadSeek + '_>> {
        let file = File::open(self)
            .with_context(|| format!("Datei '{}' kann nicht geöffnet werden", self.display()))?;
        Ok(Box::new(file))
    }
}

/// Daten im Speicher.
impl Source for [u8] {
    fn open(&self) -> Result<Box<dyn ReadSeek + '_>> {
        Ok(Box::new(Cursor::new(self)))
    }
}

/// Rahmendaten eines Laufs: was erkannt bzw. vorgegeben wurde.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunInfo {
    pub delimiter: u8,
    pub delimiter_detected: bool,
    pub encoding: &'static str,
    pub encoding_detected: bool,
    pub bom: bool,
    /// Spaltentypen wurden aus den Daten erkannt (`type_check`).
    pub types_inferred: bool,
}

/// Ergebnis eines vollständigen Laufs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub summary: Summary,
    pub info: RunInfo,
}

impl Outcome {
    /// Keine Fehler und keine Warnungen (Hinweise zählen nicht).
    pub fn is_clean(&self) -> bool {
        self.summary.is_clean()
    }
}

/// Abschnitt eines Laufs, für die Fortschrittsanzeige.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    /// Noch nicht gestartet.
    Idle = 0,
    /// Kodierung erkennen (liest bei UTF-8-Verdacht die ganze Datei).
    Detecting = 1,
    /// Spaltentypen lernen (nur mit `type_check`).
    Inferring = 2,
    /// Datensätze prüfen und ggf. bereinigte Datei schreiben.
    Validating = 3,
    /// Fertig, abgebrochen oder mit Fehler beendet.
    Finished = 4,
}

impl Phase {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Detecting,
            2 => Self::Inferring,
            3 => Self::Validating,
            4 => Self::Finished,
            _ => Self::Idle,
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Idle => "bereit",
            Self::Detecting => "Kodierung erkennen",
            Self::Inferring => "Spaltentypen erkennen",
            Self::Validating => "Datensätze prüfen",
            Self::Finished => "fertig",
        })
    }
}

/// Momentaufnahme des Fortschritts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    /// Im aktuellen Abschnitt gelesene Bytes der Eingabedatei.
    pub bytes_read: u64,
    /// Größe der Eingabedatei.
    pub total_bytes: u64,
}

impl Progress {
    /// Anteil des aktuellen Abschnitts zwischen 0.0 und 1.0.
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.bytes_read as f64 / self.total_bytes as f64).min(1.0) as f32
        }
    }
}

/// Steuerung eines laufenden Prüflaufs: Fortschritt abfragen, abbrechen.
///
/// Klone teilen denselben Zustand.
#[derive(Debug, Clone, Default)]
pub struct Control(Arc<Shared>);

#[derive(Debug, Default)]
struct Shared {
    cancelled: AtomicBool,
    phase: AtomicU8,
    bytes_read: AtomicU64,
    total_bytes: AtomicU64,
}

impl Control {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bricht den Lauf beim nächsten Lesezugriff ab; [`run`] liefert dann
    /// einen Fehler vom Typ [`Cancelled`].
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Relaxed)
    }

    pub fn progress(&self) -> Progress {
        Progress {
            phase: Phase::from_u8(self.0.phase.load(Ordering::Relaxed)),
            bytes_read: self.0.bytes_read.load(Ordering::Relaxed),
            total_bytes: self.0.total_bytes.load(Ordering::Relaxed),
        }
    }

    fn start(&self, phase: Phase) {
        self.0.bytes_read.store(0, Ordering::Relaxed);
        self.0.phase.store(phase as u8, Ordering::Relaxed);
    }

    fn check(&self) -> io::Result<()> {
        if self.is_cancelled() {
            Err(io::Error::other(Cancelled))
        } else {
            Ok(())
        }
    }
}

/// Fehler von [`run`], wenn der Lauf über [`Control::cancel`] abgebrochen wurde.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Prüfung abgebrochen")
    }
}

impl std::error::Error for Cancelled {}

/// Prüft eine Datei vollständig.
///
/// Jeder Befund wird sofort an `on_issue` übergeben; gibt der Callback einen
/// Fehler zurück, endet der Lauf mit diesem Fehler. Schlägt der Lauf fehl oder
/// wird er abgebrochen, wird eine bereits angelegte `out`-Datei wieder entfernt.
pub fn run(
    opts: &Options,
    control: &Control,
    on_issue: impl FnMut(&Issue) -> Result<()>,
) -> Result<Outcome> {
    let mut out_created = false;
    let result = if opts
        .out
        .as_ref()
        .is_some_and(|out| same_file(&opts.input, out))
    {
        Err(anyhow!(
            "die bereinigte Datei darf nicht die Eingabedatei sein"
        ))
    } else {
        let created = &mut out_created;
        let create_out = opts.out.as_ref().map(|path| {
            move || -> Result<Box<dyn Write>> {
                let f = File::create(path).with_context(|| {
                    format!(
                        "Ausgabedatei '{}' kann nicht erstellt werden",
                        path.display()
                    )
                })?;
                *created = true;
                Ok(Box::new(BufWriter::new(f)))
            }
        });
        run_inner(
            opts.input.as_path(),
            create_out,
            &opts.check,
            control,
            on_issue,
        )
    };
    if result.is_err()
        && out_created
        && let Some(out) = &opts.out
    {
        let _ = fs::remove_file(out);
    }
    finish(control, result)
}

/// Wie [`run`], aber für eine beliebige Eingabe; die bereinigten Daten gehen
/// an `out`.
///
/// `out` wird je Datensatz beschrieben und sollte daher puffern. Bei einem
/// Fehler oder Abbruch können bereits Daten geschrieben sein; sie zu verwerfen
/// ist Sache des Aufrufers.
pub fn run_source<S: Source + ?Sized>(
    source: &S,
    out: Option<&mut dyn Write>,
    opts: &CheckOptions,
    control: &Control,
    on_issue: impl FnMut(&Issue) -> Result<()>,
) -> Result<Outcome> {
    let create_out = out.map(|w| || -> Result<Box<dyn Write + '_>> { Ok(Box::new(w)) });
    finish(
        control,
        run_inner(source, create_out, opts, control, on_issue),
    )
}

/// Ende eines Laufs: Fortschritt abschließen, Abbruch als [`Cancelled`] melden.
fn finish<T>(control: &Control, result: Result<T>) -> Result<T> {
    control.start(Phase::Finished);
    result.map_err(|err| {
        if control.is_cancelled() {
            Cancelled.into()
        } else {
            err
        }
    })
}

/// `create_out` wird erst nach Erkennung und Typ-Durchlauf aufgerufen, damit
/// eine vorhandene Ausgabedatei bei frühen Fehlern erhalten bleibt.
fn run_inner<'w, S: Source + ?Sized>(
    input_source: &S,
    create_out: Option<impl FnOnce() -> Result<Box<dyn Write + 'w>>>,
    opts: &CheckOptions,
    control: &Control,
    mut on_issue: impl FnMut(&Issue) -> Result<()>,
) -> Result<Outcome> {
    let input = Input::detect(input_source, opts, control)?;
    let Input {
        detected,
        source,
        working,
        delimiter,
        line_break,
        ..
    } = input;
    let open_records = || input.records(input_source, opts, control);

    // Erster Durchlauf (nur mit type_check): Spaltentypen aus den Daten lernen
    let inferred_types = if opts.type_check {
        control.start(Phase::Inferring);
        types::infer(open_records()?, working, opts.has_header)
            .context("Eingabedatei konnte nicht gelesen werden")?
    } else {
        Vec::new()
    };

    let mut out = match create_out {
        Some(create) => {
            let target = opts.out_encoding.unwrap_or(source);
            Some(
                OutWriter::new(create()?, source, working, target)
                    .with_cr_line_breaks(line_break == b'\r'),
            )
        }
        None => None,
    };

    let config = validator::Config {
        delimiter,
        has_header: opts.has_header,
        encoding: working,
        text_column: opts.text_column.clone(),
        inferred_types,
        column_types: opts.column_types.clone(),
        file_bom: detected.bom.map(|bom| FileBom {
            bom: bom.name(),
            read_as: detected.bom_mismatch().then(|| source.name()),
        }),
        fixes: opts.fixes,
        cr_line_breaks: line_break == b'\r',
    };
    control.start(Phase::Validating);
    let records = open_records()?;
    let summary = validator::validate(records, &config, out.as_mut(), &mut on_issue)?;
    if let Some(out) = out {
        out.finish()
            .context("Ausgabedatei konnte nicht geschrieben werden")?;
    }

    Ok(Outcome {
        summary,
        info: RunInfo {
            delimiter,
            delimiter_detected: opts.delimiter.is_none(),
            encoding: source.name(),
            encoding_detected: opts.encoding.is_none(),
            bom: detected.bom_len > 0,
            types_inferred: opts.type_check,
        },
    })
}

/// Vorschau einer Datei vor dem Prüflauf: erkannte Einstellungen und Spalten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    /// Größe in Bytes.
    pub size: u64,
    pub encoding: &'static str,
    pub bom: bool,
    pub delimiter: u8,
    /// Spaltennamen aus der Kopfzeile; ohne Kopfzeile „Spalte 1“, „Spalte 2“ …
    /// Leer, wenn die Datei keinen lesbaren ersten Datensatz hat.
    pub columns: Vec<String>,
}

/// Erkennt Kodierung und Trennzeichen (wie [`run`], Vorgaben in `opts` haben
/// Vorrang) und liest die Spalten aus dem ersten Datensatz. Gedacht für
/// Oberflächen, die vor dem Lauf Spalten zur Auswahl anbieten.
///
/// Ohne vorgegebene Kodierung wird für die UTF-8-Prüfung die ganze Datei
/// gelesen; das kann über `control` beobachtet und abgebrochen werden.
pub fn inspect(opts: &Options, control: &Control) -> Result<FileInfo> {
    inspect_source(opts.input.as_path(), &opts.check, control)
}

/// Wie [`inspect`], aber für eine beliebige Eingabe.
pub fn inspect_source<S: Source + ?Sized>(
    source: &S,
    opts: &CheckOptions,
    control: &Control,
) -> Result<FileInfo> {
    let result = (|| {
        let input = Input::detect(source, opts, control)?;
        let mut records = input.records(source, opts, control)?;
        let mut columns = Vec::new();
        while let Some(item) = records.next_item()? {
            match item {
                Item::Empty { .. } => continue,
                Item::Record { raw, parsed, .. } => {
                    columns = parsed
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(i, f)| {
                            let name = types::field_value(input.working, &raw, f);
                            let name = name.trim();
                            if opts.has_header && !name.is_empty() {
                                name.to_string()
                            } else {
                                format!("Spalte {}", i + 1)
                            }
                        })
                        .collect();
                }
                Item::Unclosed { .. } => {}
            }
            break;
        }
        Ok(FileInfo {
            size: control.progress().total_bytes,
            encoding: input.source.name(),
            bom: input.detected.bom_len > 0,
            delimiter: input.delimiter,
            columns,
        })
    })();
    finish(control, result)
}

/// Erkannte bzw. vorgegebene Eigenschaften der Eingabedatei.
#[derive(Clone, Copy)]
struct Input {
    detected: Detected,
    /// Kodierung der Datei.
    source: &'static Encoding,
    /// Kodierung der Bytes, die der Reader liefert.
    working: &'static Encoding,
    delimiter: u8,
    line_break: u8,
}

impl Input {
    fn detect<S: Source + ?Sized>(
        input: &S,
        opts: &CheckOptions,
        control: &Control,
    ) -> Result<Self> {
        let mut file = input.open()?;
        let size = file.seek(SeekFrom::End(0))?;
        file.rewind()?;
        control.0.total_bytes.store(size, Ordering::Relaxed);
        let mut sample = Vec::new();
        (&mut file).take(SAMPLE_SIZE).read_to_end(&mut sample)?;
        file.rewind()?;

        // Kodierung
        control.start(Phase::Detecting);
        let detected = match opts.encoding {
            Some(encoding) => Detected::explicit(encoding, &sample),
            None => encoding::detect(&sample, Counting::new(&mut file, control))?,
        };
        let source = detected.encoding;
        let working = working_encoding(source);

        // Stichprobe in der Kodierung, die der Reader liefert
        let body = &sample[detected.bom_len..];
        let body: Cow<[u8]> = if working == source {
            Cow::Borrowed(body)
        } else {
            Cow::Owned(decode_lossy(source, body).into_owned().into_bytes())
        };

        // Trennzeichen und Zeilenumbruch
        let delimiter = opts
            .delimiter
            .unwrap_or_else(|| delimiter::detect(&body).unwrap_or(b','));
        let line_break = records::detect_line_break(&body);

        Ok(Self {
            detected,
            source,
            working,
            delimiter,
            line_break,
        })
    }

    /// Öffnet die Eingabe für einen Durchlauf über alle Datensätze.
    fn records<'a, S: Source + ?Sized>(
        &self,
        input: &'a S,
        opts: &CheckOptions,
        control: &'a Control,
    ) -> Result<RecordReader<Box<dyn BufRead + 'a>>> {
        let replacements = self.replacements(&opts.manual_edits)?;
        let reader = open_input(input, self.detected, control)?;
        Ok(
            RecordReader::new(reader, self.delimiter, opts.max_record_lines)
                .with_line_break(self.line_break)
                .with_line_bom_stripping(self.working == UTF_8)
                .with_replacements(replacements),
        )
    }

    /// Manuelle Korrekturen in der Kodierung des Readers.
    fn replacements(&self, edits: &[ManualEdit]) -> Result<HashMap<u64, Replacement>> {
        edits
            .iter()
            .map(|e| {
                let segments = e
                    .text
                    .split('⏎')
                    .map(|s| {
                        encode(self.working, &s.replace('␍', "\r")).with_context(|| {
                            format!(
                                "Manuelle Korrektur in Zeile {}: Zeichen lassen sich nicht \
                                 als {} darstellen",
                                e.line,
                                self.working.name()
                            )
                        })
                    })
                    .collect::<Result<_>>()?;
                let rep = Replacement {
                    lines: e.lines.max(1),
                    segments,
                };
                Ok((e.line, rep))
            })
            .collect()
    }
}

/// Zeigen beide Pfade auf dieselbe vorhandene Datei?
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Kodierung der Bytes, die der Reader liefert. Nicht ASCII-kompatible
/// Kodierungen (UTF-16 …) werden beim Lesen nach UTF-8 umkodiert, damit
/// Trennzeichen und Zeilenenden byteweise erkannt werden.
fn working_encoding(source: &'static Encoding) -> &'static Encoding {
    if source.is_ascii_compatible() {
        source
    } else {
        UTF_8
    }
}

/// Öffnet die Eingabe hinter der BOM, ggf. mit Umkodierung nach UTF-8.
fn open_input<'a, S: Source + ?Sized>(
    input: &'a S,
    detected: Detected,
    control: &'a Control,
) -> Result<Box<dyn BufRead + 'a>> {
    let mut file = input.open()?;
    file.seek(SeekFrom::Start(detected.bom_len as u64))?;
    let file = Counting::new(file, control);
    let source = detected.encoding;
    Ok(if working_encoding(source) == source {
        Box::new(BufReader::new(file))
    } else {
        let decoder = DecodeReaderBytesBuilder::new()
            .encoding(Some(source))
            .bom_sniffing(false)
            .build(file);
        Box::new(BufReader::new(decoder))
    })
}

/// Zählt gelesene Bytes für die Fortschrittsanzeige und bricht auf Wunsch ab.
struct Counting<'a, R> {
    inner: R,
    control: &'a Control,
}

impl<'a, R> Counting<'a, R> {
    fn new(inner: R, control: &'a Control) -> Self {
        Self { inner, control }
    }
}

impl<R: Read> Read for Counting<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.control.check()?;
        let n = self.inner.read(buf)?;
        self.control
            .0
            .bytes_read
            .fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validator::Severity;

    fn tmp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("csvlint-core-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn run_detects_and_collects_issues() {
        let dir = tmp("run");
        let input = dir.join("in.csv");
        let data = "a;b\r\n1;2\r\n3;4;5\r\n";
        fs::write(&input, data).unwrap();
        let mut opts = Options::new(&input);
        opts.out = Some(dir.join("out.csv"));

        let control = Control::new();
        let mut issues = Vec::new();
        let outcome = run(&opts, &control, |i| {
            issues.push(i.clone());
            Ok(())
        })
        .unwrap();

        assert_eq!(outcome.info.delimiter, b';');
        assert!(outcome.info.delimiter_detected);
        assert_eq!(outcome.info.encoding, "UTF-8");
        assert_eq!(outcome.summary.records, 2);
        assert_eq!(outcome.summary.invalid, 1);
        assert!(!outcome.is_clean());
        assert!(issues.iter().any(|i| i.kind.severity() == Severity::Error));
        assert_eq!(fs::read(dir.join("out.csv")).unwrap(), b"a;b\n1;2\n");

        let p = control.progress();
        assert_eq!(p.phase, Phase::Finished);
        assert_eq!(p.total_bytes, data.len() as u64);
    }

    #[test]
    fn progress_counts_bytes_of_last_pass() {
        let dir = tmp("progress");
        let input = dir.join("in.csv");
        fs::write(&input, "a,b\n1,2,3\n").unwrap();
        let control = Control::new();
        assert_eq!(control.progress().phase, Phase::Idle);

        // Der Callback läuft mitten in der Prüfung und sieht deren Fortschritt
        let c = control.clone();
        let mut seen = None;
        run(&Options::new(&input), &control, |_| {
            seen = Some(c.progress());
            Ok(())
        })
        .unwrap();
        let seen = seen.expect("ein Befund");
        assert_eq!(seen.phase, Phase::Validating);
        assert_eq!(seen.total_bytes, 10);
        assert!(seen.bytes_read > 0 && seen.fraction() <= 1.0);
    }

    #[test]
    fn cancel_stops_run_and_removes_partial_out() {
        let dir = tmp("cancel");
        let input = dir.join("in.csv");
        let out = dir.join("out.csv");
        let mut data = String::from("id,text\n");
        for i in 0..200_000 {
            data.push_str(&format!("{i},x,zu viel\n"));
        }
        fs::write(&input, data).unwrap();
        let mut opts = Options::new(&input);
        opts.check.delimiter = Some(b',');
        opts.out = Some(out.clone());

        let control = Control::new();
        let c = control.clone();
        let err = run(&opts, &control, |_| {
            c.cancel();
            Ok(())
        })
        .unwrap_err();

        assert!(err.is::<Cancelled>(), "{err:#}");
        assert!(!out.exists(), "halb geschriebene Ausgabe muss weg");
    }

    #[test]
    fn existing_out_file_is_kept_on_early_errors() {
        let dir = tmp("early");
        let out = dir.join("out.csv");
        fs::write(&out, "alt").unwrap();
        let mut opts = Options::new(dir.join("fehlt.csv"));
        opts.out = Some(out.clone());
        let err = run(&opts, &Control::new(), |_| Ok(())).unwrap_err();
        assert!(format!("{err:#}").contains("kann nicht geöffnet werden"));
        assert_eq!(fs::read(&out).unwrap(), b"alt");
    }

    #[test]
    fn out_must_not_be_input() {
        let dir = tmp("same");
        let input = dir.join("in.csv");
        fs::write(&input, "a,b\n").unwrap();
        let mut opts = Options::new(&input);
        opts.out = Some(input.clone());
        assert!(run(&opts, &Control::new(), |_| Ok(())).is_err());
        assert_eq!(fs::read(&input).unwrap(), b"a,b\n");
    }

    #[test]
    fn inspect_reads_columns_without_full_run() {
        let dir = tmp("inspect");
        let input = dir.join("in.csv");
        fs::write(
            &input,
            "\u{feff}\n id ;\"Beschreibung; lang\";;Betrag\n1;2;3;4\n",
        )
        .unwrap();

        let info = inspect(&Options::new(&input), &Control::new()).unwrap();
        assert_eq!(info.encoding, "UTF-8");
        assert!(info.bom);
        assert_eq!(info.delimiter, b';');
        assert_eq!(
            info.columns,
            ["id", "Beschreibung; lang", "Spalte 3", "Betrag"]
        );

        let mut opts = Options::new(&input);
        opts.check.has_header = false;
        let info = inspect(&opts, &Control::new()).unwrap();
        assert_eq!(
            info.columns,
            ["Spalte 1", "Spalte 2", "Spalte 3", "Spalte 4"]
        );
    }

    #[test]
    fn options_and_control_can_move_to_another_thread() {
        fn assert_send<T: Send + Sync + 'static>() {}
        assert_send::<Options>();
        assert_send::<Control>();
        assert_send::<Outcome>();
        assert_send::<Issue>();
    }

    /// Lauf mit manuellen Korrekturen: (Befunde als (Zeile, Art, Inhalt), Ausgabe).
    fn run_edited(
        name: &str,
        data: &[u8],
        edits: Vec<ManualEdit>,
    ) -> Result<(Vec<Found>, Vec<u8>)> {
        let dir = tmp(name);
        let input = dir.join("in.csv");
        fs::write(&input, data).unwrap();
        let mut opts = Options::new(&input);
        opts.out = Some(dir.join("out.csv"));
        opts.check.manual_edits = edits;
        let mut issues = Vec::new();
        run(&opts, &Control::new(), |i| {
            issues.push((i.line, format!("{:?}", i.kind), i.content.clone()));
            Ok(())
        })?;
        let out = fs::read(dir.join("out.csv")).unwrap();
        Ok((issues, out))
    }
    /// Befund als (Zeile, Art, Inhalt).
    type Found = (u64, String, String);

    #[test]
    fn manual_edits_replace_records() {
        // einfache Zeile; Zeilennummern danach bleiben die der Datei
        let (issues, out) = run_edited(
            "manual1",
            b"a;b\r\n1;2;3\r\n4;5\r\n6;7;8\r\n",
            vec![ManualEdit::new(2, "1;2;3", "1;2")],
        )
        .unwrap();
        assert_eq!(out, b"a;b\n1;2\n4;5\n");
        assert_eq!(issues[0], (2, "ManualEdit".into(), "1;2".into()));
        assert_eq!(issues[1].0, 4);

        // mehrzeiliger Datensatz: alle seine Zeilen werden ersetzt
        let content = "1;\"x⏎y\"";
        let edit = ManualEdit::new(2, content, "1;\"x y\"");
        assert_eq!(edit.lines, 2);
        let (issues, out) = run_edited("manual2", b"a;b\n1;\"x\ny\"\n3;4;5\n", vec![edit]).unwrap();
        assert_eq!(out, b"a;b\n1;\"x y\"\n");
        assert_eq!(issues[1].0, 4);

        // neuer Zeilenumbruch im maskierten Feld
        let (_, out) = run_edited(
            "manual3",
            b"a;b\n1;x\n",
            vec![ManualEdit::new(2, "1;x", "1;\"x⏎z\"")],
        )
        .unwrap();
        assert_eq!(out, b"a;b\n1;\"x\nz\"\n");

        // leerer Inhalt entfernt die Zeile
        let (issues, out) = run_edited(
            "manual4",
            b"a;b\n1;2;3\n4;5\n",
            vec![ManualEdit::new(2, "1;2;3", "")],
        )
        .unwrap();
        assert_eq!(out, b"a;b\n4;5\n");
        assert!(issues.iter().any(|i| i.1 == "EmptyLine"));
    }

    #[test]
    fn manual_edit_closes_quote_and_reads_following_lines() {
        let (issues, out) = run_edited(
            "manual5",
            b"a;b\n1;\"x\n2;3\n",
            vec![ManualEdit::new(2, "1;\"x", "1;\"x\"")],
        )
        .unwrap();
        assert_eq!(out, b"a;b\n1;\"x\"\n2;3\n");
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn manual_edit_must_fit_the_encoding() {
        let err = run_edited(
            "manual6",
            b"a;b\nM\xfcller;2\n",
            vec![ManualEdit::new(2, "Müller;2", "Łukasz;2")],
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("Zeile 2"), "{err:#}");

        let (_, out) = run_edited(
            "manual7",
            b"a;b\nM\xfcller;2;3\n",
            vec![ManualEdit::new(2, "Müller;2;3", "Müller;2")],
        )
        .unwrap();
        assert_eq!(out, b"a;b\nM\xfcller;2\n");
    }

    #[test]
    fn inspect_uses_edited_header() {
        let dir = tmp("manual-header");
        let input = dir.join("in.csv");
        fs::write(&input, "a;;c\n1;2;3\n").unwrap();
        let mut opts = Options::new(&input);
        opts.check.manual_edits = vec![ManualEdit::new(1, "a;;c", "a;b;c")];
        let info = inspect(&opts, &Control::new()).unwrap();
        assert_eq!(info.columns, ["a", "b", "c"]);
    }

    /// Eine Datei und dieselben Daten im Speicher liefern dasselbe: Vorschau,
    /// Befunde, Ergebnis und bereinigte Bytes.
    #[test]
    fn memory_source_matches_file() {
        let utf16: Vec<u8> = "\u{feff}a;b\r\nä;2\r\n3;4;5\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let cases: [(&str, &[u8]); 7] = [
            (
                "beispiel",
                include_bytes!("../../../examples/beispiel.csv").as_slice(),
            ),
            ("utf8-bom", "\u{feff}a;b\nä;2\n3;4;5\n".as_bytes()),
            ("ansi", b"a;b\r\nM\xfcller;2\r\n;;\r\n"),
            ("utf16", &utf16),
            ("cr", b"a,b\r1,2\r3\r"),
            ("offen", b"a;b\n1;\"x\n2;3"),
            ("leer", b""),
        ];
        for (name, data) in cases {
            for all in [false, true] {
                let dir = tmp(&format!("memory-{name}-{all}"));
                let mut opts = Options::new(dir.join("in.csv"));
                opts.out = Some(dir.join("out.csv"));
                if all {
                    opts.check.type_check = true;
                    opts.check.fixes = Fixes::ALL;
                    opts.check.out_encoding = Some(UTF_8);
                }
                fs::write(&opts.input, data).unwrap();

                let control = Control::new();
                assert_eq!(
                    inspect(&opts, &control).unwrap(),
                    inspect_source(data, &opts.check, &control).unwrap(),
                    "{name}"
                );

                let mut from_file = Vec::new();
                let file = run(&opts, &control, |i| {
                    from_file.push(i.clone());
                    Ok(())
                })
                .unwrap();
                let mut from_memory = Vec::new();
                let mut out = Vec::new();
                let memory = run_source(data, Some(&mut out), &opts.check, &control, |i| {
                    from_memory.push(i.clone());
                    Ok(())
                })
                .unwrap();
                assert_eq!(file, memory, "{name}");
                assert_eq!(from_file, from_memory, "{name}");
                assert_eq!(fs::read(dir.join("out.csv")).unwrap(), out, "{name}");
            }
        }
    }

    #[test]
    fn cancel_stops_run_on_memory_source() {
        let control = Control::new();
        control.cancel();
        let data: &[u8] = b"a;b\n1;2\n";
        let opts = CheckOptions::default();
        let err = run_source(data, None, &opts, &control, |_| Ok(())).unwrap_err();
        assert!(err.is::<Cancelled>(), "{err:#}");
        assert_eq!(control.progress().phase, Phase::Finished);
    }
}
