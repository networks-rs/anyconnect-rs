#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
export LANG=C

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"

targets=${ANYCONNECT_WINDOWS_TARGETS:-"x86_64-pc-windows-gnu aarch64-pc-windows-gnullvm"}
jobs=${ANYCONNECT_JOBS:-4}
manifest="$root/tests/platform/windows/smoke/Cargo.toml"
package_root=${ANYCONNECT_WINDOWS_PACKAGE_DIR:-"$root/target/windows-packages"}

for tool in cargo cargo-zigbuild rustup zig; do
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
llvm_readobj=$(find_llvm_tool llvm-readobj "${LLVM_READOBJ:-}") || {
    echo "required tool not found: llvm-readobj" >&2
    exit 1
}
llvm_rc=$(find_llvm_tool llvm-rc "${LLVM_RC:-}") || {
    echo "required tool not found: llvm-rc" >&2
    exit 1
}

if [[ -n ${ANYCONNECT_LLD:-} && -x ${ANYCONNECT_LLD:-} ]]; then
    lld=$ANYCONNECT_LLD
elif command -v brew >/dev/null && [[ -x "$(brew --prefix lld)/bin/ld.lld" ]]; then
    lld="$(brew --prefix lld)/bin/ld.lld"
elif command -v ld.lld >/dev/null; then
    lld=$(command -v ld.lld)
else
    echo "required tool not found: ld.lld" >&2
    exit 1
fi

cc="$root/tests/platform/windows/zig-cc.sh"
ar="$root/tests/platform/windows/zig-ar.sh"
ranlib="$root/tests/platform/windows/zig-ranlib.sh"
ld="$root/tests/platform/windows/zig-ld.sh"
rust_linker="$root/tests/platform/windows/rust-linker.sh"
third_party_dll='(libopenconnect|libssl|libcrypto|libxml2|zlib|libz)[^[:space:]]*\.dll'

imports() {
    "$llvm_readobj" --coff-imports "$1" | sed -n 's/^  Name: //p'
}

check_machine() {
    local file=$1
    local machine=$2
    "$llvm_readobj" --file-headers "$file" \
        | grep -q "Machine: IMAGE_FILE_MACHINE_$machine"
}

audit_static() {
    local exe=$1
    local found
    found=$(imports "$exe")
    if grep -Eiq "$third_party_dll" <<<"$found"; then
        echo "unexpected third-party DLL in static executable:" >&2
        grep -Ei "$third_party_dll" <<<"$found" >&2
        exit 1
    fi
}

audit_dynamic() {
    local exe=$1
    local dll=$2
    local exe_imports dll_imports
    exe_imports=$(imports "$exe")
    dll_imports=$(imports "$dll")
    grep -Eiq '^libopenconnect-0\.dll$' <<<"$exe_imports" || {
        echo "dynamic executable does not import libopenconnect-0.dll" >&2
        exit 1
    }
    if grep -Eiq '(libssl|libcrypto|libxml2|zlib|libz)[^[:space:]]*\.dll' \
        <<<"$dll_imports"; then
        echo "OpenConnect DLL leaked a source dependency:" >&2
        grep -Ei '(libssl|libcrypto|libxml2|zlib|libz)[^[:space:]]*\.dll' \
            <<<"$dll_imports" >&2
        exit 1
    fi
}

run_wine() {
    local package=$1
    local image=$2
    local platform=$3
    local output
    output=$(docker run --rm \
        --platform "$platform" \
        --volume "$package:/work:ro" \
        "$image" /work/anyconnect-windows-smoke.exe 2>&1)
    printf '%s\n' "$output"
    grep -q 'anyconnect-rs Windows smoke: PASS' <<<"$output"
}

