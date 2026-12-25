//! csvlint-core – Prüflogik für CSV-Dateien, unabhängig von der Oberfläche.
//!
//! Einstieg für Anwendungen ist [`check::run`] mit [`Options`]: ein kompletter
//! Prüflauf inkl. Erkennung, Typprüfung und bereinigter Ausgabe. Befunde kommen
//! als [`Issue`] über einen Callback, Fortschritt und Abbruch laufen über
//! [`Control`]. [`report::Reporter`] formatiert Befunde und Zusammenfassung als
//! Text (Kommandozeile, Export). Ohne Dateisystem (z.B. im Browser):
//! [`run_source`] mit einer beliebigen [`Source`].
//!
//! ```no_run
//! use csvlint_core::{Control, Options, run};
//!
//! let mut opts = Options::new("daten.csv"); // alles automatisch
//! opts.out = Some("sauber.csv".into());
//! let control = Control::new(); // klonbar, für Fortschritt und Abbruch
//! let outcome = run(&opts, &control, |issue| {
//!     println!("Zeile {} [{}]: {}", issue.line, issue.kind.severity(), issue.kind);
//!     Ok(())
//! })?;
//! println!("{} von {} Datensätzen fehlerhaft", outcome.summary.invalid, outcome.summary.records);
//! # Ok::<(), anyhow::Error>(())
//! ```
//!
//! Die übrigen Module sind die Bausteine dafür und können auch einzeln
//! verwendet werden.

pub mod check;
pub mod delimiter;
pub mod encoding;
pub mod fix;
pub mod output;
pub mod parse;
pub mod preview;
pub mod records;
pub mod report;
pub mod types;
pub mod validator;
pub mod wording;

pub use check::{
    Cancelled, CheckOptions, Control, FileInfo, Options, Outcome, Phase, Progress, RunInfo, Source,
    inspect, inspect_source, run, run_source,
};
pub use fix::{Fix, Fixes, ManualEdit};
pub use types::{ColumnType, ColumnTypeSpec};
pub use validator::{ColumnInfo, Issue, IssueKind, Severity, Summary};
