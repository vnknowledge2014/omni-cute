#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "$0")" && pwd)"
SDK_ROOT="${ANDROID_SDK_ROOT:-/usr/local/share/android-commandlinetools}"
BUILD_TOOLS="${ANDROID_BUILD_TOOLS:-$SDK_ROOT/build-tools/35.0.0}"
ANDROID_JAR="${ANDROID_JAR:-$SDK_ROOT/platforms/android-34/android.jar}"
KEYSTORE="${KEYSTORE:-$HOME/.android/debug.keystore}"

cd "$PROJECT_DIR"
rm -rf build
mkdir -p build/classes build/dex

javac --release 11 \
  -classpath "$ANDROID_JAR" \
  -d build/classes \
  src/local/mike/autowirelessadb/*.java

"$BUILD_TOOLS/d8" \
  --min-api 30 \
  --lib "$ANDROID_JAR" \
  --output build/dex \
  build/classes/local/mike/autowirelessadb/*.class

"$BUILD_TOOLS/aapt2" link \
  -I "$ANDROID_JAR" \
  --manifest AndroidManifest.xml \
  --min-sdk-version 30 \
  --target-sdk-version 31 \
  -o build/unsigned.apk

(cd build/dex && zip -q -u ../unsigned.apk classes.dex)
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

"$BUILD_TOOLS/apksigner" verify build/auto-wireless-adb.apk
ls -lh build/auto-wireless-adb.apk
