# csvlint – Plan

CLI-Werkzeug in Rust, das eine CSV-Datei validiert, fehlerhafte Zeilen meldet
und optional eine bereinigte Kopie schreibt.

## Aufruf

```
csvlint <DATEI> [-d <ZEICHEN>] [-e <KODIERUNG>] [-out <DATEI> [--out-encoding <KODIERUNG>]]
                [-report <DATEI>] [-t <SPALTE>] [--type-check] [-c <SPALTE=TYP>]... [--no-header]
                [-f <KORREKTUR>]... [--max-record-lines N]
```

| Parameter | Bedeutung |
|---|---|
| `<DATEI>` | zu prüfende CSV-Datei |
| `-d`, `--delimiter` | Trennzeichen (`,` `;` `\|` `~` `tab` …); ohne Angabe automatische Erkennung |
| `-e`, `--encoding` | Kodierung der Eingabe (`utf8`, `latin1`, `windows-1252`, `utf16`, …); ohne Angabe automatische Erkennung |
| `-o`, `-out`, `--out` | schreibt eine neue Datei ohne fehlerhafte Zeilen; gültige Zeilen bleiben **byte-genau unverändert**, nur die Zeilenenden werden zu LF; immer **ohne BOM** |
| `--out-encoding` | Kodierung der `--out`-Datei (Standard: wie die Eingabe) – Konvertierung |
| `-r`, `-report`, `--report` | schreibt den Bericht in eine Datei statt nach stdout |
| `-t`, `--text-column` | Freitext-Spalte (Name oder Nummer ab 1) für die Reparatur nicht maskierter Trennzeichen |
| `--no-header` | erste Zeile ist keine Kopfzeile |
| `--type-check` | Spaltentypen aus den Daten erkennen und prüfen (opt-in) |
| `-c`, `--column-type` | Spaltentyp vorgeben, z.B. `Betrag=zahl` (mehrfach oder kommagetrennt) |
| `-f`, `--fix` | automatische Korrekturen (opt-in): `trailing`, `quotes`, `eol`, `header`, `join`, `cr`, `unclosed`, `fill`, `all`; siehe „Automatische Korrekturen“ |
| `--max-record-lines` | max. physische Zeilen eines Datensatzes (Standard 100), siehe „Wiederaufsetzen“ |

Alle langen Optionen funktionieren auch mit einem Bindestrich (`-out`, `-report`,
`-encoding` …); sie werden vor clap umgeschrieben (`cli::normalize_args`).

**Exit-Codes:** `0` fehlerfrei · `1` Fehler oder Warnungen (fehlerhafte, reparierte Zeilen, Typ-Abweichungen) ·
`2` Laufzeitfehler (Datei fehlt, unbekannte Spalte …). **Hinweise** (leere Zeilen,
Zeilenenden, BOM) beeinflussen den Exit-Code nicht.

## Architektur

