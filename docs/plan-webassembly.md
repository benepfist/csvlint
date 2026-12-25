# csvlint im Browser (WebAssembly) – Plan

Branch: `feature/webassembly` · Stand: 25.12.2026 (v0.5.1) · Status: Phasen 1 und 2 umgesetzt

## Ziel

csvlint läuft als statische Webseite: Datei wählen oder hineinziehen, Befunde
sehen, bereinigte Datei und Bericht herunterladen. Die Prüfung läuft vollständig
im Browser, **die CSV-Datei wird nicht hochgeladen**. Ergebnisse sind identisch
mit denen der Kommandozeile. CLI und Desktop-GUI bleiben unverändert nutzbar.

Nicht Teil dieses Vorhabens: Server, Benutzerkonten, Offline-Installation (PWA),
Veröffentlichung als npm-Paket.

## Ausgangslage

- `csvlint-core` ist von CLI und GUI getrennt. Parser, Prüfungen, Korrekturen und
  Bericht arbeiten bereits auf `BufRead`/`Write`.
- An Dateipfade gebunden ist nur `check.rs` (`Options::input`, `Options::out`,
  `open_file`, `File::create`). Im Browser gibt es keine Pfade.
- `run` blockiert. Im Browser muss es deshalb in einem Web Worker laufen.

## Zentrale Entscheidung: Oberfläche

gpui 0.3 hat ein Web-Backend (`gpui_platform_web`). Die vorhandene Oberfläche
wäre also grundsätzlich portierbar. Geprüft im Quelltext, nicht ausprobiert:

| | A: HTML/CSS/JS (Empfehlung) | B: gpui im Browser |
|---|---|---|
| Vorhandene Oberfläche | wird neu gebaut | `view.rs`, `input.rs`, `theme.rs` weitgehend nutzbar |
| Öffnen, Speichern, Drag & Drop | Browser-Standard | vom Backend nicht unterstützt, eigene Anbindung nötig |
| Hintergrundprüfung | Web Worker | auch Web Worker; gpui-Threads brauchen SharedArrayBuffer und damit besondere HTTP-Header |
| Darstellung | normales HTML | Canvas über WebGPU/WebGL |
| Bedienhilfen, Textauswahl, Suche im Browser | vorhanden | eingeschränkt |
| Downloadgröße | nur Core und Bindings | zusätzlich gpui und Renderer |
| Pflege | zwei Oberflächen | eine Oberfläche mit Web-Sonderfällen |

**Empfehlung A.** Dateizugriff ist der Kern der Anwendung, und genau den deckt
das gpui-Backend nicht ab. Der Preis ist eine zweite Oberfläche. Damit sie klein
bleibt, liegt alle Fachlogik in Rust. Phasen 1 und 2 sind für A und B gleich
nötig; die Entscheidung wirkt sich erst ab Phase 3 aus.

## Architektur

```
Hauptthread (JS)                         Web Worker
index.html, app.js  ── File, Optionen ─→  worker.js → csvlint-web (WASM)
Liste, Filter,      ←─ Befunde,        ──             → csvlint-core
Details, Download      Fortschritt,
                       Ergebnis, Blob
```

```
crates/csvlint-web/
  Cargo.toml        cdylib + rlib; wasm-bindgen, js-sys, web-sys
  src/lib.rs        Bindings: inspect, check, report
  src/blob.rs       Eingabe aus File/Blob, Ausgabe in Blob
  www/              index.html, style.css, app.js, worker.js
```

- **Lesen:** `FileReaderSync` liest im Worker Blöcke aus `File.slice()`. Das passt
  zum synchronen Core, und die Eingabe muss nicht ganz in den Speicher.
- **Schreiben:** Ausgabe in Blöcken sammeln, daraus einen `Blob` zum Download
  machen. Bei Fehler oder Abbruch wird nichts angeboten.
- **Fortschritt:** Der Reader meldet gedrosselt den Stand aus `Control::progress()`
  per `postMessage`; Befunde gehen gebündelt an den Hauptthread.
- **Abbrechen:** Worker beenden und neu starten. `Control::cancel()` hilft nicht,
  weil der Worker während `run` keine Nachrichten empfängt.
- **Markierungen:** `Issue::marks` sind UTF-8-Byte-Bereiche, JavaScript zählt in
  UTF-16. Die Bindings rechnen um, sonst sitzen Markierungen hinter Umlauten falsch.
- **Werkzeuge:** stabiles Rust, `wasm-bindgen-cli` in der Version aus `Cargo.lock`
  (derzeit 0.2.130). Kein JS-Framework, kein Bundler.

## Phasen

### 1. Core von Dateipfaden lösen ✅

- [x] Trait `Source` (`open()` je Durchlauf, liefert `Read + Seek`) mit Umsetzungen für Datei und Speicher
- [x] Einstellungen ohne Pfade aus `Options` herauslösen (`CheckOptions`)
- [x] pfadfreie Varianten `run_source` und `inspect_source`: Eingabe `Source`, Ausgabe `Write`
- [x] bisherige `run`/`inspect` als dünne Hüllen darüber, inklusive `same_file` und
      Löschen der halben Ausgabedatei
