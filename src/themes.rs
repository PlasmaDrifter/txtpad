//! Built-in color themes and typography helpers for `txtpad`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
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

/// Dedicated font family name used for the document viewport so UI chrome stays consistent.
pub const DOC_FONT_FAMILY: &str = "Doc";

/// An installed regular system font discovered lazily via `fc-list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemFontEntry {
    /// Primary font family name (e.g. `"Fira Code"`).
    pub family: String,
    /// Path to the font file on disk.
    pub path: PathBuf,
    /// Whether this font is monospace.
    pub is_mono: bool,
}

/// Holds the base `FontDefinitions` (UI font + built-in fallbacks) so switching
/// document fonts only reads the single selected `.ttf`/`.otf` file and swaps `"doc_font"`.
#[derive(Clone)]
pub struct FontManager {
    base_fonts: FontDefinitions,
}

impl FontManager {
    /// Initialize UI font (`Proportional`) and the single active document font (`Doc`) at startup.
    /// Returns a warning string if a persisted `custom_family` could not be found.
    pub fn init(
        ctx: &egui::Context,
        style: FontStyle,
        custom_family: Option<&str>,
    ) -> (Self, Option<String>) {
        let mut base_fonts = FontDefinitions::default();
        if let Some(sans_bytes) = resolve_font_bytes("sans:weight=regular") {
            base_fonts.font_data.insert(
                "sys_sans".to_owned(),
                Arc::new(FontData::from_owned(sans_bytes)),
            );
            base_fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "sys_sans".to_owned());
        }
        let manager = Self { base_fonts };
        let warning = manager.apply_doc_font(ctx, style, custom_family, None);
        (manager, warning)
    }

    /// Replace only the document viewport font (`Doc`) without re-reading the UI font
    /// or accumulating previous font binaries in memory.
    pub fn apply_doc_font(
        &self,
        ctx: &egui::Context,
        style: FontStyle,
        custom_family: Option<&str>,
        known_path: Option<&Path>,
    ) -> Option<String> {
        let mut fonts = self.base_fonts.clone();
        let mut warning = None;
        let mut is_mono_fallback = style == FontStyle::Mono;

        let loaded = if let Some(path) = known_path {
            fs::read(path).ok().map(|b| (b, true))
        } else if let Some(family) = custom_family {
            match resolve_exact_family_bytes(family) {
                Some(bytes) => {
                    is_mono_fallback = family_looks_mono(family);
                    Some((bytes, true))
                }
                None => {
                    warning = Some(format!("Font \"{family}\" not found; using preset"));
                    None
                }
            }
        } else {
            None
        };

        let doc_bytes = loaded.map(|(b, _)| b).or_else(|| match style {
            FontStyle::Mono => resolve_font_bytes("monospace:weight=regular"),
            FontStyle::Sans => None, // Reuse already-loaded sys_sans in base_fonts.
            FontStyle::Serif => resolve_font_bytes("serif:weight=regular"),
        });

        let mut doc_chain = Vec::new();
        if let Some(bytes) = doc_bytes {
            fonts
                .font_data
                .insert("doc_font".to_owned(), Arc::new(FontData::from_owned(bytes)));
            doc_chain.push("doc_font".to_owned());
        }

        let fallback_family = if is_mono_fallback {
            FontFamily::Monospace
        } else {
            FontFamily::Proportional
        };
        if let Some(fallback) = fonts.families.get(&fallback_family) {
            for name in fallback {
                if !doc_chain.contains(name) {
                    doc_chain.push(name.clone());
                }
            }
        }
        fonts
            .families
            .insert(FontFamily::Name(Arc::from(DOC_FONT_FAMILY)), doc_chain);
        ctx.set_fonts(fonts);
        warning
    }
}

/// Return the `egui::FontId` used for document content.
pub fn document_font_id(font_size: f32, zoom_factor: f32) -> FontId {
    let size = effective_font_size(font_size, zoom_factor);
    FontId::new(size, FontFamily::Name(Arc::from(DOC_FONT_FAMILY)))
}