```
Cargo.toml                 Workspace: Versionen, Abhängigkeiten, Release-Profil
crates/
  csvlint-core/             Prüflogik, ohne Abhängigkeit von CLI oder GUI
    src/
      lib.rs               öffentliche Schnittstelle (Re-Exporte)
      check.rs             kompletter Prüflauf: Options → run() → Outcome;
                           Befunde per Callback, Fortschritt/Abbruch über Control;
                           inspect(): Kodierung, Trennzeichen, Spalten vorab;
                           run_source()/inspect_source(): dasselbe ohne Dateipfade
      encoding.rs          Kodierung erkennen und parsen, BOM, strikt dekodieren, kodieren (inkl. UTF-16)
      delimiter.rs         Trennzeichen erkennen und parsen
      parse.rs             Zerlegung eines Datensatzes in Felder (RFC 4180) mit Quote-Fehlern
      records.rs           physische Zeilen → Datensätze (mehrzeilige Felder, leere Zeilen,
                           Wiederaufsetzen, Zeilenenden zählen, BOM am Zeilenanfang entfernen)
      types.rs             Spaltentypen: Vorgaben parsen, lernen (1. Durchlauf), Werte prüfen
      fix.rs               automatische Korrekturen (--fix): leere Felder am Ende, Anführungs-
                           zeichen, Zeilenende am Dateiende, eindeutige Spaltennamen,
                           umgebrochene Zeilen, einzelnes CR, offene Anführungszeichen,
                           fehlende Felder
      validator.rs         Prüfungen, Reparatur der Freitext-Spalte, Korrekturen (2. Durchlauf)
      output.rs            bereinigte Datei: Originalbytes oder umkodiert, LF, ohne BOM
      report.rs            Textbericht und Zusammenfassung
      preview.rs           Hinweise zu einer manuellen Korrektur während der Eingabe
      wording.rs           Texte für grafische Oberflächen (statt CLI-Optionen)
  csvlint-cli/              Kommandozeile (Binary `csvlint`)
    src/main.rs            Argumente → csvlint_core::run → Bericht → Exit-Code
    src/cli.rs             clap-Definition, Einbindestrich-Optionen, Cli → Options
    tests/cli.rs           End-to-End-Tests des Binaries
  csvlint-gui/              grafische Oberfläche mit gpui (Binary `csvlint-gui`)
    src/main.rs            Fenster öffnen, optional Datei aus der Befehlszeile
    src/view.rs            Hauptansicht: Zustand, Abläufe, Darstellung
    src/job.rs             Prüfläufe in eigenem Thread, Befunde/Ergebnis per poll()
    src/settings.rs        Auswahlen der Oberfläche → Options (testbar ohne gpui)
    src/theme.rs           Farben und Bedienelemente aus gpui-Grundelementen
  csvlint-web/              Browser (WebAssembly), siehe docs/plan-webassembly.md
    src/                   Bindings: Blob lesen/schreiben, Einstellungen, Meldungen
    www/                   Webseite und Web Worker
    build.mjs              baut die Webseite nach target/web
    tests/browser.mjs      vergleicht den Browser mit der Kommandozeile
    tests/ui.mjs           bedient die Webseite (Chrome/Edge, Firefox)
```

### Schnittstelle für Anwendungen (`csvlint-core`)

```rust
use csvlint_core::{Control, Options, run};

let mut opts = Options::new("daten.csv");      // alles automatisch
opts.out = Some("sauber.csv".into());
let control = Control::new();                    // klonbar, threadsicher
let outcome = run(&opts, &control, |issue| {     // Befund sofort, während des Laufs
    println!("Zeile {}: {}", issue.line, issue.kind);
    Ok(())
})?;
println!("{} fehlerhaft", outcome.summary.invalid);
```

- `Options` entspricht den CLI-Optionen (ohne `--report`): die Pfade `input` und
  `out` sowie `check` (`CheckOptions`) mit allen übrigen Einstellungen; `None`
  heißt „automatisch erkennen“.
- Ohne Dateisystem (z.B. im Browser): `run_source` und `inspect_source` lesen aus
  einer beliebigen `Source` (Daten im Speicher, eigene Umsetzung) und schreiben
  die bereinigten Daten in ein `Write`. Bei Fehler oder Abbruch verwirft der
  Aufrufer bereits geschriebene Daten selbst.
- `Control` liefert `progress()` (Abschnitt, gelesene Bytes, Dateigröße) und
  `cancel()`. Ein abgebrochener Lauf endet mit dem Fehler `Cancelled`
  (`err.is::<Cancelled>()`); eine angefangene bereinigte Datei wird entfernt.
- `Issue`, `Summary`, `RunInfo`, `Outcome` sind einfache Daten (`Clone`,
  `Send`) und können an einen UI-Thread übergeben werden.
- Der Core hängt nur von `anyhow`, `encoding_rs` und `encoding_rs_io` ab; `clap`
  gehört allein zur CLI. Texte (Meldungen, Typnamen) sind deutsch und kommen
  aus dem Core, damit CLI und GUI gleich formulieren.

### GUI (`csvlint-gui`)

- **Abläufe:** Datei öffnen → `inspect` (Spalten für die Auswahl) → `run`. Jede
  Änderung einer Einstellung bricht den laufenden Job ab und startet neu.
  „Bereinigte Datei speichern“ ist ein Lauf mit `out`, „Bericht speichern“ ein
  Lauf mit dem `Reporter` der CLI – beide liefern dasselbe wie die CLI.
