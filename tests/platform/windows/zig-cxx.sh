#!/usr/bin/env bash
set -euo pipefail
args=()
skip_next=0
for argument in "$@"; do
    if (( skip_next )); then
        skip_next=0
        continue
    fi
    case "$argument" in
        --) ;;
        -target|--target) skip_next=1 ;;
        -target=*|--target=*|-Wl,-Bstatic|-Wl,-Bdynamic) ;;
        *) args+=("$argument") ;;
    esac
done
exec "${ZIG:-zig}" c++ -target "${ANYCONNECT_ZIG_TARGET:-x86_64-windows-gnu}" "${args[@]}"
