#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$PROJECT_DIR/.." && pwd)"
APP_DIR="${APP_DIR:-$HOME/Applications/Omni-Cute.app}"
LEGACY_APP_DIR="${LEGACY_APP_DIR:-$HOME/Applications/Pixel 3 XL.app}"
SERVER_JAR="${SERVER_JAR:-$REPO_ROOT/desktop-rust/assets/udp-mirror-server.jar}"

mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources/src"
cp "$PROJECT_DIR/Info.plist" "$APP_DIR/Contents/Info.plist"
cp "$PROJECT_DIR/src/"*.swift "$APP_DIR/Contents/Resources/src/"

if [ -f "$SERVER_JAR" ]; then
  cp "$SERVER_JAR" "$APP_DIR/Contents/Resources/udp-mirror-server.jar"
fi

swiftc -O -parse-as-library \
  "$PROJECT_DIR/src/Models.swift" \
  "$PROJECT_DIR/src/AeronTransport.swift" \
  "$PROJECT_DIR/src/AudioEngine.swift" \
  "$PROJECT_DIR/src/QRPairing.swift" \
  "$PROJECT_DIR/src/ContinuityPeer.swift" \
  "$PROJECT_DIR/src/EcosystemOverlay.swift" \
  "$PROJECT_DIR/src/VMFileExplorer.swift" \
  "$PROJECT_DIR/src/UDPMirrorWindow.swift" \
  "$PROJECT_DIR/src/HubApp.swift" \
  -o "$APP_DIR/Contents/MacOS/mirror-hub"

plutil -lint "$APP_DIR/Contents/Info.plist"
codesign --force --deep --sign - "$APP_DIR"
codesign --verify --verbose "$APP_DIR"
"$APP_DIR/Contents/MacOS/mirror-hub" --check
echo "Built & signed: $APP_DIR"

if [ -n "$LEGACY_APP_DIR" ] && [ "$LEGACY_APP_DIR" != "$APP_DIR" ]; then
  rm -rf "$LEGACY_APP_DIR"
  mkdir -p "$(dirname "$LEGACY_APP_DIR")"
  ditto "$APP_DIR" "$LEGACY_APP_DIR"
  codesign --verify --verbose "$LEGACY_APP_DIR"
  echo "Synced legacy bundle: $LEGACY_APP_DIR"
fi
