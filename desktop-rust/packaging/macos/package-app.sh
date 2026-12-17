#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
BIN_PATH="${1:-$ROOT_DIR/target/release/pixel-mirror}"
PLIST_SRC="${PLIST_SRC:-$ROOT_DIR/packaging/macos/Info.plist}"
ICNS_PATH="${ICNS_PATH:-$ROOT_DIR/assets/AppIcon.icns}"
SERVER_JAR="${SERVER_JAR:-$ROOT_DIR/assets/udp-mirror-server.jar}"
DEFAULT_APP_DIR="$HOME/Applications/Omni-Cute Rust.app"
APP_DIR="${APP_DIR:-$DEFAULT_APP_DIR}"
LEGACY_SYNC_DIR="${LEGACY_SYNC_DIR:-}"

if [ ! -f "$BIN_PATH" ]; then
  echo "ERROR: $BIN_PATH missing" >&2
  exit 1
fi
if [ ! -f "$PLIST_SRC" ]; then
  echo "ERROR: $PLIST_SRC missing" >&2
  exit 1
fi

rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources/icons/ui"
cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/pixel-mirror"
chmod +x "$APP_DIR/Contents/MacOS/pixel-mirror"
cp "$PLIST_SRC" "$APP_DIR/Contents/Info.plist"

if [ -f "$ICNS_PATH" ]; then
  cp "$ICNS_PATH" "$APP_DIR/Contents/Resources/AppIcon.icns"
fi
for asset in omni-cute.svg omni-cute-icon-256.png omni-cute-icon-512.png; do
  if [ -f "$ROOT_DIR/assets/$asset" ]; then
    cp "$ROOT_DIR/assets/$asset" "$APP_DIR/Contents/Resources/$asset"
  fi
done
if [ -d "$ROOT_DIR/assets/icons/ui" ]; then
  cp "$ROOT_DIR/assets/icons/ui/"*.svg "$APP_DIR/Contents/Resources/icons/ui/"
fi
if [ -f "$SERVER_JAR" ]; then
  cp "$SERVER_JAR" "$APP_DIR/Contents/Resources/udp-mirror-server.jar"
fi

plutil -lint "$APP_DIR/Contents/Info.plist"
codesign --force --deep --sign - "$APP_DIR"
codesign --verify --verbose "$APP_DIR"
echo "Packaged & signed: $APP_DIR"

if [ -n "$LEGACY_SYNC_DIR" ] && [ "$LEGACY_SYNC_DIR" != "$APP_DIR" ]; then
  rm -rf "$LEGACY_SYNC_DIR"
  mkdir -p "$(dirname "$LEGACY_SYNC_DIR")"
  ditto "$APP_DIR" "$LEGACY_SYNC_DIR"
  codesign --force --deep --sign - "$LEGACY_SYNC_DIR"
  codesign --verify --verbose "$LEGACY_SYNC_DIR"
  echo "Synced legacy bundle: $LEGACY_SYNC_DIR"
fi
