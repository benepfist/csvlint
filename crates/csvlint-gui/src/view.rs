//! Hauptfenster: Datei wählen, Einstellungen, Befundliste, Speichern.
//!
//! Ablauf: Nach dem Öffnen einer Datei erkennt ein Hintergrund-Job Kodierung,
//! Trennzeichen und Spalten ([`Kind::Inspect`]), danach wird sofort geprüft
//! ([`Kind::Check`]). Ändert sich eine Einstellung, wird der laufende Job
//! abgebrochen und neu gestartet. Speichern der bereinigten Datei ist ein
//! Prüflauf mit `out`, der Bericht ein eigener Lauf, der die Textausgabe der
//! CLI in eine Datei schreibt.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use csvlint_core::parse::parse;
use csvlint_core::report::{describe_eol, display_delimiter};
use csvlint_core::{FileInfo, Fix, Issue, ManualEdit, Outcome, Phase, Severity};
use gpui::{
    AnyElement, App, Context, Div, Entity, ExternalPaths, Focusable, FontWeight, KeyBinding,
    PathPromptOptions, SharedString, StyledText, Subscription, UniformListScrollHandle, Window,
    WindowAppearance, actions, deferred, div, prelude::*, px, relative, rgb, rgba, uniform_list,
};

use crate::input::LineInput;
use crate::job::{Done, Job, Kind};
use crate::settings::{
    AppearanceChoice, Choice, DelimiterChoice, EncodingChoice, OutEncodingChoice, Settings,
    next_column_type,
};
use crate::theme::{self, *};

/// Wie oft die Oberfläche neue Befunde und den Fortschritt abholt.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Höhe einer Zeile der Befundliste (für die virtualisierte Liste fest).
const ROW_HEIGHT: f32 = 26.;

/// Mindesthöhe der Befundliste (Kopfzeile und gut vier Zeilen).
const MIN_LIST_HEIGHT: f32 = 140.;

/// Höchsthöhe des Detailbereichs; längerer Inhalt wird darin gescrollt.
const MAX_DETAIL_HEIGHT: f32 = 220.;

/// Höchsthöhe der Feldvorschau im Editor.
const MAX_PREVIEW_HEIGHT: f32 = 260.;

/// Tastenkontext des Editors für die manuelle Korrektur.
const EDITOR_CONTEXT: &str = "LineEditor";

actions!(csvlint, [ApplyEdit, CancelEdit]);

/// Tastenbelegung des Editors; einmal beim Start der Anwendung aufrufen.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", ApplyEdit, Some(EDITOR_CONTEXT)),
        KeyBinding::new("escape", CancelEdit, Some(EDITOR_CONTEXT)),
    ]);
}

/// Schweregrade in Anzeigereihenfolge.
const SEVERITIES: [Severity; 3] = [Severity::Error, Severity::Warning, Severity::Info];

fn severity_index(s: Severity) -> usize {
    match s {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    }
}

fn severity_plural(s: Severity) -> &'static str {
    match s {
        Severity::Error => "Fehler",
        Severity::Warning => "Warnungen",
        Severity::Info => "Hinweise",
    }
}

/// Die Meldungen aus dem Core nennen CLI-Optionen; in der GUI heißen die
/// Bedienelemente anders.
fn gui_wording(text: &str) -> String {
    let mut text = text.to_string();
    for fix in Fix::ALL {
        text = text.replace(
            &format!("(Korrektur: --fix {fix})"),
            &format!("(Korrektur: „{}“)", fix_label(fix)),
        );
    }
    text.replace("siehe --text-column", "Freitext-Spalte festlegen")
        .replace("(--out schreibt LF)", "(bereinigte Datei erhält LF)")
        .replace("--out schreibt ohne BOM", "bereinigte Datei ohne BOM")
        .replace(" (--encoding)", "")
}

/// Kurze Beschriftung einer Korrektur für die Seitenleiste.
fn fix_label(fix: Fix) -> &'static str {
    match fix {
        Fix::Trailing => "Leere Felder am Ende entfernen",
        Fix::Quotes => "Anführungszeichen maskieren",
        Fix::Eol => "Zeilenende am Dateiende ergänzen",
        Fix::Header => "Spaltennamen eindeutig machen",
        Fix::Join => "Umgebrochene Zeilen zusammenführen",
        Fix::Cr => "Einzelne CR-Zeichen bereinigen",
        Fix::Unclosed => "Offene Anführungszeichen reparieren",
        Fix::Fill => "Fehlende Felder auffüllen",
    }
}

/// Zeileninhalt eines Befunds, betroffene Stellen hervorgehoben.
fn content_text(issue: &Issue) -> StyledText {
    let style = theme::mark_style(issue.kind.severity());
    StyledText::new(issue.content.clone()).with_highlights(
        issue
            .marks
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| (r.clone(), style)),
    )
}

