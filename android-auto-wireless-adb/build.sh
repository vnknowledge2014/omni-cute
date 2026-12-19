#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "$0")" && pwd)"
SDK_ROOT="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-/usr/local/share/android-commandlinetools}}"
BUILD_TOOLS="${ANDROID_BUILD_TOOLS:-$SDK_ROOT/build-tools/35.0.0}"
if [ ! -d "$BUILD_TOOLS" ] && [ -d "$SDK_ROOT/build-tools" ]; then
  LATEST_BT="$(ls -1 "$SDK_ROOT/build-tools" | sort -V | tail -n 1)"
  if [ -n "$LATEST_BT" ]; then
    BUILD_TOOLS="$SDK_ROOT/build-tools/$LATEST_BT"
  fi
fi

ANDROID_JAR="${ANDROID_JAR:-$SDK_ROOT/platforms/android-34/android.jar}"
if [ ! -f "$ANDROID_JAR" ] && [ -d "$SDK_ROOT/platforms" ]; then
  LATEST_JAR="$(find "$SDK_ROOT/platforms" -maxdepth 2 -name android.jar | sort -V | tail -n 1)"
  if [ -n "$LATEST_JAR" ]; then
    ANDROID_JAR="$LATEST_JAR"
  fi
fi

KEYSTORE="${KEYSTORE:-$HOME/.android/debug.keystore}"

if [ ! -x "$BUILD_TOOLS/aapt2" ] || [ ! -x "$BUILD_TOOLS/d8" ] || [ ! -x "$BUILD_TOOLS/apksigner" ]; then
  echo "ERROR: Android build-tools not found under $BUILD_TOOLS" >&2
  exit 1
fi
if [ ! -f "$ANDROID_JAR" ]; then
  echo "ERROR: android.jar not found at $ANDROID_JAR" >&2
  exit 1
fi

cd "$PROJECT_DIR"
rm -rf build
mkdir -p build/classes build/dex build/gen build/test

if [ -d test ] && ls test/*.java >/dev/null 2>&1; then
  echo "[1/5] Running host JVM protocol tests..."
  ZXING_CP=""
  if [ -f "$PROJECT_DIR/../android-controller/libs/zxing-core-3.5.3.jar" ]; then
    ZXING_CP=":$PROJECT_DIR/../android-controller/libs/zxing-core-3.5.3.jar"
  fi
  javac --release 11 \
    -classpath "$ANDROID_JAR$ZXING_CP" \
    -d build/test \
    src/local/mike/autowirelessadb/PxdrProtocol.java \
    src/local/mike/autowirelessadb/OrlyV2Protocol.java \
    src/local/mike/autowirelessadb/OmniPairUri.java \
    src/local/mike/autowirelessadb/QrCodeEncoder.java \
    test/*.java
  java -cp "build/test$ZXING_CP" AgentProtocolTest
fi

echo "[2/5] Compiling Android resources..."
if [ -d res ]; then
  "$BUILD_TOOLS/aapt2" compile --dir res -o build/res.zip
  "$BUILD_TOOLS/aapt2" link \
    -I "$ANDROID_JAR" \
    --manifest AndroidManifest.xml \
    --min-sdk-version 30 \
    --target-sdk-version 31 \
    --java build/gen \
    build/res.zip \
    -o build/unsigned.apk
else
  "$BUILD_TOOLS/aapt2" link \
    -I "$ANDROID_JAR" \
    --manifest AndroidManifest.xml \
    --min-sdk-version 30 \
    --target-sdk-version 31 \
    -o build/unsigned.apk
fi

echo "[3/5] Compiling Java sources & converting to DEX..."
JAVA_SRCS=$(find src build/gen -name '*.java')
javac --release 11 \
  -Xlint:deprecation -Xlint:unchecked \
  -classpath "$ANDROID_JAR" \
  -d build/classes \
  $JAVA_SRCS

"$BUILD_TOOLS/d8" \
  --min-api 30 \
  --lib "$ANDROID_JAR" \
  --output build/dex \
  $(find build/classes -name '*.class')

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
  --out build/auto-wireless-adb.apk \
  build/aligned.apk

echo "[5/5] Verifying APK..."
"$BUILD_TOOLS/apksigner" verify --verbose build/auto-wireless-adb.apk
"$BUILD_TOOLS/aapt2" dump badging build/auto-wireless-adb.apk | head -n 5
ls -lh build/auto-wireless-adb.apk
