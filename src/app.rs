//! Main application state, frameless window chrome, tab bar, and text viewport for `txtpad`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::text::LayoutJob;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Event, FontId, Key, Layout, Margin, Modifiers,
    MouseWheelUnit, Pos2, Rect, ResizeDirection, RichText, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, TextFormat, Vec2, ViewportCommand,
};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::document::{Document, format_byte_size};
use crate::icon::theme_icon_data;
use crate::settings::{
    DEFAULT_FONT_SIZE, FontStyle, MAX_FONT_SIZE, MAX_LINE_GAP, MAX_SCROLL_LINES, MAX_ZOOM,
    MIN_FONT_SIZE, MIN_LINE_GAP, MIN_SCROLL_LINES, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, MIN_ZOOM,
    Settings, save_settings,
};
use crate::themes::{
    FontManager, SystemFontEntry, THEMES, apply_theme, discover_system_fonts, document_font_id,
    get_theme, next_theme_key,
};

const RESIZE_MARGIN: f32 = 7.0;
const SETTINGS_SAVE_DEBOUNCE: Duration = Duration::from_millis(400);
const STATUS_FLASH_DURATION: Duration = Duration::from_secs(3);
const WATCH_SELF_SAVE_DEBOUNCE: Duration = Duration::from_millis(400);
const TOP_BAR_HEIGHT: f32 = 36.0;
const STATUS_BAR_HEIGHT: f32 = 22.0;

#[derive(Default)]
struct WheelZoomBridge {
    accum: f32,
    pending_steps: i32,
}

struct WheelZoomPlugin {
    bridge: Arc<Mutex<WheelZoomBridge>>,
}

impl WheelZoomPlugin {
    fn new(bridge: Arc<Mutex<WheelZoomBridge>>) -> Self {
        Self { bridge }
    }
}

impl egui::Plugin for WheelZoomPlugin {
    fn debug_name(&self) -> &'static str {
        "txtpad::WheelZoomPlugin"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        let mut steps = 0_i32;
        let mut point_delta = 0.0_f32;
        input.events.retain(|ev| {
            if let Event::MouseWheel {
                unit,
                delta,
                modifiers,
                ..
            } = ev
                && (modifiers.ctrl || modifiers.command)
                && delta.y != 0.0
            {
                match unit {
                    MouseWheelUnit::Line | MouseWheelUnit::Page => {
                        steps += if delta.y > 0.0 { 1 } else { -1 };
                    }
                    MouseWheelUnit::Point => {
                        point_delta += delta.y;
                    }
                }
                return false;
            }
            true
        });