/// Felder einer Zeile als Tabelle (Nr., Spalte, Wert); markierte Stellen
/// hervorgehoben, fehlende und überzählige Felder rot hinterlegt.
fn fields_table(content: &str, marks: &[Range<usize>], severity: Severity, info: &FileInfo) -> Div {
    let parsed = parse(content.as_bytes(), info.delimiter);
    let columns = &info.columns;
    let style = theme::mark_style(severity);
    let rows = parsed.fields.len().max(columns.len());
    div()
        .flex()
        .flex_col()
        .text_sm()
        .children((0..rows).map(|i| {
            let value: AnyElement = match parsed.fields.get(i) {
                Some(f) if f.start < f.end => {
                    let highlights: Vec<_> = marks
                        .iter()
                        .filter_map(|m| {
                            let (start, end) = (m.start.max(f.start), m.end.min(f.end));
                            (start < end).then(|| (start - f.start..end - f.start, style))
                        })
                        .collect();
                    StyledText::new(content[f.start..f.end].to_string())
                        .with_highlights(highlights)
                        .into_any_element()
                }
                Some(_) => div()
                    .text_color(rgb(c().muted))
                    .child("(leer)")
                    .into_any_element(),
                None => div()
                    .text_color(rgb(c().error))
                    .child("(fehlt)")
                    .into_any_element(),
            };
            let extra = !columns.is_empty() && i >= columns.len();
            let missing = i >= parsed.fields.len();
            let name = columns
                .get(i)
                .cloned()
                .unwrap_or_else(|| "(überzählig)".into());
            div()
                .flex()
                .gap_2()
                .px_1()
                .py(px(2.))
                .border_b_1()
                .border_color(rgb(c().hover))
                .when(extra || missing, |r| r.bg(rgb(c().error_bg)))
                .child(
                    div()
                        .w(px(28.))
                        .flex_none()
                        .text_color(rgb(c().muted))
                        .child((i + 1).to_string()),
                )
                .child(
                    div()
                        .w(px(170.))
                        .flex_none()
                        .truncate()
                        .text_color(rgb(if extra { c().error } else { c().muted }))
                        .child(name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(mono_font())
                        .child(value),
                )
        }))
}

/// Darstellung des Zeileninhalts im Detailbereich.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DetailView {
    /// Zeile wie in der Datei
    Raw,
    /// ein Feld je Zeile mit Spaltenname
    Table,
}

/// Offener Editor für die manuelle Korrektur einer Zeile.
struct Editor {
    line: u64,
    /// Inhalt der Zeile beim Öffnen (Anzahl ersetzter Zeilen, Zurücksetzen).
    original: String,
    input: Entity<LineInput>,
    _changes: Subscription,
}

/// Statuszeile unten im Fenster.
enum Message {
    Success(String),
    Error(String),
}

pub struct CsvLint {
    input: Option<PathBuf>,
    info: Option<FileInfo>,
    settings: Settings,
    job: Option<Job>,
    /// Nach der Erkennung automatisch prüfen.
    check_after_inspect: bool,
    /// Ziel der bereinigten Datei des laufenden Prüflaufs.
    out_path: Option<PathBuf>,
    polling: bool,

    issues: Vec<Issue>,
    counts: [usize; 3],
    /// Anzeige je Schwere ein/aus (Reihenfolge wie [`SEVERITIES`]).
    shown: [bool; 3],
    /// Indizes der angezeigten Befunde in `issues`.
    visible: Vec<usize>,
    selected: Option<usize>,
    outcome: Option<Outcome>,
    message: Option<Message>,
    list_scroll: UniformListScrollHandle,
    window_title: String,
    detail_view: DetailView,
    editor: Option<Editor>,
}

impl CsvLint {
    pub fn new() -> Self {
        Self {
            input: None,
            info: None,
            settings: Settings::default(),
            job: None,
            check_after_inspect: false,
            out_path: None,
            polling: false,
            issues: Vec::new(),
            counts: [0; 3],
            shown: [true; 3],
            visible: Vec::new(),
            selected: None,
            outcome: None,
            message: None,
            list_scroll: UniformListScrollHandle::new(),
            window_title: String::new(),
            detail_view: DetailView::Raw,
            editor: None,
        }
    }

    // ---------------------------------------------------------------- Abläufe

