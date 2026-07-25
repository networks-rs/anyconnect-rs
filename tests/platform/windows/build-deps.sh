#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
export LANG=C

target=${1:?usage: build-deps.sh <x86_64-pc-windows-gnu|aarch64-pc-windows-gnullvm>}
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)

case "$target" in
    x86_64-pc-windows-gnu)
        zig_target=x86_64-windows-gnu
        processor=AMD64
        ;;
    aarch64-pc-windows-gnullvm)
        zig_target=aarch64-windows-gnu
        processor=ARM64
        ;;
    *)
        echo "unsupported Windows target: $target" >&2
        exit 1
        ;;
esac

for tool in git curl cmake ninja zig; do
    command -v "$tool" >/dev/null || {
        echo "required tool not found: $tool" >&2
        exit 1
    }
done

find_llvm_tool() {
    local name=$1
    local override=$2
    if [[ -n "$override" && -x "$override" ]]; then
        printf '%s\n' "$override"
    elif command -v brew >/dev/null \
        && [[ -x "$(brew --prefix llvm)/bin/$name" ]]; then
        printf '%s/bin/%s\n' "$(brew --prefix llvm)" "$name"
    elif command -v "$name" >/dev/null; then
        command -v "$name"
    else
        return 1
    fi
}

llvm_ar=$(find_llvm_tool llvm-ar "${LLVM_AR:-}") || {
    echo "required tool not found: llvm-ar" >&2
    exit 1
}
llvm_ranlib=$(find_llvm_tool llvm-ranlib "${LLVM_RANLIB:-}") || {
    echo "required tool not found: llvm-ranlib" >&2
    exit 1
}
llvm_rc=$(find_llvm_tool llvm-rc "${LLVM_RC:-}") || {
    echo "required tool not found: llvm-rc" >&2
    exit 1
}

export ANYCONNECT_ZIG_TARGET=$zig_target
export LLVM_AR=$llvm_ar
export LLVM_RANLIB=$llvm_ranlib
export ZIG_GLOBAL_CACHE_DIR=${ZIG_GLOBAL_CACHE_DIR:-"$root/target/zig-cache/global"}
export ZIG_LOCAL_CACHE_DIR=${ZIG_LOCAL_CACHE_DIR:-"$root/target/zig-cache/local"}

cc="$root/tests/platform/windows/zig-cc.sh"
ar="$root/tests/platform/windows/zig-ar.sh"
ranlib="$root/tests/platform/windows/zig-ranlib.sh"
prefix=${ANYCONNECT_WINDOWS_DEPS_DIR:-"$root/target/windows-deps"}/$target
build_root=${ANYCONNECT_WINDOWS_BUILD_DIR:-"$root/target/windows-build"}
cache=${ANYCONNECT_CACHE_DIR:-"$root/target/source-cache"}
mkdir -p "$prefix" "$build_root" "$cache" "$ZIG_GLOBAL_CACHE_DIR" "$ZIG_LOCAL_CACHE_DIR"

sha256() {
    if command -v sha256sum >/dev/null; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        openssl dgst -sha256 "$1" | awk '{print $NF}'
    fi
}

zlib_commit=da607da739fa6047df13e66a2af6b8bec7c2a498
zlib_source="$cache/zlib-$zlib_commit"
if [[ ! -d "$zlib_source/.git" ]]; then
    git clone --filter=blob:none --no-checkout https://github.com/madler/zlib.git "$zlib_source"
fi
if ! git -C "$zlib_source" cat-file -e "$zlib_commit^{commit}" 2>/dev/null; then
    git -C "$zlib_source" fetch --depth 1 origin "$zlib_commit"
fi
git -C "$zlib_source" checkout --detach "$zlib_commit" >/dev/null
[[ $(git -C "$zlib_source" rev-parse HEAD) == "$zlib_commit" ]]

zlib_build="$build_root/zlib-$target-ninja"
cmake -S "$zlib_source" -B "$zlib_build" -G Ninja \
    -DCMAKE_SYSTEM_NAME=Windows \
    -DCMAKE_SYSTEM_PROCESSOR="$processor" \
    -DCMAKE_C_COMPILER="$cc" \
    -DCMAKE_AR="$ar" \
    -DCMAKE_RANLIB="$ranlib" \
    -DCMAKE_RC_COMPILER="$llvm_rc" \
    -DCMAKE_INSTALL_PREFIX="$prefix" \
    -DCMAKE_BUILD_TYPE=Release \
    -DZLIB_BUILD_SHARED=OFF \
    -DZLIB_BUILD_STATIC=ON \
    -DZLIB_BUILD_TESTING=OFF
cmake --build "$zlib_build" --target install --parallel