        if (steps != 0 || point_delta != 0.0)
            && let Ok(mut bridge) = self.bridge.lock()
        {
            bridge.pending_steps += steps;
            if point_delta != 0.0 {
                bridge.accum += point_delta / 40.0;
                let whole = bridge.accum.trunc() as i32;
                if whole != 0 {
                    bridge.pending_steps += whole;
                    bridge.accum -= whole as f32;
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowControlKind {
    Minimize,
    Maximize,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingCloseAction {
    CloseTab(u64),
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingLossySave {
    tab_id: u64,
    save_as: bool,
    resume_quit: bool,
}

struct CachedGalley {
    text: String,
    wrap_width_bits: u32,
    font_id: FontId,
    font_rev: u64,
    line_height_bits: u32,
    color: Color32,
    galley: Option<Arc<egui::Galley>>,
}

enum TopBarAction {
    SelectTab(usize),
    CloseTab(u64),
    NewTab,
    OpenDialog,
    Save,
    SaveAs,
    CopyAll,
    Reload,
    ToggleWrap,
    ToggleLineNumbers,
    SetFontStyle(FontStyle),
    OpenFontPicker,
    SetLineGap(f32),
    AdjustLineGap(f32),
    SetScrollLines(u32),
    SetTheme(&'static str),
    AdjustZoom(f32),
    ResetZoom,
    AdjustFontSize(f32),
    ResetFontSize,
    Minimize,
    ToggleMaximize,
    RequestQuit,
}

/// Main `eframe::App` state for `txtpad`.
pub struct TxtPadApp {
    settings: Settings,
    settings_save_due: Option<Instant>,
    tabs: Vec<Document>,
    active_tab: usize,
    next_doc_id: u64,
    untitled_counter: usize,
    pending_close: Option<PendingCloseAction>,
    pending_lossy_save: Option<PendingLossySave>,
    allow_close: bool,
    status_msg: Option<(String, Instant)>,
    watcher: Option<RecommendedWatcher>,
    watch_rx: Option<Receiver<PathBuf>>,
    watched_dirs: HashSet<PathBuf>,
    last_saves: HashMap<PathBuf, Instant>,
    galley_cache: HashMap<u64, CachedGalley>,
    last_line_scroll_speed: f32,
    font_manager: FontManager,
    font_rev: u64,
    show_font_picker: bool,
    font_search: String,
    font_filter_mono: bool,
    discovered_fonts: Option<Vec<SystemFontEntry>>,
    maximized: bool,
    fullscreen: bool,
    theme_dirty: bool,
    did_show: bool,
    wheel_zoom_bridge: Arc<Mutex<WheelZoomBridge>>,
}

impl TxtPadApp {
    /// Construct the application, opening any CLI-supplied files as tabs.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        settings: Settings,
        settings_warning: Option<String>,
        initial_files: Vec<PathBuf>,
    ) -> Self {
        let wheel_zoom_bridge = Arc::new(Mutex::new(WheelZoomBridge::default()));
        cc.egui_ctx
            .add_plugin(WheelZoomPlugin::new(Arc::clone(&wheel_zoom_bridge)));
        let (font_manager, font_warning) = FontManager::init(
            &cc.egui_ctx,
            settings.font_style,
            settings.font_family.as_deref(),
        );
        apply_theme(&cc.egui_ctx, &settings.theme);

        let (watch_tx, watch_rx) = mpsc::channel();
        let watcher = create_watcher(watch_tx, cc.egui_ctx.clone());

        let mut app = Self {
            settings,
            settings_save_due: None,
            tabs: Vec::new(),
            active_tab: 0,
            next_doc_id: 1,
            untitled_counter: 0,
            pending_close: None,
            pending_lossy_save: None,
            allow_close: false,
            status_msg: None,
            watcher,
            watch_rx: Some(watch_rx),
            watched_dirs: HashSet::new(),
            last_saves: HashMap::new(),
            galley_cache: HashMap::new(),
            last_line_scroll_speed: 0.0,
            font_manager,
            font_rev: 1,
            show_font_picker: false,
            font_search: String::new(),
            font_filter_mono: true,
            discovered_fonts: None,
            maximized: false,
            fullscreen: false,
            theme_dirty: false,
            did_show: false,
            wheel_zoom_bridge,
        };

        if let Some(warning) = settings_warning {
            app.flash_status(warning);
        } else if let Some(warning) = font_warning {
            app.flash_status(warning);
        }
        for path in initial_files {
            if let Err(err) = app.open_path(path) {
                app.flash_status(format!("{err:#}"));
            }
        }
        app
    }

    fn alloc_doc_id(&mut self) -> u64 {
        let id = self.next_doc_id;
        self.next_doc_id += 1;
        id
    }

    fn flash_status(&mut self, message: impl Into<String>) {
        self.status_msg = Some((message.into(), Instant::now()));
    }

    fn schedule_settings_save(&mut self) {
        self.settings_save_due = Some(Instant::now() + SETTINGS_SAVE_DEBOUNCE);
    }

    fn flush_settings_save(&mut self, ctx: &egui::Context) {
        let Some(due) = self.settings_save_due else {
            return;
        };
        let now = Instant::now();
        if now >= due {
            self.settings_save_due = None;
            let _ = save_settings(&self.settings, None);
        } else {
            ctx.request_repaint_after(due - now);
        }
    }

    fn sync_watched_dirs(&mut self) {
        let Some(watcher) = self.watcher.as_mut() else {
            return;
        };
        let desired: HashSet<PathBuf> = self
            .tabs
            .iter()
            .filter_map(|doc| doc.watch_dir().map(Path::to_path_buf))
            .collect();

        let to_remove: Vec<PathBuf> = self.watched_dirs.difference(&desired).cloned().collect();
        for dir in to_remove {
            let _ = watcher.unwatch(&dir);
            self.watched_dirs.remove(&dir);
        }

        for dir in desired {
            if !self.watched_dirs.contains(&dir)
                && watcher.watch(&dir, RecursiveMode::NonRecursive).is_ok()
            {
                self.watched_dirs.insert(dir);
            }
        }
    }

    fn poll_file_watcher(&mut self) {
        self.last_saves
            .retain(|_, at| at.elapsed() < WATCH_SELF_SAVE_DEBOUNCE);
        let Some(rx) = &self.watch_rx else {
            return;
        };
        let mut changed = HashSet::new();
        while let Ok(path) = rx.try_recv() {
            changed.insert(path);
        }
        if changed.is_empty() {
            return;
        }

        let mut notice = None;
        for path in changed {
            let canon = fs::canonicalize(&path).ok();
            let recently_saved = self
                .last_saves
                .get(canon.as_deref().unwrap_or(&path))
                .or_else(|| self.last_saves.get(&path))
                .is_some_and(|at| at.elapsed() < WATCH_SELF_SAVE_DEBOUNCE);
            if recently_saved {
                continue;
            }
            for doc in &mut self.tabs {
                if !doc.matches_path(&path, canon.as_deref()) {
                    continue;
                }
                if doc.dirty {
                    doc.external_change_pending = true;
                    notice = Some(format!("{} changed on disk", doc.title()));
                } else if doc.reload_from_disk().is_ok() {
                    notice = Some(format!("Reloaded {}", doc.title()));
                }
            }
        }
        if let Some(msg) = notice {
            self.flash_status(msg);
        }
    }

    fn tab_index_by_id(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn find_tab_by_path(&self, path: &Path) -> Option<usize> {
        let canon = fs::canonicalize(path).ok();
        self.tabs
            .iter()
            .position(|doc| doc.matches_path(path, canon.as_deref()))
    }

    fn new_tab(&mut self) {
        self.untitled_counter += 1;
        let id = self.alloc_doc_id();
        self.tabs
            .push(Document::new_untitled(id, self.untitled_counter));
        self.active_tab = self.tabs.len() - 1;
    }

    fn open_path(&mut self, path: PathBuf) -> anyhow::Result<()> {
        if let Some(existing_idx) = self.find_tab_by_path(&path) {
            self.active_tab = existing_idx;
            return Ok(());
        }
        let id = self.alloc_doc_id();
        let doc = Document::from_path(id, path.clone())?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.settings.last_dir = Some(parent.to_path_buf());
            self.schedule_settings_save();
        }
        self.tabs.push(doc);
        self.active_tab = self.tabs.len() - 1;
        self.sync_watched_dirs();
        Ok(())
    }

    fn open_file_dialog(&mut self) {
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = &self.settings.last_dir
            && dir.is_dir()
        {
            dialog = dialog.set_directory(dir);
        }
        let Some(paths) = dialog.pick_files() else {
            return;
        };
        let mut last_err = None;
        for path in paths {
            if let Err(err) = self.open_path(path) {
                last_err = Some(format!("{err:#}"));
            }
        }
        if let Some(msg) = last_err {
            self.flash_status(msg);
        }
    }

    fn request_save_active(&mut self, save_as: bool) -> bool {
        let Some(doc) = self.tabs.get(self.active_tab) else {
            return false;
        };
        let tab_id = doc.id;
        self.request_save_tab(tab_id, save_as, false)
    }

    fn request_save_tab(&mut self, tab_id: u64, save_as: bool, resume_quit: bool) -> bool {
        let Some(idx) = self.tab_index_by_id(tab_id) else {
            return false;
        };
        if self.tabs[idx].lossy_utf8 && !save_as {
            self.pending_lossy_save = Some(PendingLossySave {
                tab_id,
                save_as,
                resume_quit,
            });
            return false;
        }
        self.perform_save_tab(idx, save_as)
    }

    fn perform_save_tab(&mut self, idx: usize, save_as: bool) -> bool {
        let Some(doc) = self.tabs.get(idx) else {
            return false;
        };
        let target = if save_as || doc.path.is_none() {
            let mut dialog = rfd::FileDialog::new();
            if let Some(dir) = doc
                .path
                .as_ref()
                .and_then(|p| p.parent())
                .or(self.settings.last_dir.as_deref())
                && dir.is_dir()
            {
                dialog = dialog.set_directory(dir);
            }
            let suggested = if doc.path.is_some() {
                doc.title().to_owned()
            } else {
                format!("{}.txt", doc.title().to_lowercase().replace(' ', "_"))
            };
            dialog = dialog.set_file_name(&suggested);
            let Some(chosen) = dialog.save_file() else {
                return false;
            };
            chosen
        } else if let Some(path) = &doc.path {
            path.clone()
        } else {
            return false;
        };

        let result = self.tabs[idx].save_to(&target);
        match result {
            Ok(()) => {
                let now = Instant::now();
                self.last_saves.insert(target.clone(), now);
                if let Some(canon) = self.tabs[idx].canonical_path.clone() {
                    self.last_saves.insert(canon, now);
                }
                if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
                    self.settings.last_dir = Some(parent.to_path_buf());
                    self.schedule_settings_save();
                }
                let saved_id = self.tabs[idx].id;
                let saved_canon = self.tabs[idx].canonical_path.clone();
                let dup_indices =
                    find_duplicate_tabs(&self.tabs, saved_id, &target, saved_canon.as_deref());
                for dup_idx in dup_indices.into_iter().rev() {
                    self.remove_tab_at(dup_idx);
                }
                if let Some(new_idx) = self.tab_index_by_id(saved_id) {
                    self.active_tab = new_idx;
                }
                self.sync_watched_dirs();
                let title = self
                    .tab_index_by_id(saved_id)
                    .map(|i| self.tabs[i].title().to_owned())
                    .unwrap_or_else(|| "file".to_owned());
                self.flash_status(format!("Saved {title}"));
                true
            }
            Err(err) => {
                self.flash_status(format!("{err:#}"));
                false
            }
        }
    }

    fn reload_active_tab(&mut self) {
        let Some(doc) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if doc.path.is_none() {
            return;
        }
        match doc.reload_from_disk() {
            Ok(()) => {
                let title = doc.title().to_owned();
                self.flash_status(format!("Reloaded {title}"));
            }
            Err(err) => self.flash_status(format!("{err:#}")),
        }
    }

    fn copy_all_active(&mut self, ctx: &egui::Context) {
        let Some(doc) = self.tabs.get(self.active_tab) else {
            return;
        };
        ctx.copy_text(doc.content.clone());
        self.flash_status("Copied full document");
    }

    fn request_close_tab(&mut self, tab_id: u64) {
        let Some(idx) = self.tab_index_by_id(tab_id) else {
            return;
        };
        if self.tabs[idx].dirty {
            self.active_tab = idx;
            self.pending_close = Some(PendingCloseAction::CloseTab(tab_id));
        } else {
            self.remove_tab_at(idx);
        }
    }

    fn remove_tab_at(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(idx);
        self.galley_cache.remove(&removed.id);
        self.active_tab = adjusted_active_tab(self.active_tab, idx, self.tabs.len());
        self.sync_watched_dirs();
    }

    fn request_quit(&mut self, ctx: &egui::Context) {
        if self.tabs.iter().any(|t| t.dirty) {
            self.pending_close = Some(PendingCloseAction::Quit);
        } else {
            self.allow_close = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn switch_tab_relative(&mut self, delta: isize) {
        if self.tabs.is_empty() {
            return;
        }
        let len = self.tabs.len() as isize;
        let next = (self.active_tab as isize + delta).rem_euclid(len) as usize;
        self.active_tab = next;
    }

    fn set_theme(&mut self, key: &str) {
        self.settings.theme = key.to_owned();
        self.theme_dirty = true;
        self.schedule_settings_save();
        self.flash_status(format!("Theme: {}", get_theme(key).label));
    }

    fn cycle_theme(&mut self) {
        let next = next_theme_key(&self.settings.theme);
        self.set_theme(next);
    }

    fn adjust_zoom(&mut self, delta: f32) {
        let next =
            ((self.settings.zoom_factor + delta).clamp(MIN_ZOOM, MAX_ZOOM) * 100.0).round() / 100.0;
        self.settings.zoom_factor = next;
        self.schedule_settings_save();
    }

    fn reset_zoom(&mut self) {
        self.settings.zoom_factor = 1.0;
        self.schedule_settings_save();
    }

    fn adjust_font_size(&mut self, delta: f32) {
        self.settings.font_size =
            (self.settings.font_size + delta).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.schedule_settings_save();
    }

    fn continue_save_all_and_quit(&mut self, ctx: &egui::Context) {
        let dirty_ids: Vec<u64> = self.tabs.iter().filter(|t| t.dirty).map(|t| t.id).collect();
        for id in dirty_ids {
            if !self.request_save_tab(id, false, true) {
                return;
            }
        }
        self.pending_close = None;
        self.allow_close = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn handle_shortcuts_and_drops(&mut self, ctx: &egui::Context) {
        let modal_open = self.pending_close.is_some()
            || self.pending_lossy_save.is_some()
            || self.show_font_picker;

        // Drain wheel zoom events so buffered steps don't fire when a modal closes.
        let zoom_steps = self
            .wheel_zoom_bridge
            .lock()
            .ok()
            .map(|mut b| std::mem::take(&mut b.pending_steps))
            .unwrap_or(0);

        if modal_open {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                if self.show_font_picker {
                    self.show_font_picker = false;
                } else if self.pending_lossy_save.is_some() {
                    self.pending_lossy_save = None;
                } else {
                    self.pending_close = None;
                }
            }
            return;
        }

        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let mut last_err = None;
        for file in dropped {
            let path = file.path().to_path_buf();
            if path.is_file()
                && let Err(err) = self.open_path(path)
            {
                last_err = Some(format!("{err:#}"));
            }
        }
        if let Some(msg) = last_err {
            self.flash_status(msg);
        }

        if zoom_steps != 0 {
            self.adjust_zoom(zoom_steps as f32 * 0.1);
        }

        if ctx.input(|i| i.modifiers.alt && i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }

        let cmd = Modifiers::COMMAND;
        let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;

        if ctx.input_mut(|i| i.consume_key(cmd, Key::N)) {
            self.new_tab();
        }
        if ctx.input_mut(|i| i.consume_key(cmd, Key::O)) {
            self.open_file_dialog();
        }
        if ctx.input_mut(|i| i.consume_key(cmd_shift, Key::S)) {
            self.request_save_active(true);
        } else if ctx.input_mut(|i| i.consume_key(cmd, Key::S)) {
            self.request_save_active(false);
        }
        if ctx.input_mut(|i| i.consume_key(cmd_shift, Key::C)) {
            self.copy_all_active(ctx);
        }
        if ctx.input_mut(|i| i.consume_key(cmd_shift, Key::W)) {
            if let Some(doc) = self.tabs.get(self.active_tab) {
                self.request_close_tab(doc.id);
            }
        } else if ctx.input_mut(|i| i.consume_key(cmd, Key::W) || i.consume_key(cmd, Key::Q)) {
            self.request_quit(ctx);
        }
        if ctx.input_mut(|i| i.consume_key(cmd_shift, Key::Tab)) {
            self.switch_tab_relative(-1);
        } else if ctx.input_mut(|i| i.consume_key(cmd, Key::Tab)) {
            self.switch_tab_relative(1);
        }
        for (idx, key) in [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ]
        .into_iter()
        .enumerate()
        {
            if ctx.input_mut(|i| i.consume_key(cmd, key)) && idx < self.tabs.len() {
                self.active_tab = idx;
            }
        }
        if ctx.input_mut(|i| i.consume_key(cmd, Key::T)) {
            self.cycle_theme();
        }
        if ctx.input_mut(|i| i.consume_key(cmd, Key::Plus) || i.consume_key(cmd, Key::Equals)) {
            self.adjust_zoom(0.1);
        }
        if ctx.input_mut(|i| i.consume_key(cmd, Key::Minus)) {
            self.adjust_zoom(-0.1);
        }
        if ctx.input_mut(|i| i.consume_key(cmd, Key::Num0)) {
            self.reset_zoom();
        }
        if ctx.input_mut(|i| i.consume_key(cmd, Key::CloseBracket)) {
            self.adjust_font_size(1.0);
        }
        if ctx.input_mut(|i| i.consume_key(cmd, Key::OpenBracket)) {
            self.adjust_font_size(-1.0);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F11)) {
            self.fullscreen = !self.fullscreen;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
        }
    }

    fn handle_edge_resize(&self, ctx: &egui::Context) -> bool {
        if self.maximized || self.fullscreen {
            return false;
        }
        let rect = ctx.content_rect();
        if rect.width() <= RESIZE_MARGIN * 2.0 || rect.height() <= RESIZE_MARGIN * 2.0 {
            return false;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
            return false;
        };
        let Some(dir) = edge_resize_direction(rect, pos) else {
            return false;
        };
        let icon = match dir {
            ResizeDirection::NorthWest | ResizeDirection::SouthEast => egui::CursorIcon::ResizeNwSe,
            ResizeDirection::NorthEast | ResizeDirection::SouthWest => egui::CursorIcon::ResizeNeSw,
            ResizeDirection::West | ResizeDirection::East => egui::CursorIcon::ResizeHorizontal,
            ResizeDirection::North | ResizeDirection::South => egui::CursorIcon::ResizeVertical,
        };
        ctx.set_cursor_icon(icon);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
        true
    }

    fn apply_top_bar_action(&mut self, action: TopBarAction, ctx: &egui::Context) {
        match action {
            TopBarAction::SelectTab(idx) => {
                if idx < self.tabs.len() {
                    self.active_tab = idx;
                }
            }
            TopBarAction::CloseTab(id) => self.request_close_tab(id),
            TopBarAction::NewTab => self.new_tab(),
            TopBarAction::OpenDialog => self.open_file_dialog(),
            TopBarAction::Save => {
                self.request_save_active(false);
            }
            TopBarAction::SaveAs => {
                self.request_save_active(true);
            }
            TopBarAction::CopyAll => self.copy_all_active(ctx),
            TopBarAction::Reload => self.reload_active_tab(),
            TopBarAction::ToggleWrap => {
                self.settings.word_wrap = !self.settings.word_wrap;
                self.schedule_settings_save();
            }
            TopBarAction::ToggleLineNumbers => {
                self.settings.show_line_numbers = !self.settings.show_line_numbers;
                self.schedule_settings_save();
            }
            TopBarAction::SetFontStyle(style) => {
                self.settings.font_style = style;
                self.settings.font_family = None;
                self.apply_active_font(ctx, None);
            }
            TopBarAction::OpenFontPicker => {
                if self.discovered_fonts.is_none() {
                    self.discovered_fonts = Some(discover_system_fonts());
                }
                self.show_font_picker = true;
            }
            TopBarAction::SetLineGap(gap) => {
                self.settings.line_gap =
                    (gap.clamp(MIN_LINE_GAP, MAX_LINE_GAP) * 100.0).round() / 100.0;
                self.schedule_settings_save();
            }
            TopBarAction::AdjustLineGap(delta) => {
                let next = ((self.settings.line_gap + delta).clamp(MIN_LINE_GAP, MAX_LINE_GAP)
                    * 100.0)
                    .round()
                    / 100.0;
                self.settings.line_gap = next;
                self.schedule_settings_save();
            }
            TopBarAction::SetScrollLines(lines) => {
                self.settings.scroll_lines = lines.clamp(MIN_SCROLL_LINES, MAX_SCROLL_LINES);
                self.schedule_settings_save();
            }
            TopBarAction::SetTheme(key) => self.set_theme(key),
            TopBarAction::AdjustZoom(delta) => self.adjust_zoom(delta),
            TopBarAction::ResetZoom => self.reset_zoom(),
            TopBarAction::AdjustFontSize(delta) => self.adjust_font_size(delta),
            TopBarAction::ResetFontSize => {
                self.settings.font_size = DEFAULT_FONT_SIZE;
                self.schedule_settings_save();
            }
            TopBarAction::Minimize => {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            }
            TopBarAction::ToggleMaximize => {
                self.maximized = !self.maximized;
                ctx.send_viewport_cmd(ViewportCommand::Maximized(self.maximized));
            }
            TopBarAction::RequestQuit => self.request_quit(ctx),
        }
    }

    fn draw_top_bar(&mut self, ui: &mut egui::Ui, edge_resizing: bool) {
        let ctx = ui.ctx().clone();
        let theme = *get_theme(&self.settings.theme);
        let mut actions = Vec::new();
        let active_tab = self.active_tab;
        let has_active = self.tabs.get(active_tab).is_some();
        let active_tab_id = self.tabs.get(active_tab).map(|d| d.id);
        let active_dirty = self.tabs.get(active_tab).is_some_and(|d| d.dirty);
        let active_has_path = self.tabs.get(active_tab).is_some_and(|d| d.path.is_some());
        let word_wrap = self.settings.word_wrap;
        let show_line_numbers = self.settings.show_line_numbers;
        let font_style = self.settings.font_style;
        let font_family = self.settings.font_family.clone();
        let font_size = self.settings.font_size;
        let zoom_factor = self.settings.zoom_factor;
        let line_gap = self.settings.line_gap;
        let scroll_lines = self.settings.scroll_lines;
        let theme_key = self.settings.theme.clone();

        egui::Panel::top("txtpad_top_bar")
            .exact_size(TOP_BAR_HEIGHT)
            .frame(
                egui::Frame::new()
                    .fill(theme.surface)
                    .inner_margin(Margin::symmetric(6, 4))
                    .stroke(Stroke::new(1.0, theme.border)),
            )
            .show(ui, |ui| {
                let bar_rect = ui.max_rect();
                let drag_resp = ui.interact(
                    bar_rect,
                    ui.scope_id().with("top_bar_drag"),
                    Sense::click_and_drag(),
                );
                if !edge_resizing && drag_resp.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                if drag_resp.double_clicked() {
                    actions.push(TopBarAction::ToggleMaximize);
                }

                ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                ui.spacing_mut().button_padding = Vec2::new(8.0, 3.0);
                ui.spacing_mut().interact_size.y = 26.0;

                let row_size = Vec2::new(ui.available_width(), 26.0);
                ui.allocate_ui_with_layout(row_size, Layout::left_to_right(Align::Center), |ui| {
                    // Right-side controls reserved first so tabs fill remaining space cleanly.
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if window_control_button(
                            ui,
                            WindowControlKind::Close,
                            theme.text,
                            theme.accent,
                        )
                        .on_hover_text("Close (Ctrl+W)")
                        .clicked()
                        {
                            actions.push(TopBarAction::RequestQuit);
                        }
                        if window_control_button(
                            ui,
                            WindowControlKind::Maximize,
                            theme.text,
                            theme.accent,
                        )
                        .on_hover_text("Maximize / Restore")
                        .clicked()
                        {
                            actions.push(TopBarAction::ToggleMaximize);
                        }
                        if window_control_button(
                            ui,
                            WindowControlKind::Minimize,
                            theme.text,
                            theme.accent,
                        )
                        .on_hover_text("Minimize")
                        .clicked()
                        {
                            actions.push(TopBarAction::Minimize);
                        }

                        ui.add_space(4.0);
                        ui.menu_button("Menu", |ui| {
                            draw_menu(
                                ui,
                                MenuSnapshot {
                                    has_active,
                                    active_tab_id,
                                    active_dirty,
                                    active_has_path,
                                    word_wrap,
                                    show_line_numbers,
                                    font_style,
                                    font_family: font_family.as_deref(),
                                    font_size,
                                    zoom_factor,
                                    line_gap,
                                    scroll_lines,
                                    theme_key: &theme_key,
                                    theme,
                                },
                                &mut actions,
                            );
                        });

                        if has_active
                            && active_dirty
                            && ui
                                .button(RichText::new("Save").color(theme.accent))
                                .on_hover_text("Save (Ctrl+S)")
                                .clicked()
                        {
                            actions.push(TopBarAction::Save);
                        }

                        // Left-to-right tab strip inside remaining width.
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let tab_strip_width = (ui.available_width() - 32.0).max(40.0);
                            ScrollArea::horizontal()
                                .id_salt("txtpad_tab_scroll")
                                .max_width(tab_strip_width)
                                .scroll_bar_visibility(
                                    egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                                )
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        for (idx, doc) in self.tabs.iter().enumerate() {
                                            let is_active = idx == active_tab;
                                            let full_tip = doc
                                                .path
                                                .as_ref()
                                                .map(|p| p.display().to_string())
                                                .unwrap_or_else(|| doc.untitled_title.clone());
                                            let (tab_resp, close_clicked) = draw_tab_item(
                                                ui,
                                                doc.id,
                                                doc.title(),
                                                doc.dirty,
                                                is_active,
                                                theme,
                                            );
                                            if close_clicked || tab_resp.middle_clicked() {
                                                actions.push(TopBarAction::CloseTab(doc.id));
                                            } else if tab_resp.clicked() {
                                                actions.push(TopBarAction::SelectTab(idx));
                                            }
                                            tab_resp.on_hover_text(full_tip);
                                        }
                                    });
                                });

                            if ui.button("+").on_hover_text("New Tab (Ctrl+N)").clicked() {
                                actions.push(TopBarAction::NewTab);
                            }
                        });
                    });
                });
            });

        for action in actions {
            self.apply_top_bar_action(action, &ctx);
        }
    }

    fn draw_status_bar(&mut self, ui: &mut egui::Ui) {
        let theme = *get_theme(&self.settings.theme);
        if let Some((_, at)) = &self.status_msg {
            let elapsed = at.elapsed();
            if elapsed >= STATUS_FLASH_DURATION {
                self.status_msg = None;
            } else {
                ui.ctx()
                    .request_repaint_after(STATUS_FLASH_DURATION - elapsed);
            }
        }
        let flash = self.status_msg.as_ref().map(|(m, _)| m.clone());
        let info = self.tabs.get_mut(self.active_tab).map(|doc| {
            let lines = doc.line_count();
            let size = format_byte_size(doc.content.len());
            let enc = if doc.lossy_utf8 {
                "UTF-8 (lossy)"
            } else {
                "UTF-8"
            };
            let dirty = if doc.dirty { "  Modified" } else { "" };
            let large = if doc.use_virtualized_view() {
                "  Read-only"
            } else {
                ""
            };
            format!("{lines} lines   {size}   {enc}{large}{dirty}")
        });
        let zoom_pct = (self.settings.zoom_factor * 100.0).round() as u32;

        egui::Panel::bottom("txtpad_status_bar")
            .exact_size(STATUS_BAR_HEIGHT)
            .frame(
                egui::Frame::new()
                    .fill(theme.surface)
                    .inner_margin(Margin::symmetric(10, 3))
                    .stroke(Stroke::new(1.0, theme.border)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(msg) = flash {
                        ui.label(RichText::new(msg).small().color(theme.accent));
                    } else if let Some(text) = info {
                        ui.label(RichText::new(text).small().color(theme.muted));
                    } else {
                        ui.label(RichText::new("No file open").small().color(theme.muted));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "{}   {zoom_pct}%",
                                get_theme(&self.settings.theme).label
                            ))
                            .small()
                            .color(theme.muted),
                        );
                    });
                });
            });
    }

    fn draw_empty_state(&mut self, ui: &mut egui::Ui) {
        let theme = *get_theme(&self.settings.theme);
        let full_rect = ui.max_rect();
        draw_subtle_dot_grid(ui.painter(), full_rect, theme);

        let block_width = 360.0_f32.min((full_rect.width() - 40.0).max(240.0));
        let block_height = 272.0;
        let center_rect = Rect::from_center_size(
            Pos2::new(full_rect.center().x, full_rect.center().y - 12.0),
            Vec2::new(block_width, block_height),
        );

        let mut new_clicked = false;
        let mut open_clicked = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(center_rect), |ui| {
            ui.set_width(block_width);
            ui.vertical_centered(|ui| {
                draw_empty_page_icon(ui, theme);
                ui.add_space(14.0);
                ui.label(
                    RichText::new("txtpad")
                        .size(24.0)
                        .strong()
                        .color(theme.text),
                );
                ui.add_space(5.0);
                ui.label(
                    RichText::new("Drop a file here, open one, or start a new tab.")
                        .size(13.0)
                        .color(theme.muted),
                );
                ui.add_space(20.0);

                // Center button row explicitly so horizontal layout never aligns to the left edge.
                let btn_gap = 10.0;
                let btn_w = 112.0;
                let row_w = btn_w * 2.0 + btn_gap;
                let (row_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
                let buttons_rect =
                    Rect::from_center_size(row_rect.center(), Vec2::new(row_w, 34.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(buttons_rect), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = btn_gap;
                        let primary_fg = contrast_text(theme.accent);
                        if styled_button(
                            ui,
                            "New Tab",
                            Vec2::new(btn_w, 34.0),
                            ModalButtonStyle {
                                fill: theme.accent,
                                hover_fill: theme.accent.linear_multiply(0.88),
                                text: primary_fg,
                                hover_text: primary_fg,
                                stroke: Stroke::NONE,
                                strong: true,
                            },
                        )
                        .clicked()
                        {
                            new_clicked = true;
                        }
                        if styled_button(
                            ui,
                            "Open File",
                            Vec2::new(btn_w, 34.0),
                            ModalButtonStyle {
                                fill: theme.surface,
                                hover_fill: theme.surface_alt,
                                text: theme.text,
                                hover_text: theme.text,
                                stroke: Stroke::new(1.0, theme.border),
                                strong: false,
                            },
                        )
                        .clicked()
                        {
                            open_clicked = true;
                        }
                    });
                });

                ui.add_space(26.0);
                draw_shortcut_grid(ui, theme);
            });
        });

        if new_clicked {
            self.new_tab();
        }
        if open_clicked {
            self.open_file_dialog();
        }
    }

    fn draw_banners(&mut self, ui: &mut egui::Ui) {
        let theme = *get_theme(&self.settings.theme);
        let Some(doc) = self.tabs.get_mut(self.active_tab) else {
            return;
        };

        if doc.external_change_pending {
            let mut action = None;
            egui::Frame::new()
                .fill(theme.surface_alt)
                .inner_margin(Margin::symmetric(10, 6))
                .stroke(Stroke::new(1.0, theme.accent))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("File changed on disk while you have unsaved edits.")
                                .color(theme.text),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Keep local").clicked() {
                                action = Some(false);
                            }
                            if ui.button("Reload from disk").clicked() {
                                action = Some(true);
                            }
                        });
                    });
                });
            match action {
                Some(true) => self.reload_active_tab(),
                Some(false) => {
                    if let Some(d) = self.tabs.get_mut(self.active_tab) {
                        d.external_change_pending = false;
                    }
                }
                None => {}
            }
            return;
        }

        if doc.use_virtualized_view() {
            let size_label = format_byte_size(doc.content.len());
            egui::Frame::new()
                .fill(theme.surface_alt)
                .inner_margin(Margin::symmetric(10, 5))
                .stroke(Stroke::new(1.0, theme.border))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Large file ({size_label}) - read-only for fast scrolling."
                            ))
                            .small()
                            .color(theme.muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(RichText::new("Edit anyway").small()).clicked() {
                                doc.editing = true;
                            }
                        });
                    });
                });
        }
    }

    fn draw_active_document(&mut self, ui: &mut egui::Ui) {
        self.draw_banners(ui);

        let theme = *get_theme(&self.settings.theme);
        let font_id = document_font_id(self.settings.font_size, self.settings.zoom_factor);
        let font_rev = self.font_rev;
        let word_wrap = self.settings.word_wrap;
        let show_line_numbers = self.settings.show_line_numbers;
        let line_gap = self.settings.line_gap;
        let scroll_lines = self.settings.scroll_lines;

        let line_height_px = (font_id.size * line_gap).max(font_id.size);
        let target_scroll_speed = line_height_px * 3.0;
        if (target_scroll_speed - self.last_line_scroll_speed).abs() > 0.01 {
            self.last_line_scroll_speed = target_scroll_speed;
            ui.ctx().options_mut(|o| {
                // 3 lines as baseline when wheel_scroll_multiplier = scroll_lines / 3.0.
                o.input_options.line_scroll_speed = target_scroll_speed;
            });
        }

        let Some(doc) = self.tabs.get_mut(self.active_tab) else {
            return;
        };

        let view = ViewOptions {
            font_id,
            font_rev,
            line_gap,
            scroll_lines,
            word_wrap,
            show_line_numbers,
            theme,
        };

        if doc.use_virtualized_view() {
            doc.ensure_line_index();
            draw_virtualized_reader(ui, doc, &view);
        } else {
            let cached = self
                .galley_cache
                .entry(doc.id)
                .or_insert_with(|| CachedGalley {
                    text: String::new(),
                    wrap_width_bits: 0,
                    font_id: FontId::default(),
                    font_rev: 0,
                    line_height_bits: 0,
                    color: Color32::TRANSPARENT,
                    galley: None,
                });
            draw_text_edit_pane(ui, doc, &view, cached);
        }
    }

    fn apply_active_font(&mut self, ctx: &egui::Context, known_path: Option<&Path>) {
        if let Some(warning) = self.font_manager.apply_doc_font(
            ctx,
            self.settings.font_style,
            self.settings.font_family.as_deref(),
            known_path,
        ) {
            self.flash_status(warning);
        }
        self.font_rev = self.font_rev.wrapping_add(1);
        self.last_line_scroll_speed = 0.0;
        self.schedule_settings_save();
    }

    fn draw_font_picker_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_font_picker {
            return;
        }
        let theme = *get_theme(&self.settings.theme);
        let screen = ctx.content_rect();
        let scrim = if theme.is_dark {
            Color32::from_black_alpha(130)
        } else {
            Color32::from_black_alpha(72)
        };
        let card_width = 380.0_f32.min((screen.width() - 36.0).max(280.0));
        let frame = egui::Frame::new()
            .fill(theme.surface)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(8))
            .shadow(egui::epaint::Shadow {
                offset: [0, 6],
                blur: 20,
                spread: 0,
                color: Color32::from_black_alpha(if theme.is_dark { 140 } else { 60 }),
            })
            .inner_margin(Margin::same(16));

        let needle = self.font_search.trim().to_ascii_lowercase();
        let filter_mono = self.font_filter_mono;
        let active_family = self.settings.font_family.as_deref();
        let filtered: Vec<(String, PathBuf, bool)> = self
            .discovered_fonts
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .filter(|e| {
                (!filter_mono || e.is_mono)
                    && (needle.is_empty() || e.family.to_ascii_lowercase().contains(&needle))
            })
            .map(|e| (e.family.clone(), e.path.clone(), e.is_mono))
            .collect();

        let mut picked: Option<(String, PathBuf)> = None;
        let mut reset_to_preset = false;
        let mut close_picker = false;

        let modal_resp = egui::Modal::new(egui::Id::unique("txtpad_font_picker"))
            .backdrop_color(scrim)
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(card_width);
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Select Font")
                            .size(16.0)
                            .strong()
                            .color(theme.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if window_control_button(
                            ui,
                            WindowControlKind::Close,
                            theme.text,
                            theme.accent,
                        )
                        .clicked()
                        {
                            close_picker = true;
                        }
                    });
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let toggle_w = 96.0;
                    let search_w = (ui.available_width() - toggle_w - 6.0).max(120.0);
                    ui.add_sized(
                        Vec2::new(search_w, 28.0),
                        TextEdit::singleline(&mut self.font_search).hint_text("Search fonts..."),
                    );
                    let mono_active = self.font_filter_mono;
                    if styled_button(
                        ui,
                        "Mono",
                        Vec2::new(45.0, 28.0),
                        filter_pill_style(mono_active, theme),
                    )
                    .clicked()
                    {
                        self.font_filter_mono = true;
                    }
                    if styled_button(
                        ui,
                        "All",
                        Vec2::new(45.0, 28.0),
                        filter_pill_style(!mono_active, theme),
                    )
                    .clicked()
                    {
                        self.font_filter_mono = false;
                    }
                });

                ui.add_space(10.0);
                egui::Frame::new()
                    .fill(theme.bg)
                    .stroke(Stroke::new(1.0, theme.border))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(4))
                    .show(ui, |ui| {
                        if filtered.is_empty() {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 120.0),
                                Layout::centered_and_justified(egui::Direction::TopDown),
                                |ui| {
                                    ui.label(
                                        RichText::new("No matching system fonts found.")
                                            .color(theme.muted),
                                    );
                                },
                            );
                        } else {
                            let row_h = 26.0;
                            let list_w = ui.available_width();
                            ScrollArea::vertical()
                                .id_salt("txtpad_font_picker_scroll")
                                .max_height(260.0)
                                .auto_shrink([false, false])
                                .show_rows(ui, row_h, filtered.len(), |ui, range| {
                                    for idx in range {
                                        let (family, path, is_mono) = &filtered[idx];
                                        let selected = active_family
                                            .is_some_and(|a| a.eq_ignore_ascii_case(family));
                                        let (rect, resp) = ui.allocate_exact_size(
                                            Vec2::new(list_w, row_h),
                                            Sense::click(),
                                        );
                                        if selected || resp.hovered() {
                                            ui.painter().rect_filled(
                                                rect,
                                                CornerRadius::same(4),
                                                if selected {
                                                    theme.surface_alt
                                                } else {
                                                    theme.surface
                                                },
                                            );
                                        }
                                        if selected {
                                            let cx = rect.min.x + 10.0;
                                            let cy = rect.center().y;
                                            let stroke = Stroke::new(1.6, theme.accent);
                                            ui.painter().line_segment(
                                                [
                                                    Pos2::new(cx - 3.5, cy + 0.5),
                                                    Pos2::new(cx - 1.0, cy + 3.0),
                                                ],
                                                stroke,
                                            );
                                            ui.painter().line_segment(
                                                [
                                                    Pos2::new(cx - 1.0, cy + 3.0),
                                                    Pos2::new(cx + 4.0, cy - 3.0),
                                                ],
                                                stroke,
                                            );
                                        }
                                        ui.painter().text(
                                            Pos2::new(rect.min.x + 22.0, rect.center().y),
                                            Align2::LEFT_CENTER,
                                            family,
                                            FontId::new(13.0, egui::FontFamily::Proportional),
                                            theme.text,
                                        );
                                        if !filter_mono && *is_mono {
                                            ui.painter().text(
                                                Pos2::new(rect.max.x - 8.0, rect.center().y),
                                                Align2::RIGHT_CENTER,
                                                "Mono",
                                                FontId::new(11.0, egui::FontFamily::Proportional),
                                                theme.muted,
                                            );
                                        }
                                        if resp.clicked() {
                                            picked = Some((family.clone(), path.clone()));
                                        }
                                    }
                                });
                        }
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if self.settings.font_family.is_some()
                        && styled_button(
                            ui,
                            "Use Preset",
                            Vec2::new(92.0, 30.0),
                            ModalButtonStyle {
                                fill: Color32::TRANSPARENT,
                                hover_fill: theme.surface_alt,
                                text: theme.text,
                                hover_text: theme.text,
                                stroke: Stroke::new(1.0, theme.border),
                                strong: false,
                            },
                        )
                        .clicked()
                    {
                        reset_to_preset = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let primary_fg = contrast_text(theme.accent);
                        if styled_button(
                            ui,
                            "Done",
                            Vec2::new(78.0, 30.0),
                            ModalButtonStyle {
                                fill: theme.accent,
                                hover_fill: theme.accent.linear_multiply(0.88),
                                text: primary_fg,
                                hover_text: primary_fg,
                                stroke: Stroke::NONE,
                                strong: true,
                            },
                        )
                        .clicked()
                        {
                            close_picker = true;
                        }
                    });
                });
            });

        if let Some((family, path)) = picked {
            self.settings.font_family = Some(family.clone());
            self.apply_active_font(ctx, Some(&path));
            self.flash_status(format!("Font: {family}"));
        } else if reset_to_preset {
            self.settings.font_family = None;
            self.apply_active_font(ctx, None);
        }
        if close_picker || modal_resp.backdrop_response.clicked() {
            self.show_font_picker = false;
        }
    }

    fn draw_close_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending_close else {
            return;
        };
        let theme = *get_theme(&self.settings.theme);
        let (title, body, detail, save_label) = match action {
            PendingCloseAction::CloseTab(tab_id) => {
                let name = self
                    .tab_index_by_id(tab_id)
                    .map(|i| self.tabs[i].title().to_owned())
                    .unwrap_or_else(|| "Untitled".to_owned());
                (
                    "Unsaved Changes",
                    format!("Save changes to \"{name}\" before closing?"),
                    "If you discard, changes since your last save will be lost.".to_owned(),
                    "Save",
                )
            }
            PendingCloseAction::Quit => {
                let dirty_names: Vec<String> = self
                    .tabs
                    .iter()
                    .filter(|t| t.dirty)
                    .map(|t| t.title().to_owned())
                    .collect();
                let count = dirty_names.len();
                let (body, save_label) = if count == 1 {
                    (
                        format!("Save changes to \"{}\" before quitting?", dirty_names[0]),
                        "Save",
                    )
                } else {
                    (
                        format!("Save changes to {count} open tabs before quitting?"),
                        "Save All",
                    )
                };
                let detail = if count == 1 {
                    "If you discard, changes since your last save will be lost.".to_owned()
                } else {
                    let preview = dirty_names
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ");
                    let suffix = if count > 3 {
                        format!(", and {} more", count - 3)
                    } else {
                        String::new()
                    };
                    format!("Modified: {preview}{suffix}")
                };
                ("Unsaved Changes", body, detail, save_label)
            }
        };

        let choice = draw_modal_dialog(
            ctx,
            ModalSpec {
                id: "txtpad_close_modal",
                title,
                body: &body,
                detail: &detail,
                primary_label: save_label,
                alt_label: "Discard",
                alt_destructive: true,
            },
            theme,
        );

        match choice {
            Some(ModalChoice::Primary) => match action {
                PendingCloseAction::CloseTab(tab_id) => {
                    if self.request_save_tab(tab_id, false, false) {
                        self.pending_close = None;
                        if let Some(idx) = self.tab_index_by_id(tab_id) {
                            self.remove_tab_at(idx);
                        }
                    }
                }
                PendingCloseAction::Quit => {
                    self.continue_save_all_and_quit(ctx);
                }
            },
            Some(ModalChoice::Alternate) => {
                self.pending_close = None;
                match action {
                    PendingCloseAction::CloseTab(tab_id) => {
                        if let Some(idx) = self.tab_index_by_id(tab_id) {
                            self.remove_tab_at(idx);
                        }
                    }
                    PendingCloseAction::Quit => {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
            }
            Some(ModalChoice::Cancel) => {
                self.pending_close = None;
            }
            None => {}
        }
    }

    fn draw_lossy_save_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_lossy_save else {
            return;
        };
        let theme = *get_theme(&self.settings.theme);
        let choice = draw_modal_dialog(
            ctx,
            ModalSpec {
                id: "txtpad_lossy_modal",
                title: "Non-UTF-8 File",
                body: "This file contained invalid UTF-8 bytes decoded with replacement characters.",
                detail: "Saving directly will overwrite the original file as UTF-8. Use Save As to keep the original untouched.",
                primary_label: "Save as UTF-8",
                alt_label: "Save As...",
                alt_destructive: false,
            },
            theme,
        );

        match choice {
            Some(ModalChoice::Primary) => {
                self.pending_lossy_save = None;
                let saved = self
                    .tab_index_by_id(pending.tab_id)
                    .is_some_and(|idx| self.perform_save_tab(idx, pending.save_as));
                if saved && pending.resume_quit {
                    self.continue_save_all_and_quit(ctx);
                } else if saved
                    && matches!(self.pending_close, Some(PendingCloseAction::CloseTab(id)) if id == pending.tab_id)
                {
                    self.pending_close = None;
                    if let Some(idx) = self.tab_index_by_id(pending.tab_id) {
                        self.remove_tab_at(idx);
                    }
                }
            }
            Some(ModalChoice::Alternate) => {
                self.pending_lossy_save = None;
                let saved = self
                    .tab_index_by_id(pending.tab_id)
                    .is_some_and(|idx| self.perform_save_tab(idx, true));
                if saved && pending.resume_quit {
                    self.continue_save_all_and_quit(ctx);
                } else if saved
                    && matches!(self.pending_close, Some(PendingCloseAction::CloseTab(id)) if id == pending.tab_id)
                {
                    self.pending_close = None;
                    if let Some(idx) = self.tab_index_by_id(pending.tab_id) {
                        self.remove_tab_at(idx);
                    }
                }
            }
            Some(ModalChoice::Cancel) => {
                self.pending_lossy_save = None;
            }
            None => {}
        }
    }
}

