// Oberfläche: Datei wählen, Einstellungen, Befunde, Speichern.
//
// Ablauf wie in der Desktop-Oberfläche: Nach dem Öffnen werden Kodierung,
// Trennzeichen und Spalten erkannt, dann wird geprüft. Jede Änderung einer
// Einstellung bricht den laufenden Auftrag ab und prüft neu.
import { IssueList, Issues, SEVERITIES, contentNodes } from "./issues.js";
import { Cancelled, Jobs } from "./jobs.js";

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
  busy: false,
  /** Nummer des letzten Ablaufs; ältere Abläufe enden ohne Wirkung. */
  run: 0,
};

const jobs = new Jobs(renderFixes);
const list = new IssueList($("#list"), renderDetail);

// ------------------------------------------------------------------- Abläufe

function open(file) {
  state.file = file;
  state.info = null;
  state.textColumn = null;
  state.types = [];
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

function renderDetail(issue) {
  const detail = $("#detail");
  detail.hidden = !issue;
  if (!issue) return;
  const { key, label } = SEVERITIES[issue.severity];
  detail.className = key;
  $("#detail-title").textContent = `Zeile ${issue.line} · ${label}`;
  $("#detail-message").textContent = issue.message;
  $("#detail-content").hidden = !issue.content;
  $("#detail-content").replaceChildren(...contentNodes(issue));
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
