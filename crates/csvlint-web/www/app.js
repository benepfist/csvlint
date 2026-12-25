// Oberfläche: Datei wählen, Einstellungen, Befunde, Speichern.
//
// Ablauf wie in der Desktop-Oberfläche: Nach dem Öffnen werden Kodierung,
// Trennzeichen und Spalten erkannt, dann wird geprüft. Jede Änderung einer
// Einstellung bricht den laufenden Auftrag ab und prüft neu.
import { IssueList, Issues, SEVERITIES, contentNodes } from "./issues.js";
import { Cancelled, Jobs } from "./jobs.js";
import init, { fields, preview_edit as previewEdit } from "./pkg/csvlint_web.js";

const $ = (selector) => document.querySelector(selector);
const form = $("#settings");
const fileInput = $("#file");
const numbers = new Intl.NumberFormat("de-DE");

/** Typen einer Spalte: Wert für die Optionen und Beschriftung. */
const TYPES = [
  ["text", "Text"],
  ["ganzzahl", "Ganzzahl"],
  ["zahl", "Zahl"],
  ["datum", "Datum"],
];

const state = {
  file: null,
  /** Ergebnis von "inspect". */
  info: null,
  /** Ergebnis von "check". */
  outcome: null,
  issues: new Issues(),
  /** Freitext-Spalte (Index ab 0). */
  textColumn: null,
  /** Vorgegebener Typ je Spalte, "" = keiner. */
  types: [],
  /** Manuelle Korrekturen {line, original, text}, nach Zeile sortiert. */
  edits: [],
  /** Ausgewählter Befund. */
  issue: null,
  /** Details als Tabelle statt als Zeile. */
  table: false,
  /** Das WASM-Modul ist auch in der Seite geladen (für Tabelle und Editor). */
  loaded: false,
  busy: false,
  /** Nummer des letzten Ablaufs; ältere Abläufe enden ohne Wirkung. */
  run: 0,
};

const jobs = new Jobs((fixes) => {
  renderFixes(fixes);
  loadModule();
});
const list = new IssueList($("#list"), (issue) => {
  state.issue = issue;
  renderDetail();
});

// ------------------------------------------------------------------- Abläufe

function open(file) {
  state.file = file;
  state.info = null;
  state.textColumn = null;
  state.types = [];
  state.edits = [];
  editor.close();
  $("#file-name").textContent = file.name;
  document.title = `${file.name} – csvlint`;
  $("#welcome").hidden = true;
  $("#results").hidden = false;
  check(true);
}

function options() {
  const data = new FormData(form);
  return {
    delimiter: data.get("delimiter") || null,
    encoding: data.get("encoding") || null,
    outEncoding: data.get("outEncoding") || null,
    hasHeader: data.has("hasHeader"),
    typeCheck: data.has("typeCheck"),
    fixes: data.getAll("fixes"),
    // Spalten über ihre Nummer, damit gleichnamige eindeutig sind
    textColumn: state.textColumn === null ? null : String(state.textColumn + 1),
    columnTypes: state.types.flatMap((type, i) => (type ? [`${i + 1}=${type}`] : [])),
    manualEdits: state.edits,
  };
}

/** Führt `steps` aus und zeigt Fortschritt und Fehler an. */
async function flow(cancelled, steps) {
  const run = ++state.run;
  state.busy = true;
  showProgress("wird geladen", 0);
  render();
  let message = ["Bereit"];
  try {
    message = (await steps()) ?? message;
  } catch (error) {
    if (run !== state.run) return;
    message = [error instanceof Cancelled ? cancelled : `Fehler: ${error.message}`, "error"];
  }
  if (run !== state.run) return;
  state.busy = false;
  showMessage(...message);
  render();
}

