#!/usr/bin/env bash
set -euo pipefail

MOD_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$MOD_DIR/.." && pwd)"
SERVER_JAR="$REPO_ROOT/android-server/build/udp-mirror-server.jar"
OUT_DIR="$MOD_DIR/build"
OUT_ZIP="$OUT_DIR/omni-cute-headless-magisk-ksu.zip"

if [ ! -f "$SERVER_JAR" ]; then
  echo "ERROR: missing $SERVER_JAR — run android-server/build.sh first" >&2
  exit 1
fi

for shf in "$MOD_DIR/customize.sh" "$MOD_DIR/post-fs-data.sh" "$MOD_DIR/service.sh"; do
  sh -n "$shf"
done

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR/stage"
cp "$MOD_DIR/module.prop" "$MOD_DIR/customize.sh" "$MOD_DIR/post-fs-data.sh" "$MOD_DIR/service.sh" "$OUT_DIR/stage/"
cp "$SERVER_JAR" "$OUT_DIR/stage/udp-mirror-server.jar"
chmod 755 "$OUT_DIR/stage/customize.sh" "$OUT_DIR/stage/post-fs-data.sh" "$OUT_DIR/stage/service.sh"

(cd "$OUT_DIR/stage" && zip -q -r "$OUT_ZIP" .)
rm -rf "$OUT_DIR/stage"
unzip -t "$OUT_ZIP"
ls -lh "$OUT_ZIP"
