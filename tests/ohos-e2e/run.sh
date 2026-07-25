#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
export LANG=C

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
HAP_ROOT="$ROOT/tests/ohos-e2e/hap"
BUNDLE_NAME=io.github.southorange.anyconnect.e2e
TARGET=${OHOS_E2E_TARGET:-aarch64-unknown-linux-ohos}

fail() {
  echo "anyconnect-rs OHOS E2E: $*" >&2
  exit 1
}

case "$TARGET" in
  aarch64-unknown-linux-ohos) ABI=arm64-v8a ;;
  armv7-unknown-linux-ohos) ABI=armeabi-v7a ;;
  x86_64-unknown-linux-ohos) ABI=x86_64 ;;
  *) fail "unsupported OpenHarmony target: $TARGET" ;;
esac

find_command() {
  local variable=$1
  local fallback=$2
  local value=${!variable:-}
  if [[ -n "$value" ]]; then
    [[ -x "$value" ]] || fail "$variable is not executable: $value"
    printf '%s\n' "$value"
    return
  fi
  command -v "$fallback" 2>/dev/null || true
}

SDK_NATIVE=${OHOS_SDK_NATIVE:-${OHOS_NDK_HOME:-}}
if [[ -d "$SDK_NATIVE/native/sysroot" ]]; then
  SDK_NATIVE="$SDK_NATIVE/native"
fi
[[ -n "$SDK_NATIVE" && -d "$SDK_NATIVE/llvm" && -d "$SDK_NATIVE/sysroot" ]] ||
  fail "set OHOS_SDK_NATIVE to a complete OpenHarmony Native SDK"
export OHOS_SDK_NATIVE="$SDK_NATIVE"
if [[ -z "${DEVECO_SDK_HOME:-}" ]]; then
  DEVECO_SDK_HOME=$(cd "$SDK_NATIVE/../../.." && pwd)
fi
[[ -f "$DEVECO_SDK_HOME/default/sdk-pkg.json" ]] ||
  fail "DEVECO_SDK_HOME is not a DevEco SDK root: $DEVECO_SDK_HOME"
export DEVECO_SDK_HOME

TOOLCHAINS=${OHOS_TOOLCHAINS:-"$(dirname "$SDK_NATIVE")/toolchains"}
HDC=$(find_command HDC hdc)
if [[ -z "$HDC" && -x "$TOOLCHAINS/hdc" ]]; then
  HDC="$TOOLCHAINS/hdc"
fi
[[ -n "$HDC" ]] || fail "set HDC or add hdc to PATH"
HVIGORW=$(find_command HVIGORW hvigorw)
[[ -n "$HVIGORW" ]] || fail "set HVIGORW or add hvigorw to PATH"

"$ROOT/scripts/verify-ohos.sh" "$TARGET"
PACKAGE="$ROOT/target/ohos-packages/$TARGET/libs/$ABI"
rm -rf "$HAP_ROOT/entry/libs"
mkdir -p "$HAP_ROOT/entry/libs/$ABI"
cp "$PACKAGE/libanyconnect_ohos_e2e_runner.so" \
  "$PACKAGE/libentry.so" "$HAP_ROOT/entry/libs/$ABI/"

HVIGOR_ARGS=(
  assembleHap --mode module
  -p product=default
  -p module=entry@default
  -p buildMode=debug
  --no-daemon
)
if [[ -n "${NODE_HOME:-}" ]]; then
  HVIGOR_ARGS+=(--node-home "$NODE_HOME")
fi
(cd "$HAP_ROOT" && "$HVIGORW" "${HVIGOR_ARGS[@]}")

UNSIGNED_HAP="$HAP_ROOT/entry/build/default/outputs/default/entry-default-unsigned.hap"
[[ -f "$UNSIGNED_HAP" ]] || fail "Hvigor did not produce $UNSIGNED_HAP"
SIGN_DIR="$HAP_ROOT/.ohos-sign"
SIGNED_HAP="$SIGN_DIR/anyconnect-e2e-signed.hap"
mkdir -p "$SIGN_DIR"

UDID=$("$HDC" shell 'bm get --udid' | tail -n 1 | tr -d '\r\n ')
[[ -n "$UDID" ]] || fail "could not read the target device UDID"

if [[ -n "${OHOS_E2E_SIGNER:-}" ]]; then
  [[ -x "$OHOS_E2E_SIGNER" ]] || fail "OHOS_E2E_SIGNER is not executable"
  "$OHOS_E2E_SIGNER" "$UNSIGNED_HAP" "$SIGNED_HAP" "$BUNDLE_NAME" "$UDID"
