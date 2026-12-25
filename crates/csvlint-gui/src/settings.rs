//! Einstellungen der Oberfläche und ihre Umsetzung in [`Options`].
//!
//! Die GUI bietet nur Auswahlen an (keine Freitext-Eingaben): Trennzeichen und
//! Kodierungen aus festen Listen, Spalten über ihre Nummer aus der Vorschau.

use std::path::Path;

use csvlint_core::encoding::{Encoding, parse_encoding};
use csvlint_core::{ColumnType, ColumnTypeSpec, Fixes, ManualEdit, Options};

/// Auswahl mit fester Liste von Werten, für Umschaltgruppen in der Oberfläche.
pub trait Choice: Copy + PartialEq + 'static {
    const ALL: &'static [Self];
    fn label(self) -> &'static str;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DelimiterChoice {
    #[default]
    Auto,
    Comma,
    Semicolon,
    Tab,
    Pipe,
    Tilde,
}

impl DelimiterChoice {
    pub fn value(self) -> Option<u8> {
        match self {
            Self::Auto => None,
            Self::Comma => Some(b','),
            Self::Semicolon => Some(b';'),
            Self::Tab => Some(b'\t'),
            Self::Pipe => Some(b'|'),
            Self::Tilde => Some(b'~'),
        }
    }
}

impl Choice for DelimiterChoice {
    const ALL: &'static [Self] = &[
        Self::Auto,
        Self::Comma,
        Self::Semicolon,
        Self::Tab,
        Self::Pipe,
        Self::Tilde,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Comma => ",",
            Self::Semicolon => ";",
            Self::Tab => "Tab",
            Self::Pipe => "|",
            Self::Tilde => "~",
        }
    }
}

/// Kodierung der Eingabe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EncodingChoice {
    #[default]
    Auto,
    Utf8,
    Windows1252,
    Utf16Le,
    Utf16Be,
}

impl EncodingChoice {
    pub fn value(self) -> Option<&'static Encoding> {
        let name = match self {
            Self::Auto => return None,
            Self::Utf8 => "utf-8",
            Self::Windows1252 => "windows-1252",
            Self::Utf16Le => "utf-16le",
            Self::Utf16Be => "utf-16be",
        };
        Some(parse_encoding(name).expect("bekannte Kodierung"))
    }
}

impl Choice for EncodingChoice {
    const ALL: &'static [Self] = &[
        Self::Auto,
        Self::Utf8,
        Self::Windows1252,
        Self::Utf16Le,
        Self::Utf16Be,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Utf8 => "UTF-8",
            Self::Windows1252 => "ANSI",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
        }
    }
}

/// Kodierung der bereinigten Datei.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutEncodingChoice {
    #[default]
    SameAsInput,
    Utf8,
    Windows1252,
}

impl OutEncodingChoice {
    pub fn value(self) -> Option<&'static Encoding> {
        match self {
            Self::SameAsInput => None,
            Self::Utf8 => EncodingChoice::Utf8.value(),
            Self::Windows1252 => EncodingChoice::Windows1252.value(),
        }
    }
}

impl Choice for OutEncodingChoice {
    const ALL: &'static [Self] = &[Self::SameAsInput, Self::Utf8, Self::Windows1252];
    fn label(self) -> &'static str {
        match self {
            Self::SameAsInput => "wie Eingabe",
            Self::Utf8 => "UTF-8",
            Self::Windows1252 => "ANSI",
        }
    }
}

/// Hell oder dunkel; `System` folgt der Einstellung des Betriebssystems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppearanceChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl AppearanceChoice {
    /// Dunkle Darstellung verwenden? `system_dark`: Einstellung des Systems.
    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

impl Choice for AppearanceChoice {
    const ALL: &'static [Self] = &[Self::System, Self::Light, Self::Dark];
    fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Hell",
            Self::Dark => "Dunkel",
        }
    }
}

/// Reihenfolge beim Durchschalten des Typs einer Spalte; `None` = nicht vorgegeben.
pub fn next_column_type(ty: Option<ColumnType>) -> Option<ColumnType> {
    match ty {
        None => Some(ColumnType::Text),
        Some(ColumnType::Text) => Some(ColumnType::Integer),
        Some(ColumnType::Integer) => Some(ColumnType::Number),
        Some(ColumnType::Number) => Some(ColumnType::Date),
        Some(ColumnType::Date) => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub delimiter: DelimiterChoice,
    pub encoding: EncodingChoice,
    pub has_header: bool,
    pub type_check: bool,
    pub out_encoding: OutEncodingChoice,
    /// Freitext-Spalte (Index ab 0).
    pub text_column: Option<usize>,
    /// Vorgegebener Typ je Spalte (Index ab 0).
    pub column_types: Vec<Option<ColumnType>>,
    /// Eingeschaltete automatische Korrekturen.
    pub fixes: Fixes,
    /// Manuell korrigierte Zeilen der geöffneten Datei.
    pub manual_edits: Vec<ManualEdit>,
    /// Helle oder dunkle Darstellung der Oberfläche.
    pub appearance: AppearanceChoice,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            delimiter: DelimiterChoice::Auto,
            encoding: EncodingChoice::Auto,
            has_header: true,
            type_check: false,
            out_encoding: OutEncodingChoice::SameAsInput,
            text_column: None,
            column_types: Vec::new(),
            fixes: Fixes::default(),
            manual_edits: Vec::new(),
            appearance: AppearanceChoice::System,
        }
    }
}