- **Hintergrund:** `run` blockiert und läuft daher in einem eigenen Thread
  (`job.rs`). Befunde landen in einem gemeinsamen Puffer; die Ansicht holt sie
  alle 50 ms ab und liest dabei `control.progress()`. „Abbrechen“ ruft `cancel()`.
- **Befundliste:** virtualisiert (`uniform_list`), damit auch Hunderttausende
  Befunde flüssig bleiben; Filter je Schwere arbeiten auf einer Indexliste.
- **Markierungen:** `Issue::marks` liefert die betroffenen Stellen als
  Byte-Bereiche in `Issue::content` (`validator::issue_marks`); die GUI zeigt sie
  per `StyledText::with_highlights` in der Farbe der Schwere. Keine Markierung
  z.B. bei zu wenigen Feldern, Freitext-Reparatur und Hinweisen ohne Inhalt.
- **Hell und dunkel:** `theme::Palette` mit `LIGHT` und `DARK`; `theme::c()` liefert
  die aktuelle Palette, `render` legt sie vor allem anderen fest (Auswahl oder
  `window.appearance()`), `observe_window_appearance` zeichnet bei einem
  Systemwechsel neu. Die Windows-Titelleiste färbt gpui nach dem System, nicht
  nach der Auswahl.
- **Einstellungen ohne Texteingabe:** Alle Einstellungen sind Auswahlen
  (Trennzeichen und Kodierungen aus festen Listen, Spalten aus der Vorschau).
- **Manuelle Korrektur:** `CheckOptions::manual_edits` (`fix::ManualEdit`: Startzeile,
  Anzahl ersetzter physischer Zeilen, neuer Inhalt in der Form von
  `Issue::content`). `RecordReader::with_replacements` setzt den Ersatz beim
  Lesen ein – für alle Durchläufe (Erkennung, Typen, Prüfung, Ausgabe); danach
  wird normal geprüft und `ManualEdit` als Hinweis gemeldet. Das Eingabefeld
  (`input.rs`) folgt dem gpui-Beispiel `input.rs`, einzeilig mit waagrechtem
  Scrollen; nach dem Übernehmen läuft die Erkennung neu (Kopfzeile kann sich
  geändert haben). Grenze: Eine bearbeitete Zeile, die `--fix join` an einen
  vorherigen Datensatz anhängt, wird nicht als manuell korrigiert gemeldet.
- **Keine Widget-Bibliothek:** Schaltflächen, Umschaltgruppen und Kontrollkästchen
  sind aus gpui-Grundelementen gebaut (`theme.rs`); Abhängigkeiten nur `gpui`,
  `gpui_platform` und `csvlint-core`.
- Meldungen kommen aus dem Core; CLI-Begriffe wie `--text-column` ersetzt die
  GUI durch ihre eigenen (`gui_wording`, mit Test).

- **Eigener Parser statt `csv`-Crate:** nötig, um die Originalbytes jeder Zeile
  zu behalten, Quote-Fehler zu erkennen und die Feldpositionen für die
  Reparatur zu kennen.
- **Streaming:** Die Datei wird zeilenweise gelesen (bei automatischer
  Kodierungserkennung einmal zusätzlich für die UTF-8-Prüfung).
- **Crates:** `clap` (nur CLI), `anyhow`, `encoding_rs`, `encoding_rs_io`.

### Kodierung
1. `--encoding` gesetzt → diese Kodierung. Eine BOM wird trotzdem erkannt und
   übersprungen, auch wenn sie zu einer anderen Kodierung gehört (Warnung).
2. sonst: BOM (UTF-8, UTF-16LE/BE) → UTF-16 ohne BOM (Null-Byte-Muster) →
   ganze Datei gültiges UTF-8 → sonst **Windows-1252** (Obermenge von Latin-1).

ASCII-kompatible Kodierungen werden byteweise verarbeitet. Andere (UTF-16 …)
werden beim Lesen nach UTF-8 umkodiert und für `--out` zurückkodiert.

