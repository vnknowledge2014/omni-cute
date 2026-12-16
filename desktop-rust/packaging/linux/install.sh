#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
BIN_SRC=""
for cand in "$SCRIPT_DIR/pixel-mirror" "$SCRIPT_DIR/../../dist/linux-x86_64/pixel-mirror" "$SCRIPT_DIR/../../target/release/pixel-mirror"; do
  if [ -f "$cand" ]; then
    BIN_SRC="$cand"
    break
  fi
done

if [ -z "$BIN_SRC" ]; then
  echo "ERROR: pixel-mirror binary not found" >&2
  exit 1
fi

ICON_SVG=""
ICON_PNG=""
for cand in "$SCRIPT_DIR/omni-cute.svg" "$SCRIPT_DIR/../../assets/omni-cute.svg"; do
  if [ -f "$cand" ]; then
    ICON_SVG="$cand"
    break
  fi
done
for cand in "$SCRIPT_DIR/omni-cute-icon-512.png" "$SCRIPT_DIR/../../assets/omni-cute-icon-512.png"; do
  if [ -f "$cand" ]; then
    ICON_PNG="$cand"
    break
  fi
done

if [ "$(id -u)" -eq 0 ]; then
  install -Dm755 "$BIN_SRC" /usr/local/bin/pixel-mirror
  install -Dm644 "$SCRIPT_DIR/pixel-mirror.desktop" /usr/share/applications/pixel-mirror.desktop
  [ -n "$ICON_SVG" ] && install -Dm644 "$ICON_SVG" /usr/share/icons/hicolor/scalable/apps/omni-cute.svg
  [ -n "$ICON_PNG" ] && install -Dm644 "$ICON_PNG" /usr/share/icons/hicolor/512x512/apps/omni-cute.png
  echo "Installed globally to /usr/local/bin/pixel-mirror"
else
  mkdir -p "$HOME/.local/bin" "$HOME/.local/share/applications" \
    "$HOME/.local/share/icons/hicolor/scalable/apps" \
    "$HOME/.local/share/icons/hicolor/512x512/apps"
  install -m755 "$BIN_SRC" "$HOME/.local/bin/pixel-mirror"
  install -m644 "$SCRIPT_DIR/pixel-mirror.desktop" "$HOME/.local/share/applications/pixel-mirror.desktop"
  [ -n "$ICON_SVG" ] && install -m644 "$ICON_SVG" "$HOME/.local/share/icons/hicolor/scalable/apps/omni-cute.svg"
  [ -n "$ICON_PNG" ] && install -m644 "$ICON_PNG" "$HOME/.local/share/icons/hicolor/512x512/apps/omni-cute.png"
  echo "Installed to $HOME/.local/bin/pixel-mirror"
fi
