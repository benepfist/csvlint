//! Prüfläufe im Hintergrund.
//!
//! Jeder Job läuft in einem eigenen Thread. Die Oberfläche fragt in kurzen
//! Abständen [`Job::poll`] ab: neue Befunde und – am Ende – das Ergebnis.
//! Fortschritt und Abbruch laufen über [`Control`] aus `csvlint-core`.

use std::fs::File;
use std::io::BufWriter;
use std::mem;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use anyhow::{Context as _, Result};
use csvlint_core::report::Reporter;
use csvlint_core::{Cancelled, Control, FileInfo, Issue, Options, Outcome, inspect, run};

/// Was ein Job tut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Kodierung, Trennzeichen und Spalten erkennen.
    Inspect,
    /// Datei prüfen und Befunde sammeln (mit `Options::out`: dabei die
    /// bereinigte Datei schreiben).
    Check,
    /// Datei prüfen und den Textbericht (wie die CLI) in eine Datei schreiben.
    Report(PathBuf),
}

/// Ende eines Jobs.
#[derive(Debug)]
pub enum Done {
    Inspected(FileInfo),
    Checked(Outcome),
    Reported(PathBuf),
    Cancelled,
    Failed(String),
}

#[derive(Default)]
struct Shared {
    issues: Vec<Issue>,
    done: Option<Done>,
}

pub struct Job {
    pub kind: Kind,
    pub control: Control,
    shared: Arc<Mutex<Shared>>,
}

impl Job {
    pub fn start(kind: Kind, opts: Options) -> Self {
        let control = Control::new();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let job = Self {
            kind: kind.clone(),
            control: control.clone(),
            shared: shared.clone(),
        };
        thread::Builder::new()
            .name("csvlint-job".into())
            .spawn(move || {
                let done = match execute(&kind, &opts, &control, &shared) {
                    Ok(done) => done,
                    Err(err) if err.is::<Cancelled>() => Done::Cancelled,
                    Err(err) => Done::Failed(format!("{err:#}")),
                };
                lock(&shared).done = Some(done);
            })
            .expect("Thread für den Prüflauf");
        job
    }

    /// Neue Befunde seit dem letzten Aufruf und, falls der Job fertig ist,
    /// sein Ergebnis.
    pub fn poll(&self) -> (Vec<Issue>, Option<Done>) {
        let mut shared = lock(&self.shared);
        (mem::take(&mut shared.issues), shared.done.take())
    }
}

fn execute(kind: &Kind, opts: &Options, control: &Control, shared: &Mutex<Shared>) -> Result<Done> {
    Ok(match kind {
        Kind::Inspect => Done::Inspected(inspect(opts, control)?),
        Kind::Check => Done::Checked(run(opts, control, |issue| {
            lock(shared).issues.push(issue.clone());
            Ok(())
        })?),
        Kind::Report(path) => {
            let file = File::create(path).with_context(|| {
                format!(
                    "Berichtsdatei '{}' kann nicht erstellt werden",
                    path.display()
                )
            })?;
            let mut reporter = Reporter::new(Box::new(BufWriter::new(file)));
            let result =
                run(opts, control, |issue| Ok(reporter.issue(issue)?)).and_then(|outcome| {
                    reporter.summary(&outcome.summary, &outcome.info)?;
                    Ok(reporter.finish()?)
                });
            if result.is_err() {
                // keinen halben Bericht liegen lassen
                let _ = std::fs::remove_file(path);
            }
            result?;
            Done::Reported(path.clone())
        }
    })
}

/// Sperrt den gemeinsamen Zustand; eine Vergiftung durch einen Panic im
/// Job-Thread wird ignoriert (der Zustand bleibt lesbar).
fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};

    fn wait(job: &Job) -> (Vec<Issue>, Done) {
        let start = Instant::now();
        let mut issues = Vec::new();
        loop {
            let (mut new, done) = job.poll();
            issues.append(&mut new);
            if let Some(done) = done {
                return (issues, done);
            }
            assert!(start.elapsed() < Duration::from_secs(20), "Job hängt");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("csvlint-gui-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn inspect_check_and_report_jobs() {
        let dir = tmp("jobs");
        let input = dir.join("in.csv");
        fs::write(&input, "a;b\n1;2\n3;4;5\n").unwrap();
        let opts = Options::new(&input);

        let (_, done) = wait(&Job::start(Kind::Inspect, opts.clone()));
        let Done::Inspected(info) = done else {
            panic!("{done:?}")
        };
        assert_eq!(info.columns, ["a", "b"]);

        let (issues, done) = wait(&Job::start(Kind::Check, opts.clone()));
        let Done::Checked(outcome) = done else {
            panic!("{done:?}")
        };
        assert_eq!(outcome.summary.invalid, 1);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].line, 3);

        let report = dir.join("bericht.txt");
        let (_, done) = wait(&Job::start(Kind::Report(report.clone()), opts));
        assert!(matches!(done, Done::Reported(_)), "{done:?}");
        let text = fs::read_to_string(&report).unwrap();
        assert!(text.starts_with("Zeile 3 [Fehler]"), "{text}");
        assert!(text.contains("fehlerhaft:      1"), "{text}");
    }

    #[test]
    fn failures_are_reported_as_text() {
        let job = Job::start(Kind::Check, Options::new("gibt-es-nicht.csv"));
        let (_, done) = wait(&job);
        let Done::Failed(msg) = done else {
            panic!("{done:?}")
        };
        assert!(msg.contains("kann nicht geöffnet werden"), "{msg}");
    }
}
