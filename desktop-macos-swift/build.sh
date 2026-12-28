#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$PROJECT_DIR/.." && pwd)"
APP_DIR="${APP_DIR:-$HOME/Applications/Omni-Cute.app}"
LEGACY_APP_DIR="${LEGACY_APP_DIR:-$HOME/Applications/Pixel 3 XL.app}"
SERVER_JAR="${SERVER_JAR:-$REPO_ROOT/desktop-rust/assets/udp-mirror-server.jar}"
ARCH_MODE="${ARCH_MODE:-universal2}"
SKIP_LEGACY_SYNC="${SKIP_LEGACY_SYNC:-0}"

mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources/src" "$APP_DIR/Contents/Resources/icons/ui"
cp "$PROJECT_DIR/Info.plist" "$APP_DIR/Contents/Info.plist"
cp "$PROJECT_DIR/src/"*.swift "$APP_DIR/Contents/Resources/src/"

if [ -f "$PROJECT_DIR/AppIcon.icns" ]; then
  cp "$PROJECT_DIR/AppIcon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns"
fi

if [ -d "$PROJECT_DIR/assets/icons/ui" ]; then
  cp "$PROJECT_DIR/assets/icons/ui/"*.svg "$APP_DIR/Contents/Resources/icons/ui/"
fi

if [ -f "$SERVER_JAR" ]; then
  cp "$SERVER_JAR" "$APP_DIR/Contents/Resources/udp-mirror-server.jar"
fi

SRC_FILES=(
  "$PROJECT_DIR/src/SvgIcons.swift"
  "$PROJECT_DIR/src/DarkGraphiteUI.swift"
  "$PROJECT_DIR/src/Models.swift"
  "$PROJECT_DIR/src/AeronTransport.swift"
  "$PROJECT_DIR/src/AudioEngine.swift"
  "$PROJECT_DIR/src/QRPairing.swift"
  "$PROJECT_DIR/src/LanRelayServer.swift"
  "$PROJECT_DIR/src/ContinuityPeer.swift"
  "$PROJECT_DIR/src/EcosystemOverlay.swift"
  "$PROJECT_DIR/src/VMFileExplorer.swift"
  "$PROJECT_DIR/src/GapSidecar.swift"
  "$PROJECT_DIR/src/ApplianceClient.swift"
  "$PROJECT_DIR/src/UDPMirrorWindow.swift"
  "$PROJECT_DIR/src/HubApp.swift"
)

FRAMEWORKS=(
  -framework GameController
)

OUT_BIN="$APP_DIR/Contents/MacOS/mirror-hub"

case "$ARCH_MODE" in
  universal2)
    rm -f "$OUT_BIN" "$OUT_BIN.x86_64" "$OUT_BIN.arm64"
    echo "Compiling x86_64-apple-macos13.0 slice..."
    swiftc -O -parse-as-library -target x86_64-apple-macos13.0 "${FRAMEWORKS[@]}" "${SRC_FILES[@]}" -o "$OUT_BIN.x86_64"
    echo "Compiling arm64-apple-macos13.0 slice..."
    swiftc -O -parse-as-library -target arm64-apple-macos13.0 "${FRAMEWORKS[@]}" "${SRC_FILES[@]}" -o "$OUT_BIN.arm64"
    lipo -create "$OUT_BIN.x86_64" "$OUT_BIN.arm64" -output "$OUT_BIN"
    rm -f "$OUT_BIN.x86_64" "$OUT_BIN.arm64"
    LIPO_INFO="$(lipo -info "$OUT_BIN")"
    echo "$LIPO_INFO"
    if [[ "$LIPO_INFO" != *"x86_64"* ]] || [[ "$LIPO_INFO" != *"arm64"* ]]; then
      echo "ERROR: universal2 lipo verification failed: $LIPO_INFO" >&2
      exit 1
    fi
    ;;
  x86_64)
    swiftc -O -parse-as-library -target x86_64-apple-macos13.0 "${FRAMEWORKS[@]}" "${SRC_FILES[@]}" -o "$OUT_BIN"
    lipo -info "$OUT_BIN"
    ;;
  arm64)
    swiftc -O -parse-as-library -target arm64-apple-macos13.0 "${FRAMEWORKS[@]}" "${SRC_FILES[@]}" -o "$OUT_BIN"
    lipo -info "$OUT_BIN"
    ;;
  native)
    swiftc -O -parse-as-library "${FRAMEWORKS[@]}" "${SRC_FILES[@]}" -o "$OUT_BIN"
    lipo -info "$OUT_BIN"
    ;;
  *)
    echo "ERROR: unsupported ARCH_MODE=$ARCH_MODE (expected universal2|x86_64|arm64|native)" >&2
    exit 1
    ;;
esac

plutil -lint "$APP_DIR/Contents/Info.plist"

# Bundle embedded GAP AI Agent sidecar (`pixel-mirror` daemon) inside Contents/Helpers/pixel-mirror-gap
RESOLVED_GAP_SIDECAR=""
for cand in \
  "${GAP_SIDECAR_BIN:-}" \
  "$REPO_ROOT/dist/Omni-Cute Rust.app/Contents/MacOS/pixel-mirror" \
  "$REPO_ROOT/desktop-rust/target/release/pixel-mirror" \
  "/Applications/Omni-Cute Rust.app/Contents/MacOS/pixel-mirror" \
  "$HOME/Applications/Omni-Cute Rust.app/Contents/MacOS/pixel-mirror"
do
  if [ -n "$cand" ] && [ -x "$cand" ]; then
    RESOLVED_GAP_SIDECAR="$cand"
    break
  fi
done
if [ -n "$RESOLVED_GAP_SIDECAR" ]; then
  mkdir -p "$APP_DIR/Contents/Helpers"
  cp "$RESOLVED_GAP_SIDECAR" "$APP_DIR/Contents/Helpers/pixel-mirror-gap"
  chmod +x "$APP_DIR/Contents/Helpers/pixel-mirror-gap"
  echo "Bundled GAP sidecar ($RESOLVED_GAP_SIDECAR) -> $APP_DIR/Contents/Helpers/pixel-mirror-gap"
fi

codesign --force --deep --sign - "$APP_DIR"
codesign --verify --verbose "$APP_DIR"
"$OUT_BIN" --check
echo "Built & signed ($ARCH_MODE): $APP_DIR"

if [ "$SKIP_LEGACY_SYNC" != "1" ] && [ -n "$LEGACY_APP_DIR" ] && [ "$LEGACY_APP_DIR" != "$APP_DIR" ]; then
  rm -rf "$LEGACY_APP_DIR"
  mkdir -p "$(dirname "$LEGACY_APP_DIR")"
  ditto "$APP_DIR" "$LEGACY_APP_DIR"
  codesign --verify --verbose "$LEGACY_APP_DIR"
  echo "Synced legacy bundle: $LEGACY_APP_DIR"
fi