xml_version=2.15.3
xml_sha256=78262a6e7ac170d6528ebfe2efccdf220191a5af6a6cd61ea4a9a9a5042c7a07
xml_archive="$cache/libxml2-$xml_version.tar.xz"
xml_source="$cache/libxml2-$xml_version"
if [[ ! -f "$xml_archive" ]]; then
    curl -fsSL \
        "https://download.gnome.org/sources/libxml2/2.15/libxml2-$xml_version.tar.xz" \
        -o "$xml_archive"
fi
actual=$(sha256 "$xml_archive")
if [[ "$actual" != "$xml_sha256" ]]; then
    echo "libxml2 archive checksum mismatch: $actual" >&2
    exit 1
fi
if [[ ! -f "$xml_source/CMakeLists.txt" ]]; then
    tar -xf "$xml_archive" -C "$cache"
fi

xml_build="$build_root/libxml2-$target-ninja"
cmake -S "$xml_source" -B "$xml_build" -G Ninja \
    -DCMAKE_SYSTEM_NAME=Windows \
    -DCMAKE_SYSTEM_PROCESSOR="$processor" \
    -DCMAKE_C_COMPILER="$cc" \
    -DCMAKE_AR="$ar" \
    -DCMAKE_RANLIB="$ranlib" \
    -DCMAKE_RC_COMPILER="$llvm_rc" \
    -DCMAKE_INSTALL_PREFIX="$prefix" \
    -DCMAKE_BUILD_TYPE=Release \
    -DBUILD_SHARED_LIBS=OFF \
    -DLIBXML2_WITH_DOCS=OFF \
    -DLIBXML2_WITH_HTTP=OFF \
    -DLIBXML2_WITH_ICONV=OFF \
    -DLIBXML2_WITH_ICU=OFF \
    -DLIBXML2_WITH_MODULES=OFF \
    -DLIBXML2_WITH_PROGRAMS=OFF \
    -DLIBXML2_WITH_PYTHON=OFF \
    -DLIBXML2_WITH_TESTS=OFF \
    -DLIBXML2_WITH_THREADS=ON \
    -DLIBXML2_WITH_ZLIB=OFF
cmake --build "$xml_build" --target install --parallel

# openssl-src currently has no Rust target mapping for
# aarch64-pc-windows-gnullvm, even though its bundled OpenSSL supports the
# matching mingwarm64 configuration. Build that exact, checksummed crate
# source here and point openssl-sys at the resulting prefix.
if [[ "$target" == aarch64-pc-windows-gnullvm ]] \
    && [[ ! -f "$prefix/lib/libssl.a" || ! -f "$prefix/lib/libcrypto.a" ]]; then
    for tool in make perl; do
        command -v "$tool" >/dev/null || {
            echo "required tool not found: $tool" >&2
            exit 1
        }
    done

    openssl_src_version=300.6.1+3.6.3
    openssl_src_sha256=46eb8fb9fb3b61ce1c0f8a026c4c1a0714d3a9e138e7fbde78753ce2babc3846
    openssl_src_archive="$cache/openssl-src-$openssl_src_version.crate"
    openssl_src_root="$cache/openssl-src-$openssl_src_version"
    if [[ ! -f "$openssl_src_archive" ]]; then
        curl -fsSL \
            "https://static.crates.io/crates/openssl-src/openssl-src-$openssl_src_version.crate" \
            -o "$openssl_src_archive"
    fi
    actual=$(sha256 "$openssl_src_archive")
    if [[ "$actual" != "$openssl_src_sha256" ]]; then
        echo "openssl-src crate checksum mismatch: $actual" >&2
        exit 1
    fi
    if [[ ! -f "$openssl_src_root/openssl/Configure" ]]; then
        tar -xf "$openssl_src_archive" -C "$cache"
    fi

    openssl_build="$build_root/openssl-$target"
    mkdir -p "$openssl_build"
    (
        cd "$openssl_build"
        env \
            CC="$cc" \
            AR="$ar" \
            RANLIB="$ranlib" \
            perl "$openssl_src_root/openssl/Configure" \
                --prefix="$prefix" \
                --openssldir="$prefix/ssl" \
                --libdir=lib \
                no-shared no-module no-tests no-comp no-zlib no-zlib-dynamic \
                no-ssl3 no-md2 no-rc5 no-weak-ssl-ciphers no-camellia no-idea \
                no-seed no-capieng no-quic mingwarm64
        make --jobs "${ANYCONNECT_JOBS:-4}" build_libs
        make install_dev
    )
fi

test -f "$prefix/include/zlib.h"
test -f "$prefix/lib/libzs.a"
test -f "$prefix/include/libxml2/libxml/parser.h"
test -f "$prefix/lib/libxml2.a"
if [[ "$target" == aarch64-pc-windows-gnullvm ]]; then
    test -f "$prefix/include/openssl/ssl.h"
    test -f "$prefix/lib/libssl.a"
    test -f "$prefix/lib/libcrypto.a"
fi
printf '%s\n' "$prefix"