impl eframe::App for TxtPadApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.did_show {
            self.did_show = true;
            // Avoid eframe 0.38 Wayland startup deadlock where the window stays hidden.
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        }

        let (vp_max, vp_full, close_req) = ctx.input(|i| {
            let vp = i.viewport();
            (vp.maximized, vp.fullscreen, vp.close_requested())
        });
        if let Some(m) = vp_max {
            self.maximized = m;
        }
        if let Some(f) = vp_full {
            self.fullscreen = f;
        }
        if close_req && !self.allow_close && self.tabs.iter().any(|t| t.dirty) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.pending_close.is_none() {
                self.pending_close = Some(PendingCloseAction::Quit);
            }
        }
        self.flush_settings_save(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.theme_dirty {
            apply_theme(&ctx, &self.settings.theme);
            ctx.send_viewport_cmd(ViewportCommand::Icon(Some(Arc::new(theme_icon_data(
                &self.settings.theme,
            )))));
            self.theme_dirty = false;
        }
        self.poll_file_watcher();
        self.handle_shortcuts_and_drops(&ctx);
        let edge_resizing = self.handle_edge_resize(&ctx);

        self.draw_top_bar(ui, edge_resizing);
        self.draw_status_bar(ui);

        let rect = ctx.content_rect();
        if rect.width() >= MIN_WINDOW_WIDTH
            && rect.height() >= MIN_WINDOW_HEIGHT
            && !self.maximized
            && !self.fullscreen
            && ((rect.width() - self.settings.window_width).abs() >= 1.0
                || (rect.height() - self.settings.window_height).abs() >= 1.0)
        {
            self.settings.window_width = rect.width();
            self.settings.window_height = rect.height();
            self.schedule_settings_save();
        }

        let theme = *get_theme(&self.settings.theme);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme.bg)
                    .stroke(Stroke::new(1.0, theme.border)),
            )
            .show(ui, |ui| {
                if self.tabs.is_empty() {
                    self.draw_empty_state(ui);
                } else {
                    self.draw_active_document(ui);
                }
            });

        if self.show_font_picker {
            self.draw_font_picker_dialog(&ctx);
        } else if self.pending_lossy_save.is_some() {
            self.draw_lossy_save_dialog(&ctx);
        } else {
            self.draw_close_dialog(&ctx);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.settings_save_due = None;
        let _ = save_settings(&self.settings, None);
    }
}

