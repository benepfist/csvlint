# csvlint – Plan

CLI-Werkzeug in Rust, das eine CSV-Datei validiert, fehlerhafte Zeilen meldet
und optional eine bereinigte Kopie schreibt.

## Aufruf

```
csvlint <DATEI> [-d <ZEICHEN>] [-e <KODIERUNG>] [-out <DATEI> [--out-encoding <KODIERUNG>]]
                [-report <DATEI>] [-t <SPALTE>] [--no-header] [--no-type-check]
                [--max-record-lines N]
```

| Parameter | Bedeutung |
|---|---|
| `<DATEI>` | zu prüfende CSV-Datei |
| `-d`, `--delimiter` | Trennzeichen (`,` `;` `\|` `tab` …); ohne Angabe automatische Erkennung |
| `-e`, `--encoding` | Kodierung der Eingabe (`utf8`, `latin1`, `windows-1252`, `utf16`, …); ohne Angabe automatische Erkennung |
| `-o`, `-out`, `--out` | schreibt eine neue Datei ohne fehlerhafte Zeilen; gültige Zeilen bleiben **byte-genau unverändert** |
| `--out-encoding` | Kodierung der `--out`-Datei (Standard: wie die Eingabe) – Konvertierung |
| `-r`, `-report`, `--report` | schreibt den Bericht in eine Datei statt nach stdout |
| `-t`, `--text-column` | Freitext-Spalte (Name oder Nummer ab 1) für die Reparatur nicht maskierter Trennzeichen |
| `--no-header` | erste Zeile ist keine Kopfzeile |
| `--no-type-check` | keine Spaltentypen erkennen und prüfen |
| `--max-record-lines` | max. physische Zeilen eines Datensatzes (Standard 100), siehe „Wiederaufsetzen“ |

Alle langen Optionen funktionieren auch mit einem Bindestrich (`-out`, `-report`,
`-encoding` …); sie werden vor clap umgeschrieben (`cli::normalize_args`).

**Exit-Codes:** `0` fehlerfrei · `1` Fehler oder Warnungen (fehlerhafte, reparierte Zeilen, Typ-Abweichungen) ·
`2` Laufzeitfehler (Datei fehlt, unbekannte Spalte …). Leere Zeilen beeinflussen
den Exit-Code nicht.

## Architektur

```
src/
  main.rs       Ablauf: Argumente → Kodierung → Trennzeichen → Validierung → Bericht → Exit-Code
  cli.rs        clap-Definition, Parsing von Trennzeichen, Einbindestrich-Optionen
  encoding.rs   Kodierung erkennen, BOM, strikt dekodieren, kodieren (inkl. UTF-16)
  delimiter.rs  Trennzeichen erkennen
  parse.rs      Zerlegung eines Datensatzes in Felder (RFC 4180) mit Quote-Fehlern
  records.rs    physische Zeilen → Datensätze (mehrzeilige Felder, leere Zeilen, Wiederaufsetzen)
  types.rs      Spaltentypen lernen (1. Durchlauf) und Werte prüfen
  validator.rs  Prüfungen, Reparatur der Freitext-Spalte (2. Durchlauf)
  output.rs     --out: Originalbytes durchreichen oder umkodieren
  report.rs     Textbericht und Zusammenfassung
tests/cli.rs    End-to-End-Tests des Binaries
```

- **Eigener Parser statt `csv`-Crate:** nötig, um die Originalbytes jeder Zeile
  zu behalten, Quote-Fehler zu erkennen und die Feldpositionen für die
  Reparatur zu kennen.
- **Streaming:** Die Datei wird zeilenweise gelesen (bei automatischer
  Kodierungserkennung einmal zusätzlich für die UTF-8-Prüfung).
- **Crates:** `clap`, `anyhow`, `encoding_rs`, `encoding_rs_io`.

### Kodierung
1. `--encoding` gesetzt → diese Kodierung (eine passende BOM wird übersprungen).
2. sonst: BOM (UTF-8, UTF-16LE/BE) → UTF-16 ohne BOM (Null-Byte-Muster) →
   ganze Datei gültiges UTF-8 → sonst **Windows-1252** (Obermenge von Latin-1).

ASCII-kompatible Kodierungen werden byteweise verarbeitet. Andere (UTF-16 …)
werden beim Lesen nach UTF-8 umkodiert und für `--out` zurückkodiert.

`--out`: ohne `--out-encoding` werden die Originalbytes geschrieben (inkl. BOM).
Mit Konvertierung wird eine BOM geschrieben, wenn die Quelle eine hatte oder das
Ziel UTF-16 ist. Nicht darstellbare Zeichen → Zeile wird als Fehler gemeldet und
nicht geschrieben.

### Prüfungen
| Befund | Schwere | in `--out` |
|---|---|---|
| leere Zeile (auch nur Leerzeichen) | Hinweis | nein (übersprungen) |
| Feldanzahl weicht von der Kopfzeile ab | Fehler | nein |
| ungültige Zeichen für die Kodierung | Fehler | nein |
| `"` im maskierten Feld nicht verdoppelt (`"er sagte "nein""`) | Fehler | nein |
| Anführungszeichen nicht geschlossen | Fehler | nein |
| zu viele Felder, mit `--text-column` repariert | Warnung | ja, repariert |
| zu viele Felder, Reparatur passt nicht zu den Spaltentypen | Fehler | nein |
| Wert passt nicht zum Spaltentyp | Warnung | ja |
| Zeichen in `--out-encoding` nicht darstellbar | Fehler | nein |