/** Prüft die Datei; mit `inspect` werden vorher die Spalten neu erkannt. */
function check(inspect = false) {
  if (!state.file) return;
  state.outcome = null;
  state.issues = new Issues();
  list.reset(state.issues);
  return flow("Prüfung abgebrochen", async () => {
    const { file, issues } = state;
    if (inspect || !state.info) {
      const old = state.info?.columns ?? [];
      state.info = null;
      const info = await jobs.run("inspect", { file, options: options(), onEvent });
      state.info = info;
      if (JSON.stringify(old) !== JSON.stringify(info.columns)) {
        state.textColumn = null;
        state.types = info.columns.map(() => "");
      }
      render();
    }
    state.outcome = await jobs.run("check", {
      file,
      options: options(),
      onEvent: (event) => {
        if (event.type !== "issues") return onEvent(event);
        issues.add(event);
        list.update();
        renderFilters();
      },
    });
  });
}

/** Lauf, der eine Datei erzeugt; `use(result)` liefert den Blob zum Speichern. */
function save(action, suffix, label, use) {
  const { file } = state;
  return flow("Speichern abgebrochen", async () => {
    const issues = new Issues();
    const result = await jobs.run(action, {
      file,
      options: options(),
      clean: true,
      onEvent: (event) => {
        if (event.type === "issues") issues.add(event);
        else onEvent({ ...event, phase: `${label} schreiben` });
      },
    });
    const name = `${file.name.replace(/\.[^.]*$/, "") || "datei"}_${suffix}`;
    download(use(result, issues), name);
    return [`${label} gespeichert: ${name}`, "ok"];
  });
}

/**
 * Zeichen, die in der Ausgabekodierung fehlen, fallen erst beim Schreiben auf.
 * Hat dieser Lauf andere Befunde als die Prüfung, ersetzen sie die Anzeige.
 */
function useCleaned({ out, ...outcome }, issues) {
  if (JSON.stringify(outcome) !== JSON.stringify({ ...state.outcome, out: undefined })) {
    state.outcome = outcome;
    state.issues = issues;
    list.reset(issues);
  }
  return out;
}

function download(blob, name) {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = name;
  link.click();
  // der Browser liest den Blob erst nach dem Klick
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
}

function onEvent(event) {
  if (event.type === "progress") {
    showProgress(event.phase, event.total ? Math.min(1, event.bytes / event.total) : 0);
  }
}

// ------------------------------------------------------------------- Anzeige