`--out`: ohne `--out-encoding` werden die Originalbytes geschrieben. Zeilenenden
werden dabei immer in LF umgewandelt (siehe „Zeilenenden“), und die Datei wird
immer **ohne BOM** geschrieben (siehe „Byte-Order-Mark“), auch bei UTF-16.
Nicht darstellbare Zeichen → Zeile wird als Fehler gemeldet und nicht geschrieben.

### Prüfungen
| Befund | Schwere | in `--out` |
|---|---|---|
| leere Zeile (auch nur Leerzeichen) | Hinweis | nein (übersprungen) |
| Feldanzahl weicht von der Kopfzeile ab | Fehler | nein |
| ungültige Zeichen für die Kodierung | Fehler | nein |
| `"` im maskierten Feld nicht verdoppelt (`"er sagte "nein""`) | Fehler | nein |
| Anführungszeichen nicht geschlossen | Fehler | nein; mit `--fix unclosed` repariert (Warnung) |
| zu wenige Felder | Fehler | nein; mit `--fix fill` aufgefüllt (Warnung) |
| zu viele Felder, mit `--text-column` repariert | Warnung | ja, repariert |
| zu viele Felder, Reparatur passt nicht zu den Spaltentypen | Fehler | nein |
| Wert passt nicht zum Spaltentyp | Warnung | ja |
| Zeichen in `--out-encoding` nicht darstellbar | Fehler | nein |
| Zeilenenden nicht LF (CRLF, CR) – **einmal pro Datei** | Hinweis | ja, mit LF |
| BOM am Dateianfang (auch: passt nicht zu `--encoding`) – einmal pro Datei | Hinweis | ja, ohne BOM |
| BOM (U+FEFF) am Anfang einer späteren Zeile | Hinweis | ja, BOM entfernt |
| letzte Zeile ohne Zeilenende | Hinweis | ja; mit `--fix eol` mit LF |
| leerer/doppelter Spaltenname in der Kopfzeile | Hinweis | ja; mit `--fix header` umbenannt |
| mit `--fix trailing` / `--fix quotes` korrigiert | Warnung | ja, korrigiert |
| umgebrochene Zeile | Fehler | nein; mit `--fix join` zusammengeführt (Warnung) |
| einzelnes `\r` mitten in der Zeile (LF/CRLF-Dateien) | Hinweis | ja; mit `--fix cr` bereinigt |

### Nicht maskierte Trennzeichen in Freitext
Ohne `--text-column`: Zeilen mit zu vielen Feldern werden mit dem Hinweis auf ein
mögliches nicht maskiertes Trennzeichen gemeldet.

Mit `--text-column <SPALTE>`: Hat eine Zeile `k` Felder zu viel, werden die
Felder `SPALTE … SPALTE+k` zu einem Feld zusammengeführt und in
Anführungszeichen gesetzt (enthaltene `"` werden verdoppelt). Alle übrigen Bytes
der Zeile bleiben unverändert. Eindeutig ist das nur bei **einer**
Freitext-Spalte; sind Teile bereits maskiert, wird nicht repariert.

Ist die Typprüfung aktiv, wird die Reparatur nur übernommen, wenn danach alle
typisierten Spalten (außer der Freitext-Spalte) zum Spaltentyp passen. Sonst ist
die Zeile ein Fehler mit Begründung, z.B. „'viele' in Spalte 'Betrag' ist kein
Wert vom Typ Zahl“. Ohne Typprüfung wird jede Reparatur übernommen.

### Automatische Korrekturen (`--fix`, opt-in)
Nur eindeutige, risikoarme Fälle (`fix.rs`); jede Korrektur ändert nur die
betroffene Stelle, der Bericht zeigt die Originalzeile.

- `trailing`: leere Felder (auch `""`) am Zeilenende entfernen, höchstens so
  viele, wie die Zeile zu viel hat. Läuft vor der Freitext-Reparatur.
- `quotes`: im maskierten Feld schließt `"` nur vor Trennzeichen/Zeilenende;
  jedes andere einzelne `"` wird verdoppelt. Nur übernommen, wenn die Zeile
  danach fehlerfrei zerlegt wird.