for target in $targets; do
    case "$target" in
        x86_64-pc-windows-gnu)
            zig_target=x86_64-windows-gnu
            machine=AMD64
            docker_platform=linux/amd64
            docker_arch=amd64
            target_dir_stem=windows-smoke
            ;;
        aarch64-pc-windows-gnullvm)
            zig_target=aarch64-windows-gnu
            machine=ARM64
            docker_platform=linux/arm64
            docker_arch=arm64
            target_dir_stem=windows-smoke-arm64
            ;;
        *)
            echo "unsupported Windows target: $target" >&2
            exit 1
            ;;
    esac

    echo "==> Windows dependencies $target"
    rustup target add "$target" >/dev/null
    if [[ ${ANYCONNECT_WINDOWS_SKIP_DEPS:-0} != 1 ]]; then
        LLVM_AR="$llvm_ar" \
            LLVM_RANLIB="$llvm_ranlib" \
            LLVM_RC="$llvm_rc" \
            "$root/tests/platform/windows/build-deps.sh" "$target"
    fi
    prefix=${ANYCONNECT_WINDOWS_DEPS_DIR:-"$root/target/windows-deps"}/$target

    target_env=${target//-/_}
    target_env_upper=$(printf '%s' "$target_env" | tr '[:lower:]' '[:upper:]')
    for linkage in static dynamic; do
        echo "==> Windows $target $linkage"
        cargo_target_dir="$root/target/$target_dir_stem-$linkage"
        release="$cargo_target_dir/$target/release"
        package="$package_root/$target/$linkage"
        mkdir -p "$package"

        (
            export ANYCONNECT_ZIG_TARGET=$zig_target
            export ZIG_GLOBAL_CACHE_DIR=${ZIG_GLOBAL_CACHE_DIR:-"$root/target/zig-cache/global"}
            export ZIG_LOCAL_CACHE_DIR=${ZIG_LOCAL_CACHE_DIR:-"$root/target/zig-cache/local"}
            export CARGO_TARGET_DIR=$cargo_target_dir
            export LLVM_AR=$llvm_ar
            export LLVM_RANLIB=$llvm_ranlib
            export ANYCONNECT_LLD=$lld
            export ANYCONNECT_LIBXML2_DIR=$prefix
            export ANYCONNECT_LIBXML2_LIBS=xml2
            export ANYCONNECT_ZLIB_DIR=$prefix
            export ANYCONNECT_ZLIB_LIBS=zs
            export OPENSSL_STATIC=1
            export "CARGO_TARGET_${target_env_upper}_LINKER=$rust_linker"
            export "CC_${target_env}=$cc"
            export "AR_${target_env}=$ar"
            export "RANLIB_${target_env}=$ranlib"
            export "${target_env_upper}_CC=$cc"
            export "${target_env_upper}_AR=$ar"
            export "${target_env_upper}_RANLIB=$ranlib"
            export "${target_env_upper}_LD=$ld"

            if [[ "$target" == aarch64-pc-windows-gnullvm ]]; then
                export ANYCONNECT_OPENSSL_DIR=$prefix
                export OPENSSL_DIR=$prefix
                export "${target_env_upper}_OPENSSL_DIR=$prefix"
                export OPENSSL_NO_VENDOR=1
            fi

            cargo_args=(
                build
                --jobs "$jobs"
                --manifest-path "$manifest"
                --target "$target"
                --release
            )
            if [[ "$linkage" == static ]]; then
                cargo_args+=(--features static)
            fi
            cargo "${cargo_args[@]}"
        )

        exe="$release/anyconnect-windows-smoke.exe"
        test -f "$exe"
        check_machine "$exe" "$machine"
        cp "$exe" "$package/anyconnect-windows-smoke.exe"
        cp "$root/crates/anyconnect-sys/vendor/openconnect/COPYING.LGPL" \
            "$package/COPYING.LGPL"

        if [[ "$linkage" == static ]]; then
            rm -f "$package/libopenconnect-0.dll"
            audit_static "$exe"
        else
            dll=$(find "$release/build" \
                -path '*/out/native/build/.libs/libopenconnect-0.dll' \
                -print -quit)
            test -n "$dll"
            check_machine "$dll" "$machine"
            cp "$dll" "$package/libopenconnect-0.dll"
            audit_dynamic "$exe" "$dll"
        fi
    done

    if [[ ${ANYCONNECT_WINDOWS_SKIP_DOCKER:-0} != 1 ]]; then
        command -v docker >/dev/null || {
            echo "required tool not found: docker" >&2
            exit 1
        }
        image="anyconnect-rs-wine:$docker_arch"
        echo "==> Wine 10 image $docker_platform"
        docker build \
            --platform "$docker_platform" \
            --tag "$image" \
            --file "$root/tests/platform/windows/Dockerfile.wine" \
            "$root/tests/platform/windows"
        for linkage in static dynamic; do
            echo "==> Wine runtime $target $linkage"
            run_wine "$package_root/$target/$linkage" "$image" "$docker_platform"
        done
    fi
done

echo "Windows source builds, PE dependency audits, and runtime checks passed."
