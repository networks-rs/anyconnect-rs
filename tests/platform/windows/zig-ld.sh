#!/bin/sh
set -eu

lld=${ANYCONNECT_LLD:-ld.lld}
if [ "$#" -eq 1 ] && [ "$1" = "--help" ]; then
    "$lld" --help
    # GNU libtool enables MinGW DLL output only when the linker help mentions
    # auto-import. LLD implements it, but does not advertise the GNU spelling.
    printf '%s\n' '--enable-auto-import' '--no-whole-archive'
    exit 0
fi

exec "$lld" "$@"