- `eol`: LF an die letzte Zeile anhängen. Ohne `--fix eol` wird das fehlende
  Zeilenende als Hinweis gemeldet.
- `header`: leere Namen → `Spalte_N`, doppelte (Groß-/Kleinschreibung egal) →
  `Name_2`, `Name_3` …, ohne Kollision mit vorhandenen Namen. Die neuen Namen
  gelten für `--text-column`/`--column-type`. Ohne `--fix header` ein Hinweis.
- `join`: Bei zu wenigen Feldern werden Folgezeilen (über
  `RecordReader::next_physical_line`) angehängt, bis die Feldanzahl genau
  passt (`MAX_JOIN_LINES` = 10). Letztes Feld der ersten Zeile bis erstes Feld
  der letzten Zeile wird ein maskiertes Feld. Keine Teile maskiert, keine
  leere oder ungültig kodierte Folgezeile, mit Typprüfung alle Typen passend –
  sonst werden die Zeilen zurückgelegt (`unread_lines`) und normal geprüft.
- `cr`: einzelnes `\r` (nicht vor `\n`) im maskierten Feld → `\n`, sonst
  Leerzeichen bzw. entfernt am Feldrand/neben Leerzeichen. Ohne `--fix cr`
  ein Hinweis. Nicht bei CR-Dateien (dort ist `\r` das Zeilenende).
- `unclosed`: für `Item::Unclosed` (nur erste Zeile, Rest wird wie bisher neu
  gelesen). a) `"` am Zeilenende anhängen, b) öffnendes `"` als Zeichen:
  Feld neu maskiert (`"""offen"`). Übernommen wird die erste Variante mit
  fehlerfreier Zerlegung und genau der erwarteten Feldanzahl. Nicht für die
  Kopfzeile und nicht vor der ersten Zeile, die die Feldanzahl festlegt.
- `fill`: fehlende Felder als leere Felder am Zeilenende anhängen; läuft nach
  `join`. Leere Werte passen zu jedem Spaltentyp.
- Korrigierte Datensätze zählen als „repariert“ (Warnung, Exit-Code 1);
  Korrekturen werden nur gemeldet, wenn der Datensatz übernommen wird.

### Spaltentypen (opt-in)
Standardmäßig werden keine Typen geprüft. Aktivieren lässt sich die Prüfung auf
zwei Arten, die sich kombinieren lassen:

- `--type-check`: ein zusätzlicher erster Durchlauf lernt die Typen aus allen
  Datensätzen mit richtiger Feldanzahl.
- `--column-type SPALTE=TYP` (`-c`): Typ fest vorgeben, SPALTE als Name oder
  Nummer ab 1, TYP = `text`, `ganzzahl`, `zahl`, `datum` (auch englisch:
  `string`, `integer`, `number`, `date`). Mehrfach angebbar oder durch Komma
  getrennt: `-c Betrag=zahl,Datum=datum`. Ohne `--type-check` werden nur diese
  Spalten geprüft; mit `--type-check` hat die Vorgabe Vorrang vor dem erkannten
  Typ (z.B. `-c PLZ=text`, falls eine Spalte fälschlich als Zahl erkannt wird).
  Unbekannte Spalte oder unbekannter Typ → Exit-Code 2.

| Typ | Beispiele |
|---|---|
| Ganzzahl | `42`, `-7`, `007` |
| Zahl | `1,50`, `0.25`, `1.234,56`, `1,234,567.8` |
| Datum | `31.12.2026`, `1.2.26`, `2026-12-31`, `12/31/2026`, optional mit Uhrzeit (`2026-12-31T08:00:00Z`) |
| Text | alles andere |

Regel für die Erkennung: Eine Spalte bekommt einen Typ, wenn mindestens 5 Werte passen und
höchstens 5 % der Werte abweichen, **mindestens aber ein Ausreißer erlaubt ist**.
So wird auch in kleinen Dateien ein einzelner falscher Wert gefunden.
Leere Werte zählen nicht und passen zu jedem Typ. Ganzzahl nur, wenn alle Zahlen
der Spalte ganzzahlig sind.