- [x] gemeinsam genutzte Texte in den Core (`wording.rs`): `gui_wording`, `fix_label`

Abweichung vom Entwurf: `columns_changed` bleibt in der GUI. Es setzt nur deren
eigenen Zustand zurück; die Weboberfläche hält ihren Zustand in JavaScript.

**Fertig, wenn** alle bestehenden Tests ohne geänderte Erwartungen bestehen und ein
neuer Test für Datei und Speicher dieselben Befunde und Ausgabebytes nachweist.

### 2. WASM-Crate und Durchstich ✅

- [x] Ziel `wasm32-unknown-unknown` einrichten, `csvlint-core` dafür bauen
- [x] Crate `csvlint-web` mit Bindings, `blob.rs` und Worker
- [x] eigenes Release-Profil `release-web`: `panic = "abort"` passt, `strip = true`
      nicht (entfernt Angaben, die `wasm-bindgen` braucht)
- [x] Minimalseite: Datei wählen, Textbericht anzeigen
- [x] Größe des Pakets sowie Tempo und Speicher mit einer Datei von etwa 100 MB messen

**Fertig, wenn** `examples/beispiel.csv` im Browser denselben Bericht liefert wie die CLI.

Bauen und testen (Node.js, Browsertest mit Chrome oder Edge):

```
node crates/csvlint-web/build.mjs            # → target/web
node crates/csvlint-web/tests/browser.mjs    # Vergleich mit der CLI
```

Der Browsertest deckt den Vergleichstest aus Phase 5 bereits ab; dort fehlt noch
die Einbindung in die CI.

Messung vom 25.12.2026 (Edge ohne Fenster, ein Lauf je Wert, Vergleich mit dem
CLI-Release-Build 0.5.0, der zusätzlich in Dateien schreibt):

| Fall | Browser | CLI |
|---|---|---|
| 100 MB, 1 % Fehler, mit bereinigter Datei | 3,8 s | 3,2 s |
| … mit Typprüfung und allen Korrekturen | 9,7 s | 7,8 s |
| 20 MB, jede Zeile fehlerhaft (625.000 Befunde) | 13–16 s | 2,4 s |

WASM 478 KB (gzip 246 KB). WASM-Speicher unter 7 MB, unabhängig von der
Dateigröße; bei 625.000 Befunden belegt die Seite rund 190 MB. Teuer ist die
Übergabe der einzelnen Befunde an JavaScript. `opt-level = "s"` spart gepackt nur
12 KB, daher bleibt es bei Stufe 3.

### 3. Oberfläche, erste nutzbare Version

- [ ] Datei wählen und Drag & Drop, Hinweis „Datei bleibt auf diesem Gerät“
- [ ] Trennzeichen, Kodierung, Kopfzeile, Typprüfung, alle acht Korrekturen
- [ ] Spalten: Freitext und Typ
- [ ] Übergabe vieler Befunde beschleunigen oder Anzahl in der Anzeige begrenzen
- [ ] Befundliste mit Filter und Markierungen; nur sichtbare Zeilen im DOM
- [ ] Details als Rohzeile, Zusammenfassung, Fortschritt, Abbrechen
- [ ] Download von bereinigter Datei (mit Ausgabekodierung) und Bericht
- [ ] Hell, Dunkel, System; Bedienung per Tastatur
- [ ] Dateiinhalte nur als Text einsetzen, nie als HTML; strikte Content Security Policy

**Fertig, wenn** Prüfen und Bereinigen in aktuellem Chrome, Firefox und Safari funktionieren.

### 4. Gleichstand mit der Desktop-GUI

- [ ] Detailansicht als Tabelle
- [ ] manuelle Korrektur mit Live-Prüfung, Liste der Korrekturen, Verwerfen

Kann nach einer ersten Veröffentlichung folgen.

### 5. Tests, CI und Veröffentlichung

- [ ] CI: WASM-Build und Browsertest (`wasm-bindgen-test`, headless)
- [ ] Vergleichstest Web gegen CLI: UTF-8, Windows-1252, UTF-16, CRLF, BOM, `--fix all`
- [ ] Bereitstellung auf GitHub Pages, ausgelöst durch Versions-Tags
- [ ] Web-Paket als Archiv im Release
- [ ] README und `PLAN.md` ergänzen

## Risiken

| Risiko | Umgang |
|---|---|
| Große Dateien: bereinigte Ausgabe und Befunde liegen im Speicher | Speicher bei 100 MB unkritisch (gemessen); sehr viele Befunde in Phase 3 behandeln |
| Phase 1 ändert die Schnittstelle, die CLI und GUI nutzen | zuerst und als eigener Commit, bestehende Tests als Absicherung |
| Zwei Oberflächen laufen auseinander | Texte und Logik im Core, Vergleichstests |
| Versionen von `wasm-bindgen` und CLI-Werkzeug weichen ab | Version in CI aus `Cargo.lock` lesen |

## Offene Entscheidungen

1. **Oberfläche:** A (HTML, empfohlen) oder B (gpui)?
2. **Umfang der ersten Version:** Phase 3 genügt (empfohlen) oder erst mit
   manueller Korrektur aus Phase 4?
3. **Bereitstellung:** GitHub Pages (empfohlen) oder eigener Webserver?
