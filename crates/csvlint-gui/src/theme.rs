//! Farben und einfache Bedienelemente aus gpui-Grundelementen.

use csvlint_core::Severity;
use gpui::{
    Div, ElementId, FontWeight, HighlightStyle, SharedString, Stateful, div, prelude::*, px, rgb,
};

pub const BG: u32 = 0xf5f6f8;
pub const PANEL: u32 = 0xffffff;
pub const BORDER: u32 = 0xdcdfe4;
pub const TEXT: u32 = 0x1f2328;
pub const MUTED: u32 = 0x656d76;
pub const HOVER: u32 = 0xeceff3;
pub const ACCENT: u32 = 0x2557d6;
pub const ACCENT_HOVER: u32 = 0x1d47b3;
pub const SELECTED: u32 = 0xdde7fb;
pub const OK: u32 = 0x1e7b34;
pub const OK_BG: u32 = 0xe6f4ea;
pub const ERROR: u32 = 0xc0281f;
pub const ERROR_BG: u32 = 0xfdebe9;
pub const WARNING: u32 = 0x9a5b00;
pub const WARNING_BG: u32 = 0xfff2db;
pub const INFO: u32 = 0x1f5fbf;
pub const INFO_BG: u32 = 0xe7effc;

/// Schrift für Dateiinhalte und Zeilennummern.
pub fn mono_font() -> &'static str {
    if cfg!(windows) {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "DejaVu Sans Mono"
    }
}

/// Hervorhebung der betroffenen Stelle im Zeileninhalt.
pub fn mark_style(severity: Severity) -> HighlightStyle {
    let (fg, bg) = match severity {
        Severity::Error => (ERROR, 0xf6c4be),
        Severity::Warning => (WARNING, 0xffdc94),
        Severity::Info => (INFO, 0xc6d8f6),
    };
    HighlightStyle {
        color: Some(rgb(fg).into()),
        background_color: Some(rgb(bg).into()),
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    }
}

/// Vorder- und Hintergrundfarbe einer Schwere.
pub fn severity_colors(severity: Severity) -> (u32, u32) {
    match severity {
        Severity::Error => (ERROR, ERROR_BG),
        Severity::Warning => (WARNING, WARNING_BG),
        Severity::Info => (INFO, INFO_BG),
    }
}

/// Normale Schaltfläche. Ohne `enabled` wird sie ausgegraut; den Klick-Handler
/// hängt der Aufrufer nur bei aktiven Schaltflächen an.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .px_3()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(PANEL))
        .text_sm()
        .child(label.into())
        .when(enabled, |b| b.cursor_pointer().hover(|s| s.bg(rgb(HOVER))))
        .when(!enabled, |b| b.opacity(0.45))
}

/// Hervorgehobene Schaltfläche für die Hauptaktion.
pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .px_3()
        .py_1()
        .rounded_md()
        .bg(rgb(ACCENT))
        .text_color(rgb(0xffffff))
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
        .when(enabled, |b| {
            b.cursor_pointer().hover(|s| s.bg(rgb(ACCENT_HOVER)))
        })
        .when(!enabled, |b| b.opacity(0.45))
}

/// Rahmen einer Umschaltgruppe; die Elemente kommen aus [`segment`].
pub fn segmented() -> Div {
    div()
        .flex()
        .flex_wrap()
        .rounded_md()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(PANEL))
        .overflow_hidden()
}

/// Ein Element einer Umschaltgruppe.
pub fn segment(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py(px(3.))
        .text_sm()
        .cursor_pointer()
        .child(label.into())
        .when(selected, |s| s.bg(rgb(ACCENT)).text_color(rgb(0xffffff)))
        .when(!selected, |s| s.hover(|s| s.bg(rgb(HOVER))))
}

/// Kontrollkästchen mit Beschriftung.
pub fn checkbox(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
) -> Stateful<Div> {
    let mark = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(15.))
        .rounded(px(3.))
        .border_1()
        .border_color(rgb(if checked { ACCENT } else { MUTED }))
        .bg(rgb(PANEL))
        .when(checked, |m| {
            m.child(div().size(px(9.)).rounded(px(2.)).bg(rgb(ACCENT)))
        });
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .cursor_pointer()
        .child(mark)
        .child(label.into())
}

/// Überschrift eines Abschnitts in der Seitenleiste.
pub fn section_title(text: &'static str) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
        .child(text)
}

/// Kennzahl in der Zusammenfassung.
pub fn stat(label: &'static str, value: u64, color: u32) -> Div {
    div()
        .flex()
        .flex_col()
        .px_3()
        .py_2()
        .min_w(px(96.))
        .rounded_md()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(PANEL))
        .child(div().text_xs().text_color(rgb(MUTED)).child(label))
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(color))
                .child(value.to_string()),
        )
}
