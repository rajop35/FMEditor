#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="$HOME/.local/bin"
APP_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
DATA_DIR="$HOME/.local/share/fmeditor"
CFG_DIR="$HOME/.config/fmeditor"

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR" "$DATA_DIR" "$CFG_DIR"

install -m 755 "$SCRIPT_DIR/fmeditor" "$BIN_DIR/fmeditor"
install -m 644 "$SCRIPT_DIR/io.github.rajop35.FMEditor.desktop" "$APP_DIR/io.github.rajop35.FMEditor.desktop"
install -m 644 "$SCRIPT_DIR/io.github.rajop35.FMEditor.svg" "$ICON_DIR/io.github.rajop35.FMEditor.svg"

if [ -d "$SCRIPT_DIR/templates" ]; then
    cp -rn "$SCRIPT_DIR/templates" "$CFG_DIR/" 2>/dev/null || true
fi
if [ -d "$SCRIPT_DIR/profiles" ]; then
    cp -rn "$SCRIPT_DIR/profiles" "$CFG_DIR/" 2>/dev/null || true
fi

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed FMEditor to $BIN_DIR/fmeditor"
echo "Launch it from your app drawer or run: fmeditor"
