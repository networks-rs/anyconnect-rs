#!/bin/sh
set -eu
expanded=''
first=1
for argument in "$@"; do
    if [ "$first" = 1 ]; then
        first=0
        case "$argument" in
            *q*) argument=rcs ;;
        esac
    fi
    case "$argument" in
        @*)
            response=${argument#@}
            while IFS= read -r item; do
                expanded="$expanded $item"
            done < "$response"
            ;;
        *) expanded="$expanded $argument" ;;
    esac
done
# CMake response files contain compiler-generated paths without whitespace.
# shellcheck disable=SC2086
exec "${LLVM_AR:-llvm-ar}" $expanded
