# csvlint

<img src="assets/csvlint.png" alt="csvlint-Icon: rostfarbene Krabbe mit Monokel, liest eine Liste" width="96" align="right">

Werkzeug in Rust, das CSV-Dateien prüft, fehlerhafte Zeilen meldet und auf Wunsch
eine bereinigte Kopie schreibt – als Kommandozeilenprogramm (`csvlint`), mit
grafischer Oberfläche (`csvlint-gui`) und als Webseite im Browser (`csvlint-web`).

- erkennt **Trennzeichen**, **Zeichenkodierung**, **Zeilenenden** und **BOM** automatisch
- findet falsche Feldanzahl, fehlerhafte Anführungszeichen und ungültige Zeichen
- repariert **nicht maskierte Trennzeichen** in Freitext-Spalten
- prüft auf Wunsch **Spaltentypen** (Ganzzahl, Zahl, Datum)
- schreibt gültige Zeilen **byte-genau** in eine neue Datei – mit Linux-Zeilenenden und ohne BOM
- Kommandozeile als einzelnes Binary ohne Abhängigkeiten für Windows und Linux
- grafische Oberfläche mit Befundliste, Filter, Fortschritt und Abbrechen
- im Browser als WebAssembly: Die Datei wird lokal geprüft und nicht hochgeladen

## Installation

### Fertiges Binary

Auf der Release-Seite des Repositorys liegen Archive für

