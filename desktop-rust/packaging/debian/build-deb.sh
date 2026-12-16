#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
BIN_PATH="${1:-$ROOT_DIR/dist/linux-x86_64/pixel-mirror}"
OUT_DEB="$ROOT_DIR/dist/pixel-mirror_0.4.0_amd64.deb"

if [ ! -f "$BIN_PATH" ]; then
  echo "Building release binary locally..."
  (cd "$ROOT_DIR" && cargo build --release -p pixel-mirror)
  BIN_PATH="$ROOT_DIR/target/release/pixel-mirror"
fi

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

mkdir -p "$STAGE/DEBIAN" "$STAGE/usr/bin" "$STAGE/usr/share/applications" \
  "$STAGE/usr/share/icons/hicolor/scalable/apps" \
  "$STAGE/usr/share/icons/hicolor/512x512/apps"
cp "$BIN_PATH" "$STAGE/usr/bin/pixel-mirror"
chmod 755 "$STAGE/usr/bin/pixel-mirror"
cp "$ROOT_DIR/packaging/linux/pixel-mirror.desktop" "$STAGE/usr/share/applications/pixel-mirror.desktop"
[ -f "$ROOT_DIR/assets/omni-cute.svg" ] && cp "$ROOT_DIR/assets/omni-cute.svg" "$STAGE/usr/share/icons/hicolor/scalable/apps/omni-cute.svg"
[ -f "$ROOT_DIR/assets/omni-cute-icon-512.png" ] && cp "$ROOT_DIR/assets/omni-cute-icon-512.png" "$STAGE/usr/share/icons/hicolor/512x512/apps/omni-cute.png"

cat > "$STAGE/DEBIAN/control" << 'EOF'
Package: pixel-mirror
Version: 0.4.0
Section: utils
Priority: optional
Architecture: amd64
Depends: libgl1, libxkbcommon0, libx11-6
Recommends: libvulkan1, libva2, gstreamer1.0-vaapi, gstreamer1.0-plugins-bad
Maintainer: Mike <mike@local>
Description: Unified Multi-GPU Android VM mirroring, pure-Rust ADB replacement & LAN Continuity suite
EOF

mkdir -p "$(dirname "$OUT_DEB")"
dpkg-deb --build --root-owner-group "$STAGE" "$OUT_DEB"
echo "Built $OUT_DEB"
