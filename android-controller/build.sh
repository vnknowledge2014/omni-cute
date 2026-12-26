#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$PROJECT_DIR/.." && pwd)"
SDK_ROOT="${ANDROID_SDK_ROOT:-/usr/local/share/android-commandlinetools}"
BUILD_TOOLS="${ANDROID_BUILD_TOOLS:-$SDK_ROOT/build-tools/35.0.0}"
ANDROID_JAR="${ANDROID_JAR:-$SDK_ROOT/platforms/android-34/android.jar}"
SERVER_JAR="${SERVER_JAR:-$PROJECT_DIR/assets/udp-mirror-server.jar}"
ZXING_JAR="${ZXING_JAR:-$PROJECT_DIR/libs/zxing-core-3.5.3.jar}"
KEYSTORE="${KEYSTORE:-$HOME/.android/debug.keystore}"

cd "$PROJECT_DIR"
rm -rf build
mkdir -p build/test build/classes build/dex build/gen assets

if [ -f "$REPO_ROOT/android-server/build/udp-mirror-server.jar" ]; then
  if [ ! -f assets/udp-mirror-server.jar ] || ! cmp -s "$REPO_ROOT/android-server/build/udp-mirror-server.jar" assets/udp-mirror-server.jar; then
    cp "$REPO_ROOT/android-server/build/udp-mirror-server.jar" assets/udp-mirror-server.jar
  fi
elif [ ! -f "$SERVER_JAR" ] && [ -f "$REPO_ROOT/desktop-rust/assets/udp-mirror-server.jar" ]; then
  cp "$REPO_ROOT/desktop-rust/assets/udp-mirror-server.jar" assets/udp-mirror-server.jar
fi

if [ ! -f assets/udp-mirror-server.jar ]; then
  echo "ERROR: Missing assets/udp-mirror-server.jar" >&2
  exit 1
fi
if [ ! -f "$ZXING_JAR" ]; then
  echo "ERROR: Missing $ZXING_JAR" >&2
  exit 1
fi

echo "[1/5] Running host JVM unit tests (ControllerSelfTest)..."
javac --release 11 \
  -classpath "$ZXING_JAR" \
  -d build/test \
  src/local/mike/pixel3controller/core/*.java \
  test/ControllerSelfTest.java
java -cp "build/test:$ZXING_JAR" ControllerSelfTest

echo "[2/5] Compiling Android resources..."
"$BUILD_TOOLS/aapt2" compile --dir res -o build/res.zip
"$BUILD_TOOLS/aapt2" link \
  -I "$ANDROID_JAR" \
  --manifest AndroidManifest.xml \
  --min-sdk-version 26 \
  --target-sdk-version 34 \
  --java build/gen \
  -A assets \
  build/res.zip \
  -o build/unsigned.apk

echo "[3/5] Compiling Java sources & converting to DEX..."
javac --release 11 \
  -classpath "$ANDROID_JAR:$ZXING_JAR" \
  -d build/classes \
  src/local/mike/pixel3controller/core/*.java \
  src/local/mike/pixel3controller/agent/*.java \
  src/local/mike/pixel3controller/*.java \
  $(find build/gen -name '*.java')

"$BUILD_TOOLS/d8" \
  --min-api 26 \
  --lib "$ANDROID_JAR" \
  --output build/dex \
  $(find build/classes -name '*.class') \
  "$ZXING_JAR"

(cd build/dex && zip -q -u ../unsigned.apk classes.dex)

echo "[4/5] Aligning & signing APK..."
"$BUILD_TOOLS/zipalign" -f -p 4 build/unsigned.apk build/aligned.apk

if [ ! -f "$KEYSTORE" ]; then
  mkdir -p "$(dirname "$KEYSTORE")"
  keytool -genkeypair -v -keystore "$KEYSTORE" -storepass android -alias androiddebugkey \
    -keypass android -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US"
fi

"$BUILD_TOOLS/apksigner" sign \
  --ks "$KEYSTORE" \
  --ks-pass pass:android \
  --key-pass pass:android \
  --ks-key-alias androiddebugkey \
  --out build/Omni-Cute.apk \
  build/aligned.apk

echo "[5/5] Verifying APK..."
"$BUILD_TOOLS/apksigner" verify --verbose build/Omni-Cute.apk
badging="$("$BUILD_TOOLS/aapt2" dump badging build/Omni-Cute.apk)"
printf '%s\n' "$badging" | head -n 5
ls -lh build/Omni-Cute.apk