struct MenuSnapshot<'a> {
    has_active: bool,
    active_tab_id: Option<u64>,
    active_dirty: bool,
    active_has_path: bool,
    word_wrap: bool,
    show_line_numbers: bool,
    font_style: FontStyle,
    font_family: Option<&'a str>,
    font_size: f32,
    zoom_factor: f32,
    line_gap: f32,
    scroll_lines: u32,
    theme_key: &'a str,
    theme: crate::themes::Theme,
}

const MENU_WIDTH: f32 = 216.0;
const SUBMENU_WIDTH: f32 = 168.0;
const MENU_ROW_HEIGHT: f32 = 26.0;
const MENU_GUTTER_WIDTH: f32 = 20.0;

fn menu_action_row(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    shortcut: &str,
    enabled: bool,
    theme: crate::themes::Theme,
) -> bool {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, MENU_ROW_HEIGHT), sense);
    if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), theme.surface_alt);
    }
    let label_color = if enabled { theme.text } else { theme.muted };
    let font = FontId::new(13.0, egui::FontFamily::Proportional);
    let label_x = rect.min.x + MENU_GUTTER_WIDTH;
    ui.painter().text(
        Pos2::new(label_x, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        label_color,
    );
    if !shortcut.is_empty() {
        let sc_font = FontId::new(11.5, egui::FontFamily::Proportional);
        ui.painter().text(
            Pos2::new(rect.max.x - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            shortcut,
            sc_font,
            theme.muted,
        );
    }
    enabled && resp.clicked()
}

fn menu_toggle_row(
    ui: &mut egui::Ui,
    width: f32,
    checked: bool,
    label: &str,
    theme: crate::themes::Theme,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, MENU_ROW_HEIGHT), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), theme.surface_alt);
    }
    if checked {
        let cx = rect.min.x + 10.0;
        let cy = rect.center().y;
        let stroke = Stroke::new(1.6, theme.accent);
        ui.painter().line_segment(
            [Pos2::new(cx - 3.5, cy + 0.5), Pos2::new(cx - 1.0, cy + 3.0)],
            stroke,
        );
        ui.painter().line_segment(
            [Pos2::new(cx - 1.0, cy + 3.0), Pos2::new(cx + 4.0, cy - 3.0)],
            stroke,
        );
    }
    let font = FontId::new(13.0, egui::FontFamily::Proportional);
    ui.painter().text(
        Pos2::new(rect.min.x + MENU_GUTTER_WIDTH, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        theme.text,
    );
    resp.clicked()
}

