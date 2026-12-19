//! Grafische Oberfläche von csvlint (gpui).
//!
//! Aufruf: `csvlint-gui [DATEI]` – mit Datei wird sie direkt geöffnet und geprüft.

// Im Release-Build unter Windows kein Konsolenfenster öffnen
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod input;
mod job;
mod settings;
mod theme;
mod view;

use std::path::PathBuf;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;

use view::CsvLint;

fn main() {
    let initial: Option<PathBuf> = std::env::args_os().nth(1).map(PathBuf::from);

    application().run(move |cx: &mut App| {
        input::bind_keys(cx);
        view::bind_keys(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1200.), px(780.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("csvlint".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(820.), px(520.))),
                app_id: Some("csvlint".into()),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    // Wechsel zwischen hell und dunkel im System sofort übernehmen
                    cx.observe_window_appearance(window, |_, _, cx| cx.notify())
                        .detach();
                    let mut view = CsvLint::new();
                    if let Some(path) = initial {
                        view.open(path, cx);
                    }
                    view
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
