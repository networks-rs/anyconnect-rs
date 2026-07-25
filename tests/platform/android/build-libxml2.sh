#!/bin/sh
set -eu
export LC_ALL=C
export LANG=C

target=${1:?usage: build-libxml2.sh <rust-android-target>}
root=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd)
sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}
ndk=${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-${NDK_HOME:-}}}
if [ -z "$ndk" ] && [ -n "$sdk" ] && [ -d "$sdk/ndk" ]; then
    ndk=$(find "$sdk/ndk" -mindepth 1 -maxdepth 1 -type d | sort | tail -n 1)
fi
test -f "$ndk/build/cmake/android.toolchain.cmake"

case "$target" in
    aarch64-linux-android) abi=arm64-v8a ;;
    armv7-linux-androideabi) abi=armeabi-v7a ;;
    x86_64-linux-android) abi=x86_64 ;;
    i686-linux-android) abi=x86 ;;
    *) echo "unsupported Android target: $target" >&2; exit 1 ;;
esac

api=${ANDROID_API_LEVEL:-23}
version=2.15.3
sha256=78262a6e7ac170d6528ebfe2efccdf220191a5af6a6cd61ea4a9a9a5042c7a07
cache=${ANYCONNECT_CACHE_DIR:-"$root/target/source-cache"}
archive="$cache/libxml2-$version.tar.xz"
source="$cache/libxml2-$version"
prefix=${ANYCONNECT_ANDROID_DEPS_DIR:-"$root/target/android-deps"}/$target
build="$root/target/android-build/libxml2-$target"
mkdir -p "$cache" "$build" "$prefix"

if [ ! -f "$archive" ]; then
    ohos_archive="$root/target/ohos-cache/libxml2-$version.tar.xz"
    if [ -f "$ohos_archive" ]; then
        cp "$ohos_archive" "$archive"
    else
        curl -fsSL \
            "https://download.gnome.org/sources/libxml2/2.15/libxml2-$version.tar.xz" \
            -o "$archive"
    fi
fi
actual=$(openssl dgst -sha256 "$archive" | sed 's/^.*= //')
if [ "$actual" != "$sha256" ]; then
    echo "libxml2 archive checksum mismatch: $actual" >&2
    exit 1
fi
if [ ! -f "$source/CMakeLists.txt" ]; then
    tar -xf "$archive" -C "$cache"
fi

cmake -S "$source" -B "$build" \
    -DCMAKE_TOOLCHAIN_FILE="$ndk/build/cmake/android.toolchain.cmake" \
    -DANDROID_ABI="$abi" \
    -DANDROID_PLATFORM="android-$api" \
    -DANDROID_STL=c++_static \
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
cmake --build "$build" --target install --parallel

test -f "$prefix/include/libxml2/libxml/parser.h"
test -f "$prefix/lib/libxml2.a"
printf '%s\n' "$prefix"