fn menu_separator(ui: &mut egui::Ui, width: f32, theme: crate::themes::Theme) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 9.0), Sense::hover());
    let y = rect.center().y;
    ui.painter().line_segment(
        [
            Pos2::new(rect.min.x + 6.0, y),
            Pos2::new(rect.max.x - 6.0, y),
        ],
        Stroke::new(1.0, theme.border),
    );
}

fn draw_submenu_trigger(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    current_value: &str,
    theme: crate::themes::Theme,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, MENU_ROW_HEIGHT), Sense::click());
    let submenu_id = egui::containers::menu::SubMenu::id_from_widget_id(resp.id);
    let is_open = egui::Popup::is_id_open(ui.ctx(), submenu_id);
    if resp.hovered() || is_open {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), theme.surface_alt);
    }
    let font = FontId::new(13.0, egui::FontFamily::Proportional);
    ui.painter().text(
        Pos2::new(rect.min.x + MENU_GUTTER_WIDTH, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        theme.text,
    );
    if !current_value.is_empty() {
        let val_font = FontId::new(11.5, egui::FontFamily::Proportional);
        ui.painter().text(
            Pos2::new(rect.max.x - 20.0, rect.center().y),
            Align2::RIGHT_CENTER,
            current_value,
            val_font,
            theme.muted,
        );
    }
    let ax = rect.max.x - 9.5;
    let ay = rect.center().y;
    let arrow_stroke = Stroke::new(1.3, theme.muted);
    ui.painter().line_segment(
        [Pos2::new(ax - 2.0, ay - 3.5), Pos2::new(ax + 1.5, ay)],
        arrow_stroke,
    );
    ui.painter().line_segment(
        [Pos2::new(ax + 1.5, ay), Pos2::new(ax - 2.0, ay + 3.5)],
        arrow_stroke,
    );

    egui::containers::menu::SubMenu::new().show(ui, &resp, |ui| {
        ui.set_min_width(SUBMENU_WIDTH);
        ui.set_max_width(SUBMENU_WIDTH);
        ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
        add_contents(ui);
    });
}

