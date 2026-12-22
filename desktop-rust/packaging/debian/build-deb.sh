#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="${VERSION:-8.0.0}"
BIN_PATH="${1:-}"

normalize_arch() {
  case "${1:-}" in
    amd64|x86_64) echo "amd64" ;;
    arm64|aarch64) echo "arm64" ;;
    *) return 1 ;;
  esac
}

detect_deb_arch() {
  if [ -n "${DEB_ARCH:-}" ]; then
    normalize_arch "$DEB_ARCH" || {
      echo "ERROR: unsupported DEB_ARCH=$DEB_ARCH (expected amd64|arm64)" >&2
      exit 1
    }
    return 0
  fi

  case "$BIN_PATH" in
    *aarch64*|*arm64*)
      echo "arm64"
      return 0
      ;;
    *x86_64*|*amd64*)
      echo "amd64"
      return 0
      ;;
  esac

  if command -v dpkg >/dev/null 2>&1; then
    local host_deb
    host_deb="$(dpkg --print-architecture 2>/dev/null || true)"
    if normalize_arch "$host_deb" >/dev/null 2>&1; then
      normalize_arch "$host_deb"
      return 0
    fi
  fi

  case "$(uname -m 2>/dev/null || echo x86_64)" in
    aarch64|arm64) echo "arm64" ;;
    *) echo "amd64" ;;
  esac
}

DEB_ARCH="$(detect_deb_arch)"

if [ -z "$BIN_PATH" ]; then
  if [ "$DEB_ARCH" = "arm64" ] && [ -f "$ROOT_DIR/dist/linux-arm64/pixel-mirror" ]; then
    BIN_PATH="$ROOT_DIR/dist/linux-arm64/pixel-mirror"
  elif [ "$DEB_ARCH" = "amd64" ] && [ -f "$ROOT_DIR/dist/linux-x86_64/pixel-mirror" ]; then
    BIN_PATH="$ROOT_DIR/dist/linux-x86_64/pixel-mirror"
  else
    BIN_PATH="$ROOT_DIR/target/release/pixel-mirror"
  fi
fi

OUT_DEB="${OUT_DEB:-$ROOT_DIR/dist/pixel-mirror_${VERSION}_${DEB_ARCH}.deb}"

if [ ! -f "$BIN_PATH" ]; then
  echo "Building release binary locally..."
  (cd "$ROOT_DIR" && cargo build --release --locked -p pixel-mirror)
  BIN_PATH="$ROOT_DIR/target/release/pixel-mirror"
fi

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

mkdir -p "$STAGE/DEBIAN" "$STAGE/usr/bin" "$STAGE/usr/share/applications" \
  "$STAGE/usr/share/icons/hicolor/scalable/apps" \
  "$STAGE/usr/share/icons/hicolor/256x256/apps" \
  "$STAGE/usr/share/icons/hicolor/512x512/apps"
cp "$BIN_PATH" "$STAGE/usr/bin/pixel-mirror"
chmod 755 "$STAGE/usr/bin/pixel-mirror"
cp "$ROOT_DIR/packaging/linux/pixel-mirror.desktop" "$STAGE/usr/share/applications/pixel-mirror.desktop"
[ -f "$ROOT_DIR/assets/omni-cute.svg" ] && cp "$ROOT_DIR/assets/omni-cute.svg" "$STAGE/usr/share/icons/hicolor/scalable/apps/omni-cute.svg"
[ -f "$ROOT_DIR/assets/omni-cute-icon-256.png" ] && cp "$ROOT_DIR/assets/omni-cute-icon-256.png" "$STAGE/usr/share/icons/hicolor/256x256/apps/omni-cute.png"
[ -f "$ROOT_DIR/assets/omni-cute-icon-512.png" ] && cp "$ROOT_DIR/assets/omni-cute-icon-512.png" "$STAGE/usr/share/icons/hicolor/512x512/apps/omni-cute.png"

cat > "$STAGE/DEBIAN/control" << EOF
Package: pixel-mirror
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${DEB_ARCH}
Depends: libgl1, libxkbcommon0, libx11-6
Recommends: libwayland-client0, libvulkan1, libva2, gstreamer1.0-vaapi, gstreamer1.0-plugins-bad, gstreamer1.0-libav, libpulse0, dbus
Maintainer: Mike <mike@local>
Description: Unified Multi-GPU Android VM mirroring (HEVC/AV1 + RS-FEC), pure-Rust ADB, System Tray, GAP AI Agent & LAN Continuity suite
EOF

mkdir -p "$(dirname "$OUT_DEB")"
dpkg-deb --build --root-owner-group "$STAGE" "$OUT_DEB"
echo "Built $OUT_DEB"
