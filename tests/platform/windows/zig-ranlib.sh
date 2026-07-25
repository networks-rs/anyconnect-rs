#!/bin/sh
set -eu
exec "${LLVM_RANLIB:-llvm-ranlib}" "$@"
