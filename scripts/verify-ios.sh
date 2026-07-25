#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
export LANG=C

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$ROOT"
TARGETS=${ANYCONNECT_IOS_TARGETS:-"aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios"}

for target in $TARGETS; do
  rustup target add "$target" >/dev/null
  for linkage in static dynamic; do
    echo "==> iOS $target $linkage"
    IOS_E2E_TARGET="$target" IOS_E2E_LINKAGE="$linkage" IOS_E2E_BUILD_ONLY=1 \
      "$ROOT/tests/mobile-e2e/ios/run.sh"
  done
done

if [[ ${ANYCONNECT_IOS_SKIP_RUNTIME:-0} != 1 ]]; then
  for linkage in static dynamic; do
    echo "==> iOS Simulator runtime aarch64-apple-ios-sim $linkage"
    IOS_E2E_TARGET=aarch64-apple-ios-sim IOS_E2E_LINKAGE="$linkage" \
      "$ROOT/tests/mobile-e2e/ios/run.sh"
  done
fi