fn resolve_font_bytes(pattern: &str) -> Option<Vec<u8>> {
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

fn resolve_exact_family_bytes(requested_family: &str) -> Option<Vec<u8>> {
    let pattern = format!("{requested_family}:weight=regular");
    let output = Command::new("fc-match")
        .args(["-f", "%{family}\t%{file}", &pattern])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let line = String::from_utf8(output.stdout).ok()?;
    let (families, path) = line.trim().split_once('\t')?;
    let wanted = requested_family.trim().to_ascii_lowercase();
    let matched = families
        .split(',')
        .any(|f| f.trim().eq_ignore_ascii_case(&wanted));
    if !matched || path.trim().is_empty() {
        return None;
    }
    fs::read(path.trim()).ok()
}

fn family_looks_mono(family: &str) -> bool {
    let lower = family.to_ascii_lowercase();
    lower.contains("mono") || lower.contains("code") || lower.contains("hack")
}

fn style_rank(family_raw: &str, style_raw: &str, path: &str) -> Option<u8> {
    let lower_path = path.to_ascii_lowercase();
    if !(lower_path.ends_with(".ttf") || lower_path.ends_with(".otf")) {
        return None;
    }
    let has_subfamily_alias = family_raw.contains(',');
    let primary_style = style_raw.split(',').next().unwrap_or("").trim();
    let style_lc = primary_style.to_ascii_lowercase();
    let is_plain_regular = matches!(style_lc.as_str(), "regular" | "book" | "normal" | "roman");
    if !is_plain_regular {
        return None;
    }
    let is_variable = lower_path.contains("[wght]");
    match (has_subfamily_alias, is_variable, style_lc == "regular") {
        (false, false, true) => Some(0),
        (false, false, false) => Some(1),
        (false, true, _) => Some(2),
        (true, false, true) => Some(3),
        _ => None,
    }
}

/// Parse tab-delimited `fc-list` output into sorted, deduplicated regular font entries.
pub fn parse_fc_list_output(raw: &str) -> Vec<SystemFontEntry> {
    let mut best: HashMap<String, (u8, SystemFontEntry)> = HashMap::new();

    for line in raw.lines() {
        let mut parts = line.split('\t');
        let (Some(family_raw), Some(file_raw), Some(style_raw)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let spacing = parts.next().unwrap_or("").trim();
        let file = file_raw.trim();
        let Some(rank) = style_rank(family_raw.trim(), style_raw.trim(), file) else {
            continue;
        };
        let family = family_raw.split(',').next().unwrap_or("").trim();
        if family.is_empty() {
            continue;
        }
        let key = family.to_ascii_lowercase();
        let is_mono = spacing == "100" || spacing == "90" || family_looks_mono(family);
        let replace = best
            .get(&key)
            .is_none_or(|(prev_rank, _)| rank < *prev_rank);
        if replace {
            best.insert(
                key,
                (
                    rank,
                    SystemFontEntry {
                        family: family.to_owned(),
                        path: PathBuf::from(file),
                        is_mono,
                    },
                ),
            );
        }
    }

    let mut entries: Vec<SystemFontEntry> = best.into_values().map(|(_, e)| e).collect();
    entries.sort_by(|a, b| {
        a.family
            .to_ascii_lowercase()
            .cmp(&b.family.to_ascii_lowercase())
    });
    entries
}

/// Lazily discover installed regular fonts via `fc-list` (never called on startup).
pub fn discover_system_fonts() -> Vec<SystemFontEntry> {
    let Ok(output) = Command::new("fc-list")
        .args([":", "-f", "%{family}\t%{file}\t%{style}\t%{spacing}\n"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    parse_fc_list_output(&raw)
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

    #[test]
    fn parse_fc_list_deduplicates_and_prefers_static_regular() {
        let sample = "\
Source Code Pro,Source Code Pro ExtraLight\t/f/SCP-ExtraLight.otf\tExtraLight,Regular\t100\n\
Source Code Pro\t/f/SCP-Regular.otf\tRegular\t100\n\
Source Code Pro\t/f/SCP-Bold.otf\tBold\t100\n\
Noto Serif,Noto Serif Condensed Black\t/f/NS-CondBlack.ttf\tCondensed Black,Regular\t\n\
Noto Serif\t/f/NS-Regular.ttf\tRegular\t\n\
Noto Sans Mono\t/f/NSM-Regular.ttf\tRegular\t\n\
Some CJK\t/f/CJK.ttc\tRegular\t100\n";
        let entries = parse_fc_list_output(sample);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].family, "Noto Sans Mono");
        assert!(entries[0].is_mono);
        assert_eq!(entries[1].family, "Noto Serif");
        assert!(!entries[1].is_mono);
        assert_eq!(entries[2].family, "Source Code Pro");
        assert_eq!(entries[2].path, PathBuf::from("/f/SCP-Regular.otf"));
        assert!(entries[2].is_mono);
    }
}
