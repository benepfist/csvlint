use std::borrow::Cow;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::Parser;
use encoding_rs::{Encoding, UTF_8};
use encoding_rs_io::DecodeReaderBytesBuilder;

use csvlint::cli::{Cli, normalize_args};
use csvlint::encoding::{self, Detected, decode_lossy};
use csvlint::output::OutWriter;
use csvlint::records::{self, RecordReader};
use csvlint::report::{Reporter, RunInfo, display_delimiter};
use csvlint::validator::FileBom;
use csvlint::{delimiter, types, validator};

/// Größe der Stichprobe für die Erkennung von Kodierung und Trennzeichen.
const SAMPLE_SIZE: u64 = 64 * 1024;

fn main() -> ExitCode {
    let cli = Cli::parse_from(normalize_args(std::env::args_os()));
    match run(&cli) {
        // 0 = fehlerfrei, 1 = fehlerhafte oder reparierte Zeilen
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(err) => {
            eprintln!("Fehler: {err:#}");
            ExitCode::from(2)
        }
    }
}

/// Führt die Validierung aus. Gibt `true` zurück, wenn die Datei fehlerfrei ist.
fn run(cli: &Cli) -> Result<bool> {
    for (name, path) in [("--out", &cli.out), ("--report", &cli.report)] {
        if let Some(path) = path
            && same_file(&cli.input, path)
        {
            bail!("{name} darf nicht die Eingabedatei sein");
        }
    }

    let mut file = File::open(&cli.input)
        .with_context(|| format!("Datei '{}' kann nicht geöffnet werden", cli.input.display()))?;
    let mut sample = Vec::new();
    (&mut file).take(SAMPLE_SIZE).read_to_end(&mut sample)?;
    file.rewind()?;

    // Kodierung
    let detected = match cli.encoding {
        Some(encoding) => Detected::explicit(encoding, &sample),
        None => encoding::detect(&sample, &mut file)?,
    };
    let source = detected.encoding;
    let working = working_encoding(source);
    drop(file);

    // Stichprobe in der Kodierung, die der Reader liefert
    let body = &sample[detected.bom_len..];
    let body: Cow<[u8]> = if working == source {
        Cow::Borrowed(body)
    } else {
        Cow::Owned(decode_lossy(source, body).into_owned().into_bytes())
    };

    // Trennzeichen und Zeilenumbruch
    let delimiter = cli
        .delimiter
        .unwrap_or_else(|| delimiter::detect(&body).unwrap_or(b','));
    let line_break = records::detect_line_break(&body);

    let mut out = match &cli.out {
        Some(path) => {
            let f = File::create(path).with_context(|| {
                format!(
                    "Ausgabedatei '{}' kann nicht erstellt werden",
                    path.display()
                )
            })?;
            let target = cli.out_encoding.unwrap_or(source);
            Some(
                OutWriter::new(BufWriter::new(f), source, working, target)
                    .with_cr_line_breaks(line_break == b'\r'),
            )
        }
        None => None,
    };

    let report_out: Box<dyn io::Write> = match &cli.report {
        Some(path) => Box::new(BufWriter::new(File::create(path).with_context(|| {
            format!(
                "Berichtsdatei '{}' kann nicht erstellt werden",
                path.display()
            )
        })?)),
        None => Box::new(io::stdout().lock()),
    };
    let mut reporter = Reporter::new(report_out);

    let has_header = !cli.no_header;
    let open_records = || -> Result<_> {
        let reader = open_input(&cli.input, detected)?;
        Ok(RecordReader::new(reader, delimiter, cli.max_record_lines)
            .with_line_break(line_break)
            .with_line_bom_stripping(working == UTF_8))
    };

    // Erster Durchlauf (nur mit --type-check): Spaltentypen aus den Daten lernen
    let inferred_types = if cli.type_check {
        types::infer(open_records()?, working, has_header)
            .context("Eingabedatei konnte nicht gelesen werden")?
    } else {
        Vec::new()
    };

    let config = validator::Config {
        delimiter,
        has_header,
        encoding: working,
        text_column: cli.text_column.clone(),
        inferred_types,
        column_types: cli.column_type.clone(),
        file_bom: detected.bom.map(|bom| FileBom {
            bom: bom.name(),
            read_as: detected.bom_mismatch().then(|| source.name()),
        }),
    };
    let records = open_records()?;
    let summary = validator::validate(records, &config, out.as_mut(), |issue| {
        Ok(reporter.issue(issue)?)
    })?;
    if let Some(out) = out {
        out.finish()
            .context("Ausgabedatei konnte nicht geschrieben werden")?;
    }

    let info = RunInfo {
        delimiter,
        delimiter_detected: cli.delimiter.is_none(),
        encoding: source.name(),
        encoding_detected: cli.encoding.is_none(),
        bom: detected.bom_len > 0,
        types_inferred: cli.type_check,
    };
    reporter.summary(&summary, &info)?;

    if cli.report.is_some() {
        eprintln!(
            "{} Datensätze geprüft: {} gültig, {} repariert, {} fehlerhaft \
             (Kodierung {}, Trennzeichen {})",
            summary.records,
            summary.valid,
            summary.repaired,
            summary.invalid,
            source.name(),
            display_delimiter(delimiter)
        );
    }

    Ok(summary.is_clean())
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

/// Öffnet die Eingabedatei hinter der BOM, ggf. mit Umkodierung nach UTF-8.
fn open_input(path: &Path, detected: Detected) -> Result<Box<dyn BufRead>> {
    let mut file = File::open(path)
        .with_context(|| format!("Datei '{}' kann nicht geöffnet werden", path.display()))?;
    file.seek(SeekFrom::Start(detected.bom_len as u64))?;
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

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
