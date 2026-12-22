//! Entry point for `txtpad`, a fast, frameless, tabbed plain-text viewer and editor.

mod app;
mod document;
mod icon;
mod settings;
mod themes;

use std::env;
use std::path::PathBuf;

use anyhow::Context;
use eframe::egui;

use crate::app::TxtPadApp;
use crate::settings::{MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, load_settings_checked};

fn main() -> anyhow::Result<()> {
    // winit 0.30's Wayland backend does not implement file drag-and-drop (`DroppedFile`).
    // When XWayland/X11 (`DISPLAY`) is present and `TXTPAD_WAYLAND` is not set, clear
    // WAYLAND_DISPLAY/WAYLAND_SOCKET before creating the event loop so drag-and-drop works.
    let display_available = env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    if display_available && env::var_os("TXTPAD_WAYLAND").is_none() {
        // SAFETY: Called at the start of `main` before any threads are spawned.
        unsafe {
            env::remove_var("WAYLAND_DISPLAY");
            env::remove_var("WAYLAND_SOCKET");
        }
    }

    let initial_files: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let (settings, settings_warning) = load_settings_checked(None);

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("txtpad")
            .with_app_id("txtpad")
            .with_icon(icon::theme_icon_data(&settings.theme))
            .with_decorations(false)
            .with_inner_size([settings.window_width, settings.window_height])
            .with_min_inner_size([MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT]),
        ..Default::default()
    };

    eframe::run_native(
        "txtpad",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(TxtPadApp::new(
                cc,
                settings,
                settings_warning,
                initial_files,
            )))
        }),
    )
    .map_err(|err| anyhow::anyhow!("eframe error: {err}"))
    .context("Failed to start txtpad")
}
