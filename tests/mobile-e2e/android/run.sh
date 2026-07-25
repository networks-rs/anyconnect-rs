#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
export LANG=C

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)
APP_ROOT="$ROOT/tests/mobile-e2e/android"
RUNNER_MANIFEST="$ROOT/tests/mobile-e2e/runner/Cargo.toml"
PACKAGE=io.github.southorange.anyconnect.e2e
TARGET=${ANDROID_E2E_TARGET:-aarch64-linux-android}
API_LEVEL=${ANDROID_API_LEVEL:-23}
LINKAGE=${ANDROID_E2E_LINKAGE:-static}

fail() {
  echo "anyconnect-rs Android E2E: $*" >&2
  exit 1
}

case "$TARGET" in
  aarch64-linux-android) ABI=arm64-v8a; LLVM_TARGET=aarch64-linux-android ;;
  armv7-linux-androideabi) ABI=armeabi-v7a; LLVM_TARGET=armv7a-linux-androideabi ;;
  x86_64-linux-android) ABI=x86_64; LLVM_TARGET=x86_64-linux-android ;;
  i686-linux-android) ABI=x86; LLVM_TARGET=i686-linux-android ;;
  *) fail "unsupported Android target: $TARGET" ;;
esac
case "$LINKAGE" in
  static) RUNNER_FEATURE=static ;;
  dynamic) RUNNER_FEATURE='' ;;
  *) fail "unsupported Android linkage: $LINKAGE" ;;
esac

ANDROID_SDK_ROOT=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}
[[ -n "$ANDROID_SDK_ROOT" ]] || fail "set ANDROID_SDK_ROOT or ANDROID_HOME"
ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-${NDK_HOME:-}}}
if [[ -z "$ANDROID_NDK_HOME" && -d "$ANDROID_SDK_ROOT/ndk" ]]; then
  ANDROID_NDK_HOME=$(find "$ANDROID_SDK_ROOT/ndk" -mindepth 1 -maxdepth 1 -type d | sort | tail -n 1)
fi
[[ -f "$ANDROID_NDK_HOME/source.properties" ]] || fail "set ANDROID_NDK_HOME to a complete NDK"

