#!/bin/sh
set -eu

# cargo-zigbuild normalizes rustc's GNU/MinGW linker flags and supplies Zig's
# generated CRT/import libraries. Keep the C compiler wrappers separate so
# Autoconf and libtool continue to see an ordinary target compiler.
target=${ANYCONNECT_ZIG_TARGET:-x86_64-windows-gnu}
case "$target" in
    aarch64-windows-gnu)
        # Rust's Windows ARM64 standard library references the stack probe and
        # 128-bit division helpers. gnullvm's link args do not select a runtime,
        # so ask Zig to close them with its matching compiler-rt archive.
        set -- "$@" -rtlib=compiler-rt
        ;;
esac
exec "${CARGO_ZIGBUILD:-cargo-zigbuild}" zig cc -- \
    -target "$target" "$@"