| Plattform | Datei | Inhalt |
|---|---|---|
| Windows x86_64 | `csvlint-vX.Y.Z-x86_64-pc-windows-msvc.zip` | `csvlint.exe`, `csvlint-gui.exe` |
| Linux x86_64 (statisch, jede Distribution) | `csvlint-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz` | `csvlint` |
| Linux x86_64 (glibc) | `csvlint-gui-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz` | `csvlint-gui`, `csvlint.desktop`, Icon |
| Browser | `csvlint-web-vX.Y.Z.zip` | statische Webseite für einen eigenen Webserver, siehe [Im Browser](#im-browser) |

Zu jedem Archiv gibt es eine `.sha256`-Datei mit der Prüfsumme. Die Programme
auspacken und in einen Ordner im `PATH` legen. Die GUI braucht unter Linux eine
grafische Sitzung (X11 oder Wayland) und einen Grafiktreiber mit Vulkan.

Damit die GUI unter Linux im Anwendungsmenü mit Icon erscheint und sich CSV-Dateien
mit ihr öffnen lassen (im ausgepackten Ordner, nur für den eigenen Benutzer):

```sh
install -Dm755 csvlint-gui     ~/.local/bin/csvlint-gui
install -Dm644 csvlint.desktop ~/.local/share/applications/csvlint.desktop
install -Dm644 csvlint.svg     ~/.local/share/icons/hicolor/scalable/apps/csvlint.svg
install -Dm644 csvlint.png     ~/.local/share/icons/hicolor/256x256/apps/csvlint.png
update-desktop-database ~/.local/share/applications 2>/dev/null || true
```

`~/.local/bin` muss im `PATH` liegen. Der Name `csvlint.desktop` passt zur
App-ID des Fensters (`csvlint`); so ordnen Taskleiste und Dock das Fenster dem
Icon zu.

### Aus dem Quellcode

Voraussetzung: [Rust](https://rustup.rs) (stable).

```sh
cargo build --release -p csvlint-cli   # → target/release/csvlint(.exe)
cargo build --release -p csvlint-gui   # → target/release/csvlint-gui(.exe)
```

Die GUI nutzt [gpui](https://gpui.rs); der erste Build dauert einige Minuten.

Webseite bauen (braucht zusätzlich [Node.js](https://nodejs.org) ab Version 22):

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked --version 0.2.130   # Version wie in Cargo.lock
node crates/csvlint-web/build.mjs                           # → target/web
npx serve target/web                                        # lokal ausprobieren
```

Linux-Binary unter Windows bauen (statisch gegen musl, ohne zusätzlichen Linker):

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release -p csvlint-cli --target x86_64-unknown-linux-musl
# → target/x86_64-unknown-linux-musl/release/csvlint
```

## Schnellstart

```sh
# Datei prüfen, Bericht auf stdout
csvlint daten.csv

# bereinigte Datei schreiben, Bericht in eine Datei
csvlint daten.csv -out sauber.csv -report bericht.txt

# Trennzeichen und Kodierung vorgeben
csvlint daten.csv -d ";" -e latin1

# nicht maskierte Trennzeichen in der Spalte "Beschreibung" reparieren,
# Betrag und Datum auf ihren Typ prüfen
csvlint daten.csv -t Beschreibung -c Betrag=zahl,Datum=datum -out sauber.csv

# eindeutige Formfehler automatisch korrigieren
csvlint daten.csv --fix all -out sauber.csv
```

Lange Optionen funktionieren mit einem oder zwei Bindestrichen:
`-out` und `--out` sind gleichwertig.

## Grafische Oberfläche

![csvlint-gui mit der Beispieldatei](docs/gui.png)

```sh
csvlint-gui                  # Fenster öffnen, Datei wählen oder hineinziehen
csvlint-gui daten.csv        # Datei direkt öffnen und prüfen
```

- **Datei öffnen** über die Schaltfläche oder per Drag & Drop. Die Prüfung startet
  sofort; Kodierung, Trennzeichen und Zeilenenden werden erkannt.
- **Einstellungen** links: Trennzeichen, Kodierung, Kopfzeile, Typprüfung und
  automatische Korrekturen (wie `--fix`).
  Jede Änderung prüft die Datei sofort neu.
- **Spalten:** „Freitext“ wählt die Spalte für die Reparatur nicht maskierter
  Trennzeichen (wie `--text-column`). Ein Klick auf den Typ schaltet durch
  Text, Ganzzahl, Zahl, Datum (wie `--column-type`); mit Typprüfung steht dort
  der erkannte Typ.
- **Befunde** erscheinen schon während der Prüfung. Fehler, Warnungen und
  Hinweise lassen sich einzeln ein- und ausblenden; ein Klick auf eine Zeile
  zeigt Meldung und Inhalt vollständig. Die betroffene Stelle im Inhalt (z.B.
  überzählige Felder, das falsch maskierte Feld, der Wert mit falschem Typ)
  ist in Liste und Detailansicht farbig hervorgehoben. Die Detailansicht zeigt
  die Zeile wahlweise wie in der Datei oder als **Tabelle** (ein Feld je Zeile
  mit Spaltenname; fehlende und überzählige Felder rot).
- **Manuell korrigieren:** öffnet die Zeile in einem Editor. Während der
  Eingabe zeigt er Feldanzahl, Anführungszeichen-Fehler und nicht darstellbare
  Zeichen sowie die Felder als Tabelle. „Übernehmen“ (Enter) prüft neu; die
  Korrektur gilt für Prüfung und bereinigte Datei, die Originaldatei bleibt
  unverändert. `⏎` steht für einen Zeilenumbruch im Feld, ein leerer Inhalt
  entfernt die Zeile. Korrekturen sind in der Seitenleiste aufgeführt und
  lassen sich einzeln oder alle verwerfen; beim Öffnen einer anderen Datei
  entfallen sie.
- **Darstellung:** Hell, Dunkel oder „System“ (Standard), das der Einstellung
  des Betriebssystems folgt und einen Wechsel dort sofort übernimmt. Die Auswahl
  steht unten in der Seitenleiste und gilt bis zum Schließen des Programms.
- **Bereinigte Datei speichern…** schreibt dieselbe Datei wie `--out`,
  **Bericht speichern…** denselben Textbericht wie `--report`.
- Große Dateien: Fortschrittsbalken und **Abbrechen**; eine abgebrochene
  bereinigte Datei wird nicht geschrieben.

## Im Browser

**Direkt benutzen: <https://benepfist.github.io/csvlint/>**

![csvlint im Browser mit der Beispieldatei](docs/web.png)

`csvlint-web` ist eine statische Webseite mit derselben Prüflogik. Die Prüfung
läuft als WebAssembly im Browser: **Die CSV-Datei verlässt das Gerät nicht.**
Bericht und bereinigte Datei sind dieselben wie bei der Kommandozeile.

- Bedienung und Einstellungen wie in der Desktop-Oberfläche, einschließlich
  Tabellenansicht und manueller Korrektur einzelner Zeilen. Korrekturen gelten,
  bis eine andere Datei geöffnet oder die Seite neu geladen wird.
- Browser: aktuelle Versionen von Chrome, Edge und Firefox (ab 123 bzw. 120).
  Safari (ab 17.5) sollte funktionieren, ist aber noch nicht getestet.
- Zeichen, die in der Kodierung der bereinigten Datei fehlen, werden erst beim
  Speichern gemeldet; die Zeilen fehlen dann in der Datei.

Die Seite zeigt immer das neueste Release.

**Selbst bereitstellen:** Archiv auspacken und den Ordner über einen beliebigen
Webserver ausliefern. Dateien vom Typ `.wasm` sollten als `application/wasm`
ausgeliefert werden. Direkt aus dem Dateisystem (`file://`) läuft die Seite nicht.

## Beispiel

Für [`examples/beispiel.csv`](examples/beispiel.csv):

```
$ csvlint examples/beispiel.csv -t Beschreibung -c Betrag=zahl,Datum=datum
Zeile 3 [Warnung]: nicht maskiertes Trennzeichen in Spalte 'Beschreibung': 3 Felder zusammengeführt | 2;Schraube; verzinkt; M8;0,10;02.03.2026
Zeile 4 [Hinweis]: leere Zeile übersprungen
Zeile 5 [Fehler]: erwartet 4 Felder, gefunden 5; Reparatur über Spalte 'Beschreibung' verworfen, da 'viele' in Spalte 'Betrag' kein Wert vom Typ Zahl ist | 3;Fehler;zu;viele;03.03.2026
Zeile 6 [Fehler]: Anführungszeichen in Feld 2 nicht korrekt maskiert | 4;"er sagte "nein"";7;04.03.2026
Zeile 7 [Fehler]: Anführungszeichen wird nicht geschlossen | 5;"nicht geschlossen;8;05.03.2026
Zeile 10 [Warnung]: 'gestern' in Spalte 'Datum' ist kein Wert vom Typ Datum | 8;Dübel;0,05;gestern
Zeile 1 [Hinweis]: Zeilenenden nicht im Linux-Format (LF): CRLF (Windows) in 12 von 12 Zeilen (--out schreibt LF)

Kodierung:         UTF-8 (erkannt)
Trennzeichen:      ';' (erkannt)
Zeilenenden:       CRLF (Windows)
Datensätze:        10
  gültig:          6
    davon mit Typ-Warnung: 1
  repariert:       1
  fehlerhaft:      3
Leere Zeilen:      1 (übersprungen)
Spaltentypen:
  'id': nicht geprüft
  'Beschreibung': nicht geprüft
  'Betrag': Zahl (vorgegeben)
  'Datum': Datum (vorgegeben)
```

## Optionen

| Option | Bedeutung |
|---|---|
| `<DATEI>` | zu prüfende CSV-Datei |
| `-d`, `--delimiter <ZEICHEN>` | Trennzeichen, z.B. `,` `;` `\|` `~` oder `tab`. Ohne Angabe: automatisch |
| `-e`, `--encoding <KODIERUNG>` | Kodierung der Eingabe, z.B. `utf8`, `latin1`, `windows-1252`, `utf16`. Ohne Angabe: automatisch |
| `-o`, `--out <DATEI>` | bereinigte Datei ohne fehlerhafte Zeilen schreiben |
| `--out-encoding <KODIERUNG>` | Kodierung der `--out`-Datei (Standard: wie die Eingabe) |
| `-r`, `--report <DATEI>` | Bericht in eine Datei statt nach stdout; auf stderr erscheint dann eine Kurzfassung |
| `-t`, `--text-column <SPALTE>` | Freitext-Spalte (Name oder Nummer ab 1) für die Reparatur nicht maskierter Trennzeichen |
| `--type-check` | Spaltentypen aus den Daten erkennen und prüfen |
| `-c`, `--column-type <SPALTE=TYP>` | Spaltentyp vorgeben: `text`, `ganzzahl`, `zahl`, `datum`. Mehrfach oder kommagetrennt |
| `-f`, `--fix <KORREKTUR>` | automatische Korrekturen: `trailing`, `quotes`, `eol`, `header`, `join`, `cr`, `unclosed`, `fill` oder `all`. Mehrfach oder kommagetrennt, siehe [Automatische Korrekturen](#automatische-korrekturen) |
| `--no-header` | die erste Zeile ist keine Kopfzeile |
| `--max-record-lines <N>` | max. Zeilen eines mehrzeiligen Felds, bevor ein offenes `"` als Fehler gilt (Standard 100) |
| `-h`, `--help` / `-V`, `--version` | Hilfe / Version |

## Exit-Codes

| Code | Bedeutung |
|---|---|
| `0` | keine Fehler und keine Warnungen (Hinweise sind erlaubt) |
| `1` | Fehler oder Warnungen gefunden |
| `2` | Laufzeitfehler, z.B. Datei nicht lesbar, unbekannte Spalte in `-t`/`-c` |

Damit lässt sich csvlint direkt in Skripten und CI-Pipelines einsetzen:

```sh
csvlint import.csv -out import_sauber.csv -report pruefung.txt || echo "Bitte pruefung.txt ansehen"
```

## Was geprüft wird

| Befund | Schwere | in `--out` |
|---|---|---|
| Feldanzahl weicht von der Kopfzeile ab | Fehler | nein |
| `"` im maskierten Feld nicht verdoppelt, z.B. `"er sagte "nein""` | Fehler | nein |
| … mit `--fix quotes` maskiert | Warnung | ja, korrigiert |
| zu viele Felder, nur leere am Zeilenende, mit `--fix trailing` entfernt | Warnung | ja, korrigiert |
| Anführungszeichen nicht geschlossen | Fehler | nein; mit `--fix unclosed` repariert |
| ungültige Zeichen für die Kodierung | Fehler | nein |
| zu wenige Felder, Zeile umgebrochen | Fehler | nein; mit `--fix join` zusammengeführt |
| zu wenige Felder | Fehler | nein; mit `--fix fill` leer aufgefüllt |
| Zeichen in `--out-encoding` nicht darstellbar | Fehler | nein |
| zu viele Felder, über `--text-column` repariert | Warnung | ja, repariert |
| zu viele Felder, Reparatur passt nicht zu den Spaltentypen | Fehler | nein |
| Wert passt nicht zum Spaltentyp | Warnung | ja |
| leere Zeile | Hinweis | nein |
| Zeilenenden nicht LF (CRLF, CR) – einmal pro Datei | Hinweis | ja, mit LF |
| BOM am Dateianfang – einmal pro Datei | Hinweis | ja, ohne BOM |
| BOM am Anfang einer späteren Zeile (z.B. aneinandergehängte Dateien) | Hinweis | ja, BOM entfernt |
| letzte Zeile ohne Zeilenende | Hinweis | ja; mit `--fix eol` mit LF |
| leerer oder doppelter Spaltenname in der Kopfzeile | Hinweis | ja; mit `--fix header` umbenannt |
| einzelnes CR (`\r`) mitten in der Zeile | Hinweis | ja; mit `--fix cr` bereinigt |

Ein nicht geschlossenes Anführungszeichen verschluckt nicht den Rest der Datei:
Gemeldet wird nur die betroffene Zeile, die Prüfung setzt in der nächsten Zeile
wieder auf.

## Details

### Automatische Erkennung

- **Kodierung:** BOM → UTF-16 ohne BOM → gültiges UTF-8 (ganze Datei) → sonst
  Windows-1252 (deckt Latin-1 ab). Mit `-e` vorgeben, wenn die Erkennung danebenliegt.
- **Trennzeichen:** `,` `;` TAB `|` `~` – gewählt wird das Zeichen, das in den ersten
  Zeilen am gleichmäßigsten vorkommt; Zeichen in Anführungszeichen zählen nicht.
- **Zeilenenden:** LF, CRLF und CR (klassisches Mac OS) werden erkannt.

### Die `--out`-Datei

- enthält die Kopfzeile und alle gültigen (ggf. reparierten) Zeilen,
- übernimmt jede Zeile **byte-genau** – Anführungszeichen, Leerzeichen und
  Kodierung bleiben, wie sie sind,
- schreibt immer **LF**-Zeilenenden und **keine BOM**,
- kodiert mit `--out-encoding` um, z.B. von Latin-1 nach UTF-8.

> Hinweis: Excel erkennt UTF-8-Dateien ohne BOM beim Doppelklick nicht und zeigt
> Umlaute falsch an. Über *Daten → Aus Text/CSV* lässt sich die Datei korrekt als
> UTF-8 importieren.

### Nicht maskierte Trennzeichen reparieren

Steht das Trennzeichen in einem Freitext ohne Anführungszeichen, hat die Zeile zu
viele Felder:

```
id;Beschreibung;Betrag
2;Schraube; verzinkt; M8;0,10
```

Mit `-t Beschreibung` werden die überzähligen Felder in dieser Spalte
zusammengeführt und maskiert; der Rest der Zeile bleibt unverändert:

```
2;"Schraube; verzinkt; M8";0,10
```

Das ist eine Heuristik. Hat eine Zeile aus einem anderen Grund zu viele Felder,
würde sie ebenfalls „repariert“. Mit Typprüfung (`--type-check` oder `-c`) wird
eine Reparatur nur übernommen, wenn danach alle Spalten zu ihrem Typ passen.

### Automatische Korrekturen

Mit `--fix` (in der GUI: „Automatische Korrekturen“) korrigiert csvlint
eindeutige Formfehler, statt die Zeile zu verwerfen. Standardmäßig ist keine
Korrektur aktiv.

| Korrektur | vorher | nachher |
|---|---|---|
| `trailing` – leere Felder am Zeilenende entfernen | `1;Meier;5;` | `1;Meier;5` |
| `quotes` – nicht verdoppelte `"` im maskierten Feld verdoppeln | `"er sagte "nein""` | `"er sagte ""nein"""` |
| `eol` – fehlendes Zeilenende am Dateiende ergänzen | `3;c` (Dateiende) | `3;c` + LF |
| `header` – leere und doppelte Spaltennamen eindeutig machen | `id;;Name;name` | `id;Spalte_2;Name;name_2` |
| `join` – umgebrochene Zeile zusammenführen | `4;Text mit` / `Umbruch;5` | `4;"Text mit⏎Umbruch";5` |
| `cr` – einzelnes CR mitten in der Zeile bereinigen | `1;a␍b` | `1;a b` |
| `unclosed` – nicht geschlossenes Anführungszeichen reparieren | `5;"offen;8` | `5;"""offen";8` |
| `fill` – fehlende Felder am Zeilenende leer auffüllen | `2;Huber` | `2;Huber;` |

- `trailing` entfernt nur leere Felder (auch `""`) und nur so viele, wie die
  Zeile zu viel hat. Bleiben danach noch zu viele Felder, kann `--text-column`
  den Rest reparieren.
- `quotes` wird nur übernommen, wenn die Zeile danach sauber zerlegt werden
  kann und die Feldanzahl stimmt.
- Korrigierte Zeilen zählen als „repariert“ (Warnung, Exit-Code 1). Fehlendes
  Zeilenende und Spaltennamen sind Hinweise.
- Der Bericht zeigt immer die **Originalzeile**; geändert wird nur die
  betroffene Stelle, der Rest bleibt byte-genau.
- Die neuen Spaltennamen gelten auch für `-t` und `-c`.
- `join` hängt Folgezeilen an, bis die Feldanzahl genau passt (höchstens 10);
  das zusammengeführte Feld wird maskiert, der Zeilenumbruch bleibt darin
  erhalten. Mit Typprüfung nur, wenn danach alle Typen passen. Ein Umbruch in
  der **letzten** Spalte ist so nicht erkennbar, weil die erste Teilzeile
  schon genug Felder hat.
- `cr`: In maskierten Feldern wird das CR zum Zeilenumbruch, sonst zum
  Leerzeichen; am Feldrand oder neben einem Leerzeichen entfällt es. Im
  Bericht erscheint es als `␍`.
- `unclosed` schließt das Feld am Zeilenende oder übernimmt das öffnende `"`
  als Zeichen in den Wert – je nachdem, wobei die Zeile danach genau die
  erwartete Feldanzahl hat (Schließen hat Vorrang). Passt keine Variante,
  bleibt die Zeile ein Fehler. Zwei offene Anführungszeichen in verschiedenen
  Zeilen bilden zusammen ein mehrzeiliges Feld (RFC 4180) und gelten nicht
  als offen.
- `fill` ergänzt leere Felder am Zeilenende. Mit `join` zusammen wird zuerst
  versucht, eine umgebrochene Zeile zusammenzuführen. `fill` macht den
  Datensatz formal gültig, die Werte fehlen aber weiterhin.

### Spaltentypen

Die Typprüfung ist **opt-in**:

- `--type-check` lernt die Typen aus den Daten (zusätzlicher Lesedurchlauf).
  Eine Spalte bekommt einen Typ, wenn mindestens 5 Werte passen und höchstens
  5 % (mindestens aber ein Wert) abweichen.
- `-c SPALTE=TYP` gibt den Typ fest vor und hat Vorrang vor der Erkennung,
  z.B. `-c PLZ=text`, wenn Postleitzahlen fälschlich als Zahl erkannt werden.

| Typ | Beispiele |
|---|---|
| `ganzzahl` | `42`, `-7`, `007` |
| `zahl` | `1,50`, `0.25`, `1.234,56`, `1,234,567.8` |
| `datum` | `31.12.2026`, `1.2.26`, `2026-12-31`, `12/31/2026`, auch mit Uhrzeit |
| `text` | alles |

Leere Werte passen zu jedem Typ.

## Entwicklung

```sh
cargo test --workspace                  # Unit- und End-to-End-Tests
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings

# Webseite: nach build.mjs, mit Chrome/Edge oder dem Argument firefox
node crates/csvlint-web/tests/browser.mjs   # Vergleich mit der Kommandozeile
node crates/csvlint-web/tests/ui.mjs        # Bedienung der Seite
```

Der Code ist ein Cargo-Workspace:

| Crate | Inhalt |
|---|---|
| `crates/csvlint-core` | die gesamte Prüflogik als Bibliothek – ohne Abhängigkeit von CLI oder GUI |
| `crates/csvlint-cli` | die Kommandozeile (Binary `csvlint`) |
| `crates/csvlint-gui` | die grafische Oberfläche mit gpui (Binary `csvlint-gui`) |
| `crates/csvlint-web` | die Webseite: WebAssembly-Bindings und HTML-Oberfläche |
| `assets` | Programm-Icon: `csvlint.svg` (Quelle), daraus `csvlint.ico` (16–256 px) und `csvlint.png`; `csvlint.desktop` für Linux |

CLI, GUI und Webseite nutzen nur `csvlint-core`:
`csvlint_core::run(&options, &control, |issue| …)` führt einen kompletten
Prüflauf aus, meldet Befunde laufend über den Callback und lässt sich über
`Control` beobachten und abbrechen. Ohne Dateipfade geht dasselbe mit
`csvlint_core::run_source`.

Unter Windows betten die `build.rs` von CLI und GUI `assets/csvlint.ico` als
Ressource 1 ein (`embed-resource`); gpui verwendet sie auch als Fenster-Icon.
Nach einer Änderung am SVG müssen `.ico` und `.png` neu erzeugt werden.

GitHub Actions prüft jeden Push auf `main` und jeden Pull Request
(`.github/workflows/ci.yml`). Ein gepushter Tag `vX.Y.Z` baut die Binaries und
das Web-Paket und legt ein GitHub-Release an (`.github/workflows/release.yml`); der Tag muss zur
Version in `Cargo.toml` passen.

Architektur, Entscheidungen und bekannte Grenzen stehen in [`PLAN.md`](PLAN.md).
