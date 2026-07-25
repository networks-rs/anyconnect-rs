#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
export LANG=C

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$ROOT"
ANDROID_SDK_ROOT=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}
[[ -n "$ANDROID_SDK_ROOT" ]] || {
  echo "set ANDROID_SDK_ROOT or ANDROID_HOME" >&2
  exit 1
}
export ANDROID_SDK_ROOT
ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-${NDK_HOME:-}}}
if [[ -z "$ANDROID_NDK_HOME" && -d "$ANDROID_SDK_ROOT/ndk" ]]; then
  ANDROID_NDK_HOME=$(find "$ANDROID_SDK_ROOT/ndk" -mindepth 1 -maxdepth 1 -type d | sort | tail -n 1)
fi
[[ -f "$ANDROID_NDK_HOME/source.properties" ]] || {
  echo "set ANDROID_NDK_HOME to a complete Android NDK" >&2
  exit 1
}
export ANDROID_NDK_HOME

TARGETS=${ANYCONNECT_ANDROID_TARGETS:-"aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android"}
for target in $TARGETS; do
  rustup target add "$target" >/dev/null
  for linkage in static dynamic; do
    echo "==> Android $target $linkage"
    ANDROID_E2E_TARGET="$target" \
      ANDROID_E2E_LINKAGE="$linkage" \
      ANDROID_E2E_BUILD_ONLY=1 \
      "$ROOT/tests/mobile-e2e/android/run.sh"
  done
done