    /// Öffnet eine Datei: Erkennung, danach Prüfung.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.input = Some(path);
        self.info = None;
        self.settings.text_column = None;
        self.settings.column_types.clear();
        self.settings.manual_edits.clear();
        self.editor = None;
        self.clear_results();
        self.message = None;
        self.inspect(cx);
    }

    fn inspect(&mut self, cx: &mut Context<Self>) {
        self.check_after_inspect = true;
        self.start(Kind::Inspect, None, cx);
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        if self.info.is_some() {
            self.start(Kind::Check, None, cx);
        } else {
            // Erkennung lief noch nicht oder schlug fehl: erst erkennen
            self.inspect(cx);
        }
    }

    /// Startet einen Job; ein laufender wird abgebrochen.
    fn start(&mut self, kind: Kind, out: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(input) = &self.input else { return };
        if let Some(job) = self.job.take() {
            job.control.cancel();
        }
        let mut opts = self.settings.options(input);
        opts.out = out.clone();
        if kind == Kind::Check {
            self.clear_results();
        }
        self.out_path = out;
        self.job = Some(Job::start(kind, opts));
        self.ensure_polling(cx);
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.job {
            job.control.cancel();
            self.check_after_inspect = false;
        }
        cx.notify();
    }

    fn ensure_polling(&mut self, cx: &mut Context<Self>) {
        if self.polling {
            return;
        }
        self.polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                let keep = this.update(cx, |this, cx| this.poll(cx)).unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    /// Holt neue Befunde und das Ende des Jobs ab. `false` = nichts mehr zu tun.
    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(job) = &self.job else {
            self.polling = false;
            return false;
        };
        let kind = job.kind.clone();
        let (issues, done) = job.poll();
        if !issues.is_empty() {
            for issue in issues {
                let i = severity_index(issue.kind.severity());
                self.counts[i] += 1;
                if self.shown[i] {
                    self.visible.push(self.issues.len());
                }
                self.issues.push(issue);
            }
        }
        cx.notify();
        let Some(done) = done else { return true };

        self.job = None;
        match done {
            Done::Inspected(info) => {
                let old = self.info.as_ref().map(|i| i.columns.clone());
                self.settings
                    .columns_changed(old.as_deref().unwrap_or(&[]), &info.columns);
                self.info = Some(info);
                if self.check_after_inspect {
                    self.start(Kind::Check, None, cx);
                }
            }
            Done::Checked(outcome) => {
                self.outcome = Some(outcome);
                self.message = self.out_path.take().map(|p| {
                    Message::Success(format!("Bereinigte Datei gespeichert: {}", p.display()))
                });
            }
            Done::Reported(path) => {
                self.message = Some(Message::Success(format!(
                    "Bericht gespeichert: {}",
                    path.display()
                )));
            }
            Done::Cancelled => {
                self.message = Some(Message::Error(match kind {
                    Kind::Report(_) => "Speichern des Berichts abgebrochen".into(),
                    _ if self.out_path.take().is_some() => {
                        "Speichern abgebrochen, es wurde keine Datei geschrieben".into()
                    }
                    _ => "Prüfung abgebrochen".into(),
                }));
            }
            Done::Failed(err) => {
                self.out_path = None;
                self.message = Some(Message::Error(err));
            }
        }
        let keep = self.job.is_some();
        self.polling = keep;
        keep
    }

    fn clear_results(&mut self) {
        self.issues.clear();
        self.visible.clear();
        self.counts = [0; 3];
        self.selected = None;
        self.outcome = None;
        self.list_scroll = UniformListScrollHandle::new();
    }

    fn toggle_severity(&mut self, i: usize, cx: &mut Context<Self>) {
        self.shown[i] = !self.shown[i];
        self.visible = (0..self.issues.len())
            .filter(|&ix| self.shown[severity_index(self.issues[ix].kind.severity())])
            .collect();
        cx.notify();
    }

    fn prompt_open(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Öffnen".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| this.open(path, cx)).ok();
            }
        })
        .detach();
    }

    /// Fragt nach dem Ziel und startet `make(Pfad)`.
    fn prompt_save(
        &mut self,
        suffix: &str,
        extension: &str,
        make: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = &self.input else { return };
        let dir = input.parent().unwrap_or(Path::new(".")).to_path_buf();
        let stem = input
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "datei".into());
        let name = format!("{stem}_{suffix}.{extension}");
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                this.update(cx, |this, cx| make(this, path, cx)).ok();
            }
        })
        .detach();
    }

    fn save_cleaned(&mut self, cx: &mut Context<Self>) {
        self.prompt_save(
            "bereinigt",
            "csv",
            |this, path, cx| this.start(Kind::Check, Some(path), cx),
            cx,
        );
    }

    fn save_report(&mut self, cx: &mut Context<Self>) {
        self.prompt_save(
            "bericht",
            "txt",
            |this, path, cx| this.start(Kind::Report(path), None, cx),
            cx,
        );
    }

    // ------------------------------------------------------ Manuelle Korrektur

    /// Öffnet den Editor für die Zeile des Befunds `ix`.
    fn open_editor(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(issue) = self.issues.get(ix) else {
            return;
        };
        let line = issue.line;
        let original = issue.content.clone();
        let text = self
            .settings
            .manual_edits
            .iter()
            .find(|e| e.line == line)
            .map_or_else(|| original.clone(), |e| e.text.clone());
        let input = cx.new(|cx| LineInput::new(text, "(leer – die Zeile wird entfernt)", cx));
        let changes = cx.observe(&input, |_, _, cx| cx.notify());
        window.focus(&input.focus_handle(cx), cx);
        self.editor = Some(Editor {
            line,
            original,
            input,
            _changes: changes,
        });
        cx.notify();
    }

    fn close_editor(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        cx.notify();
    }

    /// Korrektur mit dem Text des Editors; `None` ohne offenen Editor.
    fn editor_edit(&self, cx: &App) -> Option<ManualEdit> {
        let ed = self.editor.as_ref()?;
        let text = ed.input.read(cx).text().to_string();
        Some(
            match self
                .settings
                .manual_edits
                .iter()
                .find(|e| e.line == ed.line)
            {
                // erneut bearbeitet: ersetzt dieselben Zeilen wie zuvor
                Some(e) => ManualEdit { text, ..e.clone() },
                None => ManualEdit::new(ed.line, &ed.original, text),
            },
        )
    }

    /// Übernimmt die Korrektur und prüft neu.
    fn apply_editor(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.editor_edit(cx) else {
            return;
        };
        let encoding = self.info.as_ref().map_or("UTF-8", |i| i.encoding);
        if !edit.unencodable(encoding).is_empty() {
            return; // Hinweis steht im Editor
        }
        let ed = self.editor.take().expect("Editor offen");
        let existing = self
            .settings
            .manual_edits
            .iter()
            .position(|e| e.line == edit.line);
        match existing {
            Some(i) => self.settings.manual_edits[i] = edit,
            // unverändert: nichts zu tun
            None if edit.text == ed.original => {
                cx.notify();
                return;
            }
            None => self.settings.manual_edits.push(edit),
        }
        self.settings.manual_edits.sort_by_key(|e| e.line);
        // Die Kopfzeile kann sich geändert haben: Spalten neu lesen
        self.inspect(cx);
    }

    /// Verwirft die Korrektur einer Zeile (`None` = alle) und prüft neu.
    fn discard_edits(&mut self, line: Option<u64>, cx: &mut Context<Self>) {
        self.editor = None;
        self.settings
            .manual_edits
            .retain(|e| line.is_some_and(|l| l != e.line));
        self.inspect(cx);
    }

    // ------------------------------------------------------------- Darstellung

    fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn update_title(&mut self, window: &mut Window) {
        let title = match &self.input {
            Some(p) => format!(
                "{} – csvlint",
                p.file_name().unwrap_or_default().to_string_lossy()
            ),
            None => "csvlint".to_string(),
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
    }

    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_file = self.input.is_some();
        let can_save = has_file && self.info.is_some() && !self.busy();
        let file_label: SharedString = match &self.input {
            Some(p) => p.display().to_string().into(),
            None => "Keine Datei geöffnet".into(),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .bg(rgb(c().panel))
            .border_b_1()
            .border_color(rgb(c().border))
            .child(
                primary_button("open", "Datei öffnen…", true)
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_open(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(rgb(if has_file { c().text } else { c().muted }))
                    .child(file_label),
            )
            .child(
                button("check", "Erneut prüfen", has_file && !self.busy())
                    .when(has_file && !self.busy(), |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.check(cx)))
                    }),
            )
            .child(
                button("save-out", "Bereinigte Datei speichern…", can_save).when(can_save, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| this.save_cleaned(cx)))
                }),
            )
            .child(
                button("save-report", "Bericht speichern…", can_save).when(can_save, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| this.save_report(cx)))
                }),
            )
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.settings.clone();
        div()
            .id("sidebar")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(300.))
            .h_full()
            .gap_4()
            .p_3()
            .overflow_y_scroll()
            .bg(rgb(c().panel))
            .border_r_1()
            .border_color(rgb(c().border))
            .child(self.choice_group(
                "Trennzeichen",
                "delimiter",
                s.delimiter,
                |this, v, cx| {
                    this.settings.delimiter = v;
                    this.inspect(cx);
                },
                cx,
            ))
            .child(self.choice_group(
                "Kodierung der Datei",
                "encoding",
                s.encoding,
                |this, v, cx| {
                    this.settings.encoding = v;
                    this.inspect(cx);
                },
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(theme::section_title("Prüfung"))
                    .child(
                        checkbox("has-header", "Erste Zeile ist Kopfzeile", s.has_header).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.settings.has_header = !this.settings.has_header;
                                this.inspect(cx);
                            }),
                        ),
                    )
                    .child(
                        checkbox(
                            "type-check",
                            "Spaltentypen erkennen und prüfen",
                            s.type_check,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.type_check = !this.settings.type_check;
                            this.check(cx);
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(theme::section_title("Automatische Korrekturen"))
                    .children(Fix::ALL.into_iter().map(|fix| {
                        checkbox(("fix", fix as usize), fix_label(fix), s.fixes.contains(fix))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let on = !this.settings.fixes.contains(fix);
                                this.settings.fixes.set(fix, on);
                                this.check(cx);
                            }))
                    })),
            )
            .when(!s.manual_edits.is_empty(), |d| {
                let lines: Vec<String> =
                    s.manual_edits.iter().map(|e| e.line.to_string()).collect();
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(theme::section_title("Manuelle Korrekturen"))
                        .child(div().text_sm().child(format!(
                            "{} {}: {}",
                            lines.len(),
                            if lines.len() == 1 { "Zeile" } else { "Zeilen" },
                            lines.join(", ")
                        )))
                        .child(
                            button("discard-edits", "Alle verwerfen", true)
                                .text_xs()
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.discard_edits(None, cx)),
                                ),
                        ),
                )
            })
            .child(self.render_columns(cx))
            .child(self.choice_group(
                "Darstellung",
                "appearance",
                s.appearance,
                |this, v: AppearanceChoice, cx| {
                    this.settings.appearance = v;
                    cx.notify();
                },
                cx,
            ))
            .child(self.choice_group(
                "Kodierung der bereinigten Datei",
                "out-encoding",
                s.out_encoding,
                |this, v: OutEncodingChoice, cx| {
                    this.settings.out_encoding = v;
                    cx.notify();
                },
                cx,
            ))
    }

    /// Umschaltgruppe für eine Auswahl.
    fn choice_group<C: Choice>(
        &self,
        title: &'static str,
        id: &'static str,
        current: C,
        on_change: impl Fn(&mut Self, C, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(theme::section_title(title))
            .child(
                theme::segmented().children(C::ALL.iter().enumerate().map(|(i, &value)| {
                    let on_change = on_change.clone();
                    segment((id, i), value.label(), value == current).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if value != current {
                                on_change(this, value, cx);
                            }
                        },
                    ))
                })),
            )
    }

    fn render_columns(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let columns = self
            .info
            .as_ref()
            .map(|i| i.columns.clone())
            .unwrap_or_default();
        let inferred = self
            .outcome
            .as_ref()
            .filter(|o| o.info.types_inferred)
            .map(|o| &o.summary.columns);
        let rows: Vec<AnyElement> = columns
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let is_text = self.settings.text_column == Some(i);
                let given = self.settings.column_types.get(i).copied().flatten();
                let type_label: SharedString = match (given, inferred.and_then(|c| c.get(i))) {
                    (Some(ty), _) => ty.to_string().into(),
                    (None, Some(c)) => format!("auto: {}", c.ty).into(),
                    (None, None) => "Typ –".into(),
                };
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(name.clone()),
                    )
                    .child(
                        segment(("free-text", i), "Freitext", is_text)
                            .text_xs()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(if is_text { c().accent } else { c().border }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings.text_column = (!is_text).then_some(i);
                                this.check(cx);
                            })),
                    )
                    .child(
                        div()
                            .id(("column-type", i))
                            .w(px(104.))
                            .truncate()
                            .flex_none()
                            .px_2()
                            .py(px(2.))
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(c().border))
                            .text_xs()
                            .text_color(rgb(if given.is_some() { c().text } else { c().muted }))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(c().hover)))
                            .child(type_label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(ty) = this.settings.column_types.get_mut(i) {
                                    *ty = next_column_type(*ty);
                                    this.check(cx);
                                }
                            })),
                    )
                    .into_any_element()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(theme::section_title("Spalten"))
            .when(rows.is_empty(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(rgb(c().muted))
                        .child("Nach dem Öffnen einer Datei stehen hier ihre Spalten."),
                )
            })
            .when(!rows.is_empty(), |d| {
                d.child(div().text_xs().text_color(rgb(c().muted)).child(
                    "Freitext: nicht maskierte Trennzeichen reparieren. Typ: klicken zum Vorgeben.",
                ))
                .children(rows)
            })
    }

    fn render_summary(&self) -> impl IntoElement {
        let mut details: Vec<String> = Vec::new();
        if let Some(info) = &self.info {
            let enc_auto = self.settings.encoding == EncodingChoice::Auto;
            let delim_auto = self.settings.delimiter == DelimiterChoice::Auto;
            details.push(format!(
                "Kodierung {}{}{}",
                info.encoding,
                if info.bom { " mit BOM" } else { "" },
                if enc_auto { " (erkannt)" } else { "" }
            ));
            details.push(format!(
                "Trennzeichen {}{}",
                display_delimiter(info.delimiter),
                if delim_auto { " (erkannt)" } else { "" }
            ));
        }
        if let Some(o) = &self.outcome {
            details.push(format!("Zeilenenden {}", describe_eol(&o.summary.eol)));
            if o.summary.empty_lines > 0 {
                details.push(match o.summary.empty_lines {
                    1 => "1 leere Zeile übersprungen".to_string(),
                    n => format!("{n} leere Zeilen übersprungen"),
                });
            }
        }

        let stats = self.outcome.as_ref().map(|o| {
            let s = &o.summary;
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(theme::stat("Datensätze", s.records, c().text))
                .child(theme::stat("gültig", s.valid, c().ok))
                .child(theme::stat(
                    "repariert",
                    s.repaired,
                    if s.repaired > 0 {
                        c().warning
                    } else {
                        c().muted
                    },
                ))
                .child(theme::stat(
                    "fehlerhaft",
                    s.invalid,
                    if s.invalid > 0 { c().error } else { c().muted },
                ))
                .child(theme::stat(
                    "Typ-Warnungen",
                    s.type_warnings,
                    if s.type_warnings > 0 {
                        c().warning
                    } else {
                        c().muted
                    },
                ))
        });

        let verdict = self.outcome.as_ref().map(|o| {
            let (text, fg, bg) = if o.is_clean() {
                ("Keine Fehler und Warnungen", c().ok, c().ok_bg)
            } else {
                (
                    "Die Datei hat Fehler oder Warnungen",
                    c().error,
                    c().error_bg,
                )
            };
            div()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(rgb(bg))
                .text_color(rgb(fg))
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        });

        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .p_3()
            .border_b_1()
            .border_color(rgb(c().border))
            .child(
                div().flex().items_center().gap_3().children(verdict).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(rgb(c().muted))
                        .child(details.join("  ·  ")),
                ),
            )
            .children(stats)
    }

    fn render_filters(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .children(SEVERITIES.iter().enumerate().map(|(i, &sev)| {
                let (fg, bg) = severity_colors(sev);
                let on = self.shown[i];
                div()
                    .id(("filter", i))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py(px(2.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if on { fg } else { c().border }))
                    .bg(rgb(if on { bg } else { c().panel }))
                    .text_color(rgb(if on { fg } else { c().muted }))
                    .text_sm()
                    .cursor_pointer()
                    .child(format!("{} {}", self.counts[i], severity_plural(sev)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_severity(i, cx)))
            }))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(c().muted))
                    .child("Klicken blendet ein/aus"),
            )
    }

    fn render_issue_rows(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        range
            .filter_map(|row| {
                let ix = *self.visible.get(row)?;
                let issue = &self.issues[ix];
                let sev = issue.kind.severity();
                let (fg, bg) = severity_colors(sev);
                let selected = self.selected == Some(ix);
                Some(
                    div()
                        .id(("issue", ix))
                        .flex()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .h(px(ROW_HEIGHT))
                        .px_3()
                        .text_sm()
                        .border_b_1()
                        .border_color(rgb(c().hover))
                        .cursor_pointer()
                        .when(selected, |r| r.bg(rgb(c().selected)))
                        .when(!selected, |r| r.hover(|s| s.bg(rgb(c().hover))))
                        .child(
                            div()
                                .w(px(64.))
                                .flex_none()
                                .text_right()
                                .font_family(mono_font())
                                .text_color(rgb(c().muted))
                                .child(issue.line.to_string()),
                        )
                        .child(
                            div()
                                .w(px(70.))
                                .flex_none()
                                .flex()
                                .justify_center()
                                .rounded(px(3.))
                                .bg(rgb(bg))
                                .text_color(rgb(fg))
                                .text_xs()
                                .child(sev.to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(gui_wording(&issue.kind.to_string())),
                        )
                        .child(
                            div()
                                .w(relative(0.35))
                                .flex_none()
                                .truncate()
                                .font_family(mono_font())
                                .text_color(rgb(c().muted))
                                .child(content_text(issue)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected = Some(ix);
                            cx.notify();
                        }))
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn render_issues(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let header = div()
            .flex()
            .flex_none()
            .gap_2()
            .px_3()
            .py_1()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(c().muted))
            .border_b_1()
            .border_color(rgb(c().border))
            .child(div().w(px(64.)).flex_none().text_right().child("Zeile"))
            .child(
                div()
                    .w(px(70.))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child("Schwere"),
            )
            .child(div().flex_1().child("Meldung"))
            .child(div().w(relative(0.35)).flex_none().child("Inhalt"));

        let body: AnyElement = if self.visible.is_empty() {
            let text = if self.busy() {
                ""
            } else if self.outcome.is_some() && self.issues.is_empty() {
                "Keine Befunde."
            } else if self.outcome.is_some() {
                "Alle Befunde sind ausgeblendet."
            } else {
                ""
            };
            div()
                .flex_1()
                .flex()
                .justify_center()
                .pt_8()
                .text_color(rgb(c().muted))
                .child(text)
                .into_any_element()
        } else {
            uniform_list(
                "issues",
                self.visible.len(),
                cx.processor(|this, range: Range<usize>, _window, cx| {
                    this.render_issue_rows(range, cx)
                }),
            )
            .track_scroll(&self.list_scroll)
            .flex_1()
            .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            // auch bei geöffnetem Detailbereich bleiben einige Zeilen sichtbar
            .min_h(px(MIN_LIST_HEIGHT))
            .mx_3()
            .rounded_md()
            .border_1()
            .border_color(rgb(c().border))
            .bg(rgb(c().panel))
            .overflow_hidden()
            .child(header)
            .child(body)
    }

    /// Details zum ausgewählten Befund. Die Höhe ist begrenzt, langer Inhalt
    /// wird gescrollt – sonst verdrängt er die Befundliste.
    fn render_detail(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let ix = self.selected?;
        let issue = self.issues.get(ix)?;
        let severity = issue.kind.severity();
        let (fg, _) = severity_colors(severity);
        let has_content = !issue.content.is_empty();
        // Tabelle und Korrektur brauchen Trennzeichen und Spalten
        let info = self.info.as_ref().filter(|_| has_content);
        let table = info.is_some() && self.detail_view == DetailView::Table;
        let edited = self
            .settings
            .manual_edits
            .iter()
            .any(|e| e.line == issue.line);

        let title = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .pt_2()
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(fg))
                    .child(format!("Zeile {} · {}", issue.line, severity)),
            )
            .when(info.is_some(), |t| {
                t.child(
                    segmented()
                        .text_xs()
                        .child(segment("detail-raw", "Zeile", !table).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.detail_view = DetailView::Raw;
                                cx.notify();
                            },
                        )))
                        .child(
                            segment("detail-table", "Tabelle", table).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.detail_view = DetailView::Table;
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .child(
                    button(
                        "fix-manual",
                        if edited {
                            "Korrektur bearbeiten…"
                        } else {
                            "Manuell korrigieren…"
                        },
                        true,
                    )
                    .text_xs()
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_editor(ix, window, cx)),
                    ),
                )
            })
            .child(
                button("close-detail", "Schließen", true)
                    .text_xs()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selected = None;
                        cx.notify();
                    })),
            );
        let content: Option<AnyElement> = match info {
            Some(info) if table => {
                Some(fields_table(&issue.content, &issue.marks, severity, info).into_any_element())
            }
            _ if has_content => Some(
                div()
                    .p_2()
                    .rounded(px(3.))
                    .bg(rgb(c().bg))
                    .font_family(mono_font())
                    .child(content_text(issue))
                    .into_any_element(),
            ),
            _ => None,
        };
        let body = div()
            // eigene ID je Befund: Scrollposition beginnt bei jedem Befund oben
            .id(("detail-body", ix))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .px_3()
            .pb_3()
            .overflow_y_scroll()
            .child(gui_wording(&issue.kind.to_string()))
            .children(content);
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .max_h(px(MAX_DETAIL_HEIGHT))
                .gap_1()
                .mx_3()
                .mt_2()
                .rounded_md()
                .border_1()
                .border_color(rgb(c().border))
                .bg(rgb(c().panel))
                .text_sm()
                .overflow_hidden()
                .child(title)
                .child(body),
        )
    }

    /// Editor für die manuelle Korrektur, über dem Fenster.
    fn render_editor(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let ed = self.editor.as_ref()?;
        let info = self.info.as_ref()?;
        let edit = self.editor_edit(cx)?;
        let text = edit.text.as_str();
        let existing = self.settings.manual_edits.iter().any(|e| e.line == ed.line);

        // Prüfung des neuen Inhalts, während getippt wird
        let mut notes: Vec<(u32, String)> = Vec::new();
        let unencodable = edit.unencodable(info.encoding);
        if text.is_empty() {
            notes.push((c().muted, "Leerer Inhalt: Die Zeile wird entfernt.".into()));
        } else {
            let parsed = parse(text.as_bytes(), info.delimiter);
            let found = parsed.fields.len();
            let expected = info.columns.len();
            if !parsed.complete {
                notes.push((c().error, "Anführungszeichen wird nicht geschlossen".into()));
            } else if expected > 0 && found != expected {
                notes.push((c().error, format!("{found} Felder, erwartet {expected}")));
            } else {
                notes.push((c().ok, format!("{found} Felder")));
            }
            for &field in &parsed.quote_errors {
                notes.push((
                    c().error,
                    format!(
                        "Anführungszeichen in Feld {} nicht korrekt maskiert",
                        field + 1
                    ),
                ));
            }
        }
        if !unencodable.is_empty() {
            let chars: String = unencodable.iter().collect();
            notes.push((
                c().error,
                format!("Zeichen in {} nicht darstellbar: {chars}", info.encoding),
            ));
        }
        if text.contains('\u{FFFD}') {
            notes.push((
                c().warning,
                "Enthält � (ungültige Zeichen aus der Datei) – bitte durch das richtige Zeichen ersetzen"
                    .into(),
            ));
        }
        let can_apply = unencodable.is_empty();

        let dialog = div()
            .id("editor")
            .key_context(EDITOR_CONTEXT)
            .on_action(cx.listener(|this, _: &ApplyEdit, _, cx| this.apply_editor(cx)))
            .on_action(cx.listener(|this, _: &CancelEdit, _, cx| this.close_editor(cx)))
            .flex()
            .flex_col()
            .gap_2()
            .w(relative(0.85))
            .max_w(px(1100.))
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(rgb(c().border))
            .bg(rgb(c().panel))
            .text_sm()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Zeile {} manuell korrigieren", ed.line)),
            )
            .child(div().text_color(rgb(c().muted)).child(
                "⏎ steht für einen Zeilenumbruch im Feld. Enter übernimmt, Esc bricht ab. \
                 Die Korrektur gilt für die Prüfung und die bereinigte Datei; die \
                 Originaldatei bleibt unverändert.",
            ))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(c().accent))
                    .bg(rgb(c().panel))
                    .font_family(mono_font())
                    .overflow_hidden()
                    .child(ed.input.clone()),
            )
            .children(
                notes
                    .into_iter()
                    .map(|(color, note)| div().text_color(rgb(color)).child(note)),
            )
            .child(
                div()
                    .id("editor-preview")
                    .max_h(px(MAX_PREVIEW_HEIGHT))
                    .overflow_y_scroll()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(c().border))
                    .when(!text.is_empty(), |d| {
                        d.child(fields_table(text, &[], Severity::Error, info))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .child(
                        button("editor-reset", "Ausgangstext", true).on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(ed) = &this.editor {
                                    let original = ed.original.clone();
                                    ed.input.update(cx, |i, cx| i.set_text(original, cx));
                                }
                            },
                        )),
                    )
                    .when(existing, |d| {
                        let line = ed.line;
                        d.child(
                            button("editor-discard", "Korrektur verwerfen", true).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.discard_edits(Some(line), cx)
                                }),
                            ),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        button("editor-cancel", "Abbrechen", true)
                            .on_click(cx.listener(|this, _, _, cx| this.close_editor(cx))),
                    )
                    .child(
                        primary_button("editor-apply", "Übernehmen und neu prüfen", can_apply)
                            .when(can_apply, |b| {
                                b.on_click(cx.listener(|this, _, _, cx| this.apply_editor(cx)))
                            }),
                    ),
            );

        Some(deferred(
            div()
                .id("editor-overlay")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(c().overlay))
                .occlude()
                .child(dialog),
        ))
    }

    fn render_status(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .h(px(36.))
            .px_3()
            .mt_2()
            .bg(rgb(c().panel))
            .border_t_1()
            .border_color(rgb(c().border))
            .text_sm();

        if let Some(job) = &self.job {
            let p = job.control.progress();
            let label = match (&job.kind, p.phase) {
                (Kind::Report(_), _) => "Bericht schreiben".to_string(),
                (Kind::Check, Phase::Validating) if self.out_path.is_some() => {
                    "Bereinigte Datei schreiben".to_string()
                }
                (_, phase) => phase.to_string(),
            };
            let fraction = p.fraction();
            return bar
                .child(format!("{label} … {:.0} %", fraction * 100.0))
                .child(
                    div()
                        .flex_1()
                        .h(px(6.))
                        .rounded_full()
                        .bg(rgb(c().hover))
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction))
                                .rounded_full()
                                .bg(rgb(c().accent)),
                        ),
                )
                .child(
                    button("cancel", "Abbrechen", true)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                )
                .into_any_element();
        }

        match &self.message {
            Some(Message::Success(text)) => bar
                .text_color(rgb(c().ok))
                .child(div().truncate().child(text.clone()))
                .into_any_element(),
            Some(Message::Error(text)) => bar
                .text_color(rgb(c().error))
                .child(div().truncate().child(text.clone()))
                .into_any_element(),
            None => bar
                .text_color(rgb(c().muted))
                .child("Bereit")
                .into_any_element(),
        }
    }

    fn render_welcome(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .m_3()
            .rounded_lg()
            .border_2()
            .border_dashed()
            .border_color(rgb(c().border))
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("CSV-Datei hierher ziehen"),
            )
            .child(div().text_color(rgb(c().muted)).child("oder"))
            .child(
                primary_button("open-welcome", "Datei öffnen…", true)
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_open(cx))),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(c().muted))
                    .child("Kodierung, Trennzeichen und Zeilenenden werden automatisch erkannt."),
            )
    }
}