Werte in normalen Zeilen, die nicht zum Typ passen, werden als **Warnung**
gemeldet. Die Zeile bleibt in `--out`, der Exit-Code ist 1. Bei aktiver
Typprüfung listet die Zusammenfassung alle Spalten mit Typ und Herkunft
(`erkannt`, `vorgegeben` oder `nicht geprüft`).

### Zeilenenden
Pro physischer Zeile wird das Zeilenende gezählt: LF (Linux), CRLF (Windows), CR
(klassisches Mac OS). Ist nicht jede Zeile LF, gibt es **einen** Hinweis für die
ganze Datei, an der ersten betroffenen Zeile und mit Anzahl je Art, z.B.
„CRLF (Windows) in 12 von 12 Zeilen“. Der Bericht steht am Ende der Befunde, da
die Zahlen erst nach dem Durchlauf feststehen. Die Zusammenfassung zeigt
`Zeilenenden: LF`, `CRLF (Windows)` oder `gemischt: …`.

`--out` schreibt immer LF: `\r\n` → `\n`, bei CR-Dateien auch `\r` → `\n`, und
zwar auch innerhalb mehrzeiliger maskierter Felder (wie `dos2unix`).

CR-Dateien: Enthält die Stichprobe kein `\n`, aber `\r`, werden physische
Zeilen an `\r` getrennt. Sonst ist ein einzelnes `\r` mitten in einer Zeile ein
Hinweis (`--fix cr` bereinigt es); im Bericht erscheint es als `␍`.

### Byte-Order-Mark (BOM)
- **Am Dateianfang:** wird erkannt (UTF-8, UTF-16LE/BE), beim Lesen übersprungen
  und als Hinweis gemeldet. Die Zusammenfassung zeigt `Kodierung: UTF-8 mit BOM`.
- **Passt nicht zu `--encoding`** (z.B. UTF-8-BOM, gelesen als Latin-1): Die BOM
  wird trotzdem übersprungen – früher landete sie als `ï»¿` im ersten
  Spaltennamen – und mit beiden Kodierungen gemeldet.
- **Am Anfang einer späteren Zeile** (typisch für aneinandergehängte Dateien,
  oder doppelte BOM am Dateianfang): wird entfernt und pro Zeile gemeldet. Nur
  am Anfang eines Datensatzes; innerhalb mehrzeiliger Felder bleibt U+FEFF Inhalt.
  Gilt, wenn intern UTF-8 verarbeitet wird (UTF-8- und UTF-16-Dateien).
- `--out` schreibt **nie** eine BOM.

### Wiederaufsetzen bei offenem Anführungszeichen
Ein Feld in Anführungszeichen darf Zeilenumbrüche enthalten. Bleibt es bis zum
Dateiende oder `--max-record-lines` offen, wird nur die erste Zeile als Fehler
gemeldet und die Prüfung ab der nächsten Zeile fortgesetzt – ein einzelnes
fehlerhaftes `"` verschluckt so nicht den Rest der Datei.

## Build

```
cargo build --release -p csvlint-cli                        # Windows: target/release/csvlint.exe
cargo build --release -p csvlint-gui                        # GUI:     target/release/csvlint-gui(.exe)
rustup target add x86_64-unknown-linux-musl                 # einmalig
cargo build --release -p csvlint-cli --target x86_64-unknown-linux-musl    # Linux: target/x86_64-unknown-linux-musl/release/csvlint
```

Der Linux-Build läuft direkt unter Windows: statisch gegen musl gelinkt, mit dem
von Rust mitgelieferten Linker `rust-lld` (`.cargo/config.toml`). Das Binary
hat keine Abhängigkeiten und läuft auf jeder x86_64-Linux-Distribution.
Release-Profil (`Cargo.toml`): LTO, `codegen-units = 1`, `panic = "abort"`,
`strip = true`.

Die GUI wird unter Linux nicht gegen musl gebaut: gpui lädt X11, Wayland und
Vulkan zur Laufzeit nach, das geht nur mit glibc. Das Binary hängt sonst nur von
der C-Bibliothek ab. Unter Windows hat die Release-GUI kein Konsolenfenster
(`windows_subsystem = "windows"`).