impl Settings {
    /// Optionen für einen Prüflauf. Spalten werden über ihre Nummer
    /// angesprochen, damit auch gleichnamige Spalten eindeutig sind.
    pub fn options(&self, input: &Path) -> Options {
        let mut opts = Options::new(input);
        let check = &mut opts.check;
        check.delimiter = self.delimiter.value();
        check.encoding = self.encoding.value();
        check.has_header = self.has_header;
        check.type_check = self.type_check;
        check.out_encoding = self.out_encoding.value();
        check.fixes = self.fixes;
        check.manual_edits = self.manual_edits.clone();
        check.text_column = self.text_column.map(|i| (i + 1).to_string());
        check.column_types = self
            .column_types
            .iter()
            .enumerate()
            .filter_map(|(i, ty)| {
                ty.map(|ty| ColumnTypeSpec {
                    column: (i + 1).to_string(),
                    ty,
                })
            })
            .collect();
        opts
    }

    /// Passt die spaltenbezogenen Einstellungen an neue Spalten an. Bleibt die
    /// Spaltenliste gleich, bleiben die Einstellungen erhalten.
    pub fn columns_changed(&mut self, old: &[String], new: &[String]) {
        if old != new {
            self.text_column = None;
            self.column_types.clear();
        }
        self.column_types.resize(new.len(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_use_column_numbers() {
        let settings = Settings {
            delimiter: DelimiterChoice::Semicolon,
            encoding: EncodingChoice::Windows1252,
            text_column: Some(1),
            column_types: vec![None, None, Some(ColumnType::Number)],
            ..Settings::default()
        };
        let opts = settings.options(Path::new("x.csv")).check;
        assert_eq!(opts.delimiter, Some(b';'));
        assert_eq!(opts.encoding.map(|e| e.name()), Some("windows-1252"));
        assert_eq!(opts.text_column.as_deref(), Some("2"));
        assert_eq!(
            opts.column_types,
            [ColumnTypeSpec {
                column: "3".into(),
                ty: ColumnType::Number
            }]
        );
        assert!(opts.has_header && !opts.type_check);
        assert_eq!(opts.out_encoding, None);
    }

    #[test]
    fn every_choice_has_a_value() {
        for c in EncodingChoice::ALL {
            assert_eq!(c.value().is_none(), *c == EncodingChoice::Auto);
        }
        for c in OutEncodingChoice::ALL {
            assert_eq!(c.value().is_none(), *c == OutEncodingChoice::SameAsInput);
        }
        for c in DelimiterChoice::ALL {
            assert_eq!(c.value().is_none(), *c == DelimiterChoice::Auto);
        }
    }

    #[test]
    fn column_settings_survive_only_unchanged_columns() {
        let cols = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut s = Settings {
            text_column: Some(0),
            column_types: vec![Some(ColumnType::Date), None],
            ..Settings::default()
        };
        s.columns_changed(&cols(&["a", "b"]), &cols(&["a", "b"]));
        assert_eq!(s.text_column, Some(0));
        assert_eq!(s.column_types, [Some(ColumnType::Date), None]);

        s.columns_changed(&cols(&["a", "b"]), &cols(&["x", "y", "z"]));
        assert_eq!(s.text_column, None);
        assert_eq!(s.column_types, [None, None, None]);
    }

    #[test]
    fn column_type_cycle_returns_to_none() {
        let mut ty = None;
        let mut seen = 0;
        loop {
            ty = next_column_type(ty);
            seen += 1;
            if ty.is_none() {
                break;
            }
        }
        assert_eq!(seen, 5);
    }

    #[test]
    fn appearance_follows_system_only_in_system_mode() {
        assert!(AppearanceChoice::System.is_dark(true));
        assert!(!AppearanceChoice::System.is_dark(false));
        assert!(AppearanceChoice::Dark.is_dark(false));
        assert!(!AppearanceChoice::Light.is_dark(true));
    }
}
