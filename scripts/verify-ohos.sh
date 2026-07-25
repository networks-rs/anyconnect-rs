#!/bin/sh
set -eu
export LC_ALL=C
export LANG=C

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
sdk=${OHOS_SDK_NATIVE:-${OHOS_NDK_HOME:-}}
if [ -z "$sdk" ]; then
    echo "set OHOS_SDK_NATIVE to an OpenHarmony Native SDK" >&2
    exit 1
fi
if [ -d "$sdk/native/sysroot" ]; then
    sdk=$sdk/native
fi
test -d "$sdk/llvm/bin"
export OHOS_SDK_NATIVE=$sdk

targets=${OHOS_TARGETS:-"armv7-unknown-linux-ohos aarch64-unknown-linux-ohos x86_64-unknown-linux-ohos"}
if [ "$#" -gt 0 ]; then
    targets="$*"
fi

newest_test_binary() {
    directory=$1
    pattern=$2
    newest=

    # shellcheck disable=SC2086
    for candidate in "$directory"/$pattern; do
        [ -f "$candidate" ] && [ -x "$candidate" ] || continue
        if [ -z "$newest" ] || [ "$candidate" -nt "$newest" ]; then
            newest=$candidate
        fi
    done

    test -n "$newest"
    printf '%s\n' "$newest"
}

for target in $targets; do
    case "$target" in
        aarch64-unknown-linux-ohos) abi=arm64-v8a ;;
        armv7-unknown-linux-ohos) abi=armeabi-v7a ;;
        x86_64-unknown-linux-ohos) abi=x86_64 ;;
        *) echo "unsupported OpenHarmony target: $target" >&2; exit 1 ;;
    esac

    underscored=$(printf '%s' "$target" | tr '-' '_')
    upper=$(printf '%s' "$target" | tr '[:lower:]-' '[:upper:]_')
    linker="$sdk/llvm/bin/$target-clang"
    cxx="$sdk/llvm/bin/$target-clang++"
    ar="$sdk/llvm/bin/llvm-ar"
    ranlib="$sdk/llvm/bin/llvm-ranlib"
    for tool in "$linker" "$cxx" "$ar" "$ranlib"; do
        test -x "$tool"
    done

    echo "building libxml2 and anyconnect-rs for $target"
    libxml2=$("$root/tests/platform/ohos/build-libxml2.sh" "$target" | tail -n 1)
    common_env="CC_$underscored=$linker AR_$underscored=$ar RANLIB_$underscored=$ranlib CARGO_TARGET_${upper}_LINKER=$linker ${upper}_ANYCONNECT_LIBXML2_DIR=$libxml2"

    # shellcheck disable=SC2086
    env LC_ALL=C LANG=C $common_env \
        cargo test --manifest-path "$root/Cargo.toml" -p anyconnect \
        --target "$target" --features vendored-openssl --release --no-run
    # shellcheck disable=SC2086
    env LC_ALL=C LANG=C $common_env \
        cargo build --manifest-path "$root/tests/ohos-e2e/runner/Cargo.toml" \
        --target "$target" --release

    package="$root/target/ohos-packages/$target"
    mkdir -p "$package/libs/$abi" "$package/smoke"
    runner="$root/tests/ohos-e2e/runner/target/$target/release/libanyconnect_ohos_e2e_runner.so"
    test -f "$runner"
    cp "$runner" "$package/libs/$abi/"
    "$cxx" -shared -fPIC -std=c++17 -nostdlib++ \
        -Wl,-soname,libentry.so \
        "$root/tests/ohos-e2e/hap/entry/src/main/cpp/napi_init.cpp" \
        -lace_napi.z -ldl \
        -o "$package/libs/$abi/libentry.so"

    unit=$(newest_test_binary "$root/target/$target/release/deps" 'anyconnect-*')
    client=$(newest_test_binary "$root/target/$target/release/deps" 'client-*')
    second_auth=$(newest_test_binary \
        "$root/target/$target/release/deps" 'second_auth_e2e-*')
    cp "$unit" "$package/smoke/anyconnect-tests"
    cp "$client" "$package/smoke/client-tests"
    cp "$second_auth" "$package/smoke/second-auth-e2e-tests"

    echo "auditing $target ELF outputs"
    file "$runner" "$package/smoke/anyconnect-tests" \
        "$package/smoke/client-tests" "$package/smoke/second-auth-e2e-tests"
    "$sdk/llvm/bin/llvm-readelf" -d "$runner" | grep 'Shared library:'
    tar -czf "$root/target/ohos-packages/anyconnect-rs-$target.tar.gz" \
        -C "$package" libs smoke
done
