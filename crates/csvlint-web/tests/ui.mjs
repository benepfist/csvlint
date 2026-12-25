// Bedient die Webseite im Browser:
//   node crates/csvlint-web/tests/ui.mjs [chrome|firefox]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { cli, root, withPage } from "./harness.mjs";

const example = join(root, "examples", "beispiel.csv");
const dir = mkdtempSync(join(tmpdir(), "csvlint-ui-test-"));
const browser = process.argv[2] ?? "chrome";

// ------------------------------------------------------- läuft in der Seite

const click = (selector) => document.querySelector(selector).click();
const text = (selector) => document.querySelector(selector).textContent;
const count = (selector) => document.querySelectorAll(selector).length;
const idle = () => document.querySelector("#progress").hidden;
const key = (name) =>
  document
    .querySelector("#list")
    .dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true }));
const stats = () =>
  Object.fromEntries(
    [...document.querySelectorAll("#stats div")].map((d) => [
      d.children[0].textContent,
      d.children[1].textContent,
    ]),
  );
/** Zieht eine Datei auf die Seite: `head`, dann `repeat` mal `part`. */
const drop = (name, head, part = "", repeat = 0) => {
  const dataTransfer = new DataTransfer();
  dataTransfer.items.add(new File([head, ...Array(repeat).fill(part)], name));
  for (const type of ["dragover", "drop"]) {
    const event = new DragEvent(type, { dataTransfer, bubbles: true, cancelable: true });
    document.querySelector("main").dispatchEvent(event);
    if (!event.defaultPrevented) throw new Error(`${type} nicht behandelt`);
  }
};

// --------------------------------------------------------------------------

