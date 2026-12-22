//! XDG-compliant JSON settings persistence and atomic file writes for `txtpad`.

use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::themes::THEMES;

/// Minimum configurable base font size in logical pixels.
pub const MIN_FONT_SIZE: f32 = 8.0;
/// Maximum configurable base font size in logical pixels.
pub const MAX_FONT_SIZE: f32 = 36.0;
/// Default base font size in logical pixels.
pub const DEFAULT_FONT_SIZE: f32 = 14.0;
/// Minimum line-height multiplier.
pub const MIN_LINE_GAP: f32 = 1.0;
/// Maximum line-height multiplier.
pub const MAX_LINE_GAP: f32 = 2.5;
/// Default line-height multiplier.
pub const DEFAULT_LINE_GAP: f32 = 1.25;
/// Minimum scroll lines per wheel notch.
pub const MIN_SCROLL_LINES: u32 = 1;
/// Maximum scroll lines per wheel notch.
pub const MAX_SCROLL_LINES: u32 = 25;
/// Default scroll lines per wheel notch.
pub const DEFAULT_SCROLL_LINES: u32 = 3;
/// Minimum zoom multiplier.
pub const MIN_ZOOM: f32 = 0.5;
/// Maximum zoom multiplier.
pub const MAX_ZOOM: f32 = 3.0;
/// Minimum window width.
pub const MIN_WINDOW_WIDTH: f32 = 480.0;
/// Minimum window height.
pub const MIN_WINDOW_HEIGHT: f32 = 340.0;
/// Default window width.
pub const DEFAULT_WINDOW_WIDTH: f32 = 920.0;
/// Default window height.
pub const DEFAULT_WINDOW_HEIGHT: f32 = 680.0;

/// Text font family preset for the document viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FontStyle {
    /// Monospace font for logs, notes, and aligned text.
    #[default]
    Mono,
    /// Proportional sans-serif font for prose.
    Sans,
    /// Serif font for long-form reading.
    Serif,
}

/// Persisted user preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Active theme key from `themes::THEMES`.
    pub theme: String,
    /// Document font family preset (used when `font_family` is `None`).
    pub font_style: FontStyle,
    /// Optional explicit system font family selected from the font picker.
    pub font_family: Option<String>,
    /// Base document font size before zoom.
    pub font_size: f32,
    /// Document zoom factor.
    pub zoom_factor: f32,
    /// Line-height multiplier controlling vertical gap between lines.
    pub line_gap: f32,
    /// Number of lines scrolled per mouse-wheel notch.
    pub scroll_lines: u32,
    /// Wrap long lines at the viewport width.
    pub word_wrap: bool,
    /// Show line numbers beside the text.
    pub show_line_numbers: bool,
    /// Last non-maximized window width.
    pub window_width: f32,
    /// Last non-maximized window height.
    pub window_height: f32,
    /// Last directory used in open/save dialogs.
    pub last_dir: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "dark".to_owned(),
            font_style: FontStyle::Mono,
            font_family: None,
            font_size: DEFAULT_FONT_SIZE,
            zoom_factor: 1.0,
            line_gap: DEFAULT_LINE_GAP,
            scroll_lines: DEFAULT_SCROLL_LINES,
            word_wrap: true,
            show_line_numbers: false,
            window_width: DEFAULT_WINDOW_WIDTH,
            window_height: DEFAULT_WINDOW_HEIGHT,
            last_dir: None,
        }
    }
}

impl Settings {
    /// Clamp numeric values and reset invalid theme keys to `"dark"`.
    pub fn normalize(&mut self) {
        if !THEMES.iter().any(|t| t.key == self.theme) {
            self.theme = "dark".to_owned();
        }
        self.font_family = self
            .font_family
            .take()
            .map(|f| f.trim().to_owned())
            .filter(|f| !f.is_empty());
        if !self.font_size.is_finite() {
            self.font_size = DEFAULT_FONT_SIZE;
        }
        self.font_size = self.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);

        if !self.zoom_factor.is_finite() {
            self.zoom_factor = 1.0;
        }
        self.zoom_factor = (self.zoom_factor.clamp(MIN_ZOOM, MAX_ZOOM) * 100.0).round() / 100.0;

        if !self.line_gap.is_finite() {
            self.line_gap = DEFAULT_LINE_GAP;
        }
        self.line_gap = (self.line_gap.clamp(MIN_LINE_GAP, MAX_LINE_GAP) * 100.0).round() / 100.0;

        self.scroll_lines = self.scroll_lines.clamp(MIN_SCROLL_LINES, MAX_SCROLL_LINES);

        if !self.window_width.is_finite() {
            self.window_width = DEFAULT_WINDOW_WIDTH;
        }
        self.window_width = self.window_width.max(MIN_WINDOW_WIDTH);

        if !self.window_height.is_finite() {
            self.window_height = DEFAULT_WINDOW_HEIGHT;
        }
        self.window_height = self.window_height.max(MIN_WINDOW_HEIGHT);
    }
}

/// Resolve the XDG configuration directory without hardcoded user paths.
pub fn config_dir() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("txtpad")
}

/// Default settings JSON path.
pub fn default_settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