### Nicht maskierte Trennzeichen in Freitext
Ohne `--text-column`: Zeilen mit zu vielen Feldern werden mit dem Hinweis auf ein
mögliches nicht maskiertes Trennzeichen gemeldet.

Mit `--text-column <SPALTE>`: Hat eine Zeile `k` Felder zu viel, werden die
Felder `SPALTE … SPALTE+k` zu einem Feld zusammengeführt und in
Anführungszeichen gesetzt (enthaltene `"` werden verdoppelt). Alle übrigen Bytes
der Zeile bleiben unverändert. Eindeutig ist das nur bei **einer**
Freitext-Spalte; sind Teile bereits maskiert, wird nicht repariert.

Die Reparatur wird nur übernommen, wenn danach alle typisierten Spalten (außer
der Freitext-Spalte) zum Spaltentyp passen. Sonst ist die Zeile ein Fehler mit
Begründung, z.B. „'viele' in Spalte 'Betrag' ist kein Wert vom Typ Zahl“.

### Spaltentypen
Ein zusätzlicher erster Durchlauf lernt die Typen aus allen Datensätzen mit
richtiger Feldanzahl (abschaltbar mit `--no-type-check`).

| Typ | Beispiele |
|---|---|
| Ganzzahl | `42`, `-7`, `007` |
| Zahl | `1,50`, `0.25`, `1.234,56`, `1,234,567.8` |
| Datum | `31.12.2026`, `1.2.26`, `2026-12-31`, `12/31/2026`, optional mit Uhrzeit (`2026-12-31T08:00:00Z`) |
| Text | alles andere |

Regel: Eine Spalte bekommt einen Typ, wenn mindestens 5 Werte passen und
höchstens 5 % der Werte abweichen, **mindestens aber ein Ausreißer erlaubt ist**.
So wird auch in kleinen Dateien ein einzelner falscher Wert gefunden.
Leere Werte zählen nicht und passen zu jedem Typ. Ganzzahl nur, wenn alle Zahlen
der Spalte ganzzahlig sind.

Werte in normalen Zeilen, die nicht zum Typ passen, werden als **Warnung**
gemeldet. Die Zeile bleibt in `--out`, der Exit-Code ist 1. Die erkannten Typen
stehen in der Zusammenfassung des Berichts.

### Wiederaufsetzen bei offenem Anführungszeichen
Ein Feld in Anführungszeichen darf Zeilenumbrüche enthalten. Bleibt es bis zum
Dateiende oder `--max-record-lines` offen, wird nur die erste Zeile als Fehler
gemeldet und die Prüfung ab der nächsten Zeile fortgesetzt – ein einzelnes
fehlerhaftes `"` verschluckt so nicht den Rest der Datei.

## Phasen

1. **Grundgerüst** ✅
2. **Robustere Prüfungen** ✅ – eigener Parser, Quote-Fehler, leere Zeilen,
   Kodierung (Erkennung, `--encoding`, `--out-encoding`), byte-genaue Ausgabe,
   Reparatur der Freitext-Spalte
2b. **Spaltentypen** ✅ – Erkennung (Ganzzahl, Zahl, Datum, Text), Typ-Warnungen,
   Plausibilitätsprüfung reparierter Zeilen
3. **Ausgabe**
   - `--format text|json|csv` für den Bericht
   - `--max-errors N` / `--quiet`
   - Option `--out-bom` / `--no-bom` bei Konvertierung
4. **Erweiterte Validierung (optional)**
   - Spaltentypen explizit vorgeben (`--column-type Datum=datum` oder Schema-Datei
     mit Pflichtfeld, Regex), statt sie nur aus den Daten zu lernen
   - Freitext-Spalte automatisch bestimmen: die Text-Spalte, bei der die
     Reparatur als einzige typkonsistent ist
   - weitere Typen: Wahrheitswert, Betrag mit Währung/Prozent
   - doppelte/leere Spaltennamen in der Kopfzeile
5. **Qualität & Auslieferung**
   - CI (GitHub Actions: fmt, clippy, test), Release-Builds für Windows/Linux

## Getroffene Entscheidungen
- Leere Zeilen werden übersprungen und nur als Hinweis im Bericht aufgeführt.
- Die Kopfzeile wird immer in die `--out`-Datei geschrieben, auch wenn sie Fehler hat.
- Reparierte Zeilen landen in `--out`, führen aber zu Exit-Code 1.
- Fallback-Kodierung bei ungültigem UTF-8 ist Windows-1252.
- Spaltentypen werden aus den Daten gelernt; Typ-Abweichungen sind Warnungen
  (Zeile bleibt in `--out`), führen aber zu Exit-Code 1.

## Bekannte Grenzen
- Die Reparatur bleibt eine Heuristik: Passen nach dem Zusammenführen zufällig
  alle Typen (z.B. nur Text-Spalten hinter der Freitext-Spalte), wird auch eine
  aus anderem Grund verschobene Zeile „repariert“.
- Gibt es zu wenige Werte (weniger als 5 passende) oder zu viele Ausreißer, gilt
  die Spalte als Text und wird nicht geprüft.
- Bei `/`-Datumsangaben wird nicht zwischen T/M/J und M/T/J unterschieden.
- Bei UTF-16-Eingaben werden ungültige Byte-Folgen beim Umkodieren ersetzt
  und nicht als Fehler gemeldet.
- Shift_JIS u.ä. werden byteweise verarbeitet; `|` als Trennzeichen kann dort
  im zweiten Byte eines Zeichens vorkommen.
