#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
APPS_DIR="$DATA_HOME/applications"
ICONS_DIR="$DATA_HOME/icons/hicolor/scalable/apps"

SET_DEFAULT=1
for arg in "$@"; do
    case "$arg" in
        --no-default)
            SET_DEFAULT=0
            ;;
        -h|--help)
            cat <<'EOF'
Usage: ./install.sh [--no-default]

Builds txtpad in release mode, installs the binary to ~/.local/bin, and
installs the desktop entry and icon.

Options:
  --no-default   Skip setting txtpad as the default handler for plain-text files
  -h, --help     Show this help message
EOF
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

if ! command -v cargo >/dev/null 2>&1; then
    echo "Error: cargo (Rust toolchain) is required to build txtpad." >&2
    exit 1
fi

echo "Building txtpad (release)..."
cargo build --release --manifest-path "$SCRIPT_DIR/Cargo.toml"

echo "Installing binary, icon, and desktop entry..."
mkdir -p "$BIN_DIR" "$APPS_DIR" "$ICONS_DIR"
install -m 755 "$SCRIPT_DIR/target/release/txtpad" "$BIN_DIR/txtpad"
cp "$SCRIPT_DIR/assets/txtpad.svg" "$ICONS_DIR/txtpad.svg"
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
        Exec=*) printf 'Exec=%s %%F\n' "$BIN_DIR/txtpad" ;;
        *) printf '%s\n' "$line" ;;
    esac
done < "$SCRIPT_DIR/txtpad.desktop" > "$APPS_DIR/txtpad.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
fi

if [ "$SET_DEFAULT" -eq 1 ] && command -v xdg-mime >/dev/null 2>&1; then
    echo "Setting txtpad as default handler for plain-text files..."
    xdg-mime default txtpad.desktop text/plain
    xdg-mime default txtpad.desktop text/x-log
    xdg-mime default txtpad.desktop text/x-readme
    xdg-mime default txtpad.desktop application/x-zerosize
fi

if command -v kbuildsycoca6 >/dev/null 2>&1; then
    kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
elif command -v kbuildsycoca5 >/dev/null 2>&1; then
    kbuildsycoca5 --noincremental >/dev/null 2>&1 || true
fi

echo "Installation complete."
echo "Run 'txtpad' or launch it from Utilities in your application menu."