## CI (GitHub Actions)

- `.github/workflows/ci.yml` – bei Push auf `main` und Pull Requests:
  `cargo fmt --check`, `clippy -D warnings`, Tests unter Linux und Windows,
  statischer Linux-Build (musl) inkl. Probelauf mit `examples/beispiel.csv`,
  Webseite mit Browsertests in Chrome und Firefox.
- `.github/workflows/release.yml` – beim Push eines Tags `v*`: prüft, dass der
  Tag zur Version in `Cargo.toml` passt, testet, baut Linux (musl) und Windows,
  packt `.tar.gz` / `.zip` mit SHA-256-Prüfsumme und legt ein GitHub-Release an;
  dazu die Webseite als `csvlint-web-vX.Y.Z.zip`.
- `.github/actions/build-web` – baut die Webseite für beide Workflows;
  `wasm-bindgen` kommt als fertiges Binary in der Version aus `Cargo.lock`.

```
# neue Version veröffentlichen
# 1. version in Cargo.toml erhöhen und committen
git tag -a v0.2.0 -m "csvlint 0.2.0"
git push origin main v0.2.0
```

## Phasen

1. **Grundgerüst** ✅
2. **Robustere Prüfungen** ✅ – eigener Parser, Quote-Fehler, leere Zeilen,
   Kodierung (Erkennung, `--encoding`, `--out-encoding`), byte-genaue Ausgabe,
   Reparatur der Freitext-Spalte
2b. **Spaltentypen** ✅ – Erkennung (Ganzzahl, Zahl, Datum, Text), Typ-Warnungen,
   Plausibilitätsprüfung reparierter Zeilen; opt-in über `--type-check` und
   `--column-type`
2c. **Zeilenenden** ✅ – Erkennung LF/CRLF/CR, Hinweis, `--out` schreibt LF
2d. **BOM** ✅ – Hinweis bei BOM am Dateianfang, BOM-Konflikt mit `--encoding`,
   BOM im Dateiinneren; `--out` immer ohne BOM
3. **Ausgabe**
   - `--format text|json|csv` für den Bericht
   - `--max-errors N` / `--quiet`
   - Option `--out-bom` / `--no-bom` bei Konvertierung
4. **Erweiterte Validierung (optional)**
   - Schema-Datei (Spaltentypen, Pflichtfeld, Regex) statt vieler `--column-type`
   - Freitext-Spalte automatisch bestimmen: die Text-Spalte, bei der die
     Reparatur als einzige typkonsistent ist
   - weitere Typen: Wahrheitswert, Betrag mit Währung/Prozent
5. **Qualität & Auslieferung** ✅ – Release-Builds Windows/Linux, v0.1.0,
   CI und Release-Workflow (GitHub Actions)
6. **Modularisierung** ✅ – Cargo-Workspace mit `csvlint-core` (Bibliothek mit
   `run`, Fortschritt, Abbruch) und `csvlint-cli`
7. **GUI mit gpui** ✅ – Crate `csvlint-gui`: Datei öffnen (auch Drag & Drop),
   Einstellungen, Spalten mit Freitext/Typ, Befundliste mit Filter und Details,
   Fortschritt, Abbrechen, bereinigte Datei und Bericht speichern
7b. **Automatische Korrekturen** ✅ – `--fix trailing|quotes|eol|header|all`,
   Hinweise auf fehlendes Zeilenende und leere/doppelte Spaltennamen;
   in der GUI als Kontrollkästchen
7c. **Weitere Korrekturen** ✅ – umgebrochene Zeilen (`--fix join`), einzelnes CR
   (`--fix cr`), offene Anführungszeichen (`--fix unclosed`), fehlende Felder
   (`--fix fill`)
7d. **Browser** ✅ – `csvlint-web` als WebAssembly mit HTML-Oberfläche; offen
   ist ein Test in Safari (`docs/plan-webassembly.md`)