else
  SIGN_TOOL="$TOOLCHAINS/lib/hap-sign-tool.jar"
  KEYSTORE="$TOOLCHAINS/lib/OpenHarmony.p12"
  PROFILE_TEMPLATE="$TOOLCHAINS/lib/UnsgnedDebugProfileTemplate.json"
  PROFILE_CERT="$TOOLCHAINS/lib/OpenHarmonyProfileDebug.pem"
  for tool in java jq keytool; do
    command -v "$tool" >/dev/null || fail "$tool is required for SDK development signing"
  done
  for file in "$SIGN_TOOL" "$KEYSTORE" "$PROFILE_TEMPLATE" "$PROFILE_CERT"; do
    [[ -f "$file" ]] || fail "SDK development signing material is missing: $file"
  done

  NOW=$(date +%s)
  jq --arg bundle "$BUNDLE_NAME" --arg udid "$UDID" \
    --argjson before "$((NOW - 3600))" --argjson after "$((NOW + 31536000))" \
    '.validity["not-before"]=$before
     | .validity["not-after"]=$after
     | .["bundle-info"]["bundle-name"]=$bundle
     | .["debug-info"]["device-ids"]=[$udid]' \
    "$PROFILE_TEMPLATE" > "$SIGN_DIR/profile.json"
  jq -r '.["bundle-info"]["development-certificate"]' \
    "$SIGN_DIR/profile.json" > "$SIGN_DIR/app-leaf.pem"
  keytool -exportcert -rfc -alias 'openharmony application ca' \
    -storetype PKCS12 -keystore "$KEYSTORE" -storepass 123456 \
    > "$SIGN_DIR/app-ca.pem"
  keytool -exportcert -rfc -alias 'openharmony application root ca' \
    -storetype PKCS12 -keystore "$KEYSTORE" -storepass 123456 \
    > "$SIGN_DIR/app-root.pem"
  cp "$SIGN_DIR/app-root.pem" "$SIGN_DIR/app-chain.pem"
  printf '\n' >> "$SIGN_DIR/app-chain.pem"
  sed -n '/-----BEGIN CERTIFICATE-----/,/-----END CERTIFICATE-----/p' \
    "$SIGN_DIR/app-ca.pem" >> "$SIGN_DIR/app-chain.pem"
  printf '\n' >> "$SIGN_DIR/app-chain.pem"
  sed -n '/-----BEGIN CERTIFICATE-----/,/-----END CERTIFICATE-----/p' \
    "$SIGN_DIR/app-leaf.pem" >> "$SIGN_DIR/app-chain.pem"

  java -jar "$SIGN_TOOL" sign-profile -mode localSign \
    -keyAlias 'openharmony application profile debug' -keyPwd 123456 \
    -profileCertFile "$PROFILE_CERT" -inFile "$SIGN_DIR/profile.json" \
    -signAlg SHA256withECDSA -keystoreFile "$KEYSTORE" -keystorePwd 123456 \
    -outFile "$SIGN_DIR/profile.p7b"
  java -jar "$SIGN_TOOL" sign-app -mode localSign \
    -keyAlias 'openharmony application release' -keyPwd 123456 \
    -appCertFile "$SIGN_DIR/app-chain.pem" -profileFile "$SIGN_DIR/profile.p7b" \
    -inFile "$UNSIGNED_HAP" -signAlg SHA256withECDSA \
    -keystoreFile "$KEYSTORE" -keystorePwd 123456 -outFile "$SIGNED_HAP" \
    -compatibleVersion 12 -signCode 0
fi
[[ -f "$SIGNED_HAP" ]] || fail "signer did not produce $SIGNED_HAP"

"$HDC" uninstall "$BUNDLE_NAME" >/dev/null 2>&1 || true
"$HDC" install -r "$SIGNED_HAP"
"$HDC" shell "aa start -b $BUNDLE_NAME -a EntryAbility"

RESULT=''
for _ in $(seq 1 60); do
  RESULT=$("$HDC" shell -b "$BUNDLE_NAME" \
    'cat data/storage/el2/base/files/anyconnect-rs-e2e.txt 2>/dev/null' \
    2>/dev/null | tr -d '\r' || true)
  case "$RESULT" in
    PASS*|FAIL*) break ;;
  esac
  sleep 1
done

printf '%s\n' "$RESULT"
[[ "$RESULT" == PASS* ]] || fail "application E2E did not pass"
