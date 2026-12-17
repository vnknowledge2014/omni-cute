#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$PROJECT_DIR/.." && pwd)"
SDK_ROOT="${ANDROID_SDK_ROOT:-/usr/local/share/android-commandlinetools}"
BUILD_TOOLS="${ANDROID_BUILD_TOOLS:-$SDK_ROOT/build-tools/35.0.0}"
ANDROID_JAR="${ANDROID_JAR:-$SDK_ROOT/platforms/android-34/android.jar}"
APP_RES="${APP_RES:-$HOME/Applications/Pixel 3 XL.app/Contents/Resources}"
OUT_JAR_RUST="$REPO_ROOT/desktop-rust/assets/udp-mirror-server.jar"
OUT_JAR_CTRL="$REPO_ROOT/android-controller/assets/udp-mirror-server.jar"

cd "$PROJECT_DIR"
rm -rf build
mkdir -p build/classes build/test-classes build/dex

javac --release 11 \
  -classpath "$ANDROID_JAR" \
  -d build/classes \
  src/local/mike/udpmirror/*.java

javac --release 11 \
  -classpath "build/classes" \
  -d build/test-classes \
  test/ServerV7SelfTest.java

java -cp "build/classes:build/test-classes" ServerV7SelfTest

"$BUILD_TOOLS/d8" \
  --min-api 30 \
  --lib "$ANDROID_JAR" \
  --output build/dex \
  build/classes/local/mike/udpmirror/*.class

(cd build/dex && zip -q -r ../udp-mirror-server.jar classes.dex)
if [[ "${SKIP_ASSET_SYNC:-0}" != "1" ]]; then
  mkdir -p "$(dirname "$OUT_JAR_RUST")" "$(dirname "$OUT_JAR_CTRL")" "$APP_RES"
  cp build/udp-mirror-server.jar "$OUT_JAR_RUST"
  cp build/udp-mirror-server.jar "$OUT_JAR_CTRL"
  cp build/udp-mirror-server.jar "$APP_RES/udp-mirror-server.jar"
fi
ls -lh build/udp-mirror-server.jar
