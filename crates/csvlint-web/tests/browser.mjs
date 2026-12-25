// Vergleicht die Webseite im Browser mit der Kommandozeile:
//   node crates/csvlint-web/build.mjs
//   node crates/csvlint-web/tests/browser.mjs [chrome|firefox]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { Issues } from "../www/issues.js";
import { cli, root, withPage } from "./harness.mjs";

const example = join(root, "examples", "beispiel.csv");

// größer als mehrere Leseblöcke (1 MB), mit Mehrbyte-Zeichen an den Grenzen
let large = "id;Name;Wert\r\n";
for (let i = 0; large.length < 2_500_000; i++) {
  large += i % 500 ? `${i};Grüße 🦀 aus Köln;${i},5\r\n` : `${i};zu;viele;Felder\r\n`;
}

const cases = [
  { name: "Beispiel", data: readFileSync(example) },
  {
    name: "Beispiel mit Spalten",
    data: readFileSync(example),
    args: ["-t", "Beschreibung", "-c", "Betrag=zahl,Datum=datum"],
    options: { textColumn: "Beschreibung", columnTypes: ["Betrag=zahl", "Datum=datum"] },
  },
  {
    name: "alle Korrekturen",
    data: readFileSync(example),
    args: ["--fix", "all", "--type-check"],
    options: { fixes: ["all"], typeCheck: true },
  },
  { name: "UTF-8 mit BOM", data: Buffer.from("\ufeffa,b\nä,1\nö,2,3\n") },
  { name: "Windows-1252", data: Buffer.from("a;b\r\nMüller;1\r\nx;y;z", "latin1") },
  {
    name: "ANSI nach UTF-8",
    data: Buffer.from("a;b\r\nMüller;1\r\n", "latin1"),
    args: ["--out-encoding", "utf8"],
    options: { outEncoding: "utf8" },
  },
  { name: "UTF-16", data: Buffer.from("\ufeffa;b\r\nä;1\r\nx;y;z\r\n", "utf16le") },
  {
    name: "Vorgaben, ohne Kopfzeile",
    data: Buffer.from("1|2\n3|4|5\n"),
    args: ["-d", "|", "-e", "latin1", "--no-header"],
    options: { delimiter: "|", encoding: "latin1", hasHeader: false },
  },
  { name: "leere Datei", data: Buffer.alloc(0) },
  {
    name: "große Datei",
    data: Buffer.from(large),
    args: ["--type-check"],
    options: { typeCheck: true },
  },
  {
    name: "unbekannte Spalte",
    data: Buffer.from("a;b\n1;2\n"),
    args: ["-t", "fehlt"],
    options: { textColumn: "fehlt" },
  },
];

/** Läuft in der Seite: ein Auftrag im Worker, Blobs als Base64, Befunde gepackt. */
async function runJob(path, action, options, clean) {
  const file = new File([await (await fetch(path)).blob()], "test.csv");
  const worker = new Worker("worker.js", { type: "module" });
  const base64 = async (blob) => {
    let text = "";
    for (const byte of new Uint8Array(await blob.arrayBuffer())) text += String.fromCharCode(byte);
    return btoa(text);
  };
  try {
    return await new Promise((resolve, reject) => {
      const batches = [];
      let progress = 0;
      worker.onerror = (e) => reject(new Error(e.message));
      worker.onmessage = async ({ data }) => {
        if (data.type === "issues") batches.push({ text: data.text, data: [...data.data] });
        else if (data.type === "progress") progress++;
        else if (data.type === "ready") return;
        else if (data.type === "failed") resolve({ error: data.message });
        else if (data.result instanceof Blob) resolve({ text: await base64(data.result) });
        else {
          const { out, ...result } = data.result;
          resolve({ ...result, batches, progress, out: out && (await base64(out)) });
        }
      };
      worker.postMessage({ id: 1, action, file, options, clean });
    });
  } finally {
    worker.terminate();
  }
}

/** Entpackt die Befunde wie die Seite. */
function unpack({ batches }) {
  const issues = new Issues();
  for (const { text, data } of batches) issues.add({ text, data: Float64Array.from(data) });
  return Array.from({ length: issues.length }, (_, i) => issues.get(i));
}

const dir = mkdtempSync(join(tmpdir(), "csvlint-web-test-"));
const bytes = (base64) => Buffer.from(base64, "base64");
const files = new Map(cases.map((c, i) => [`/test/${i}.csv`, c.data]));

try {
  await withPage(files, async (page) => {
    for (const [i, { name, data, args = [], options = {} }] of cases.entries()) {
      const input = join(dir, `${i}.csv`);
      const out = join(dir, `${i}-out.csv`);
      writeFileSync(input, data);
      const native = spawnSync(cli, [input, "--out", out, ...args], { maxBuffer: 1 << 28 });
      const [report, check] = await Promise.all([
        page.run(runJob, `/test/${i}.csv`, "report", options),
        page.run(runJob, `/test/${i}.csv`, "check", options, true),
      ]);
      if (native.status === 2) {
        const expected = native.stderr.toString().trim().replace(/^Fehler: /, "");
        assert.equal(report.error, expected, name);
        assert.equal(check.error, expected, name);
        assert.ok(!existsSync(out), name);
      } else {
        assert.ok(!report.error && !check.error, `${name}: ${report.error ?? check.error}`);
        assert.equal(bytes(report.text).toString(), native.stdout.toString(), name);
        assert.ok(bytes(check.out).equals(readFileSync(out)), `${name}: bereinigte Datei`);
        assert.equal(check.clean, native.status === 0, name);
        // Zeile und Inhalt wie im Bericht; die Meldung ist für Oberflächen umformuliert
        const labels = ["Fehler", "Warnung", "Hinweis"];
        const found = native.stdout.toString().match(/^Zeile \d+ \[.*$/gm) ?? [];
        const issues = unpack(check);
        assert.equal(issues.length, found.length, `${name}: Anzahl Befunde`);
        issues.forEach(({ line, severity, message, content }, n) => {
          assert.ok(found[n].startsWith(`Zeile ${line} [${labels[severity]}]: `), found[n]);
          assert.ok(found[n].endsWith(content ? ` | ${content}` : ""), found[n]);
          assert.ok(message && !message.includes("--"), message);
        });
      }
      console.log(`ok  ${name}`);
    }

    // Vorschau; Markierungen passen zu JavaScript-Zeichenketten
    const info = await page.run(runJob, "/test/0.csv", "inspect", {});
    assert.deepEqual(info.columns, ["id", "Beschreibung", "Betrag", "Datum"]);
    const typed = await page.run(runJob, "/test/1.csv", "check", cases[1].options, false);
    assert.equal(typed.out, null);
    const date = unpack(typed).find((issue) => issue.message.startsWith("'gestern'"));
    assert.deepEqual(date.marks.map(([a, b]) => date.content.slice(a, b)), ["gestern"]);
    console.log("ok  Vorschau und Markierungen");

    const invalid = await page.run(runJob, "/test/0.csv", "check", { fixes: "all" });
    assert.match(invalid.error, /'fixes'/);
    const noText = await page.run(runJob, "/test/0.csv", "check", { manualEdits: [{ line: 3 }] });
    assert.match(noText.error, /'original'/);
    console.log("ok  ungültige Einstellungen");

    assert.deepEqual(page.problems, [], "Fehler in der Browserkonsole");
  });
} finally {
  rmSync(dir, { recursive: true, force: true });
}
