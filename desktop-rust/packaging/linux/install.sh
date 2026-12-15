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

if [ "$(id -u)" -eq 0 ]; then
  install -Dm755 "$BIN_SRC" /usr/local/bin/pixel-mirror
  install -Dm644 "$SCRIPT_DIR/pixel-mirror.desktop" /usr/share/applications/pixel-mirror.desktop
  echo "Installed globally to /usr/local/bin/pixel-mirror"
else
  mkdir -p "$HOME/.local/bin" "$HOME/.local/share/applications"
  install -m755 "$BIN_SRC" "$HOME/.local/bin/pixel-mirror"
  install -m644 "$SCRIPT_DIR/pixel-mirror.desktop" "$HOME/.local/share/applications/pixel-mirror.desktop"
  echo "Installed to $HOME/.local/bin/pixel-mirror"
fi