fn draw_menu(ui: &mut egui::Ui, s: MenuSnapshot<'_>, actions: &mut Vec<TopBarAction>) {
    let theme = s.theme;
    ui.set_min_width(MENU_WIDTH);
    ui.set_max_width(MENU_WIDTH);
    ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);

    if menu_action_row(ui, MENU_WIDTH, "New Tab", "Ctrl+N", true, theme) {
        actions.push(TopBarAction::NewTab);
        ui.close();
    }
    if menu_action_row(ui, MENU_WIDTH, "Open...", "Ctrl+O", true, theme) {
        actions.push(TopBarAction::OpenDialog);
        ui.close();
    }
    if s.has_active {
        if menu_action_row(ui, MENU_WIDTH, "Save", "Ctrl+S", s.active_dirty, theme) {
            actions.push(TopBarAction::Save);
            ui.close();
        }
        if menu_action_row(ui, MENU_WIDTH, "Save As...", "Ctrl+Shift+S", true, theme) {
            actions.push(TopBarAction::SaveAs);
            ui.close();
        }
        if s.active_has_path && menu_action_row(ui, MENU_WIDTH, "Reload", "", true, theme) {
            actions.push(TopBarAction::Reload);
            ui.close();
        }
        if menu_action_row(ui, MENU_WIDTH, "Copy All", "Ctrl+Shift+C", true, theme) {
            actions.push(TopBarAction::CopyAll);
            ui.close();
        }
        if let Some(tab_id) = s.active_tab_id
            && menu_action_row(ui, MENU_WIDTH, "Close Tab", "Ctrl+Shift+W", true, theme)
        {
            actions.push(TopBarAction::CloseTab(tab_id));
            ui.close();
        }
    }

    menu_separator(ui, MENU_WIDTH, theme);

    if menu_toggle_row(ui, MENU_WIDTH, s.word_wrap, "Word Wrap", theme) {
        actions.push(TopBarAction::ToggleWrap);
        ui.close();
    }
    if menu_toggle_row(ui, MENU_WIDTH, s.show_line_numbers, "Line Numbers", theme) {
        actions.push(TopBarAction::ToggleLineNumbers);
        ui.close();
    }

    menu_separator(ui, MENU_WIDTH, theme);

    let font_label = if let Some(fam) = s.font_family {
        truncate_title(fam, 14)
    } else {
        match s.font_style {
            FontStyle::Mono => "Mono",
            FontStyle::Sans => "Sans",
            FontStyle::Serif => "Serif",
        }
        .to_owned()
    };
    let font_size_label = format!("{}px", s.font_size.round() as u32);
    let font_summary = format!("{font_label} {font_size_label}");
    draw_submenu_trigger(ui, MENU_WIDTH, "Font", &font_summary, theme, |ui| {
        for (style, label) in [
            (FontStyle::Mono, "Monospace"),
            (FontStyle::Sans, "Sans"),
            (FontStyle::Serif, "Serif"),
        ] {
            let selected = s.font_family.is_none() && s.font_style == style;
            if menu_toggle_row(ui, SUBMENU_WIDTH, selected, label, theme) {
                actions.push(TopBarAction::SetFontStyle(style));
                ui.close();
            }
        }
        if menu_action_row(ui, SUBMENU_WIDTH, "Browse Fonts...", "", true, theme) {
            actions.push(TopBarAction::OpenFontPicker);
            ui.close();
        }
        menu_separator(ui, SUBMENU_WIDTH, theme);
        if menu_action_row(ui, SUBMENU_WIDTH, "Larger", "Ctrl+]", true, theme) {
            actions.push(TopBarAction::AdjustFontSize(1.0));
            ui.close();
        }
        if menu_action_row(ui, SUBMENU_WIDTH, "Smaller", "Ctrl+[", true, theme) {
            actions.push(TopBarAction::AdjustFontSize(-1.0));
            ui.close();
        }
        if menu_action_row(ui, SUBMENU_WIDTH, "Reset Size", "14px", true, theme) {
            actions.push(TopBarAction::ResetFontSize);
            ui.close();
        }
    });

    let zoom_pct = format!("{}%", (s.zoom_factor * 100.0).round() as u32);
    draw_submenu_trigger(ui, MENU_WIDTH, "Zoom", &zoom_pct, theme, |ui| {
        if menu_action_row(ui, SUBMENU_WIDTH, "Zoom In", "Ctrl++", true, theme) {
            actions.push(TopBarAction::AdjustZoom(0.1));
            ui.close();
        }
        if menu_action_row(ui, SUBMENU_WIDTH, "Zoom Out", "Ctrl+-", true, theme) {
            actions.push(TopBarAction::AdjustZoom(-0.1));
            ui.close();
        }
        if menu_action_row(ui, SUBMENU_WIDTH, "Reset Zoom", "Ctrl+0", true, theme) {
            actions.push(TopBarAction::ResetZoom);
            ui.close();
        }
    });

    let line_gap_label = format_line_gap(s.line_gap);
    draw_submenu_trigger(ui, MENU_WIDTH, "Line Gap", &line_gap_label, theme, |ui| {
        for (value, label) in [
            (1.10, "Tight (1.1x)"),
            (1.25, "Normal (1.25x)"),
            (1.50, "Relaxed (1.5x)"),
            (1.80, "Loose (1.8x)"),
        ] {
            let selected = (s.line_gap - value).abs() < 0.01;
            if menu_toggle_row(ui, SUBMENU_WIDTH, selected, label, theme) {
                actions.push(TopBarAction::SetLineGap(value));
                ui.close();
            }
        }
        menu_separator(ui, SUBMENU_WIDTH, theme);
        if menu_action_row(ui, SUBMENU_WIDTH, "Increase", "+0.1", true, theme) {
            actions.push(TopBarAction::AdjustLineGap(0.1));
            ui.close();
        }
        if menu_action_row(ui, SUBMENU_WIDTH, "Decrease", "-0.1", true, theme) {
            actions.push(TopBarAction::AdjustLineGap(-0.1));
            ui.close();
        }
    });

    let scroll_summary = if s.scroll_lines == 1 {
        "1 line".to_owned()
    } else {
        format!("{} lines", s.scroll_lines)
    };
    draw_submenu_trigger(ui, MENU_WIDTH, "Scroll", &scroll_summary, theme, |ui| {
        for preset in [1_u32, 3, 6, 9, 12] {
            let label = if preset == 1 {
                "1 line".to_owned()
            } else {
                format!("{preset} lines")
            };
            if menu_toggle_row(ui, SUBMENU_WIDTH, s.scroll_lines == preset, &label, theme) {
                actions.push(TopBarAction::SetScrollLines(preset));
                ui.close();
            }
        }
        menu_separator(ui, SUBMENU_WIDTH, theme);
        if menu_action_row(ui, SUBMENU_WIDTH, "Increase", "+1", true, theme) {
            actions.push(TopBarAction::SetScrollLines(
                s.scroll_lines.saturating_add(1),
            ));
            ui.close();
        }
        if menu_action_row(ui, SUBMENU_WIDTH, "Decrease", "-1", true, theme) {
            actions.push(TopBarAction::SetScrollLines(
                s.scroll_lines.saturating_sub(1).max(MIN_SCROLL_LINES),
            ));
            ui.close();
        }
    });

    let active_theme_label = get_theme(s.theme_key).label;
    draw_submenu_trigger(ui, MENU_WIDTH, "Theme", active_theme_label, theme, |ui| {
        for t in THEMES {
            if menu_toggle_row(ui, SUBMENU_WIDTH, s.theme_key == t.key, t.label, theme) {
                actions.push(TopBarAction::SetTheme(t.key));
                ui.close();
            }
        }
    });

    menu_separator(ui, MENU_WIDTH, theme);

    if menu_action_row(ui, MENU_WIDTH, "Quit", "Ctrl+W", true, theme) {
        actions.push(TopBarAction::RequestQuit);
        ui.close();
    }
}

fn draw_tab_item(
    ui: &mut egui::Ui,
    tab_id: u64,
    title: &str,
    dirty: bool,
    is_active: bool,
    theme: crate::themes::Theme,
) -> (egui::Response, bool) {
    let display = truncate_title(title, 24);
    let font = FontId::new(12.5, egui::FontFamily::Proportional);
    let text_galley = ui.painter().layout_no_wrap(
        display,
        font,
        if is_active { theme.text } else { theme.muted },
    );
    let dot_space = if dirty { 10.0 } else { 0.0 };
    let close_space = 18.0;
    let width = (text_galley.size().x + dot_space + close_space + 18.0).clamp(72.0, 210.0);
    let size = Vec2::new(width, 26.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());

    let fill = if is_active {
        theme.bg
    } else if response.hovered() {
        theme.surface_alt
    } else {
        theme.surface
    };
    let border = if is_active {
        Stroke::new(1.0, theme.border)
    } else {
        Stroke::NONE
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(4),
        fill,
        border,
        StrokeKind::Inside,
    );
    if is_active {
        let bar_y = rect.max.y - 1.5;
        ui.painter().line_segment(
            [
                Pos2::new(rect.min.x + 6.0, bar_y),
                Pos2::new(rect.max.x - 6.0, bar_y),
            ],
            Stroke::new(2.0, theme.accent),
        );
    }

    let mut text_x = rect.min.x + 8.0;
    if dirty {
        ui.painter()
            .circle_filled(Pos2::new(text_x + 3.0, rect.center().y), 3.0, theme.accent);
        text_x += dot_space;
    }

    let text_y = rect.center().y - text_galley.size().y * 0.5;
    ui.painter()
        .galley(Pos2::new(text_x, text_y), text_galley, theme.text);

    let close_rect = Rect::from_center_size(
        Pos2::new(rect.max.x - 11.0, rect.center().y),
        Vec2::splat(14.0),
    );
    let close_resp = ui.interact(
        close_rect,
        ui.scope_id().with(("tab_close", tab_id)),
        Sense::click(),
    );
    let close_color = if close_resp.hovered() {
        theme.text
    } else {
        theme.muted
    };
    let c = close_rect.center();
    let stroke = Stroke::new(1.3, close_color);
    ui.painter().line_segment(
        [
            Pos2::new(c.x - 3.0, c.y - 3.0),
            Pos2::new(c.x + 3.0, c.y + 3.0),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [
            Pos2::new(c.x + 3.0, c.y - 3.0),
            Pos2::new(c.x - 3.0, c.y + 3.0),
        ],
        stroke,
    );

    (
        response,
        close_resp.clicked() || close_resp.middle_clicked(),
    )
}

fn truncate_title(title: &str, max_chars: usize) -> String {
    let count = title.chars().count();
    if count <= max_chars {
        return title.to_owned();
    }
    let keep = max_chars.saturating_sub(3);
    let prefix: String = title.chars().take(keep).collect();
    format!("{prefix}...")
}

fn window_control_button(
    ui: &mut egui::Ui,
    kind: WindowControlKind,
    text_color: Color32,
    accent: Color32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(26.0, 22.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if hovered {
            if kind == WindowControlKind::Close {
                Color32::from_rgb(0xc7, 0x3e, 0x3a)
            } else {
                accent.linear_multiply(0.22)
            }
        } else {
            Color32::TRANSPARENT
        };
        let fg = if hovered && kind == WindowControlKind::Close {
            Color32::WHITE
        } else {
            text_color
        };
        ui.painter().rect_filled(rect, CornerRadius::same(4), fill);

        let c = rect.center();
        let stroke = Stroke::new(1.4, fg);
        match kind {
            WindowControlKind::Minimize => {
                ui.painter().line_segment(
                    [
                        Pos2::new(c.x - 4.5, c.y + 2.5),
                        Pos2::new(c.x + 4.5, c.y + 2.5),
                    ],
                    stroke,
                );
            }
            WindowControlKind::Maximize => {
                let box_rect = Rect::from_center_size(c, Vec2::splat(8.5));
                ui.painter().rect_stroke(
                    box_rect,
                    CornerRadius::same(1),
                    stroke,
                    StrokeKind::Inside,
                );
            }
            WindowControlKind::Close => {
                ui.painter().line_segment(
                    [
                        Pos2::new(c.x - 4.0, c.y - 4.0),
                        Pos2::new(c.x + 4.0, c.y + 4.0),
                    ],
                    stroke,
                );
                ui.painter().line_segment(
                    [
                        Pos2::new(c.x + 4.0, c.y - 4.0),
                        Pos2::new(c.x - 4.0, c.y + 4.0),
                    ],
                    stroke,
                );
            }
        }
    }
    response
}

fn format_line_gap(value: f32) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if ((rounded * 10.0) - (rounded * 10.0).round()).abs() < 0.01 {
        format!("{rounded:.1}x")
    } else {
        format!("{rounded:.2}x")
    }
}

struct ViewOptions {
    font_id: FontId,
    font_rev: u64,
    line_gap: f32,
    scroll_lines: u32,
    word_wrap: bool,
    show_line_numbers: bool,
    theme: crate::themes::Theme,
}

fn filter_pill_style(active: bool, theme: crate::themes::Theme) -> ModalButtonStyle {
    if active {
        let fg = contrast_text(theme.accent);
        ModalButtonStyle {
            fill: theme.accent,
            hover_fill: theme.accent.linear_multiply(0.9),
            text: fg,
            hover_text: fg,
            stroke: Stroke::NONE,
            strong: true,
        }
    } else {
        ModalButtonStyle {
            fill: theme.surface_alt,
            hover_fill: theme.border,
            text: theme.muted,
            hover_text: theme.text,
            stroke: Stroke::new(1.0, theme.border),
            strong: false,
        }
    }
}

fn gutter_width(total_lines: usize, font_size: f32) -> f32 {
    let digits = total_lines.max(1).to_string().len().max(2) as f32;
    (digits * font_size * 0.62 + 16.0).max(36.0)
}

fn find_duplicate_tabs(
    tabs: &[Document],
    saved_id: u64,
    target: &Path,
    target_canon: Option<&Path>,
) -> Vec<usize> {
    tabs.iter()
        .enumerate()
        .filter(|(_, doc)| doc.id != saved_id && doc.matches_path(target, target_canon))
        .map(|(idx, _)| idx)
        .collect()
}

fn show_text_edit<'a>(
    ui: &mut egui::Ui,
    text: &'a mut dyn egui::TextBuffer,
    editor_id: egui::Id,
    font_id: FontId,
    theme: crate::themes::Theme,
    desired_width: f32,
    layouter: &'a mut dyn FnMut(&egui::Ui, &dyn egui::TextBuffer, f32) -> Arc<egui::Galley>,
) -> egui::text_edit::TextEditOutput {
    TextEdit::multiline(text)
        .id(editor_id)
        .font(font_id)
        .text_color(theme.text)
        .background_color(theme.bg)
        .frame(egui::Frame::NONE)
        .desired_width(desired_width)
        .desired_rows(20)
        .layouter(layouter)
        .show(ui)
}

