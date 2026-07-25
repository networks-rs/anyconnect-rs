#!/bin/sh
set -eu
export LC_ALL=C
export LANG=C

target=${1:?usage: build-libxml2.sh <rust-ohos-target>}
root=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd)
sdk=${OHOS_SDK_NATIVE:-${OHOS_NDK_HOME:-}}
if [ -z "$sdk" ]; then
    echo "set OHOS_SDK_NATIVE to an OpenHarmony Native SDK" >&2
    exit 1
fi
if [ -d "$sdk/native/sysroot" ]; then
    sdk=$sdk/native
fi
test -f "$sdk/build/cmake/ohos.toolchain.cmake"

case "$target" in
    aarch64-unknown-linux-ohos) abi=arm64-v8a ;;
    armv7-unknown-linux-ohos) abi=armeabi-v7a ;;
    x86_64-unknown-linux-ohos) abi=x86_64 ;;
    *) echo "unsupported OpenHarmony target: $target" >&2; exit 1 ;;
esac

version=2.15.3
sha256=78262a6e7ac170d6528ebfe2efccdf220191a5af6a6cd61ea4a9a9a5042c7a07
cache=${ANYCONNECT_CACHE_DIR:-"$root/target/ohos-cache"}
archive="$cache/libxml2-$version.tar.xz"
source="$cache/libxml2-$version"
prefix=${ANYCONNECT_OHOS_DEPS_DIR:-"$root/target/ohos-deps"}/$target
build="$root/target/ohos-build/libxml2-$target"
mkdir -p "$cache" "$build" "$prefix"

if [ ! -f "$archive" ]; then
    curl -fsSL \
        "https://download.gnome.org/sources/libxml2/2.15/libxml2-$version.tar.xz" \
        -o "$archive"
fi
actual=$(openssl dgst -sha256 "$archive" | sed 's/^.*= //')
if [ "$actual" != "$sha256" ]; then
    echo "libxml2 archive checksum mismatch: $actual" >&2
    exit 1
fi
if [ ! -f "$source/CMakeLists.txt" ]; then
    tar -xf "$archive" -C "$cache"
fi

LC_ALL=C LANG=C cmake -S "$source" -B "$build" \
    -DCMAKE_TOOLCHAIN_FILE="$sdk/build/cmake/ohos.toolchain.cmake" \
    -DOHOS_ARCH="$abi" \
    -DCMAKE_INSTALL_PREFIX="$prefix" \
    -DCMAKE_BUILD_TYPE=Release \
    -DBUILD_SHARED_LIBS=OFF \
    -DLIBXML2_WITH_ICONV=OFF \
    -DLIBXML2_WITH_ICU=OFF \
    -DLIBXML2_WITH_MODULES=OFF \
    -DLIBXML2_WITH_PROGRAMS=OFF \
    -DLIBXML2_WITH_PYTHON=OFF \
    -DLIBXML2_WITH_TESTS=OFF \
    -DLIBXML2_WITH_THREADS=ON \
    -DLIBXML2_WITH_ZLIB=OFF
LC_ALL=C LANG=C cmake --build "$build" --target install --parallel

test -f "$prefix/include/libxml2/libxml/parser.h"
test -f "$prefix/lib/libxml2.a"
printf '%s\n' "$prefix"
