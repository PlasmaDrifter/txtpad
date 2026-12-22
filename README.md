# txtpad

A fast, frameless, tabbed plain-text viewer and editor written in Rust with [`eframe`](https://crates.io/crates/eframe) (`egui` + OpenGL `glow`).

`txtpad` opens directly into a clean, editable buffer for everyday text files, logs, and notes with zero browser-engine overhead, while switching to a virtualized read-only viewport for very large files so scrolling stays smooth.

## Features

- **Frameless Window**: No OS titlebar (`with_decorations(false)`), with an integrated top tab bar, draggable empty header space, double-click to maximize/restore, 8-edge resize zones, `Alt + Left-Drag` window movement, and `F11` fullscreen.
- **Tabs**: Open multiple files via CLI arguments, `Ctrl+O` multi-select, or drag-and-drop. Includes canonical-path deduplication (including on `Save As...`), middle-click or `x` / `Ctrl+Shift+W` to close, horizontal tab scrolling, dirty-state dot indicators, and `Ctrl+Tab` / `Ctrl+1..9` navigation.
- **Editable from Launch**: Normal files (`<= 512 KB`) open directly in edit mode with undo/redo, word wrap toggle, optional pinned line numbers, configurable `Line Gap` (`1.0x`–`2.5x`) and `Scroll` lines per wheel click (`1`–`25`), atomic saves (`Ctrl+S` / `Ctrl+Shift+S`), and unsaved-change modal prompts on tab close and quit.
- **System Fonts & Lazy Font Picker**: Crisp regular system font rendering (`fc-match` with raw glyph coverage to avoid overly bold dark-mode text), quick `Monospace` / `Sans` / `Serif` presets, and a lazy `Menu -> Font -> Browse Fonts...` modal with search, `Mono` / `All` filtering, live preview, and `Use Preset` reset. Document text uses a dedicated `Doc` font family so UI chrome stays consistent, and only the active document font is loaded at startup.
- **Find & Replace and Go to Line**: Inline Find & Replace bar (`Ctrl+F` / `Ctrl+H` / `Ctrl+R`, `F3` / `Shift+F3`) with case-sensitive toggle (`Aa`), match count, active-match highlighting, `Replace`, and `Replace All`, plus a `Go to Line` modal (`Ctrl+G`) that works in both editable and virtualized large-file views.
- **Status Bar Info**: Displays cursor position (`Ln X, Col Y`), line count, word count, character count, byte size, encoding, read-only/modified state, active theme, and zoom level.
- **Large-File Virtualized View**: Files larger than `512 KB` open in a virtualized read-only `ScrollArea::show_rows` renderer for fast scrolling, with an inline banner to opt into editing when needed.
- **10 Built-In Themes & Dynamic App Icon**: `Dark`, `Midnight`, `Nord`, `Dracula`, `Tokyo Night`, `Catppuccin Mocha`, `Gruvbox Dark`, `Solarized Dark`, `Light`, and `Sepia`. Switching themes (`Ctrl+T` or `Menu -> Theme`) immediately updates both the UI and the runtime window/taskbar icon (standalone transparent folded-sheet vector generated from the active theme palette).
- **External File Watching**: Uses `notify` on canonical target parent directories (so symlinks and relative paths are tracked) to auto-reload clean tabs when modified on disk and displays a non-blocking banner (`Reload from disk` / `Keep local`) when a tab has unsaved edits.
- **Persistent Settings**: Saved atomically to `$XDG_CONFIG_HOME/txtpad/settings.json` (defaults to `~/.config/txtpad/settings.json`), including window geometry, theme, font preset/family, `Line Gap`, and `Scroll` lines. Malformed configs are backed up to `.bak` with a status warning instead of being silently overwritten.
- **Safe Non-UTF-8 & Symlink Handling**: Opens invalid UTF-8 files with lossy replacement and warns before overwriting the original file as UTF-8 (resuming `Quit -> Save All` after confirmation). Atomic writes refuse to overwrite dangling symlinks.

## Screenshots

### Opening Screen (Gruvbox Dark)

![txtpad Opening Screen](assets/screenshots/empty-state.png)

### Multiple Tabs & Line Numbers (Gruvbox Dark)

![txtpad Gruvbox Dark Tabs](assets/screenshots/gruvbox-tabs.png)

### Nord Theme

![txtpad Nord Theme](assets/screenshots/nord-theme.png)

### Sepia Theme

![txtpad Sepia Theme](assets/screenshots/sepia-theme.png)

### Theme-Matched App Icons

![txtpad Theme-Matched App Icons](assets/screenshots/theme-icons.png)

## Display Backend Note (XWayland vs. Native Wayland)

Both `wayland` and `x11` backends are compiled in. When an X11/XWayland `DISPLAY` is available and `TXTPAD_WAYLAND` is not set, `txtpad` starts on XWayland so file drag-and-drop works (`winit 0.30.13` does not implement `DroppedFile` on its Wayland backend).

To run on native Wayland instead:

```bash
TXTPAD_WAYLAND=1 txtpad path/to/file.txt
```

## Installation (Linux)

### Quick Install Script

Builds the release binary, installs `txtpad` to `~/.local/bin/txtpad`, installs the SVG icon and `.desktop` menu entry (`Utilities`), sets it as the default handler for `text/plain`, `text/x-log`, `text/x-readme`, and `application/x-zerosize`, and refreshes desktop/KDE caches:

```bash
git clone https://github.com/PlasmaDrifter/txtpad.git
cd txtpad
./install.sh
```

Skip changing your default plain-text MIME associations with:

```bash
./install.sh --no-default
```

### Build Manually

Requires a Rust toolchain (`cargo`):

```bash
cargo build --release
./target/release/txtpad file1.txt file2.txt
```

## Uninstallation

```bash
./uninstall.sh
```

To also remove saved settings (`~/.config/txtpad`):

```bash
./uninstall.sh --purge
```

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+N` | New untitled tab |
| `Ctrl+O` | Open file(s) in new tab(s) |
| `Ctrl+S` / `Ctrl+Shift+S` | Save / Save As |
| `Ctrl+F` | Open Find bar |
| `Ctrl+H` / `Ctrl+R` | Open Find & Replace bar |
| `F3` / `Shift+F3` | Next / previous match (while Find bar is open) |
| `Ctrl+G` | Go to line |
| `Ctrl+Shift+W` | Close active tab (prompts if modified) |
| `Ctrl+W` / `Ctrl+Q` | Quit (prompts if any tab is modified) |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab |
| `Ctrl+1` .. `Ctrl+9` | Switch to tab N |
| `Ctrl+T` | Cycle theme |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Zoom in / out / reset |
| `Ctrl + Wheel` | Zoom in / out |
| `Ctrl+]` / `Ctrl+[` | Increase / decrease base font size |
| `Ctrl+Shift+C` | Copy full active file contents |
| `Alt + Left-Drag` | Move window anywhere |
| `F11` | Toggle fullscreen |
