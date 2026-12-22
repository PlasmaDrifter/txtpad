//! Built-in color themes and typography helpers for `txtpad`.

use std::fs;
use std::process::Command;
use std::sync::Arc;

use eframe::egui::style::CodeVisuals;
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
    Visuals,
};

use crate::settings::FontStyle;

/// Minimum clamped effective document font size.
pub const MIN_EFFECTIVE_FONT_SIZE: f32 = 8.0;
/// Maximum clamped effective document font size.
pub const MAX_EFFECTIVE_FONT_SIZE: f32 = 72.0;

/// Compute the zoomed document font size clamped to a readable range.
pub fn effective_font_size(font_size: f32, zoom_factor: f32) -> f32 {
    (font_size * zoom_factor).clamp(MIN_EFFECTIVE_FONT_SIZE, MAX_EFFECTIVE_FONT_SIZE)
}

/// Color palette for the window chrome and text viewport.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    /// Stable identifier saved in `settings.json`.
    pub key: &'static str,
    /// Display name shown in menus and status notifications.
    pub label: &'static str,
    /// Whether this theme uses dark base colors.
    pub is_dark: bool,
    /// Primary editor/viewer background.
    pub bg: Color32,
    /// Top bar, status bar, and dialog background.
    pub surface: Color32,
    /// Interactive control and active tab background.
    pub surface_alt: Color32,
    /// Primary foreground text color.
    pub text: Color32,
    /// Secondary/muted label and line-number color.
    pub muted: Color32,
    /// Hairline divider and window border color.
    pub border: Color32,
    /// Highlight/accent color for focus rings, active tab indicator, and dirty dot.
    pub accent: Color32,
    /// Text selection fill color.
    pub selection: Color32,
}

impl Theme {
    /// Convert this theme palette into `egui::Visuals`.
    pub fn to_visuals(self) -> Visuals {
        let mut visuals = if self.is_dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };

        visuals.dark_mode = self.is_dark;
        visuals.panel_fill = self.bg;
        visuals.window_fill = self.surface;
        visuals.faint_bg_color = self.surface;
        visuals.extreme_bg_color = self.bg;
        visuals.hyperlink_color = self.accent;
        visuals.weak_text_color = Some(self.muted);
        visuals.text_options.font_hinting = true;
        visuals.text_options.color_transfer_function =
            eframe::epaint::FontColorTransferFunction::Off;

        visuals.code = CodeVisuals {
            bg_color: self.surface_alt,
            stroke: Stroke::NONE,
            text_color: Some(self.text),
            corner_radius: CornerRadius::same(4),
            ..visuals.code
        };

        let strong_color = if self.is_dark {
            Color32::from_rgb(0xf8, 0xfa, 0xfc)
        } else {
            Color32::from_rgb(0x0b, 0x0e, 0x14)
        };

        visuals.selection.bg_fill = self.selection;
        visuals.selection.stroke = Stroke::new(1.0, strong_color);

        visuals.widgets.noninteractive.bg_fill = self.surface;
        visuals.widgets.noninteractive.weak_bg_fill = self.surface;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);

        visuals.widgets.inactive.bg_fill = self.surface_alt;
        visuals.widgets.inactive.weak_bg_fill = self.surface_alt;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, self.border);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text);

        visuals.widgets.hovered.bg_fill = self.surface_alt;
        visuals.widgets.hovered.weak_bg_fill = self.surface_alt;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, self.accent);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.5, strong_color);

        visuals.widgets.active.bg_fill = self.surface_alt;
        visuals.widgets.active.weak_bg_fill = self.surface_alt;
        visuals.widgets.active.bg_stroke = Stroke::new(1.5, self.accent);
        visuals.widgets.active.fg_stroke = Stroke::new(1.5, strong_color);

        visuals.widgets.open.bg_fill = self.surface_alt;
        visuals.widgets.open.weak_bg_fill = self.surface_alt;
        visuals.widgets.open.bg_stroke = Stroke::new(1.0, self.accent);
        visuals.widgets.open.fg_stroke = Stroke::new(1.5, strong_color);

        visuals.window_stroke = Stroke::new(1.0, self.border);
        visuals
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied_const(r, g, b, a)
}