fn draw_text_edit_pane(
    ui: &mut egui::Ui,
    doc: &mut Document,
    view: &ViewOptions,
    cached: &mut CachedGalley,
) {
    let font_id = view.font_id.clone();
    let font_rev = view.font_rev;
    let line_gap = view.line_gap;
    let scroll_lines = view.scroll_lines;
    let word_wrap = view.word_wrap;
    let show_line_numbers = view.show_line_numbers;
    let theme = view.theme;
    let scroll_scale = scroll_lines as f32 / 3.0;

    // Outer vertical scroll keeps the line-number gutter pinned horizontally
    // while vertically scrolling in lockstep with the text.
    ScrollArea::vertical()
        .id_salt(("txtpad_edit_vscroll", doc.id))
        .auto_shrink([false, false])
        .wheel_scroll_multiplier(Vec2::new(1.0, scroll_scale))
        .show(ui, |ui| {
            let g_width = if show_line_numbers {
                gutter_width(doc.line_count(), font_id.size)
            } else {
                0.0
            };

            let avail_height = ui.available_height();
            let text_width = (ui.available_width() - g_width - 20.0).max(120.0);

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;

                let gutter_rect = if show_line_numbers {
                    Some(
                        ui.allocate_space(Vec2::new(g_width, avail_height.max(1.0)))
                            .1,
                    )
                } else {
                    None
                };

                let doc_id = doc.id;
                let mut row_markers: Vec<(f32, usize)> = Vec::new();
                let line_height_px = (font_id.size * line_gap).max(font_id.size);
                let line_height_bits = line_height_px.to_bits();
                let layout_font = font_id.clone();
                let text_color = theme.text;
                let desired_width = if word_wrap { text_width } else { f32::INFINITY };

                let mut render_editor = |ui: &mut egui::Ui| {
                    let frame_resp = egui::Frame::new()
                        .inner_margin(Margin {
                            left: 10,
                            right: 10,
                            top: 8,
                            bottom: 12,
                        })
                        .show(ui, |ui| {
                            let editor_id = egui::Id::unique(("txtpad_editor", doc_id));
                            let mut layouter =
                                |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
                                    let wrap_bits = wrap_width.to_bits();
                                    let text = buffer.as_str();
                                    if let Some(existing) = &cached.galley
                                        && cached.font_rev == font_rev
                                        && cached.wrap_width_bits == wrap_bits
                                        && cached.line_height_bits == line_height_bits
                                        && cached.color == text_color
                                        && cached.font_id == layout_font
                                        && cached.text == text
                                    {
                                        return Arc::clone(existing);
                                    }
                                    let mut job = LayoutJob::single_section(
                                        text.to_owned(),
                                        TextFormat {
                                            font_id: layout_font.clone(),
                                            color: text_color,
                                            line_height: Some(line_height_px),
                                            ..Default::default()
                                        },
                                    );
                                    job.wrap.max_width = wrap_width;
                                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                                    cached.text.clear();
                                    cached.text.push_str(text);
                                    cached.wrap_width_bits = wrap_bits;
                                    cached.line_height_bits = line_height_bits;
                                    cached.color = text_color;
                                    cached.font_id = layout_font.clone();
                                    cached.font_rev = font_rev;
                                    cached.galley = Some(Arc::clone(&galley));
                                    galley
                                };

                            let output = if doc.editing {
                                show_text_edit(
                                    ui,
                                    &mut doc.content,
                                    editor_id,
                                    font_id.clone(),
                                    theme,
                                    desired_width,
                                    &mut layouter,
                                )
                            } else {
                                let mut readonly = doc.content.as_str();
                                show_text_edit(
                                    ui,
                                    &mut readonly,
                                    editor_id,
                                    font_id.clone(),
                                    theme,
                                    desired_width,
                                    &mut layouter,
                                )
                            };

                            if doc.editing && output.response.changed() {
                                doc.mark_edited();
                            }
                            if show_line_numbers {
                                let origin_y = output.galley_pos.y;
                                let mut line_no = 1usize;
                                let mut next_is_line_start = true;
                                for row in &output.galley.rows {
                                    if next_is_line_start {
                                        row_markers
                                            .push((origin_y + row.rect().center().y, line_no));
                                        line_no += 1;
                                    }
                                    next_is_line_start = row.ends_with_newline;
                                }
                            }
                        });
                    frame_resp.response.rect.max.y
                };

                let content_bottom = if word_wrap {
                    render_editor(ui)
                } else {
                    ScrollArea::horizontal()
                        .id_salt(("txtpad_edit_hscroll", doc_id))
                        .auto_shrink([false, false])
                        .show(ui, render_editor)
                        .inner
                };

                if let Some(g_rect) = gutter_rect {
                    let full_gutter =
                        Rect::from_min_max(g_rect.min, Pos2::new(g_rect.max.x, content_bottom));
                    ui.painter().rect_filled(full_gutter, 0.0, theme.bg);
                    ui.painter().line_segment(
                        [
                            Pos2::new(full_gutter.max.x - 1.0, full_gutter.min.y),
                            Pos2::new(full_gutter.max.x - 1.0, full_gutter.max.y),
                        ],
                        Stroke::new(1.0, theme.border),
                    );
                    let num_font = FontId::new(font_id.size, egui::FontFamily::Monospace);
                    for (center_y, line_no) in row_markers {
                        ui.painter().text(
                            Pos2::new(full_gutter.max.x - 8.0, center_y),
                            Align2::RIGHT_CENTER,
                            line_no.to_string(),
                            num_font.clone(),
                            theme.muted,
                        );
                    }
                }
            });
        });
}

fn draw_virtualized_reader(ui: &mut egui::Ui, doc: &Document, view: &ViewOptions) {
    let font_id = view.font_id.clone();
    let line_gap = view.line_gap;
    let scroll_lines = view.scroll_lines;
    let show_line_numbers = view.show_line_numbers;
    let theme = view.theme;
    let total_rows = doc.line_starts.len();
    let row_height = (font_id.size * line_gap).max(font_id.size);
    let g_width = if show_line_numbers {
        gutter_width(total_rows, font_id.size)
    } else {
        0.0
    };
    let num_font = FontId::new(font_id.size, egui::FontFamily::Monospace);
    let scroll_scale = scroll_lines as f32 / 3.0;

    ScrollArea::both()
        .id_salt(("txtpad_virt_scroll", doc.id))
        .auto_shrink([false, false])
        .wheel_scroll_multiplier(Vec2::new(1.0, scroll_scale))
        .show_rows(ui, row_height, total_rows, |ui, row_range| {
            ui.set_min_height((row_range.len() as f32) * row_height);
            for row_idx in row_range {
                let line = doc.line_slice(row_idx);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if show_line_numbers {
                        let (num_rect, _) =
                            ui.allocate_exact_size(Vec2::new(g_width, row_height), Sense::hover());
                        ui.painter().line_segment(
                            [
                                Pos2::new(num_rect.max.x - 1.0, num_rect.min.y),
                                Pos2::new(num_rect.max.x - 1.0, num_rect.max.y),
                            ],
                            Stroke::new(1.0, theme.border),
                        );
                        ui.painter().text(
                            Pos2::new(num_rect.max.x - 8.0, num_rect.center().y),
                            Align2::RIGHT_CENTER,
                            (row_idx + 1).to_string(),
                            num_font.clone(),
                            theme.muted,
                        );
                    }
                    ui.add_space(10.0);
                    ui.label(RichText::new(line).font(font_id.clone()).color(theme.text));
                });
            }
        });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModalChoice {
    Primary,
    Alternate,
    Cancel,
}

fn contrast_text(bg: Color32) -> Color32 {
    fn chan(v: u8) -> f32 {
        let s = f32::from(v) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    let lum = 0.2126 * chan(bg.r()) + 0.7152 * chan(bg.g()) + 0.0722 * chan(bg.b());
    if lum > 0.42 {
        Color32::from_rgb(0x14, 0x16, 0x1a)
    } else {
        Color32::from_rgb(0xf8, 0xfa, 0xfc)
    }
}

struct ModalButtonStyle {
    fill: Color32,
    hover_fill: Color32,
    text: Color32,
    hover_text: Color32,
    stroke: Stroke,
    strong: bool,
}

fn styled_button(
    ui: &mut egui::Ui,
    label: &str,
    size: Vec2,
    style: ModalButtonStyle,
) -> egui::Response {
    let font = FontId::new(13.0, egui::FontFamily::Proportional);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let (bg, fg, border) = if hovered {
        let hover_border = if style.stroke == Stroke::NONE {
            Stroke::NONE
        } else {
            Stroke::new(1.0, style.hover_fill)
        };
        (style.hover_fill, style.hover_text, hover_border)
    } else {
        (style.fill, style.text, style.stroke)
    };
    ui.painter()
        .rect(rect, CornerRadius::same(6), bg, border, StrokeKind::Inside);
    let center = rect.center();
    ui.painter()
        .text(center, Align2::CENTER_CENTER, label, font.clone(), fg);
    if style.strong {
        ui.painter().text(
            Pos2::new(center.x + 0.35, center.y),
            Align2::CENTER_CENTER,
            label,
            font,
            fg,
        );
    }
    resp
}

fn modal_button(ui: &mut egui::Ui, label: &str, style: ModalButtonStyle) -> egui::Response {
    let font = FontId::new(13.0, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, style.text);
    let width = (galley.size().x + 24.0).max(74.0);
    styled_button(ui, label, Vec2::new(width, 30.0), style)
}

struct ModalSpec<'a> {
    id: &'static str,
    title: &'a str,
    body: &'a str,
    detail: &'a str,
    primary_label: &'a str,
    alt_label: &'a str,
    alt_destructive: bool,
}

fn draw_modal_dialog(
    ctx: &egui::Context,
    spec: ModalSpec<'_>,
    theme: crate::themes::Theme,
) -> Option<ModalChoice> {
    let screen = ctx.content_rect();
    let scrim = if theme.is_dark {
        Color32::from_black_alpha(130)
    } else {
        Color32::from_black_alpha(72)
    };
    let card_width = 360.0_f32.min((screen.width() - 36.0).max(260.0));
    let frame = egui::Frame::new()
        .fill(theme.surface)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(8))
        .shadow(egui::epaint::Shadow {
            offset: [0, 6],
            blur: 20,
            spread: 0,
            color: Color32::from_black_alpha(if theme.is_dark { 140 } else { 60 }),
        })
        .inner_margin(Margin::same(16));

    let modal_resp = egui::Modal::new(egui::Id::unique(spec.id))
        .backdrop_color(scrim)
        .frame(frame)
        .show(ctx, |ui| {
            let mut choice = None;
            ui.set_width(card_width);
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (badge_rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                ui.painter().rect_filled(
                    badge_rect,
                    CornerRadius::same(6),
                    theme.accent.linear_multiply(0.16),
                );
                let c = badge_rect.center();
                let stroke = Stroke::new(1.8, theme.accent);
                ui.painter().line_segment(
                    [Pos2::new(c.x, c.y - 5.5), Pos2::new(c.x, c.y + 1.5)],
                    stroke,
                );
                ui.painter()
                    .circle_filled(Pos2::new(c.x, c.y + 5.0), 1.3, theme.accent);

                ui.label(
                    RichText::new(spec.title)
                        .size(16.0)
                        .strong()
                        .color(theme.text),
                );
            });

            ui.add_space(10.0);
            ui.label(RichText::new(spec.body).size(13.5).color(theme.text));
            ui.add_space(4.0);
            ui.label(RichText::new(spec.detail).size(12.0).color(theme.muted));

            ui.add_space(12.0);
            let div_w = ui.available_width();
            let (div_rect, _) = ui.allocate_exact_size(Vec2::new(div_w, 1.0), Sense::hover());
            ui.painter().rect_filled(div_rect, 0.0, theme.border);
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                let (alt_hover_bg, alt_hover_fg) = if spec.alt_destructive {
                    (Color32::from_rgb(0xc7, 0x3e, 0x3a), Color32::WHITE)
                } else {
                    (theme.surface_alt, theme.text)
                };
                let alt_fg = if spec.alt_destructive {
                    Color32::from_rgb(0xe0, 0x6c, 0x65)
                } else {
                    theme.text
                };
                if modal_button(
                    ui,
                    spec.alt_label,
                    ModalButtonStyle {
                        fill: Color32::TRANSPARENT,
                        hover_fill: alt_hover_bg,
                        text: alt_fg,
                        hover_text: alt_hover_fg,
                        stroke: Stroke::new(1.0, theme.border),
                        strong: false,
                    },
                )
                .clicked()
                {
                    choice = Some(ModalChoice::Alternate);
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let primary_fg = contrast_text(theme.accent);
                    if modal_button(
                        ui,
                        spec.primary_label,
                        ModalButtonStyle {
                            fill: theme.accent,
                            hover_fill: theme.accent.linear_multiply(0.88),
                            text: primary_fg,
                            hover_text: primary_fg,
                            stroke: Stroke::NONE,
                            strong: true,
                        },
                    )
                    .clicked()
                    {
                        choice = Some(ModalChoice::Primary);
                    }

                    if modal_button(
                        ui,
                        "Cancel",
                        ModalButtonStyle {
                            fill: theme.surface_alt,
                            hover_fill: theme.border,
                            text: theme.text,
                            hover_text: theme.text,
                            stroke: Stroke::new(1.0, theme.border),
                            strong: false,
                        },
                    )
                    .clicked()
                    {
                        choice = Some(ModalChoice::Cancel);
                    }
                });
            });

            choice
        });

    modal_resp.inner
}

