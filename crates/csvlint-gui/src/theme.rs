//! Farben und einfache Bedienelemente aus gpui-Grundelementen.

use std::sync::atomic::{AtomicBool, Ordering};

use csvlint_core::Severity;
use gpui::{
    Div, ElementId, FontWeight, HighlightStyle, SharedString, Stateful, div, prelude::*, px, rgb,
};

/// Farben einer Darstellung (Hell oder Dunkel), als `0xRRGGBB`; `selection`
/// und `overlay` als `0xRRGGBBAA`.
pub struct Palette {
    pub bg: u32,
    pub panel: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub hover: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub selected: u32,
    pub ok: u32,
    pub ok_bg: u32,
    pub error: u32,
    pub error_bg: u32,
    pub warning: u32,
    pub warning_bg: u32,
    pub info: u32,
    pub info_bg: u32,
    /// Hintergrund markierter Stellen im Zeileninhalt je Schwere
    pub mark_error: u32,
    pub mark_warning: u32,
    pub mark_info: u32,
    /// Textauswahl im Eingabefeld
    pub selection: u32,
    /// Abdunkelung hinter Dialogen
    pub overlay: u32,
}

pub const LIGHT: Palette = Palette {
    bg: 0xf5f6f8,
    panel: 0xffffff,
    border: 0xdcdfe4,
    text: 0x1f2328,
    muted: 0x656d76,
    hover: 0xeceff3,
    accent: 0x2557d6,
    accent_hover: 0x1d47b3,
    selected: 0xdde7fb,
    ok: 0x1e7b34,
    ok_bg: 0xe6f4ea,
    error: 0xc0281f,
    error_bg: 0xfdebe9,
    warning: 0x9a5b00,
    warning_bg: 0xfff2db,
    info: 0x1f5fbf,
    info_bg: 0xe7effc,
    mark_error: 0xf6c4be,
    mark_warning: 0xffdc94,
    mark_info: 0xc6d8f6,
    selection: 0x2557d640,
    overlay: 0x1f232850,
};

pub const DARK: Palette = Palette {
    bg: 0x16191d,
    panel: 0x1f2329,
    border: 0x363c45,
    text: 0xe6e8eb,
    muted: 0x9aa3ad,
    hover: 0x2a3038,
    accent: 0x3b74e8,
    accent_hover: 0x5a8bef,
    selected: 0x243a63,
    ok: 0x5cc878,
    ok_bg: 0x173322,
    error: 0xf2756c,
    error_bg: 0x3d1e1c,
    warning: 0xe3a83f,
    warning_bg: 0x3b2d12,
    info: 0x72a6f2,
    info_bg: 0x1b2b46,
    mark_error: 0x6a2a25,
    mark_warning: 0x5e4616,
    mark_info: 0x284674,
    selection: 0x5a8bef66,
    overlay: 0x00000099,
};

static DARK_MODE: AtomicBool = AtomicBool::new(false);

/// Schaltet die Farben um; gilt ab dem nächsten Zeichnen.
pub fn set_dark(dark: bool) {
    DARK_MODE.store(dark, Ordering::Relaxed);
}

/// Aktuelle Farben.
pub fn c() -> &'static Palette {
    if DARK_MODE.load(Ordering::Relaxed) {
        &DARK
    } else {
        &LIGHT
    }
}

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
        Severity::Error => (c().error, c().mark_error),
        Severity::Warning => (c().warning, c().mark_warning),
        Severity::Info => (c().info, c().mark_info),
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
        Severity::Error => (c().error, c().error_bg),
        Severity::Warning => (c().warning, c().warning_bg),
        Severity::Info => (c().info, c().info_bg),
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
        .border_color(rgb(c().border))
        .bg(rgb(c().panel))
        .text_sm()
        .child(label.into())
        .when(enabled, |b| {
            b.cursor_pointer().hover(|s| s.bg(rgb(c().hover)))
        })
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
        .bg(rgb(c().accent))
        .text_color(rgb(0xffffff))
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
        .when(enabled, |b| {
            b.cursor_pointer().hover(|s| s.bg(rgb(c().accent_hover)))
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
        .border_color(rgb(c().border))
        .bg(rgb(c().panel))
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
        .when(selected, |s| {
            s.bg(rgb(c().accent)).text_color(rgb(0xffffff))
        })
        .when(!selected, |s| s.hover(|s| s.bg(rgb(c().hover))))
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
        .border_color(rgb(if checked { c().accent } else { c().muted }))
        .bg(rgb(c().panel))
        .when(checked, |m| {
            m.child(div().size(px(9.)).rounded(px(2.)).bg(rgb(c().accent)))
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
        .text_color(rgb(c().muted))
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
        .border_color(rgb(c().border))
        .bg(rgb(c().panel))
        .child(div().text_xs().text_color(rgb(c().muted)).child(label))
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(color))
                .child(value.to_string()),
        )
}