function element(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

function showProgress(phase, fraction) {
  $("#phase").textContent = `${phase} … ${Math.floor(fraction * 100)} %`;
  $("#bar").value = fraction;
}

function showMessage(text, kind = "") {
  $("#message").textContent = text;
  $("#message").className = kind;
}

function render() {
  const { file, busy, outcome } = state;
  $("#progress").hidden = !busy;
  if (busy) showMessage("");
  $("#recheck").disabled = !file || busy;
  $("#save-clean").disabled = $("#save-report").disabled = busy || !outcome;
  renderSummary();
  renderColumns();
  renderEdits();
  renderFilters();
}

function renderSummary() {
  const { info, outcome } = state;
  const s = outcome?.summary;
  const verdict = $("#verdict");
  verdict.textContent = !outcome
    ? ""
    : outcome.clean
      ? "Keine Fehler und Warnungen"
      : "Die Datei hat Fehler oder Warnungen";
  verdict.className = outcome?.clean ? "ok" : "error";

  const details = [];
  if (info) {
    const { delimiter, encoding } = options();
    const name = { "\t": "Tab", " ": "Leerzeichen" }[info.delimiter] ?? `'${info.delimiter}'`;
    const bom = info.bom ? " mit BOM" : "";
    details.push(`Kodierung ${info.encoding}${bom}${encoding ? "" : " (erkannt)"}`);
    details.push(`Trennzeichen ${name}${delimiter ? "" : " (erkannt)"}`);
  }
  if (s) {
    details.push(`Zeilenenden ${s.eol}`);
    if (s.emptyLines) {
      const lines = s.emptyLines === 1 ? "leere Zeile" : "leere Zeilen";
      details.push(`${numbers.format(s.emptyLines)} ${lines} übersprungen`);
    }
  }
  $("#details").textContent = details.join(" · ");

  const stats = s
    ? [
        ["Datensätze", s.records, ""],
        ["gültig", s.valid, "ok"],
        ["repariert", s.repaired, s.repaired ? "warning" : ""],
        ["fehlerhaft", s.invalid, s.invalid ? "error" : ""],
        ...(s.typeWarnings ? [["Typ-Warnungen", s.typeWarnings, "warning"]] : []),
      ]
    : [];
  $("#stats").replaceChildren(
    ...stats.map(([label, value, className]) =>
      element(
        "div",
        {},
        element("dt", { textContent: label }),
        element("dd", { textContent: numbers.format(value), className }),
      ),
    ),
  );
}

let shownColumns = "";

function renderColumns() {
  const columns = state.info?.columns;
  // während der Erkennung die bisherigen Spalten stehen lassen
  if (!columns) return;
  const { summary } = state.outcome ?? {};
  const inferred = summary?.typesInferred ? summary.columns.map((c) => c.type) : [];
  // nur bei Änderungen neu aufbauen, damit der Tastaturfokus erhalten bleibt
  const key = JSON.stringify([columns, state.textColumn, state.types, inferred]);
  if (key === shownColumns) return;
  shownColumns = key;
  const focused = document.activeElement?.id;

  $("#columns-hint").textContent = columns.length
    ? "Freitext: nicht maskierte Trennzeichen reparieren. Typ: Werte prüfen."
    : "Die Datei hat keine lesbaren Spalten.";
  $("#columns").replaceChildren(
    ...columns.map((name, i) => {
      const freeText = element("button", {
        id: `free-text-${i}`,
        type: "button",
        textContent: "Freitext",
        ariaPressed: String(state.textColumn === i),
        ariaLabel: `Freitext: ${name}`,
        onclick: () => {
          state.textColumn = state.textColumn === i ? null : i;
          check();
        },
      });
      const auto = inferred[i] && !state.types[i] ? `auto: ${inferred[i]}` : "Typ –";
      const type = element(
        "select",
        {
          id: `type-${i}`,
          ariaLabel: `Typ: ${name}`,
          onchange: () => {
            state.types[i] = type.value;
            check();
          },
        },
        ...[["", auto], ...TYPES].map(([value, label]) => new Option(label, value)),
      );
      type.value = state.types[i];
      const label = element("span", { textContent: name, title: name });
      return element("div", { className: "column" }, label, freeText, type);
    }),
  );
  if (focused) document.getElementById(focused)?.focus();
}

const filters = SEVERITIES.map(({ key }, i) =>
  element("button", {
    type: "button",
    className: key,
    ariaPressed: "true",
    onclick: ({ currentTarget }) => {
      const on = currentTarget.ariaPressed !== "true";
      currentTarget.ariaPressed = String(on);
      list.show(i, on);
      renderFilters();
    },
  }),
);
$("#filters").append(...filters);

function renderFilters() {
  const { counts, length } = state.issues;
  filters.forEach((button, i) => {
    const { label, plural } = SEVERITIES[i];
    button.textContent = `${numbers.format(counts[i])} ${counts[i] === 1 ? label : plural}`;
  });
  const empty = $("#empty");
  empty.hidden = state.busy || !state.outcome || list.visibleCount > 0;
  empty.textContent = length ? "Alle Befunde sind ausgeblendet." : "Keine Befunde.";
}

function renderDetail() {
  const { issue, info } = state;
  const detail = $("#detail");
  detail.hidden = !issue;
  if (!issue) return;
  const { key, label } = SEVERITIES[issue.severity];
  detail.className = key;
  $("#detail-title").textContent = `Zeile ${issue.line} · ${label}`;
  $("#detail-message").textContent = issue.message;

  // Tabelle und Korrektur brauchen Trennzeichen und Spalten
  const editable = Boolean(issue.content && info && state.loaded);
  const table = editable && state.table;
  $("#detail-table").hidden = $("#detail-edit").hidden = !editable;
  $("#detail-table").ariaPressed = String(state.table);
  $("#detail-edit").textContent = state.edits.some((edit) => edit.line === issue.line)
    ? "Korrektur bearbeiten…"
    : "Manuell korrigieren…";
  $("#detail-content").hidden = !issue.content || table;
  $("#detail-content").replaceChildren(...(table ? [] : contentNodes(issue)));
  $("#detail-fields").hidden = !table;
  $("#detail-fields").replaceChildren(...(table ? fieldRows(issue, info) : []));
  detail.scrollTop = 0;
}

/** Felder einer Zeile als Tabellenzeilen; fehlende und überzählige rot. */
function fieldRows({ content, marks }, { delimiter, columns }) {
  const ranges = fields(content, delimiter);
  return Array.from({ length: Math.max(ranges.length, columns.length) }, (_, i) => {
    const extra = columns.length > 0 && i >= columns.length;
    const value = element("td");
    if (i >= ranges.length) {
      value.append(element("span", { className: "blank", textContent: "(fehlt)" }));
    } else {
      const [start, end] = ranges[i];
      if (start === end) {
        value.append(element("span", { className: "blank", textContent: "(leer)" }));
      }
      const inside = marks
        .map(([a, b]) => [Math.max(a, start) - start, Math.min(b, end) - start])
        .filter(([a, b]) => a < b);
      value.append(...contentNodes({ content: content.slice(start, end), marks: inside }));
    }
    const name = columns[i] ?? (extra ? "(überzählig)" : `Spalte ${i + 1}`);
    return element(
      "tr",
      { className: extra || i >= ranges.length ? "wrong" : "" },
      element("th", { className: "number", textContent: i + 1 }),
      element("th", { className: "name", scope: "row", textContent: name, title: name }),
      value,
    );
  });
}

function renderEdits() {
  $("#edits").hidden = state.edits.length === 0;
  $("#edit-list").replaceChildren(
    ...state.edits.map((edit) =>
      element(
        "div",
        {},
        element("button", {
          type: "button",
          textContent: `Zeile ${edit.line}`,
          title: edit.text || "(entfernt)",
          onclick: () => openEditor(edit),
        }),
        element("button", {
          type: "button",
          textContent: "Verwerfen",
          ariaLabel: `Korrektur in Zeile ${edit.line} verwerfen`,
          onclick: () => setEdits(state.edits.filter((other) => other !== edit)),
        }),
      ),
    ),
  );
}

/** Korrekturen zur Auswahl; Namen und Texte kommen aus dem Core. */
function renderFixes(fixes) {
  const box = $("#fixes");
  if (box.querySelector("input")) return;
  box.append(
    ...fixes.map(({ name, label }) =>
      element(
        "label",
        { className: "check" },
        element("input", { type: "checkbox", name: "fixes", value: name }),
        label,
      ),
    ),
  );
}

// ------------------------------------------------------- Manuelle Korrektur

const editor = $("#editor");
const editorText = $("#editor-text");
/** Die Korrektur im Editor: {line, original}; der Text steht im Eingabefeld. */
let editing = null;

function openEditor({ line, original, text }) {
  if (!state.info || !state.loaded) return;
  editing = { line, original };
  $("#editor-title").textContent = `Zeile ${line} manuell korrigieren`;
  $("#editor-discard").hidden = !state.edits.some((edit) => edit.line === line);
  editorText.value = text;
  renderEditor();
  editor.showModal();
  editorText.focus();
}

function renderEditor() {
  const { info } = state;
  const text = editorText.value;
  const { delimiter, columns, encoding } = info;
  const { notes, valid } = previewEdit({ ...editing, text }, delimiter, columns.length, encoding);
  $("#editor-notes").replaceChildren(
    ...notes.map((note) => element("li", { className: note.level, textContent: note.text })),
  );
  $("#editor-fields").replaceChildren(...(text ? fieldRows({ content: text, marks: [] }, info) : []));
  $("#editor-apply").disabled = !valid;
}

function applyEditor() {
  const { line, original } = editing;
  const text = editorText.value;
  const before = state.edits.find((edit) => edit.line === line);
  const others = state.edits.filter((edit) => edit !== before);
  if (text === (before?.text ?? original)) return; // unverändert
  // zurück auf den Ausgangstext heißt: keine Korrektur mehr
  setEdits(text === original ? others : [...others, { line, original, text }]);
}

function setEdits(edits) {
  state.edits = edits.sort((a, b) => a.line - b.line);
  editor.close();
  $("#list").focus();
  // die Kopfzeile kann sich geändert haben: Spalten neu erkennen
  check(true);
}

editorText.addEventListener("input", () => {
  // eingefügte Zeilenumbrüche in der Schreibweise der Befunde
  if (/[\r\n]/.test(editorText.value)) {
    const at = editorText.value.slice(0, editorText.selectionEnd).replace(/\r\n?|\n/g, "⏎").length;
    editorText.value = editorText.value.replace(/\r\n?|\n/g, "⏎");
    editorText.setSelectionRange(at, at);
  }
  renderEditor();
});
editorText.addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.isComposing) return;
  event.preventDefault();
  $("#editor-apply").click();
});
editor.querySelector("form").addEventListener("submit", applyEditor);
$("#editor-reset").addEventListener("click", () => {
  editorText.value = editing.original;
  renderEditor();
  editorText.focus();
});
$("#editor-discard").addEventListener("click", () =>
  setEdits(state.edits.filter((edit) => edit.line !== editing.line)),
);
$("#editor-cancel").addEventListener("click", () => editor.close());
$("#discard-all").addEventListener("click", () => setEdits([]));

