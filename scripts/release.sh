#!/usr/bin/env bash
set -euo pipefail

# Local reproducible release helper for Omni-Cute (Universal2 macOS + Android + Magisk/KSU).
# Usage:
#   ./scripts/release.sh v8.2.2 [--bump] [--skip-android] [--dry-run]

TAG="${1:-}"
shift || true

BUMP=0
SKIP_ANDROID=0
DRY_RUN=0

for arg in "$@"; do
  case "$arg" in
    --bump) BUMP=1 ;;
    --skip-android) SKIP_ANDROID=1 ;;
    --dry-run) DRY_RUN=1 ;;
    *)
      echo "Unknown option: $arg" >&2
      exit 2
      ;;
  esac
done

if [[ ! "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Usage: ./scripts/release.sh vX.Y.Z [--bump] [--skip-android] [--dry-run]" >&2
  exit 2
fi

VER="${TAG#v}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"
REPO_SLUG="${REPO_SLUG:-vnknowledge2014/omni-cute}"
STAGE_DIR="$ROOT/build/release-$TAG"

echo "==> Preparing Omni-Cute $TAG ($VER)"

if [[ "$BUMP" -eq 1 ]]; then
  echo "==> Bumping desktop metadata to $VER"
  python3 - "$ROOT" "$VER" <<'PY'
import pathlib, re, sys
root, ver = pathlib.Path(sys.argv[1]), sys.argv[2]

for rel in ["desktop-macos-swift/Info.plist", "desktop-rust/packaging/macos/Info.plist"]:
    p = root / rel
    txt = p.read_text(encoding="utf-8")
    txt = re.sub(r'(<key>CFBundleVersion</key>\s*<string>)[^<]+(</string>)', rf'\g<1>{ver}\2', txt)
    txt = re.sub(r'(<key>CFBundleShortVersionString</key>\s*<string>)[^<]+(</string>)', rf'\g<1>{ver}\2', txt)
    p.write_text(txt, encoding="utf-8")

deb = root / "desktop-rust/packaging/debian/build-deb.sh"
deb.write_text(re.sub(r'VERSION="\$\{VERSION:-[^}]+\}"', f'VERSION="${{VERSION:-{ver}}}"', deb.read_text(encoding="utf-8")), encoding="utf-8")

pk = root / "desktop-rust/packaging/arch/PKGBUILD"
pk.write_text(re.sub(r'^pkgver=.+$', f'pkgver={ver}', pk.read_text(encoding="utf-8"), flags=re.M), encoding="utf-8")
print(f"Bumped desktop metadata to {ver}")
PY
fi

if [[ "$DRY_RUN" -eq 1 ]]; then
  echo "==> Dry run OK (would check, build, tag $TAG, and upload to $REPO_SLUG)"
  exit 0
fi

echo "==> Checking Rust workspace (zero warnings) & running tests"
(
  cd "$ROOT/desktop-rust"
  RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --locked
  cargo test --workspace --locked
)

echo "==> Typechecking Swift Universal2 slices"
(
  cd "$ROOT/desktop-macos-swift"
  for target in x86_64-apple-macos13.0 arm64-apple-macos13.0; do
    swiftc -typecheck -warnings-as-errors -target "$target" \
      -framework Cocoa -framework AVFoundation -framework VideoToolbox \
      -framework CoreMedia -framework CoreVideo -framework Network \
      -framework UserNotifications src/*.swift
  done
)

echo "==> Building & installing macOS Universal2 bundles"
APP_DIR="$HOME/Applications/Omni-Cute Rust.app" \
LEGACY_SYNC_DIR="/Applications/Omni-Cute Rust.app" \
  bash "$ROOT/desktop-rust/scripts/build-macos-universal.sh"

GAP_SIDECAR_BIN="/Applications/Omni-Cute Rust.app/Contents/MacOS/pixel-mirror" \
APP_DIR="$HOME/Applications/Omni-Cute.app" \
  bash "$ROOT/desktop-macos-swift/build.sh"
rm -rf "/Applications/Omni-Cute.app"
ditto "$HOME/Applications/Omni-Cute.app" "/Applications/Omni-Cute.app"

if [[ "$SKIP_ANDROID" -eq 0 ]]; then
  echo "==> Building Android Server, Unified APK & Magisk/KernelSU Module"
  bash "$ROOT/android-server/build.sh"
  bash "$ROOT/android-controller/build.sh"
  bash "$ROOT/headless-module/build-module.sh"
fi

rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR"

ditto -c -k --sequesterRsrc --keepParent "/Applications/Omni-Cute.app" "$STAGE_DIR/Omni-Cute-macOS-universal2.zip"
ditto -c -k --sequesterRsrc --keepParent "/Applications/Omni-Cute Rust.app" "$STAGE_DIR/Omni-Cute-Rust-macOS-universal2.zip"
cp "/Applications/Omni-Cute.app/Contents/MacOS/mirror-hub" "$STAGE_DIR/mirror-hub-macos-universal2"
cp "/Applications/Omni-Cute Rust.app/Contents/MacOS/pixel-mirror" "$STAGE_DIR/pixel-mirror-macos-universal2"
cp "$ROOT/android-controller/build/Omni-Cute.apk" "$STAGE_DIR/Omni-Cute.apk"
cp "$ROOT/android-server/build/udp-mirror-server.jar" "$STAGE_DIR/udp-mirror-server.jar"
cp "$ROOT/headless-module/build/omni-cute-headless-magisk-ksu.zip" "$STAGE_DIR/omni-cute-headless-magisk-ksu.zip"

(
  cd "$STAGE_DIR"
  LC_ALL=C shasum -a 256 \
    Omni-Cute-macOS-universal2.zip \
    Omni-Cute-Rust-macOS-universal2.zip \
    mirror-hub-macos-universal2 \
    pixel-mirror-macos-universal2 \
    Omni-Cute.apk \
    udp-mirror-server.jar \
    omni-cute-headless-magisk-ksu.zip \
    | sort -k2 > SHA256SUMS.txt
)

git -C "$ROOT" tag -a "$TAG" -m "Omni-Cute $TAG"
git -C "$ROOT" push origin main
git -C "$ROOT" push origin "$TAG"

gh release create "$TAG" \
  --repo "$REPO_SLUG" \
  --title "Omni-Cute $TAG" \
  --generate-notes \
  --latest \
  "$STAGE_DIR/Omni-Cute-macOS-universal2.zip" \
  "$STAGE_DIR/Omni-Cute-Rust-macOS-universal2.zip" \
  "$STAGE_DIR/mirror-hub-macos-universal2" \
  "$STAGE_DIR/pixel-mirror-macos-universal2" \
  "$STAGE_DIR/Omni-Cute.apk" \
  "$STAGE_DIR/udp-mirror-server.jar" \
  "$STAGE_DIR/omni-cute-headless-magisk-ksu.zip" \
  "$STAGE_DIR/SHA256SUMS.txt"

echo "==> Published $TAG to https://github.com/$REPO_SLUG/releases/tag/$TAG"