fn draw_subtle_dot_grid(painter: &egui::Painter, rect: Rect, theme: crate::themes::Theme) {
    let spacing = 28.0_f32;
    let max_alpha = if theme.is_dark { 22.0 } else { 30.0 };
    let center = rect.center();
    let half_w = (rect.width() * 0.5).max(1.0);
    let half_h = (rect.height() * 0.5).max(1.0);
    let base = theme.muted;

    let start_x = rect.min.x + (rect.width() % spacing) * 0.5;
    let start_y = rect.min.y + (rect.height() % spacing) * 0.5;

    let mut y = start_y;
    while y < rect.max.y {
        let ny = (y - center.y) / half_h;
        let mut x = start_x;
        while x < rect.max.x {
            let nx = (x - center.x) / half_w;
            let dist = (nx * nx + ny * ny).sqrt();
            let fade = (1.0 - dist * 0.72).clamp(0.0, 1.0);
            let alpha = (max_alpha * fade * fade).round() as u8;
            if alpha >= 3 {
                let color = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha);
                painter.circle_filled(Pos2::new(x, y), 1.05, color);
            }
            x += spacing;
        }
        y += spacing;
    }
}

fn draw_empty_page_icon(ui: &mut egui::Ui, theme: crate::themes::Theme) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(40.0, 48.0), Sense::hover());
    let fold = 10.0;
    let stroke = Stroke::new(1.5, theme.muted.linear_multiply(0.65));
    let outline = vec![
        Pos2::new(rect.min.x + 2.0, rect.min.y + 2.0),
        Pos2::new(rect.max.x - 2.0 - fold, rect.min.y + 2.0),
        Pos2::new(rect.max.x - 2.0, rect.min.y + 2.0 + fold),
        Pos2::new(rect.max.x - 2.0, rect.max.y - 2.0),
        Pos2::new(rect.min.x + 2.0, rect.max.y - 2.0),
    ];
    ui.painter()
        .add(egui::Shape::convex_polygon(outline, theme.surface, stroke));
    ui.painter().line_segment(
        [
            Pos2::new(rect.max.x - 2.0 - fold, rect.min.y + 2.0),
            Pos2::new(rect.max.x - 2.0 - fold, rect.min.y + 2.0 + fold),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [
            Pos2::new(rect.max.x - 2.0 - fold, rect.min.y + 2.0 + fold),
            Pos2::new(rect.max.x - 2.0, rect.min.y + 2.0 + fold),
        ],
        stroke,
    );
    // Minimal ruled lines inside the page icon.
    let lx = rect.min.x + 9.0;
    let accent_line = Stroke::new(1.6, theme.accent.linear_multiply(0.85));
    let muted_line = Stroke::new(1.3, theme.muted.linear_multiply(0.45));
    ui.painter().line_segment(
        [
            Pos2::new(lx, rect.min.y + 18.0),
            Pos2::new(rect.min.x + 23.0, rect.min.y + 18.0),
        ],
        accent_line,
    );
    for (dy, right_pad) in [(26.0, 9.0), (33.0, 14.0), (40.0, 19.0)] {
        ui.painter().line_segment(
            [
                Pos2::new(lx, rect.min.y + dy),
                Pos2::new(rect.max.x - right_pad, rect.min.y + dy),
            ],
            muted_line,
        );
    }
}

fn draw_shortcut_grid(ui: &mut egui::Ui, theme: crate::themes::Theme) {
    let rows = [
        ("Ctrl+N", "New tab", "Ctrl+O", "Open file"),
        ("Ctrl+S", "Save", "Ctrl+T", "Next theme"),
        ("Ctrl+W", "Quit", "Ctrl+Wheel", "Zoom"),
    ];
    let col_w = 152.0_f32;
    let col_gap = 20.0_f32;
    let total_w = col_w * 2.0 + col_gap;
    let key_font = FontId::new(10.5, egui::FontFamily::Monospace);
    let label_font = FontId::new(11.5, egui::FontFamily::Proportional);

    let (grid_rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 78.0), Sense::hover());
    let start_x = grid_rect.center().x - total_w * 0.5;
    let start_y = grid_rect.min.y;
    let row_h = 26.0_f32;

    for (row_idx, (k1, l1, k2, l2)) in rows.into_iter().enumerate() {
        let cy = start_y + (row_idx as f32 + 0.5) * row_h;
        for (col_x, key, label) in [(start_x, k1, l1), (start_x + col_w + col_gap, k2, l2)] {
            let k_galley =
                ui.painter()
                    .layout_no_wrap(key.to_owned(), key_font.clone(), theme.muted);
            let pill_w = (k_galley.size().x + 10.0).max(52.0);
            let pill_rect = Rect::from_center_size(
                Pos2::new(col_x + pill_w * 0.5, cy),
                Vec2::new(pill_w, 19.0),
            );
            ui.painter().rect(
                pill_rect,
                CornerRadius::same(4),
                theme.surface,
                Stroke::new(1.0, theme.border),
                StrokeKind::Inside,
            );
            ui.painter().galley(
                Pos2::new(
                    pill_rect.center().x - k_galley.size().x * 0.5,
                    pill_rect.center().y - k_galley.size().y * 0.5,
                ),
                k_galley,
                theme.muted,
            );
            ui.painter().text(
                Pos2::new(pill_rect.max.x + 8.0, cy),
                Align2::LEFT_CENTER,
                label,
                label_font.clone(),
                theme.muted,
            );
        }
    }
}

fn create_watcher(tx: Sender<PathBuf>, ctx: egui::Context) -> Option<RecommendedWatcher> {
    notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(event) = res
            && matches!(event.kind, EventKind::Modify(_) | EventKind::Create(_))
        {
            let mut sent = false;
            for path in event.paths {
                if tx.send(path).is_ok() {
                    sent = true;
                }
            }
            if sent {
                ctx.request_repaint();
            }
        }
    })
    .ok()
}

fn edge_resize_direction(rect: Rect, pos: Pos2) -> Option<ResizeDirection> {
    let left = pos.x <= rect.min.x + RESIZE_MARGIN;
    let right = pos.x >= rect.max.x - RESIZE_MARGIN;
    let top = pos.y <= rect.min.y + RESIZE_MARGIN;
    let bottom = pos.y >= rect.max.y - RESIZE_MARGIN;

    match (left, right, top, bottom) {
        (true, false, true, false) => Some(ResizeDirection::NorthWest),
        (false, true, true, false) => Some(ResizeDirection::NorthEast),
        (true, false, false, true) => Some(ResizeDirection::SouthWest),
        (false, true, false, true) => Some(ResizeDirection::SouthEast),
        (true, false, false, false) => Some(ResizeDirection::West),
        (false, true, false, false) => Some(ResizeDirection::East),
        (false, false, true, false) => Some(ResizeDirection::North),
        (false, false, false, true) => Some(ResizeDirection::South),
        _ => None,
    }
}

fn adjusted_active_tab(active: usize, removed: usize, new_len: usize) -> usize {
    if new_len == 0 {
        return 0;
    }
    if removed < active {
        active - 1
    } else if active >= new_len {
        new_len - 1
    } else {
        active
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn edge_resize_detects_corners_and_edges() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(920.0, 680.0));
        assert_eq!(
            edge_resize_direction(rect, Pos2::new(2.0, 2.0)),
            Some(ResizeDirection::NorthWest)
        );
        assert_eq!(
            edge_resize_direction(rect, Pos2::new(918.0, 678.0)),
            Some(ResizeDirection::SouthEast)
        );
        assert_eq!(
            edge_resize_direction(rect, Pos2::new(917.0, 200.0)),
            Some(ResizeDirection::East)
        );
        assert_eq!(
            edge_resize_direction(rect, Pos2::new(400.0, 676.0)),
            Some(ResizeDirection::South)
        );
        assert_eq!(edge_resize_direction(rect, Pos2::new(400.0, 200.0)), None);
    }

    #[test]
    fn adjusted_active_tab_handles_removal_positions() {
        assert_eq!(adjusted_active_tab(0, 0, 0), 0);
        assert_eq!(adjusted_active_tab(2, 0, 2), 1);
        assert_eq!(adjusted_active_tab(2, 2, 2), 1);
        assert_eq!(adjusted_active_tab(1, 2, 2), 1);
    }

    #[test]
    fn truncate_title_preserves_short_and_shortens_long() {
        assert_eq!(truncate_title("notes.txt", 24), "notes.txt");
        let long = "a_very_long_filename_for_testing_tabs.txt";
        let truncated = truncate_title(long, 15);
        assert!(truncated.ends_with("..."));
        assert_eq!(truncated.chars().count(), 15);
    }

    #[test]
    fn format_line_gap_formats_decimals() {
        assert_eq!(format_line_gap(1.1), "1.1x");
        assert_eq!(format_line_gap(1.25), "1.25x");
        assert_eq!(format_line_gap(1.5), "1.5x");
        assert_eq!(format_line_gap(1.8), "1.8x");
    }

    #[test]
    fn find_duplicate_tabs_matches_target_excluding_saved_id() {
        let dir = env::temp_dir().join(format!("txtpad_dup_tabs_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let file = dir.join("shared.txt");
        fs::write(&file, "x").expect("write file");
        let canon = fs::canonicalize(&file).ok();

        let doc_a = Document::from_path(1, file.clone()).expect("load doc_a");
        let doc_b = Document::from_path(2, file.clone()).expect("load doc_b");
        let doc_c = Document::new_untitled(3, 1);
        let tabs = vec![doc_a, doc_b, doc_c];

        assert_eq!(
            find_duplicate_tabs(&tabs, 2, &file, canon.as_deref()),
            vec![0]
        );
        assert!(find_duplicate_tabs(&tabs, 99, Path::new("/missing"), None).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn modal_dialog_renders_and_handles_backdrop_click() {
        let ctx = egui::Context::default();
        let theme = *get_theme("gruvbox_dark");
        let run_frame = |events: Vec<Event>| -> Option<ModalChoice> {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(920.0, 680.0))),
                events,
                ..Default::default()
            };
            let mut got = None;
            let mut out = ctx.run_ui(input, |ui| {
                got = draw_modal_dialog(
                    ui.ctx(),
                    ModalSpec {
                        id: "txtpad_close_modal",
                        title: "Unsaved Changes",
                        body: "Save changes to \"test.txt\" before quitting?",
                        detail: "If you discard, changes since your last save will be lost.",
                        primary_label: "Save",
                        alt_label: "Discard",
                        alt_destructive: true,
                    },
                    theme,
                );
            });
            out.textures_delta.clear();
            got
        };

        // Initial render + click on backdrop must keep modal interactive.
        assert_eq!(run_frame(vec![]), None);
        let backdrop_click = vec![
            Event::PointerMoved(Pos2::new(20.0, 20.0)),
            Event::PointerButton {
                pos: Pos2::new(20.0, 20.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: Pos2::new(20.0, 20.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ];
        assert_eq!(run_frame(backdrop_click), None);
        let modal_layer = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("txtpad_close_modal"),
        );
        assert_eq!(ctx.layer_id_at(Pos2::new(460.0, 340.0)), Some(modal_layer));
        assert_eq!(ctx.memory(|m| m.top_modal_layer()), Some(modal_layer));
    }
}
