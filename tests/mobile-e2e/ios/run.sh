#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
export LANG=C

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)
APP_ROOT="$ROOT/tests/mobile-e2e/ios"
RUNNER_MANIFEST="$ROOT/tests/mobile-e2e/runner/Cargo.toml"
BUNDLE_ID=io.github.southorange.anyconnect.e2e
TARGET=${IOS_E2E_TARGET:-aarch64-apple-ios-sim}
DEPLOYMENT_TARGET=${IPHONEOS_DEPLOYMENT_TARGET:-14.0}
LINKAGE=${IOS_E2E_LINKAGE:-static}

fail() {
  echo "anyconnect-rs iOS E2E: $*" >&2
  exit 1
}

case "$TARGET" in
  aarch64-apple-ios-sim) SDK=iphonesimulator; ARCH=arm64; MIN_FLAG=-mios-simulator-version-min; RUNTIME=1 ;;
  x86_64-apple-ios) SDK=iphonesimulator; ARCH=x86_64; MIN_FLAG=-mios-simulator-version-min; RUNTIME=1 ;;
  aarch64-apple-ios) SDK=iphoneos; ARCH=arm64; MIN_FLAG=-miphoneos-version-min; RUNTIME=0 ;;
  *) fail "unsupported iOS target: $TARGET" ;;
esac
case "$LINKAGE" in
  static) RUNNER_FEATURE=static ;;
  dynamic) RUNNER_FEATURE='' ;;
  *) fail "unsupported iOS linkage: $LINKAGE" ;;
esac

SDK_PATH=$(xcrun --sdk "$SDK" --show-sdk-path)
CARGO_COMMAND=(cargo build --manifest-path "$RUNNER_MANIFEST" --target "$TARGET" --release)
if [[ -n "$RUNNER_FEATURE" ]]; then
  CARGO_COMMAND+=(--features "$RUNNER_FEATURE")
fi
IPHONEOS_DEPLOYMENT_TARGET="$DEPLOYMENT_TARGET" "${CARGO_COMMAND[@]}"
RUNNER_LIBRARY="$ROOT/tests/mobile-e2e/runner/target/$TARGET/release/libanyconnect_mobile_e2e_runner.a"
[[ -f "$RUNNER_LIBRARY" ]] || fail "mobile E2E runner static library was not produced"

WORK="$APP_ROOT/.build/$TARGET-$LINKAGE"
APP="$WORK/AnyconnectE2E.app"
rm -rf "$WORK"
mkdir -p "$APP"
cp "$APP_ROOT/Info.plist" "$APP/Info.plist"

LINK_ARGS=(-lxml2 -lz -liconv -framework Security -framework CoreFoundation)
if [[ "$LINKAGE" == dynamic ]]; then
  SOURCE_LIBRARY=$(find -L "$ROOT/tests/mobile-e2e/runner/target/$TARGET/release/build" \
    -path '*/out/native/build/.libs/libopenconnect.5.dylib' -print | head -n 1)
  [[ -n "$SOURCE_LIBRARY" ]] || fail "dynamic libopenconnect was not produced"
  mkdir -p "$APP/Frameworks"
  OPENCONNECT_LIBRARY="$APP/Frameworks/libopenconnect.5.dylib"
  cp -L "$SOURCE_LIBRARY" "$OPENCONNECT_LIBRARY"
  install_name_tool -id '@rpath/libopenconnect.5.dylib' "$OPENCONNECT_LIBRARY"
  LINK_ARGS+=("$OPENCONNECT_LIBRARY" -Wl,-rpath,@executable_path/Frameworks)
fi

xcrun --sdk "$SDK" clang -arch "$ARCH" "$MIN_FLAG=$DEPLOYMENT_TARGET" \
  -isysroot "$SDK_PATH" -fobjc-arc -fblocks "$APP_ROOT/main.m" \
  "$RUNNER_LIBRARY" "${LINK_ARGS[@]}" \
  -framework UIKit -framework Foundation -o "$APP/AnyconnectE2E"
if [[ "$LINKAGE" == dynamic ]]; then
  codesign --force --sign - "$OPENCONNECT_LIBRARY" >/dev/null
fi
codesign --force --deep --sign - "$APP" >/dev/null

file "$APP/AnyconnectE2E"
xcrun otool -L "$APP/AnyconnectE2E"
if [[ ${IOS_E2E_BUILD_ONLY:-0} == 1 ]]; then
  echo "iOS package: $APP"
  exit 0
fi
[[ "$RUNTIME" == 1 ]] || fail "runtime E2E requires an iOS Simulator target, got $TARGET"

DEVICE=${IOS_SIMULATOR_UDID:-}
if [[ -z "$DEVICE" ]]; then
  DEVICE=$(xcrun simctl list devices available | awk -F '[()]' '/Booted/ { print $2; exit }')
fi
if [[ -z "$DEVICE" ]]; then
  DEVICE=$(xcrun simctl list devices available | awk -F '[()]' '/iPhone/ && !/unavailable/ { print $2; exit }')
fi
[[ -n "$DEVICE" ]] || fail "no available iOS Simulator was found"
xcrun simctl boot "$DEVICE" >/dev/null 2>&1 || true
xcrun simctl bootstatus "$DEVICE" -b
xcrun simctl uninstall "$DEVICE" "$BUNDLE_ID" >/dev/null 2>&1 || true
xcrun simctl install "$DEVICE" "$APP"
xcrun simctl launch "$DEVICE" "$BUNDLE_ID" >/dev/null

RESULT=''
for _ in $(seq 1 90); do
  CONTAINER=$(xcrun simctl get_app_container "$DEVICE" "$BUNDLE_ID" data 2>/dev/null || true)
  if [[ -n "$CONTAINER" && -f "$CONTAINER/Documents/anyconnect-rs-e2e.txt" ]]; then
    RESULT=$(tr -d '\r' < "$CONTAINER/Documents/anyconnect-rs-e2e.txt")
  fi
  case "$RESULT" in PASS*|FAIL*) break ;; esac
  sleep 1
done
printf '%s\n' "$RESULT"
[[ "$RESULT" == PASS* ]] || fail "simulator application E2E did not pass"