BUILD_TOOLS=${ANDROID_BUILD_TOOLS:-}
if [[ -z "$BUILD_TOOLS" ]]; then
  BUILD_TOOLS=$(find "$ANDROID_SDK_ROOT/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)
fi
for tool in aapt2 d8 apksigner zipalign; do
  [[ -x "$BUILD_TOOLS/$tool" ]] || fail "Android build tool is missing: $BUILD_TOOLS/$tool"
done
ANDROID_JAR=${ANDROID_JAR:-}
if [[ -z "$ANDROID_JAR" ]]; then
  ANDROID_JAR=$(find "$ANDROID_SDK_ROOT/platforms" -mindepth 2 -maxdepth 2 -name android.jar | sort -V | tail -n 1)
fi
[[ -f "$ANDROID_JAR" ]] || fail "install an Android SDK platform"
ADB=${ADB:-"$ANDROID_SDK_ROOT/platform-tools/adb"}
[[ -x "$ADB" ]] || fail "adb is missing: $ADB"

PREBUILT=$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" -mindepth 1 -maxdepth 1 -type d | head -n 1)
LINKER="$PREBUILT/bin/${LLVM_TARGET}${API_LEVEL}-clang"
[[ -x "$LINKER" ]] || fail "Android linker is missing: $LINKER"
AR="$PREBUILT/bin/llvm-ar"
RANLIB="$PREBUILT/bin/llvm-ranlib"
READELF="$PREBUILT/bin/llvm-readelf"
TARGET_ENV=${TARGET//-/_}
TARGET_ENV_UPPER=$(printf '%s' "$TARGET" | tr '[:lower:]-' '[:upper:]_')
CC_ENV="CC_$TARGET_ENV"
AR_ENV="AR_$TARGET_ENV"
RANLIB_ENV="RANLIB_$TARGET_ENV"
LINKER_ENV="CARGO_TARGET_${TARGET_ENV_UPPER}_LINKER"

DEPS=$($ROOT/tests/platform/android/build-libxml2.sh "$TARGET" | tail -n 1)
BUILD_COMMAND=(cargo build --manifest-path "$RUNNER_MANIFEST" --target "$TARGET" --release)
if [[ -n "$RUNNER_FEATURE" ]]; then
  BUILD_COMMAND+=(--features "$RUNNER_FEATURE")
fi
env \
  ANDROID_NDK_HOME="$ANDROID_NDK_HOME" \
  ANDROID_API_LEVEL="$API_LEVEL" \
  ANYCONNECT_LIBXML2_DIR="$DEPS" \
  "$CC_ENV=$LINKER" \
  "$AR_ENV=$AR" \
  "$RANLIB_ENV=$RANLIB" \
  "$LINKER_ENV=$LINKER" \
  "${BUILD_COMMAND[@]}"

RUNNER_LIBRARY="$ROOT/tests/mobile-e2e/runner/target/$TARGET/release/libanyconnect_mobile_e2e_runner.so"
[[ -f "$RUNNER_LIBRARY" ]] || fail "mobile E2E runner was not produced"
NATIVE_LIBRARIES=("$RUNNER_LIBRARY")
AUDIT_LIBRARY="$RUNNER_LIBRARY"
if [[ "$LINKAGE" == dynamic ]]; then
  OPENCONNECT_LIBRARY=$(find -L "$ROOT/tests/mobile-e2e/runner/target/$TARGET/release/build" \
    -path '*/out/native/build/.libs/libopenconnect.so' -print | head -n 1)
  [[ -n "$OPENCONNECT_LIBRARY" ]] || fail "unversioned dynamic libopenconnect.so was not produced"
  NATIVE_LIBRARIES+=("$OPENCONNECT_LIBRARY")
  AUDIT_LIBRARY="$OPENCONNECT_LIBRARY"
fi

for library in "${NATIVE_LIBRARIES[@]}"; do
  echo "Android native audit: $(basename "$library")"
  "$READELF" -h "$library" | rg 'Class:|Machine:'
  "$READELF" -d "$library" | rg 'NEEDED|SONAME' || true
done
"$READELF" -d "$AUDIT_LIBRARY" | rg -q 'Shared library: \[libz\.so\]'
if "$READELF" -d "$AUDIT_LIBRARY" | rg -q 'libssl|libcrypto|libxml2'; then
  fail "OpenSSL or libxml2 unexpectedly remained a runtime dependency"
fi

WORK="$APP_ROOT/.build/$TARGET-$LINKAGE"
rm -rf "$WORK"
mkdir -p "$WORK/classes" "$WORK/dex" "$WORK/apk/lib/$ABI"
javac -source 8 -target 8 -classpath "$ANDROID_JAR" -d "$WORK/classes" \
  "$APP_ROOT/src/io/github/southorange/anyconnect/e2e/MainActivity.java"
jar cf "$WORK/classes.jar" -C "$WORK/classes" .
"$BUILD_TOOLS/d8" --lib "$ANDROID_JAR" --min-api "$API_LEVEL" \
  --output "$WORK/dex" "$WORK/classes.jar"
"$BUILD_TOOLS/aapt2" link -I "$ANDROID_JAR" --manifest "$APP_ROOT/AndroidManifest.xml" \
  --min-sdk-version "$API_LEVEL" --target-sdk-version 35 -o "$WORK/app-unsigned-unaligned.apk"
cp "$WORK/dex/classes.dex" "$WORK/apk/"
for library in "${NATIVE_LIBRARIES[@]}"; do
  cp -L "$library" "$WORK/apk/lib/$ABI/$(basename "$library")"
done
(cd "$WORK/apk" && zip -q -r -u "$WORK/app-unsigned-unaligned.apk" classes.dex lib)
"$BUILD_TOOLS/zipalign" -f 4 "$WORK/app-unsigned-unaligned.apk" "$WORK/app-unsigned.apk"

KEYSTORE=${ANDROID_E2E_KEYSTORE:-"$APP_ROOT/debug.jks"}
if [[ ! -f "$KEYSTORE" ]]; then
  keytool -genkeypair -noprompt -keystore "$KEYSTORE" -storepass android \
    -keypass android -alias androiddebugkey -dname 'CN=anyconnect-rs E2E' \
    -keyalg RSA -keysize 2048 -validity 10000 >/dev/null
fi
"$BUILD_TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-pass pass:android \
  --key-pass pass:android --out "$WORK/app.apk" "$WORK/app-unsigned.apk"

if [[ ${ANDROID_E2E_BUILD_ONLY:-0} == 1 ]]; then
  echo "Android package: $WORK/app.apk"
  exit 0
fi

EMULATOR_PID=''
if ! "$ADB" devices | awk 'NR > 1 && $2 == "device" { found=1 } END { exit !found }'; then
  EMULATOR=${EMULATOR:-"$ANDROID_SDK_ROOT/emulator/emulator"}
  AVD=${ANDROID_E2E_AVD:-$($EMULATOR -list-avds 2>/dev/null | grep -E '^[A-Za-z0-9_.-]+$' | head -n 1)}
  [[ -n "$AVD" ]] || fail "no Android Virtual Device is available"
  "$EMULATOR" -avd "$AVD" -no-window -no-audio -no-snapshot-save \
    >"$WORK/emulator.log" 2>&1 &
  EMULATOR_PID=$!
  trap '[[ -z "$EMULATOR_PID" ]] || kill "$EMULATOR_PID" 2>/dev/null || true' EXIT
  "$ADB" wait-for-device
  for _ in $(seq 1 180); do
    [[ $("$ADB" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r') == 1 ]] && break
    kill -0 "$EMULATOR_PID" 2>/dev/null || {
      tail -n 100 "$WORK/emulator.log" >&2
      fail "the Android emulator exited before boot completed"
    }
    sleep 1
  done
  [[ $("$ADB" shell getprop sys.boot_completed | tr -d '\r') == 1 ]] || fail "emulator did not boot"
fi

DEVICE_ABI=$("$ADB" shell getprop ro.product.cpu.abi | tr -d '\r')
[[ "$DEVICE_ABI" == "$ABI" ]] || fail "connected device ABI is $DEVICE_ABI, but $TARGET needs $ABI"
"$ADB" uninstall "$PACKAGE" >/dev/null 2>&1 || true
"$ADB" install "$WORK/app.apk" >/dev/null
"$ADB" logcat -c
"$ADB" shell am start -W -n "$PACKAGE/.MainActivity" >/dev/null

RESULT=''
for _ in $(seq 1 90); do
  RESULT=$("$ADB" shell run-as "$PACKAGE" cat files/anyconnect-rs-e2e.txt 2>/dev/null | tr -d '\r' || true)
  case "$RESULT" in PASS*|FAIL*) break ;; esac
  sleep 1
done
printf '%s\n' "$RESULT"
[[ "$RESULT" == PASS* ]] || {
  "$ADB" logcat -d -v threadtime | rg 'anyconnect-rs-e2e|AndroidRuntime|linker|F libc' >&2 || true
  fail "application E2E did not pass"
}
