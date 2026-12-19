//! Automatische Erkennung des Trennzeichens.

/// Kandidaten in Prioritätsreihenfolge (bei Gleichstand gewinnt der frühere).
pub const CANDIDATES: [u8; 5] = *b",;\t|~";

/// Maximale Anzahl Zeilen, die für die Erkennung betrachtet werden.
const MAX_LINES: usize = 50;

/// Liest ein vom Benutzer angegebenes Trennzeichen: genau ein ASCII-Zeichen
/// (außer `"`, CR, LF) oder `tab`.
pub fn parse_delimiter(s: &str) -> Result<u8, String> {
    match s {
        "tab" | "\\t" | "\t" => Ok(b'\t'),
        _ => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii() && c != '"' && c != '\r' && c != '\n' => {
                    Ok(c as u8)
                }
                _ => Err(format!(
                    "ungültiges Trennzeichen '{s}': erwartet wird genau ein ASCII-Zeichen oder 'tab'"
                )),
            }
        }
    }
}

/// Erkennt das Trennzeichen anhand einer Stichprobe vom Dateianfang.
///
/// Für jeden Kandidaten wird pro Zeile gezählt, wie oft er außerhalb von
/// Anführungszeichen vorkommt. Gewonnen hat der Kandidat, dessen häufigste
/// Anzahl (> 0) in den meisten Zeilen auftritt; bei Gleichstand der mit mehr
/// Spalten. Gibt `None` zurück, wenn keiner der Kandidaten vorkommt.
pub fn detect(sample: &[u8]) -> Option<u8> {
    // an \n und \r trennen: deckt LF, CRLF und CR ab (leere Teile entfallen)
    let lines: Vec<&[u8]> = sample
        .split(|&b| b == b'\n' || b == b'\r')
        .filter(|l| !l.is_empty())
        .take(MAX_LINES)
        .collect();

    let mut best: Option<(u8, usize, usize)> = None; // (Kandidat, Treffer, Anzahl)
    for &cand in &CANDIDATES {
        let counts: Vec<usize> = lines.iter().map(|l| count_unquoted(l, cand)).collect();
        let Some((mode, hits)) = mode_of(&counts) else {
            continue;
        };
        let better = match best {
            None => true,
            Some((_, b_hits, b_mode)) => hits > b_hits || (hits == b_hits && mode > b_mode),
        };
        if better {
            best = Some((cand, hits, mode));
        }
    }
    best.map(|(c, _, _)| c)
}

/// Zählt `delim` in `line`, ohne Vorkommen innerhalb von Anführungszeichen.
fn count_unquoted(line: &[u8], delim: u8) -> usize {
    let mut in_quotes = false;
    line.iter()
        .filter(|&&b| {
            if b == b'"' {
                in_quotes = !in_quotes;
            }
            !in_quotes && b == delim
        })
        .count()
}

/// Häufigster Wert > 0 und wie oft er vorkommt.
fn mode_of(counts: &[usize]) -> Option<(usize, usize)> {
    let mut freq = std::collections::BTreeMap::new();
    for &c in counts.iter().filter(|&&c| c > 0) {
        *freq.entry(c).or_insert(0usize) += 1;
    }
    freq.into_iter().max_by_key(|&(count, hits)| (hits, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delimiter_parsing() {
        assert_eq!(parse_delimiter(";"), Ok(b';'));
        assert_eq!(parse_delimiter("tab"), Ok(b'\t'));
        assert_eq!(parse_delimiter("~"), Ok(b'~'));
        assert!(parse_delimiter(";;").is_err());
        assert!(parse_delimiter("").is_err());
        assert!(parse_delimiter("\"").is_err());
    }

    #[test]
    fn detects_common_delimiters() {
        assert_eq!(detect(b"a,b,c\n1,2,3\n"), Some(b','));
        assert_eq!(detect(b"a;b;c\r\n1;2;3\r\n"), Some(b';'));
        assert_eq!(detect(b"a\tb\n1\t2\n"), Some(b'\t'));
        assert_eq!(detect(b"a|b\n1|2\n"), Some(b'|'));
        assert_eq!(detect(b"a~b~c\n1~2~3\n"), Some(b'~'));
        assert_eq!(detect(b"a;b;c\r1;2;3\r4;5;6\r"), Some(b';'));
    }

    #[test]
    fn tilde_in_text_does_not_win() {
        // Tilde nur vereinzelt im Text (z.B. "~5 min"), Komma ist das Trennzeichen
        let data = b"id,dauer,notiz\n1,~5 min,kurz\n2,10 min,lang\n3,~2 min,x~y\n";
        assert_eq!(detect(data), Some(b','));
    }

    #[test]
    fn ignores_delimiters_inside_quotes() {
        // Kommas nur in Anführungszeichen, Semikolon ist das echte Trennzeichen.
        let data = b"name;betrag\n\"Meier, Hans\";1,50\n\"Huber, Eva\";2,75\n";
        assert_eq!(detect(data), Some(b';'));
    }

    #[test]
    fn none_without_candidates() {
        assert_eq!(detect(b"nur\neine\nspalte\n"), None);
    }
}