try {
  await withPage(new Map(), async (page) => {
    const ok = (name) => console.log(`ok  ${browser}: ${name}`);
    const settled = () => page.until(idle);

    await page.until(() => document.querySelectorAll("#fixes input").length === 8);
    assert.ok(await page.run(() => document.querySelector("#save-clean").disabled));
    await page.screenshot(`${browser}-start`);
    ok("Startseite mit acht Korrekturen");

    await page.setFiles("#file", [example]);
    await page.until(() => document.querySelector("#stats").children.length > 0);
    await settled();
    assert.equal(await page.run(text, "#file-name"), "beispiel.csv");
    assert.equal(await page.run(count, ".column"), 4);
    assert.equal(await page.run(text, "#verdict"), "Die Datei hat Fehler oder Warnungen");
    assert.match(await page.run(text, "#details"), /UTF-8 \(erkannt\).*';' \(erkannt\).*CRLF/);
    ok("Datei wählen, Ergebnis und Spalten");

    // Einstellungen entsprechen den Optionen der Kommandozeile
    await page.run(click, "#free-text-1");
    await settled();
    await page.run(click, "[name=typeCheck]");
    await settled();
    await page.run(() => {
      const select = document.querySelector("#type-2");
      select.value = "zahl";
      select.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await settled();
    assert.equal((await page.run(stats)).repariert, "1");
    assert.equal(await page.run(() => document.querySelector("#type-3").selectedOptions[0].text), "auto: Datum");
    ok("Freitext, Typprüfung und Typ je Spalte");

    const args = [example, "-t", "2", "--type-check", "-c", "3=zahl"];
    const out = join(dir, "out.csv");
    const native = spawnSync(cli, [...args, "--out", out]);
    await page.run(click, "#save-clean");
    const cleaned = await page.download("beispiel_bereinigt.csv");
    assert.ok(cleaned.equals(readFileSync(out)));
    await page.until(() => document.querySelector("#message").textContent.includes("bereinigt.csv"));
    await page.run(click, "#save-report");
    const report = await page.download("beispiel_bericht.txt");
    assert.equal(report.toString(), native.stdout.toString());
    await page.until(() => document.querySelector("#message").textContent.includes("bericht.txt"));
    ok("bereinigte Datei und Bericht wie die Kommandozeile");

    // Liste: Auswahl per Maus und Tastatur, Filter
    const rows = (native.stdout.toString().match(/^Zeile \d+ \[/gm) ?? []).length;
    await page.until((n) => document.querySelectorAll(".row").length === n, rows);
    await page.run(() => [...document.querySelectorAll(".row")].find((r) => r.textContent.includes("gestern")).click());
    assert.equal(await page.run(text, "#detail-content mark"), "gestern");
    assert.match(await page.run(text, "#detail-title"), /^Zeile 10 · Warnung$/);
    await page.screenshot(`${browser}-hell`);
    await page.run(key, "Home");
    assert.match(await page.run(text, "#detail-title"), /^Zeile 3 /);
    await page.until(() => document.querySelector("#issue-0").ariaSelected === "true");
    await page.run(key, "Escape");
    assert.ok(await page.run(() => document.querySelector("#detail").hidden));
    await page.run(click, "#filters .error");
    await page.until(() => document.querySelectorAll(".row.error").length === 0);
    assert.ok((await page.run(count, ".row")) > 0);
    await page.run(click, "#filters .error");
    await page.until((n) => document.querySelectorAll(".row").length === n, rows);
    ok("Liste, Details, Tastatur und Filter");

    // Tabelle: Zeile 5 hat ein Feld zu viel
    const open = (line) =>
      page.run((prefix) => {
        const row = [...document.querySelectorAll(".row")].find((r) => r.firstChild.textContent === prefix);
        row.click();
      }, String(line));
    await open(5);
    await page.run(click, "#detail-table");
    assert.equal(await page.run(count, "#detail-fields tr"), 5);
    assert.equal(await page.run(text, "#detail-fields tr.wrong .name"), "(überzählig)");
    assert.equal(await page.run(text, "#detail-fields mark"), "viele");
    assert.ok(await page.run(() => document.querySelector("#detail-content").hidden));
    await page.screenshot(`${browser}-tabelle`);
    ok("Detailansicht als Tabelle");

    // Manuelle Korrektur: wie die Kommandozeile mit einer entsprechend geänderten Datei
    const type = (value) => {
      const field = document.querySelector("#editor-text");
      field.value = value;
      field.dispatchEvent(new InputEvent("input", { bubbles: true }));
    };
    const enter = () =>
      document
        .querySelector("#editor-text")
        .dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await page.run(click, "#detail-edit");
    assert.equal(await page.run(() => document.querySelector("#editor-text").value), "3;Fehler;zu;viele;03.03.2026");
    assert.equal(await page.run(text, "#editor-notes"), "5 Felder, erwartet 4");
    await page.run(type, "3;ä\nb;5;03.03.2026");
    assert.equal(await page.run(() => document.querySelector("#editor-text").value), "3;ä⏎b;5;03.03.2026");
    await page.run(type, "3;Größe 🦀;5;03.03.2026");
    assert.equal(await page.run(text, "#editor-notes"), "4 Felder");
    assert.equal(await page.run(text, "#editor-fields tr:nth-child(3) td"), "5");
    await page.screenshot(`${browser}-editor`);
    await page.run(enter);
    await settled();
    assert.ok(await page.run(() => !document.querySelector("#editor").open));
    assert.equal((await page.run(stats)).fehlerhaft, "2");
    assert.equal(await page.run(text, "#edit-list button"), "Zeile 5");

    // leerer Inhalt entfernt die Zeile
    await page.until(() => [...document.querySelectorAll(".row .line")].some((l) => l.textContent === "6"));
    await open(6);
    await page.run(click, "#detail-edit");
    await page.run(type, "");
    assert.match(await page.run(text, "#editor-notes"), /wird entfernt/);
    await page.run(click, "#editor-apply");
    await settled();
    assert.equal((await page.run(stats)).fehlerhaft, "1");

    const edited = join(dir, "geaendert.csv");
    const lines = readFileSync(example, "utf8").split("\r\n");
    lines[4] = "3;Größe 🦀;5;03.03.2026";
    lines[5] = "";
    writeFileSync(edited, lines.join("\r\n"));
    const editedOut = join(dir, "geaendert-out.csv");
    spawnSync(cli, [edited, ...args.slice(1), "--out", editedOut]);
    await page.run(click, "#save-clean");
    const again = await page.download("beispiel_bereinigt.csv");
    assert.equal(again.toString(), readFileSync(editedOut, "utf8"));
    await settled();

    // erneut öffnen: Korrektur im Feld, Ausgangstext wiederherstellbar
    await page.run(click, "#edit-list button");
    assert.equal(await page.run(() => document.querySelector("#editor-text").value), lines[4]);
    await page.run(click, "#editor-reset");
    assert.equal(await page.run(() => document.querySelector("#editor-text").value), "3;Fehler;zu;viele;03.03.2026");
    await page.run(click, "#editor-apply");
    await settled();
    assert.equal(await page.run(count, "#edit-list div"), 1);
    await page.run(click, "#discard-all");
    await settled();
    assert.ok(await page.run(() => document.querySelector("#edits").hidden));
    assert.equal((await page.run(stats)).fehlerhaft, "3");
    assert.equal((await page.run(stats)).repariert, "1");
    ok("manuelle Korrektur, Entfernen und Verwerfen");

    const background = () => getComputedStyle(document.body).backgroundColor;
    await page.run(click, "[name=theme][value=light]");
    assert.equal(await page.run(background), "rgb(245, 246, 248)");
    await page.run(click, "[name=theme][value=dark]");
    assert.equal(await page.run(background), "rgb(22, 25, 29)");
    await page.screenshot(`${browser}-dunkel`);
    ok("helle und dunkle Darstellung");

    // Dateiinhalte bleiben Text
    await page.run(drop, "<b>x</b>.csv", 'a;<img src=x onerror="alert(1)">\n1;2;<img src=x>\n');
    await page.until(() => document.querySelector("#file-name").textContent === "<b>x</b>.csv");
    await settled();
    await page.until(() => document.querySelector(".row .content")?.textContent.includes("<img"));
    await page.run(click, ".row");
    assert.match(await page.run(text, "#detail-fields"), /<img src=x>/);
    assert.equal(await page.run(count, "img"), 0);
    await page.run(click, "#detail-table");
    assert.match(await page.run(text, "#detail-content"), /<img src=x>/);
    assert.equal(await page.run(count, "img, #file-name b"), 0);
    // andere Spalten: spaltenbezogene Einstellungen sind zurückgesetzt
    assert.equal(await page.run(count, "#columns [aria-pressed=true]"), 0);
    ok("Drag & Drop, Inhalte nur als Text");

    // Nicht darstellbare Zeichen fallen beim Speichern auf
    await page.run(drop, "japan.csv", "a;b\n日本;1\nx;2\n");
    await settled();
    await page.run(click, "[name=outEncoding][value=windows-1252]");
    await settled();
    assert.equal((await page.run(stats)).fehlerhaft, "0");
    await page.run(click, "#save-clean");
    assert.equal((await page.download("japan_bereinigt.csv")).toString(), "a;b\nx;2\n");
    await settled();
    assert.equal((await page.run(stats)).fehlerhaft, "1");
    await page.until(() => document.querySelector(".row.error")?.textContent.includes("nicht darstellbar"));
    ok("nicht darstellbare Zeichen werden beim Speichern gemeldet");

    // Sehr viele Befunde: nur sichtbare Zeilen im DOM, letzte Zeile erreichbar
    const many = 400_000;
    await page.run(drop, "viele.csv", "a;b\n", "1;2;3\n".repeat(1000), many / 1000);
    await page.until(() => document.querySelector("#file-name").textContent === "viele.csv");
    await settled();
    assert.equal((await page.run(stats)).fehlerhaft, "400.000");
    assert.ok((await page.run(count, ".row")) < 100);
    await page.run(key, "End");
    assert.match(await page.run(text, "#detail-title"), new RegExp(`^Zeile ${many + 1} `));
    await page.until((id) => {
      const row = document.getElementById(id)?.getBoundingClientRect();
      const box = document.querySelector("#list").getBoundingClientRect();
      return row && row.top >= box.top - 2 && row.bottom <= box.bottom + 2;
    }, `issue-${many - 1}`);
    await page.run(key, "Home");
    await page.until(() => document.querySelector("#issue-0"));
    ok("400.000 Befunde");

    // Abbrechen, danach weiterarbeiten
    await page.run(drop, "gross.csv", "a;b\n", "1;2\n".repeat(250_000), 150);
    await page.until(() => / … [1-9]/.test(document.querySelector("#phase").textContent));
    await page.run(click, "#cancel");
    await settled();
    assert.equal(await page.run(text, "#message"), "Prüfung abgebrochen");
    assert.ok(await page.run(() => document.querySelector("#save-clean").disabled));
    await page.run(drop, "leer.csv", "");
    await page.until(() => document.querySelector("#verdict").textContent !== "");
    await settled();
    assert.equal(await page.run(text, "#verdict"), "Keine Fehler und Warnungen");
    ok("Abbrechen, leere Datei");

    assert.deepEqual(page.problems, [], "Fehler in der Browserkonsole");
  });
} finally {
  rmSync(dir, { recursive: true, force: true });
}