/// All built-in color themes.
pub const THEMES: &[Theme] = &[
    Theme {
        key: "dark",
        label: "Dark",
        is_dark: true,
        bg: rgb(0x14, 0x16, 0x1a),
        surface: rgb(0x1c, 0x20, 0x26),
        surface_alt: rgb(0x23, 0x28, 0x30),
        text: rgb(0xe6, 0xe9, 0xef),
        muted: rgb(0x9a, 0xa4, 0xb2),
        border: rgb(0x2c, 0x32, 0x3c),
        accent: rgb(0x6c, 0xb6, 0xff),
        selection: rgba(0x30, 0x52, 0x73, 0x90),
    },
    Theme {
        key: "midnight",
        label: "Midnight",
        is_dark: true,
        bg: rgb(0x0a, 0x0b, 0x0e),
        surface: rgb(0x12, 0x14, 0x1a),
        surface_alt: rgb(0x1a, 0x1d, 0x26),
        text: rgb(0xe4, 0xe7, 0xec),
        muted: rgb(0x8b, 0x93, 0xa5),
        border: rgb(0x22, 0x26, 0x32),
        accent: rgb(0x7a, 0xa2, 0xf7),
        selection: rgba(0x36, 0x48, 0x70, 0x90),
    },
    Theme {
        key: "nord",
        label: "Nord",
        is_dark: true,
        bg: rgb(0x2e, 0x34, 0x40),
        surface: rgb(0x3b, 0x42, 0x52),
        surface_alt: rgb(0x43, 0x4c, 0x5e),
        text: rgb(0xec, 0xef, 0xf4),
        muted: rgb(0xd8, 0xde, 0xe9),
        border: rgb(0x4c, 0x56, 0x6a),
        accent: rgb(0x88, 0xc0, 0xd0),
        selection: rgba(0x40, 0x60, 0x68, 0x90),
    },
    Theme {
        key: "dracula",
        label: "Dracula",
        is_dark: true,
        bg: rgb(0x28, 0x2a, 0x36),
        surface: rgb(0x31, 0x34, 0x42),
        surface_alt: rgb(0x3b, 0x3f, 0x51),
        text: rgb(0xf8, 0xf8, 0xf2),
        muted: rgb(0xbd, 0x93, 0xf9),
        border: rgb(0x44, 0x47, 0x5a),
        accent: rgb(0x8b, 0xe9, 0xfd),
        selection: rgba(0x52, 0x40, 0x70, 0x90),
    },
    Theme {
        key: "tokyo_night",
        label: "Tokyo Night",
        is_dark: true,
        bg: rgb(0x1a, 0x1b, 0x26),
        surface: rgb(0x22, 0x24, 0x36),
        surface_alt: rgb(0x29, 0x2e, 0x42),
        text: rgb(0xc0, 0xca, 0xf5),
        muted: rgb(0x73, 0x7a, 0xa2),
        border: rgb(0x3b, 0x42, 0x61),
        accent: rgb(0x7a, 0xa2, 0xf7),
        selection: rgba(0x38, 0x4b, 0x73, 0x90),
    },
    Theme {
        key: "catppuccin_mocha",
        label: "Catppuccin Mocha",
        is_dark: true,
        bg: rgb(0x1e, 0x1e, 0x2e),
        surface: rgb(0x26, 0x26, 0x37),
        surface_alt: rgb(0x31, 0x32, 0x44),
        text: rgb(0xcd, 0xd6, 0xf4),
        muted: rgb(0xa6, 0xad, 0xc8),
        border: rgb(0x45, 0x47, 0x5a),
        accent: rgb(0x89, 0xb4, 0xfa),
        selection: rgba(0x40, 0x54, 0x78, 0x90),
    },
    Theme {
        key: "gruvbox_dark",
        label: "Gruvbox Dark",
        is_dark: true,
        bg: rgb(0x1d, 0x20, 0x21),
        surface: rgb(0x28, 0x28, 0x28),
        surface_alt: rgb(0x32, 0x30, 0x2f),
        text: rgb(0xeb, 0xdb, 0xb2),
        muted: rgb(0xa8, 0x99, 0x84),
        border: rgb(0x3c, 0x38, 0x36),
        accent: rgb(0xfe, 0x80, 0x19),
        selection: rgba(0x70, 0x3a, 0x12, 0x90),
    },
    Theme {
        key: "solarized_dark",
        label: "Solarized Dark",
        is_dark: true,
        bg: rgb(0x00, 0x2b, 0x36),
        surface: rgb(0x07, 0x36, 0x42),
        surface_alt: rgb(0x0d, 0x43, 0x52),
        text: rgb(0x93, 0xa1, 0xa1),
        muted: rgb(0x65, 0x7b, 0x83),
        border: rgb(0x17, 0x4c, 0x5a),
        accent: rgb(0x26, 0x8b, 0xd2),
        selection: rgba(0x16, 0x50, 0x76, 0x90),
    },
    Theme {
        key: "light",
        label: "Light",
        is_dark: false,
        bg: rgb(0xfc, 0xfc, 0xfd),
        surface: rgb(0xf3, 0xf4, 0xf6),
        surface_alt: rgb(0xea, 0xec, 0xf0),
        text: rgb(0x1f, 0x23, 0x28),
        muted: rgb(0x59, 0x63, 0x6e),
        border: rgb(0xd0, 0xd7, 0xde),
        accent: rgb(0x09, 0x69, 0xda),
        selection: rgba(0x68, 0xa2, 0xe8, 0x60),
    },
    Theme {
        key: "sepia",
        label: "Sepia",
        is_dark: false,
        bg: rgb(0xf5, 0xef, 0xe2),
        surface: rgb(0xeb, 0xe3, 0xd1),
        surface_alt: rgb(0xe3, 0xd8, 0xc2),
        text: rgb(0x3b, 0x2f, 0x23),
        muted: rgb(0x6e, 0x5c, 0x49),
        border: rgb(0xd2, 0xc4, 0xaa),
        accent: rgb(0x8c, 0x4a, 0x1c),
        selection: rgba(0xb4, 0x8a, 0x64, 0x60),
    },
];

