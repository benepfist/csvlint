//! Kommandozeile von csvlint: Argumente lesen, Prüflauf starten, Bericht ausgeben.
//!
//! Die eigentliche Prüfung steckt in `csvlint-core` ([`csvlint_core::run`]).

mod cli;

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::Parser;

use csvlint_core::check::same_file;
use csvlint_core::report::{Reporter, display_delimiter};
use csvlint_core::{Control, run};

use cli::{Cli, normalize_args};

fn main() -> ExitCode {
    let cli = Cli::parse_from(normalize_args(std::env::args_os()));
    match check(&cli) {
        // 0 = fehlerfrei, 1 = Fehler oder Warnungen, 2 = Laufzeitfehler
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(err) => {
            eprintln!("Fehler: {err:#}");
            ExitCode::from(2)
        }
    }
}

/// Führt die Prüfung aus. Gibt `true` zurück, wenn die Datei fehlerfrei ist.
fn check(cli: &Cli) -> Result<bool> {
    if let Some(report) = &cli.report
        && same_file(&cli.input, report)
    {
        bail!("--report darf nicht die Eingabedatei sein");
    }
    if let Some(out) = &cli.out
        && same_file(&cli.input, out)
    {
        bail!("--out darf nicht die Eingabedatei sein");
    }

    let report_out: Box<dyn Write> = match &cli.report {
        Some(path) => Box::new(LazyFile::new(path.clone())),
        None => Box::new(io::stdout().lock()),
    };
    let mut reporter = Reporter::new(report_out);

    let outcome = run(&cli.options(), &Control::new(), |issue| {
        Ok(reporter.issue(issue)?)
    })?;
    reporter.summary(&outcome.summary, &outcome.info)?;
    reporter.finish()?;

    if cli.report.is_some() {
        let s = &outcome.summary;
        eprintln!(
            "{} Datensätze geprüft: {} gültig, {} repariert, {} fehlerhaft \
             (Kodierung {}, Trennzeichen {})",
            s.records,
            s.valid,
            s.repaired,
            s.invalid,
            outcome.info.encoding,
            display_delimiter(outcome.info.delimiter)
        );
    }

    Ok(outcome.is_clean())
}

/// Berichtsdatei, die erst beim ersten Schreiben angelegt wird. So bleibt bei
/// einem frühen Laufzeitfehler (z.B. Eingabedatei fehlt) keine leere Datei zurück.
struct LazyFile {
    path: PathBuf,
    file: Option<BufWriter<File>>,
}

impl LazyFile {
    fn new(path: PathBuf) -> Self {
        Self { path, file: None }
    }

    fn file(&mut self) -> io::Result<&mut BufWriter<File>> {
        if self.file.is_none() {
            let f = File::create(&self.path).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!(
                        "Berichtsdatei '{}' kann nicht erstellt werden: {e}",
                        self.path.display()
                    ),
                )
            })?;
            self.file = Some(BufWriter::new(f));
        }
        Ok(self.file.as_mut().expect("gerade angelegt"))
    }
}

impl Write for LazyFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file()?.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        match &mut self.file {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }
}
