#!/usr/bin/env bash
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
PLIST_SRC="${PLIST_SRC:-$ROOT_DIR/packaging/macos/Info.plist}"
ICNS_PATH="${ICNS_PATH:-$ROOT_DIR/assets/AppIcon.icns}"
SERVER_JAR="${SERVER_JAR:-$ROOT_DIR/assets/udp-mirror-server.jar}"
DEFAULT_APP_DIR="$HOME/Applications/Omni-Cute Rust.app"
APP_DIR="${APP_DIR:-$DEFAULT_APP_DIR}"
ARCH_MODE="${ARCH_MODE:-universal2}"
LEGACY_SYNC_DIR="${LEGACY_SYNC_DIR:-}"

if [ ! -f "$PLIST_SRC" ]; then
  echo "ERROR: missing Info.plist at $PLIST_SRC" >&2
  exit 1
fi

X86_TARGET="x86_64-apple-darwin"
ARM_TARGET="aarch64-apple-darwin"

rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources/icons/ui"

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

OUT_BIN="$APP_DIR/Contents/MacOS/pixel-mirror"

case "$ARCH_MODE" in
  universal2)
    echo "Building Rust $X86_TARGET release binary (MACOSX_DEPLOYMENT_TARGET=$MACOSX_DEPLOYMENT_TARGET)..."
    (cd "$ROOT_DIR" && cargo build --release --locked -p pixel-mirror --target "$X86_TARGET")
    echo "Building Rust $ARM_TARGET release binary (MACOSX_DEPLOYMENT_TARGET=$MACOSX_DEPLOYMENT_TARGET)..."
    (cd "$ROOT_DIR" && cargo build --release --locked -p pixel-mirror --target "$ARM_TARGET")

    X86_BIN="$ROOT_DIR/target/$X86_TARGET/release/pixel-mirror"
    ARM_BIN="$ROOT_DIR/target/$ARM_TARGET/release/pixel-mirror"
    lipo -create "$X86_BIN" "$ARM_BIN" -output "$OUT_BIN"
    chmod +x "$OUT_BIN"

    LIPO_INFO="$(lipo -info "$OUT_BIN")"
    echo "$LIPO_INFO"
    if [[ "$LIPO_INFO" != *"x86_64"* ]] || [[ "$LIPO_INFO" != *"arm64"* ]]; then
      echo "ERROR: universal2 lipo verification failed: $LIPO_INFO" >&2
      exit 1
    fi
    ;;
  x86_64)
    (cd "$ROOT_DIR" && cargo build --release --locked -p pixel-mirror --target "$X86_TARGET")
    cp "$ROOT_DIR/target/$X86_TARGET/release/pixel-mirror" "$OUT_BIN"
    chmod +x "$OUT_BIN"
    lipo -info "$OUT_BIN"
    ;;
  arm64)
    (cd "$ROOT_DIR" && cargo build --release --locked -p pixel-mirror --target "$ARM_TARGET")
    cp "$ROOT_DIR/target/$ARM_TARGET/release/pixel-mirror" "$OUT_BIN"
    chmod +x "$OUT_BIN"
    lipo -info "$OUT_BIN"
    ;;
  native)
    (cd "$ROOT_DIR" && cargo build --release --locked -p pixel-mirror)
    cp "$ROOT_DIR/target/release/pixel-mirror" "$OUT_BIN"
    chmod +x "$OUT_BIN"
    lipo -info "$OUT_BIN"
    ;;
  *)
    echo "ERROR: unsupported ARCH_MODE=$ARCH_MODE (expected universal2|x86_64|arm64|native)" >&2
    exit 1
    ;;
esac

plutil -lint "$APP_DIR/Contents/Info.plist"
codesign --force --deep --sign - "$APP_DIR"
codesign --verify --verbose "$APP_DIR"
"$OUT_BIN" --check
echo "Built & signed ($ARCH_MODE): $APP_DIR"

if [ -n "$LEGACY_SYNC_DIR" ] && [ "$LEGACY_SYNC_DIR" != "$APP_DIR" ]; then
  rm -rf "$LEGACY_SYNC_DIR"
  mkdir -p "$(dirname "$LEGACY_SYNC_DIR")"
  ditto "$APP_DIR" "$LEGACY_SYNC_DIR"
  codesign --force --deep --sign - "$LEGACY_SYNC_DIR"
  codesign --verify --verbose "$LEGACY_SYNC_DIR"
  echo "Synced legacy bundle: $LEGACY_SYNC_DIR"
fi
