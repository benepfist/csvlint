//! Bericht als Text: Befunde und Zusammenfassung (Kommandozeile, Export).

use std::io::{self, Write};

use crate::check::RunInfo;
use crate::records::EolStats;
use crate::validator::{Issue, Summary};

/// Schreibt Befunde und Zusammenfassung als Text.
///
/// TODO: weitere Formate (z.B. JSON, CSV) über `--format`.
pub struct Reporter {
    out: Box<dyn Write>,
}

impl Reporter {
    pub fn new(out: Box<dyn Write>) -> Self {
        Self { out }
    }

    /// Schreibt gepufferte Daten weg und meldet dabei auftretende Fehler.
    pub fn finish(mut self) -> io::Result<()> {
        self.out.flush()
    }

    pub fn issue(&mut self, issue: &Issue) -> io::Result<()> {
        write!(
            self.out,
            "Zeile {} [{}]: {}",
            issue.line,
            issue.kind.severity(),
            issue.kind
        )?;
        if issue.content.is_empty() {
            writeln!(self.out)
        } else {
            writeln!(self.out, " | {}", issue.content)
        }
    }

    pub fn summary(&mut self, summary: &Summary, info: &RunInfo) -> io::Result<()> {
        let auto = |detected: bool| if detected { " (erkannt)" } else { "" };
        let w = &mut self.out;
        writeln!(w)?;
        writeln!(
            w,
            "Kodierung:         {}{}{}",
            info.encoding,
            if info.bom { " mit BOM" } else { "" },
            auto(info.encoding_detected)
        )?;
        writeln!(
            w,
            "Trennzeichen:      {}{}",
            display_delimiter(info.delimiter),
            auto(info.delimiter_detected)
        )?;
        writeln!(w, "Zeilenenden:       {}", describe_eol(&summary.eol))?;
        writeln!(w, "Datensätze:        {}", summary.records)?;
        writeln!(w, "  gültig:          {}", summary.valid)?;
        if summary.type_warnings > 0 {
            writeln!(w, "    davon mit Typ-Warnung: {}", summary.type_warnings)?;
        }
        if summary.repaired > 0 {
            writeln!(w, "  repariert:       {}", summary.repaired)?;
        }
        writeln!(w, "  fehlerhaft:      {}", summary.invalid)?;
        if summary.header_errors > 0 {
            writeln!(w, "Fehler Kopfzeile:  {}", summary.header_errors)?;
        }
        if summary.header_repaired > 0 {
            writeln!(w, "Kopfzeile repariert: ja")?;
        }
        if summary.empty_lines > 0 {
            writeln!(
                w,
                "Leere Zeilen:      {} (übersprungen)",
                summary.empty_lines
            )?;
        }
        if summary.stray_boms > 0 {
            writeln!(w, "BOM im Dateiinneren: {} (entfernt)", summary.stray_boms)?;
        }
        if !summary.columns.is_empty() {
            writeln!(w, "Spaltentypen:")?;
            for c in &summary.columns {
                if c.explicit {
                    writeln!(w, "  {}: {} (vorgegeben)", c.label, c.ty)?;
                } else if info.types_inferred {
                    writeln!(w, "  {}: {} (erkannt)", c.label, c.ty)?;
                } else {
                    writeln!(w, "  {}: nicht geprüft", c.label)?;
                }
            }
        }
        w.flush()
    }
}

/// `LF`, `CRLF (Windows)`, `CR (klassisches Mac OS)` oder bei gemischten
/// Zeilenenden die Anzahl je Art.
pub fn describe_eol(eol: &EolStats) -> String {
    let kinds = [
        (eol.lf, "LF"),
        (eol.crlf, "CRLF (Windows)"),
        (eol.cr, "CR (klassisches Mac OS)"),
    ];
    let used: Vec<_> = kinds.iter().filter(|(n, _)| *n > 0).collect();
    match used.as_slice() {
        [] => "keine".to_string(),
        [(_, name)] => name.to_string(),
        _ => {
            let parts: Vec<_> = used
                .iter()
                .map(|(n, name)| format!("{n}× {name}"))
                .collect();
            format!("gemischt: {}", parts.join(", "))
        }
    }
}

pub fn display_delimiter(delimiter: u8) -> String {
    match delimiter {
        b'\t' => "TAB".to_string(),
        b' ' => "Leerzeichen".to_string(),
        d => format!("'{}'", d as char),
    }
}