8. **GUI-Ausbau (optional)** – Tastaturkürzel, freie Eingabe von Trennzeichen,
   Einstellungen merken, zuletzt geöffnete Dateien, Vorschau der Datei

## Getroffene Entscheidungen
- Leere Zeilen werden übersprungen und nur als Hinweis im Bericht aufgeführt.
- Die Kopfzeile wird immer in die `--out`-Datei geschrieben, auch wenn sie Fehler hat.
- Reparierte Zeilen landen in `--out`, führen aber zu Exit-Code 1.
- Fallback-Kodierung bei ungültigem UTF-8 ist Windows-1252.
- Die Typprüfung ist opt-in (`--type-check`, `--column-type`); Typ-Abweichungen
  sind Warnungen (Zeile bleibt in `--out`), führen aber zu Exit-Code 1.
- Ohne Typprüfung werden Reparaturen über `--text-column` ungeprüft übernommen.
- Zeilenenden ungleich LF sind ein Hinweis (einer pro Datei); `--out` wandelt
  sie immer in LF um. Das ersetzt für Zeilenenden die byte-genaue Übernahme.
- `--out` wird immer ohne BOM geschrieben, auch bei `--out-encoding utf16`.
  BOMs sind Hinweise.
- Automatische Korrekturen sind opt-in (`--fix`) und auf eindeutige Fälle
  beschränkt; korrigierte Zeilen führen wie Reparaturen zu Exit-Code 1.
- Keine zeilenweise Kodierungskorrektur: Die Kodierung gilt für die ganze
  Datei. Eine Erkennung nach Mehrheit mit `--fix encoding` war in 0.3.0
  eingebaut und wurde wieder entfernt.
- Die Weboberfläche ist HTML statt gpui: Das Web-Backend von gpui 0.3 kennt weder
  Dateidialoge noch das Hineinziehen von Dateien.
- Zeilenenden und BOM sind nur Hinweise (Exit-Code bleibt 0): Es sind
  Formatfragen, die `--out` ohnehin bereinigt; typische Excel-/Windows-CSVs
  gelten damit nicht als fehlerhaft.

## Bekannte Grenzen
- Die Reparatur bleibt eine Heuristik: Passen nach dem Zusammenführen zufällig
  alle Typen (z.B. nur Text-Spalten hinter der Freitext-Spalte), wird auch eine
  aus anderem Grund verschobene Zeile „repariert“.
- Bei der Erkennung gilt eine Spalte mit zu wenigen Werten (weniger als 5
  passende) oder zu vielen Ausreißern als Text und wird nicht geprüft –
  Abhilfe: Typ per `--column-type` vorgeben.
- Bei `/`-Datumsangaben wird nicht zwischen T/M/J und M/T/J unterschieden.
- Bei UTF-16-Eingaben werden ungültige Byte-Folgen beim Umkodieren ersetzt
  und nicht als Fehler gemeldet.
- Shift_JIS u.ä. werden byteweise verarbeitet; `|` als Trennzeichen kann dort
  im zweiten Byte eines Zeichens vorkommen.
- `--fix join` erkennt keinen Umbruch in der letzten Spalte (die erste Teilzeile
  hat dann schon genug Felder). Fehlen in zwei aufeinanderfolgenden Zeilen
  wirklich Felder, kann `join` sie fälschlich zusammenführen; mit Typprüfung
  ist das unwahrscheinlicher.
- UTF-16-Ausgabe ohne BOM: Programme ohne Erkennung (z.B. Excel) lesen sie evtl.
  nicht richtig; csvlint selbst erkennt UTF-16 auch ohne BOM.
- GUI: Trennzeichen und Kodierungen nur aus den angebotenen Listen; seltene
  Trennzeichen oder Kodierungen gehen nur über die CLI. `--max-record-lines`
  ist nicht einstellbar (Standard 100).
- GUI: Alle Befunde werden im Speicher gehalten; bei Dateien mit Millionen
  fehlerhafter Zeilen wächst der Speicherbedarf entsprechend.
- GUI: Das Release-Profil verwendet `panic = "abort"`; ein Programmfehler im
  Prüf-Thread beendet daher die ganze Oberfläche statt nur den Lauf.
