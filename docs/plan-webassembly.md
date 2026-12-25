# csvlint im Browser (WebAssembly) – Plan

Branch: `feature/webassembly` · Stand: 25.12.2026 (v0.5.1) · Status: alle Phasen umgesetzt, ohne GitHub Pages; Safari noch ungetestet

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

**Entschieden am 25.12.2026: A (HTML).**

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
  www/              index.html, style.css, app.js (Ablauf und Anzeige),
                    issues.js (Befunde, Liste), jobs.js und worker.js (Aufträge)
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

Bauen und testen (Node.js; Tests mit Chrome/Edge, mit dem Argument `firefox` in Firefox):

```
node crates/csvlint-web/build.mjs            # → target/web
node crates/csvlint-web/tests/browser.mjs    # Vergleich mit der CLI
node crates/csvlint-web/tests/ui.mjs         # Bedienung der Seite
```

Messung vom 25.12.2026 (Edge ohne Fenster, ein Lauf je Wert, Vergleich mit dem
CLI-Release-Build 0.5.0, der zusätzlich in Dateien schreibt):

| Fall | Browser | CLI |
|---|---|---|
| 100 MB, 1 % Fehler, mit bereinigter Datei | 3,9 s | 3,2 s |
| … mit Typprüfung und allen Korrekturen | 8,5 s | 7,8 s |
| 20 MB, jede Zeile fehlerhaft (625.000 Befunde) | 4,4 s | 2,4 s |

WASM 480 KB (gzip 247 KB). WASM-Speicher unter 7 MB, unabhängig von der
Dateigröße; bei 625.000 Befunden belegt die Seite rund 120 MB. Die Werte gelten
für den Stand nach Phase 3: Befunde gehen seitdem gepackt an JavaScript, vorher
dauerte der letzte Fall 13–16 s. `opt-level = "s"` spart gepackt nur
12 KB, daher bleibt es bei Stufe 3.

### 3. Oberfläche, erste nutzbare Version ✅ (Safari offen)

- [x] Datei wählen und Drag & Drop, Hinweis „Datei bleibt auf diesem Gerät“
- [x] Trennzeichen, Kodierung, Kopfzeile, Typprüfung, alle acht Korrekturen
- [x] Spalten: Freitext und Typ
- [x] Übergabe vieler Befunde beschleunigen
- [x] Befundliste mit Filter und Markierungen; nur sichtbare Zeilen im DOM
- [x] Details als Rohzeile, Zusammenfassung, Fortschritt, Abbrechen
- [x] Download von bereinigter Datei (mit Ausgabekodierung) und Bericht
- [x] Hell, Dunkel, System; Bedienung per Tastatur
- [x] Dateiinhalte nur als Text einsetzen, nie als HTML; strikte Content Security Policy

**Fertig, wenn** Prüfen und Bereinigen in aktuellem Chrome, Firefox und Safari funktionieren.
Automatisch getestet in Edge und Firefox; Safari braucht einen Test auf einem Mac
oder iPhone. Nötig ist Safari ab 17.5 (CSS `light-dark()`).

Verhalten wie in der Desktop-GUI: Zeichen, die in der Ausgabekodierung fehlen,
meldet erst das Speichern der bereinigten Datei; die Anzeige wird dann aktualisiert.

### 4. Gleichstand mit der Desktop-GUI ✅

- [x] Detailansicht als Tabelle
- [x] manuelle Korrektur mit Live-Prüfung, Liste der Korrekturen, Verwerfen

Die Hinweise zur Eingabe kommen für beide Oberflächen aus `csvlint_core::preview`.
Für Tabelle und Editor ist das WASM-Modul zusätzlich in der Seite geladen, damit
die Vorschau auch während einer laufenden Prüfung sofort reagiert. Anders als in
der Desktop-GUI stellt „Ausgangstext“ auch bei einer erneut bearbeiteten Zeile den
Inhalt der Datei wieder her; er zählt dann nicht mehr als Korrektur.

### 5. Tests, CI und Veröffentlichung ✅ (ohne GitHub Pages)

- [x] CI: WASM-Build und Browsertests in Chrome und Firefox (eigene Skripte statt `wasm-bindgen-test`)
- [x] Vergleichstest Web gegen CLI: UTF-8, Windows-1252, UTF-16, CRLF, BOM, `--fix all`
- [ ] Bereitstellung auf GitHub Pages – zurückgestellt (Entscheidung vom 25.12.2026)
- [x] Web-Paket als Archiv im Release
- [x] README und `PLAN.md` ergänzen

## Risiken

| Risiko | Umgang |
|---|---|
| Große Dateien: bereinigte Ausgabe und Befunde liegen im Speicher | Speicher bei 100 MB unkritisch (gemessen); auch 625.000 Befunde sind bedienbar |
| Phase 1 ändert die Schnittstelle, die CLI und GUI nutzen | zuerst und als eigener Commit, bestehende Tests als Absicherung |
| Zwei Oberflächen laufen auseinander | Texte und Logik im Core, Vergleichstests |
| Versionen von `wasm-bindgen` und CLI-Werkzeug weichen ab | Version in CI aus `Cargo.lock` lesen |

## Offene Entscheidungen

1. ~~Oberfläche~~: A (HTML)
2. ~~Umfang der ersten Version~~: mit manueller Korrektur aus Phase 4
3. **Bereitstellung:** vorerst keine öffentliche Seite; das Web-Paket im Release
   lässt sich auf einem eigenen Webserver einsetzen.