/// Look up a theme by key, falling back to `"dark"`.
pub fn get_theme(key: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.key == key).unwrap_or(&THEMES[0])
}

/// Return the next theme key in cyclic order.
pub fn next_theme_key(current_key: &str) -> &'static str {
    let idx = THEMES
        .iter()
        .position(|t| t.key == current_key)
        .unwrap_or(0);
    THEMES[(idx + 1) % THEMES.len()].key
}

/// Return the `egui::FontId` used for document content.
pub fn document_font_id(font_style: FontStyle, font_size: f32, zoom_factor: f32) -> FontId {
    let size = effective_font_size(font_size, zoom_factor);
    let family = match font_style {
        FontStyle::Mono => FontFamily::Monospace,
        FontStyle::Sans => FontFamily::Proportional,
    };
    FontId::new(size, family)
}

/// Resolve a font file path via `fc-match` (with zero hardcoded user paths).
fn resolve_system_font(pattern: &str) -> Option<Vec<u8>> {
    let output = Command::new("fc-match")
        .args(["-f", "%{file}", pattern])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8(output.stdout).ok()?;
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    fs::read(trimmed).ok()
}

/// Install the system default monospace and sans-serif fonts so text matches
/// native desktop editors (e.g. Noto Sans Mono / Noto Sans on KDE), keeping
/// `egui`'s built-in fonts as fallbacks.
pub fn install_system_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut changed = false;

    if let Some(mono_bytes) = resolve_system_font("monospace:weight=regular") {
        fonts.font_data.insert(
            "sys_mono".to_owned(),
            Arc::new(FontData::from_owned(mono_bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "sys_mono".to_owned());
        changed = true;
    }

    if let Some(sans_bytes) = resolve_system_font("sans:weight=regular") {
        fonts.font_data.insert(
            "sys_sans".to_owned(),
            Arc::new(FontData::from_owned(sans_bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "sys_sans".to_owned());
        changed = true;
    }

    if changed {
        ctx.set_fonts(fonts);
    }
}

/// Apply theme visuals and crisp UI font sizing to the `egui::Context`.
pub fn apply_theme(ctx: &egui::Context, theme_key: &str) {
    let theme = *get_theme(theme_key);
    ctx.set_visuals(theme.to_visuals());
    ctx.global_style_mut(|style| {
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(13.0, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(13.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        );
        style.spacing.scroll.floating = true;
        style.spacing.menu_margin = egui::Margin::same(6);
        style.spacing.menu_spacing = 4.0;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_theme_falls_back_to_dark() {
        assert_eq!(get_theme("missing").key, "dark");
        assert_eq!(get_theme("gruvbox_dark").label, "Gruvbox Dark");
    }

    #[test]
    fn next_theme_cycles_all() {
        let mut key = THEMES[0].key;
        for _ in 0..THEMES.len() {
            key = next_theme_key(key);
        }
        assert_eq!(key, THEMES[0].key);
    }

    #[test]
    fn effective_font_size_clamps() {
        assert_eq!(effective_font_size(4.0, 0.5), MIN_EFFECTIVE_FONT_SIZE);
        assert_eq!(effective_font_size(40.0, 3.0), MAX_EFFECTIVE_FONT_SIZE);
        assert_eq!(effective_font_size(14.0, 1.5), 21.0);
    }
}