/// Load settings from disk, falling back to defaults if missing or invalid.
/// When the file exists but fails to parse, returns a warning message and backs
/// the unreadable file up to `.bak` so user edits are not silently lost.
pub fn load_settings_checked(path: Option<&Path>) -> (Settings, Option<String>) {
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_settings_path);
    let Ok(raw) = fs::read_to_string(&target) else {
        return (Settings::default(), None);
    };
    match serde_json::from_str::<Settings>(&raw) {
        Ok(mut parsed) => {
            parsed.normalize();
            (parsed, None)
        }
        Err(_) => {
            let backup = target.with_extension("json.bak");
            let warning = if fs::copy(&target, &backup).is_ok() {
                "Invalid settings.json (backed up to .bak); using defaults".to_owned()
            } else {
                "Invalid settings.json; using defaults".to_owned()
            };
            (Settings::default(), Some(warning))
        }
    }
}

/// Load settings from disk, falling back to defaults if missing or invalid.
#[cfg(test)]
pub fn load_settings(path: Option<&Path>) -> Settings {
    load_settings_checked(path).0
}

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Atomically write `bytes` to `target` via a same-directory temp file and rename.
pub fn atomic_write_file(target: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let dest = target.to_path_buf();
    let is_symlink = fs::symlink_metadata(&dest)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);
    let dest = if is_symlink {
        fs::canonicalize(&dest)
            .with_context(|| format!("Failed to resolve symlink target for {}", dest.display()))?
    } else {
        dest
    };
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create directory {}", parent.display()))?;

    let existing_perms = fs::metadata(&dest).ok().map(|m| m.permissions());
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("txtpad");
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    let write_res = (|| -> anyhow::Result<()> {
        let mut file = File::create(&tmp_path)
            .with_context(|| format!("Failed to create temp file {}", tmp_path.display()))?;
        file.write_all(bytes)
            .with_context(|| format!("Failed to write temp file {}", tmp_path.display()))?;
        file.sync_all()
            .with_context(|| format!("Failed to sync temp file {}", tmp_path.display()))?;
        drop(file);
        if let Some(perms) = existing_perms {
            let _ = fs::set_permissions(&tmp_path, perms);
        }
        fs::rename(&tmp_path, &dest).with_context(|| {
            format!(
                "Failed to replace {} with {}",
                dest.display(),
                tmp_path.display()
            )
        })?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

/// Save settings to disk atomically, creating parent directories if needed.
pub fn save_settings(settings: &Settings, path: Option<&Path>) -> anyhow::Result<()> {
    let mut normalized = settings.clone();
    normalized.normalize();
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_settings_path);
    let json = serde_json::to_string_pretty(&normalized).context("Failed to serialize settings")?;
    atomic_write_file(&target, format!("{json}\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_missing_returns_defaults() {
        let missing = env::temp_dir().join("txtpad_nonexistent_settings_test.json");
        let s = load_settings(Some(&missing));
        assert_eq!(s.theme, "dark");
        assert_eq!(s.font_family, None);
        assert_eq!(s.font_size, DEFAULT_FONT_SIZE);
        assert!(s.word_wrap);
        assert!(!s.show_line_numbers);
    }

    #[test]
    fn normalize_clamps_and_sanitizes() {
        let mut s = Settings {
            theme: "unknown_theme".to_owned(),
            font_family: Some("   ".to_owned()),
            font_size: f32::NAN,
            zoom_factor: 9.0,
            line_gap: 0.2,
            scroll_lines: 99,
            window_width: 100.0,
            window_height: f32::INFINITY,
            ..Settings::default()
        };
        s.normalize();
        assert_eq!(s.theme, "dark");
        assert_eq!(s.font_family, None);
        assert_eq!(s.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(s.zoom_factor, MAX_ZOOM);
        assert_eq!(s.line_gap, MIN_LINE_GAP);
        assert_eq!(s.scroll_lines, MAX_SCROLL_LINES);
        assert_eq!(s.window_width, MIN_WINDOW_WIDTH);
        assert_eq!(s.window_height, DEFAULT_WINDOW_HEIGHT);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = env::temp_dir().join(format!("txtpad_settings_test_{}", std::process::id()));
        let path = dir.join("settings.json");
        let input = Settings {
            theme: "nord".to_owned(),
            font_style: FontStyle::Serif,
            font_family: Some("Fira Code".to_owned()),
            font_size: 16.0,
            zoom_factor: 1.25,
            line_gap: 1.5,
            scroll_lines: 6,
            word_wrap: false,
            show_line_numbers: true,
            window_width: 1024.0,
            window_height: 700.0,
            last_dir: Some(PathBuf::from("/tmp")),
        };
        save_settings(&input, Some(&path)).expect("save_settings should succeed");
        let loaded = load_settings(Some(&path));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(loaded, input);
    }

    #[test]
    fn malformed_settings_returns_warning_and_backs_up() {
        let dir = env::temp_dir().join(format!("txtpad_bad_settings_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("settings.json");
        fs::write(&path, "{ invalid json").expect("write malformed settings");

        let (loaded, warning) = load_settings_checked(Some(&path));
        assert!(warning.is_some());
        assert_eq!(loaded, Settings::default());
        let backup = path.with_extension("json.bak");
        assert!(backup.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_rejects_dangling_symlink() {
        let dir = env::temp_dir().join(format!("txtpad_dangling_sym_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let missing = dir.join("does_not_exist.txt");
        let link = dir.join("broken_link.txt");
        std::os::unix::fs::symlink(&missing, &link).expect("create symlink");

        let res = atomic_write_file(&link, b"hello");
        assert!(res.is_err());
        assert!(
            fs::symlink_metadata(&link)
                .expect("symlink metadata")
                .file_type()
                .is_symlink()
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