/** Lädt das Modul auch in der Seite, nachdem der Worker es geladen hat (Cache). */
async function loadModule() {
  if (state.loaded) return;
  try {
    await init();
    state.loaded = true;
    renderDetail();
  } catch (error) {
    showMessage(`Fehler: ${error.message}`, "error");
  }
}

// ----------------------------------------------------------------- Bedienung

for (const button of document.querySelectorAll("[data-open]")) {
  button.addEventListener("click", () => fileInput.click());
}
fileInput.addEventListener("change", () => {
  const [file] = fileInput.files;
  // zurücksetzen, damit dieselbe Datei erneut gewählt werden kann
  fileInput.value = "";
  if (file) open(file);
});

form.addEventListener("submit", (event) => event.preventDefault());
form.addEventListener("change", ({ target }) => {
  if (target.name === "theme") document.documentElement.dataset.theme = target.value;
  else if (["delimiter", "encoding", "hasHeader"].includes(target.name)) check(true);
  else if (target.name) check();
});

$("#recheck").addEventListener("click", () => check(true));
$("#save-clean").addEventListener("click", () => save("check", "bereinigt.csv", "Bereinigte Datei", useCleaned));
$("#save-report").addEventListener("click", () => save("report", "bericht.txt", "Bericht", (blob) => blob));
$("#cancel").addEventListener("click", () => jobs.cancel());
$("#detail-table").addEventListener("click", () => {
  state.table = !state.table;
  renderDetail();
});
$("#detail-edit").addEventListener("click", () => {
  const { line, content } = state.issue;
  // schon korrigiert: der Befund zeigt den neuen Inhalt, nicht den Ausgangstext
  openEditor(state.edits.find((edit) => edit.line === line) ?? { line, original: content, text: content });
});
$("#detail-close").addEventListener("click", () => {
  list.select(-1);
  $("#list").focus();
});

const hasFiles = (event) => event.dataTransfer?.types.includes("Files");
addEventListener("dragover", (event) => {
  if (!hasFiles(event)) return;
  event.preventDefault();
  document.body.classList.add("dragging");
});
addEventListener("dragleave", (event) => {
  if (!event.relatedTarget) document.body.classList.remove("dragging");
});
addEventListener("drop", (event) => {
  if (!hasFiles(event)) return;
  event.preventDefault();
  document.body.classList.remove("dragging");
  const [file] = event.dataTransfer.files;
  if (file) open(file);
});

// Browser stellen Formulare beim Neuladen evtl. wieder her; die Seite beginnt neu
form.reset();
