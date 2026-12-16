#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
BIN_PATH="$ROOT_DIR/target/release/pixel-mirror"
ICNS_PATH="$ROOT_DIR/assets/AppIcon.icns"
DEFAULT_APP_DIR="$HOME/Applications/Omni-Cute Rust.app"
APP_DIR="${APP_DIR:-$DEFAULT_APP_DIR}"

if [ ! -f "$BIN_PATH" ]; then
  echo "ERROR: $BIN_PATH missing" >&2
  exit 1
fi

rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/pixel-mirror"
chmod +x "$APP_DIR/Contents/MacOS/pixel-mirror"
if [ -f "$ICNS_PATH" ]; then
  cp "$ICNS_PATH" "$APP_DIR/Contents/Resources/AppIcon.icns"
fi

cat > "$APP_DIR/Contents/Info.plist" << 'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleExecutable</key>
    <string>pixel-mirror</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>local.mike.pixel-mirror</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleDisplayName</key>
    <string>Omni-Cute Rust</string>
    <key>CFBundleName</key>
    <string>Omni-Cute Rust</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>0.4.0</string>
    <key>CFBundleVersion</key>
    <string>4</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSLocalNetworkUsageDescription</key>
    <string>Omni-Cute connects to your Android device and Continuity peers over local Wi-Fi.</string>
    <key>NSMicrophoneUsageDescription</key>
    <string>Omni-Cute uses your microphone for optional call audio uplink to your Android device.</string>
</dict>
</plist>
EOF

plutil -lint "$APP_DIR/Contents/Info.plist"
codesign --force --deep --sign - "$APP_DIR"
codesign --verify --verbose "$APP_DIR"
echo "Packaged & signed: $APP_DIR"

if [ "$APP_DIR" = "$DEFAULT_APP_DIR" ]; then
  LEGACY_APP_DIR="$HOME/Applications/Pixel Mirror.app"
  rm -rf "$LEGACY_APP_DIR"
  cp -R "$APP_DIR" "$LEGACY_APP_DIR"
  codesign --force --deep --sign - "$LEGACY_APP_DIR"
  codesign --verify --verbose "$LEGACY_APP_DIR"
  echo "Synced legacy bundle: $LEGACY_APP_DIR"
fi
