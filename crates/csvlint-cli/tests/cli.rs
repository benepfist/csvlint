//! End-to-End-Tests für das csvlint-Binary.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// Eigenes Temp-Verzeichnis pro Test.
fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("csvlint-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn csvlint(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_csvlint"))
        .args(args)
        .output()
        .unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn latin1_crlf_out_keeps_bytes_but_converts_line_endings() {
    let dir = tmp("latin1");
    let input = dir.join("in.csv");
    let out = dir.join("out.csv");
    let report = dir.join("report.txt");
    fs::write(
        &input,
        b"Name;Ort;Betrag\r\nM\xfcller;\"K\xf6ln, Innenstadt\";1,50\r\n\r\nFehler;zu;viele;Felder\r\nWei\xdf;Graz;2\r\n",
    )
    .unwrap();

    let o = csvlint(&[
        input.as_os_str(),
        "-out".as_ref(),
        out.as_os_str(),
        "-report".as_ref(),
        report.as_os_str(),
    ]);
    assert_eq!(
        o.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(
        stdout(&o).is_empty(),
        "Bericht darf nicht auf stdout landen"
    );

    // Kodierung und Inhalt unverändert, Zeilenenden als LF
    assert_eq!(
        fs::read(&out).unwrap(),
        b"Name;Ort;Betrag\nM\xfcller;\"K\xf6ln, Innenstadt\";1,50\nWei\xdf;Graz;2\n"
    );
    let report = fs::read_to_string(&report).unwrap();
    assert!(
        report.contains(
            "Zeile 1 [Hinweis]: Zeilenenden nicht im Linux-Format (LF): CRLF (Windows) in 5 von 5 Zeilen"
        ),
        "{report}"
    );
    assert!(
        report.contains("Zeilenenden:       CRLF (Windows)\n"),
        "{report}"
    );
    assert!(
        report.contains("Zeile 3 [Hinweis]: leere Zeile"),
        "{report}"
    );
    assert!(
        report.contains("Zeile 4 [Fehler]: erwartet 3 Felder, gefunden 4"),
        "{report}"
    );
    assert!(report.contains("windows-1252 (erkannt)"), "{report}");
    assert!(report.contains("';' (erkannt)"), "{report}");
}

#[test]
fn utf16_input_with_conversion_and_repair() {
    let dir = tmp("utf16");
    let input = dir.join("in.csv");
    let out = dir.join("out.csv");
    let text = "id\tText\tWert\n1\tÄpfel\t3\n2\tBirnen\tgrün\t4\n";
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    fs::write(&input, bytes).unwrap();

    let o = csvlint(&[
        input.as_os_str(),
        "--out".as_ref(),
        out.as_os_str(),
        "--out-encoding".as_ref(),
        "utf8".as_ref(),
        "--text-column".as_ref(),
        "Text".as_ref(),
    ]);
    assert_eq!(o.status.code(), Some(1));
    let report = stdout(&o);
    assert!(
        report.contains("[Warnung]: nicht maskiertes Trennzeichen in Spalte 'Text'"),
        "{report}"
    );
    assert!(report.contains("UTF-16LE mit BOM (erkannt)"), "{report}");
    assert!(report.contains("TAB (erkannt)"), "{report}");
    assert!(
        report.contains("Zeile 1 [Hinweis]: Datei beginnt mit Byte-Order-Mark (BOM, UTF-16LE)"),
        "{report}"
    );

    // UTF-8 ohne BOM, obwohl die Quelle eine hatte
    assert_eq!(
        fs::read(&out).unwrap(),
        "id\tText\tWert\n1\tÄpfel\t3\n2\t\"Birnen\tgrün\"\t4\n".as_bytes()
    );
}

#[test]
fn utf8_bom_is_noted_and_not_written() {
    let dir = tmp("bom");
    let input = dir.join("in.csv");
    let out = dir.join("out.csv");
    // BOM am Anfang und eine weitere vor einer angehängten zweiten Datei
    fs::write(&input, "\u{feff}id;Name\n1;Ä\n\u{feff}2;Ö\n").unwrap();

    let o = csvlint(&[input.as_os_str(), "-out".as_ref(), out.as_os_str()]);
    assert_eq!(o.status.code(), Some(0), "BOM ist nur ein Hinweis");
    let report = stdout(&o);
    assert!(
        report.contains("Zeile 1 [Hinweis]: Datei beginnt mit Byte-Order-Mark (BOM, UTF-8); --out schreibt ohne BOM"),
        "{report}"
    );
    assert!(
        report.contains("Zeile 3 [Hinweis]: Byte-Order-Mark (U+FEFF) am Zeilenanfang entfernt"),
        "{report}"
    );
    assert!(
        report.contains("Kodierung:         UTF-8 mit BOM (erkannt)"),
        "{report}"
    );
    assert!(report.contains("BOM im Dateiinneren: 1"), "{report}");
    assert_eq!(fs::read_to_string(&out).unwrap(), "id;Name\n1;Ä\n2;Ö\n");
}

#[test]
fn bom_not_matching_explicit_encoding_is_skipped() {
    let dir = tmp("bommismatch");
    let input = dir.join("in.csv");
    let out = dir.join("out.csv");
    // UTF-8-BOM, aber als Latin-1 gelesen: früher landete "ï»¿" im Spaltennamen
    fs::write(&input, b"\xEF\xBB\xBFid;Ort\n1;K\xf6ln\n").unwrap();

    let o = csvlint(&[
        input.as_os_str(),
        "-e".as_ref(),
        "latin1".as_ref(),
        "-c".as_ref(),
        "id=ganzzahl".as_ref(),
        "-out".as_ref(),
        out.as_os_str(),
    ]);
    let report = stdout(&o);
    assert!(
        report.contains(
            "Datei beginnt mit Byte-Order-Mark für UTF-8, wird aber als windows-1252 gelesen (--encoding); BOM wird übersprungen"
        ),
        "{report}"
    );
    assert!(report.contains("'id': Ganzzahl (vorgegeben)"), "{report}");
    assert_eq!(fs::read(&out).unwrap(), b"id;Ort\n1;K\xf6ln\n");
}

#[test]
fn clean_file_exits_zero_and_explicit_options_win() {
    let dir = tmp("clean");
    let input = dir.join("in.csv");
    fs::write(&input, "a|b\n1|2\n").unwrap();
    let o = csvlint(&[
        input.as_os_str(),
        "-d".as_ref(),
        "|".as_ref(),
        "-e".as_ref(),
        "utf8".as_ref(),
    ]);
    assert_eq!(o.status.code(), Some(0));
    let report = stdout(&o);
    assert!(report.contains("Trennzeichen:      '|'\n"), "{report}");
    assert!(report.contains("Kodierung:         UTF-8\n"), "{report}");
}

#[test]
fn runtime_errors_exit_two() {
    let o = csvlint(&["gibt-es-nicht.csv".as_ref()]);
    assert_eq!(o.status.code(), Some(2));

    let dir = tmp("badcol");
    let input = dir.join("in.csv");
    fs::write(&input, "a;b\n1;2\n").unwrap();
    let o = csvlint(&[input.as_os_str(), "-text-column".as_ref(), "x".as_ref()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("nicht in der Kopfzeile gefunden"));
}

#[test]
fn implausible_repair_is_rejected_using_inferred_types() {
    let dir = tmp("types");
    let input = dir.join("in.csv");
    let out = dir.join("out.csv");
    fs::write(
        &input,
        "id;Text;Betrag\n1;a;1,50\n2;b;2\n3;c;0,99\n4;d;3,10\n5;e;7\n\
         6;Schraube; verzinkt;0,10\n7;Fehler;zu;viele\n8;f;x\n",
    )
    .unwrap();

    let base = [
        input.as_os_str(),
        "-t".as_ref(),
        "Text".as_ref(),
        "-out".as_ref(),
        out.as_os_str(),
    ];

    // Standard: keine Typprüfung, Reparatur wird ungeprüft übernommen
    let report = stdout(&csvlint(&base));
    assert!(
        report.contains("Zeile 8 [Warnung]: nicht maskiertes Trennzeichen"),
        "{report}"
    );
    assert!(!report.contains("Spaltentypen"), "{report}");

    // Opt-in: --type-check
    let mut args = base.to_vec();
    args.push("-type-check".as_ref());
    let o = csvlint(&args);
    assert_eq!(o.status.code(), Some(1));
    let report = stdout(&o);
    assert!(
        report.contains("Zeile 7 [Warnung]: nicht maskiertes Trennzeichen"),
        "{report}"
    );
    assert!(
        report.contains("Zeile 8 [Fehler]: erwartet 3 Felder, gefunden 4; Reparatur"),
        "{report}"
    );
    assert!(
        report.contains("Zeile 9 [Warnung]: 'x' in Spalte 'Betrag' ist kein Wert vom Typ Zahl"),
        "{report}"
    );
    assert!(report.contains("'Betrag': Zahl (erkannt)"), "{report}");
    let written = fs::read_to_string(&out).unwrap();
    assert!(written.contains("6;\"Schraube; verzinkt\";0,10\n"));
    assert!(!written.contains("Fehler"));
    assert!(
        written.contains("8;f;x\n"),
        "Zeilen mit Typ-Warnung bleiben erhalten"
    );
}

#[test]
fn column_types_can_be_given_explicitly() {
    let dir = tmp("coltype");
    let input = dir.join("in.csv");
    // nur 2 Datenzeilen: zu wenig für die Erkennung, Vorgabe greift trotzdem
    fs::write(&input, "id;Datum;Betrag\n1;31.12.2026;5\n2;morgen;x\n").unwrap();

    let o = csvlint(&[
        input.as_os_str(),
        "--column-type".as_ref(),
        "Datum=datum,3=zahl".as_ref(),
    ]);
    assert_eq!(o.status.code(), Some(1));
    let report = stdout(&o);
    assert!(
        report.contains("'morgen' in Spalte 'Datum' ist kein Wert vom Typ Datum"),
        "{report}"
    );
    assert!(
        report.contains("'x' in Spalte 'Betrag' ist kein Wert vom Typ Zahl"),
        "{report}"
    );
    assert!(report.contains("'id': nicht geprüft"), "{report}");
    assert!(report.contains("'Datum': Datum (vorgegeben)"), "{report}");

    // ungültiger Typ und unbekannte Spalte
    let o = csvlint(&[input.as_os_str(), "-c".as_ref(), "Datum=geld".as_ref()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("unbekannter Typ 'geld'"));
    let o = csvlint(&[input.as_os_str(), "-c".as_ref(), "Preis=zahl".as_ref()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("nicht in der Kopfzeile gefunden"));
}

#[test]
fn classic_mac_line_endings() {
    let dir = tmp("cr");
    let input = dir.join("in.csv");
    let out = dir.join("out.csv");
    fs::write(&input, "id;Text\r1;\"zwei\rZeilen\"\r2;b;zuviel\r3;c\r").unwrap();

    let o = csvlint(&[input.as_os_str(), "-out".as_ref(), out.as_os_str()]);
    assert_eq!(o.status.code(), Some(1));
    let report = stdout(&o);
    // Zeilen werden an CR getrennt, Zeilennummern stimmen
    assert!(
        report.contains("Zeile 4 [Fehler]: erwartet 2 Felder, gefunden 3"),
        "{report}"
    );
    assert!(
        report.contains("CR (klassisches Mac OS) in 5 von 5 Zeilen"),
        "{report}"
    );
    assert!(
        report.contains("Trennzeichen:      ';' (erkannt)"),
        "{report}"
    );
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        "id;Text\n1;\"zwei\nZeilen\"\n3;c\n"
    );
}

#[test]
fn lf_file_is_clean() {
    let dir = tmp("lf");
    let input = dir.join("in.csv");
    fs::write(&input, "a;b\n1;2\n").unwrap();
    let o = csvlint(&[input.as_os_str()]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    assert!(stdout(&o).contains("Zeilenenden:       LF\n"));
}

#[test]
fn excel_style_file_with_bom_and_crlf_exits_zero() {
    let dir = tmp("excel");
    let input = dir.join("in.csv");
    fs::write(&input, "\u{feff}id;Name\r\n1;Müller\r\n").unwrap();
    let o = csvlint(&[input.as_os_str()]);
    let report = stdout(&o);
    assert_eq!(o.status.code(), Some(0), "{report}");
    assert!(
        report.contains("[Hinweis]: Datei beginnt mit Byte-Order-Mark"),
        "{report}"
    );
    assert!(
        report.contains("[Hinweis]: Zeilenenden nicht im Linux-Format"),
        "{report}"
    );
    assert!(!report.contains("[Warnung]"), "{report}");
}

#[test]
fn no_report_file_is_left_behind_on_runtime_errors() {
    let dir = tmp("noreport");
    let report = dir.join("report.txt");
    let o = csvlint(&[
        dir.join("fehlt.csv").as_os_str(),
        "-report".as_ref(),
        report.as_os_str(),
    ]);
    assert_eq!(o.status.code(), Some(2));
    assert!(!report.exists(), "leere Berichtsdatei angelegt");
}

#[test]
fn fixes_repair_low_risk_problems() {
    let dir = tmp("fix");
    let input = dir.join("in.csv");
    let out = dir.join("out.csv");
    fs::write(
        &input,
        "id;;Name;name\n1;a;Meier;x;\n2;b;\"er sagte \"nein\"\";y\n3;c;d;e",
    )
    .unwrap();

    // ohne --fix: zwei fehlerhafte Zeilen, Hinweise auf die Korrekturen
    let o = csvlint(&[input.as_os_str(), "-out".as_ref(), out.as_os_str()]);
    assert_eq!(o.status.code(), Some(1));
    let text = stdout(&o);
    assert!(text.contains("(Korrektur: --fix header)"), "{text}");
    assert!(text.contains("(Korrektur: --fix eol)"), "{text}");
    assert_eq!(fs::read(&out).unwrap(), b"id;;Name;name\n3;c;d;e");

    // einzeln und per Komma kombinierbar, auch in Ein-Strich-Schreibweise
    let o = csvlint(&[
        input.as_os_str(),
        "-out".as_ref(),
        out.as_os_str(),
        "-fix".as_ref(),
        "trailing,quotes".as_ref(),
        "--fix".as_ref(),
        "eol".as_ref(),
        "-f".as_ref(),
        "header".as_ref(),
    ]);
    assert_eq!(
        o.status.code(),
        Some(1),
        "Korrekturen sind Warnungen: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let text = stdout(&o);
    assert!(text.contains("umbenannt in 'Spalte_2'"), "{text}");
    assert!(text.contains("umbenannt in 'name_2'"), "{text}");
    assert!(
        text.contains("leeres Feld am Zeilenende entfernt"),
        "{text}"
    );
    assert!(text.contains("Anführungszeichen maskiert"), "{text}");
    assert!(text.contains("Zeilenende ergänzt"), "{text}");
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        "id;Spalte_2;Name;name_2\n1;a;Meier;x\n2;b;\"er sagte \"\"nein\"\"\";y\n3;c;d;e\n"
    );

    // all = alles; unbekannte Namen werden abgelehnt
    let o = csvlint(&[input.as_os_str(), "--fix=all".as_ref()]);
    assert!(stdout(&o).contains("Zeilenende ergänzt"));
    let o = csvlint(&[input.as_os_str(), "--fix".as_ref(), "bla".as_ref()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("unbekannte Korrektur"));
}

#[test]
fn mixed_encoding_wrapped_lines_and_lone_cr() {
    let dir = tmp("fix2");
    let input = dir.join("in.csv");
    let out = dir.join("out.csv");
    // überwiegend UTF-8, eine Zeile Windows-1252, eine umgebrochene Zeile,
    // ein einzelnes CR
    let mut data = "Name;Ort;Notiz\nÄrger;Köln;über\nWeiß;Graz;a\rb\n"
        .as_bytes()
        .to_vec();
    data.extend_from_slice(b"M\xfcller;Ulm;x\n");
    data.extend_from_slice("Groß;Bad\nHonnef;y\n".as_bytes());
    fs::write(&input, &data).unwrap();

    let o = csvlint(&[input.as_os_str(), "-out".as_ref(), out.as_os_str()]);
    assert_eq!(o.status.code(), Some(1));
    let text = stdout(&o);
    assert!(text.contains("UTF-8 (erkannt)"), "{text}");
    assert!(text.contains("(Korrektur: --fix encoding)"), "{text}");
    assert!(text.contains("(Korrektur: --fix cr)"), "{text}");

    let o = csvlint(&[
        input.as_os_str(),
        "-out".as_ref(),
        out.as_os_str(),
        "--fix".as_ref(),
        "encoding,join,cr".as_ref(),
    ]);
    let text = stdout(&o);
    assert!(
        text.contains("Zeile war windows-1252-kodiert; nach UTF-8 umgewandelt"),
        "{text}"
    );
    assert!(text.contains("2 Zeilen zusammengeführt"), "{text}");
    assert!(text.contains("fehlerhaft:      0"), "{text}");
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        "Name;Ort;Notiz\nÄrger;Köln;über\nWeiß;Graz;a b\nMüller;Ulm;x\nGroß;\"Bad\nHonnef\";y\n"
    );
}

#[test]
fn unclosed_quotes_and_missing_fields() {
    let dir = tmp("fix3");
    let input = dir.join("in.csv");
    let out = dir.join("out.csv");
    fs::write(&input, "id;Name;Wert\n1;\"Meier;5\n2;Huber\n3;Kurz;7\n").unwrap();

    let o = csvlint(&[input.as_os_str(), "-out".as_ref(), out.as_os_str()]);
    let text = stdout(&o);
    assert!(text.contains("(Korrektur: --fix unclosed)"), "{text}");
    assert!(text.contains("(Korrektur: --fix fill)"), "{text}");

    let o = csvlint(&[
        input.as_os_str(),
        "-out".as_ref(),
        out.as_os_str(),
        "-f".as_ref(),
        "unclosed,fill".as_ref(),
    ]);
    let text = stdout(&o);
    assert!(
        text.contains("als Zeichen in den Wert übernommen"),
        "{text}"
    );
    assert!(text.contains("fehlendes Feld leer ergänzt"), "{text}");
    assert!(text.contains("fehlerhaft:      0"), "{text}");
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        "id;Name;Wert\n1;\"\"\"Meier\";5\n2;Huber;\n3;Kurz;7\n"
    );
}