impl Render for CsvLint {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_title(window);
        // Farben vor allem anderen festlegen: alle Elemente lesen `theme::c()`
        let system_dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        theme::set_dark(self.settings.appearance.is_dark(system_dark));

        let main: AnyElement = if self.input.is_none() {
            self.render_welcome(cx).into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(self.render_summary())
                .child(self.render_filters(cx))
                .child(self.render_issues(cx))
                .children(self.render_detail(cx))
                .into_any_element()
        };

        div()
            .id("root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(c().bg))
            .text_color(rgb(c().text))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    this.open(path.clone(), cx);
                }
            }))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(rgb(c().selected)))
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_sidebar(cx))
                    .child(main),
            )
            .child(self.render_status(cx))
            .children(self.render_editor(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use csvlint_core::IssueKind;
    use csvlint_core::validator::FileBom;

    /// Schlägt fehl, wenn sich die Texte im Core ändern und die Ersetzung
    /// nicht mehr greift.
    #[test]
    fn gui_wording_removes_cli_options() {
        let kinds = [
            IssueKind::FieldCount {
                expected: 2,
                found: 3,
            },
            IssueKind::LineEndings {
                crlf: 1,
                cr: 0,
                total: 1,
            },
            IssueKind::FileBom(FileBom {
                bom: "UTF-8",
                read_as: None,
            }),
            IssueKind::FileBom(FileBom {
                bom: "UTF-16LE",
                read_as: Some("UTF-8"),
            }),
            IssueKind::FinalLineBreak { added: false },
            IssueKind::LoneCr { fixed: false },
            IssueKind::UnclosedQuote,
            IssueKind::FieldCount {
                expected: 3,
                found: 2,
            },
            IssueKind::ColumnName {
                column: 1,
                name: String::new(),
                problem: csvlint_core::fix::NameProblem::Empty,
                renamed: None,
            },
        ];
        for kind in kinds {
            let text = gui_wording(&kind.to_string());
            assert!(!text.contains("--"), "{text}");
        }
    }
}
