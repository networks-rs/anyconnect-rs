#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
source_dir="$root/crates/anyconnect-sys/vendor/openconnect"
overlay="$root/crates/anyconnect-sys/build-aux/openconnect-9.20"
submodule_path=crates/anyconnect-sys/vendor/openconnect
expected_commit=8ae87c089bac597d9e09902bbedd03e0c45d8269
expected_tree=783e1dc3293736a2b0e21be8a20582270ccf204a

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

[[ -f "$source_dir/openconnect.h" ]] ||
    fail "OpenConnect submodule is missing; run git submodule update --init --recursive"
[[ -f "$source_dir/configure.ac" ]] ||
    fail "OpenConnect configure.ac is missing"
grep -Fqx 'AC_INIT([openconnect], [9.20])' "$source_dir/configure.ac" ||
    fail "OpenConnect source is not version 9.20"

for file in configure config.h.in Makefile.in version.c; do
    [[ -f "$overlay/$file" ]] ||
        fail "release overlay is missing $file"
done

if [[ -e "$source_dir/.git" ]]; then
    actual_commit=$(git -C "$source_dir" rev-parse HEAD)
    [[ "$actual_commit" == "$expected_commit" ]] ||
        fail "OpenConnect commit is $actual_commit, expected $expected_commit"

    actual_tree=$(git -C "$source_dir" rev-parse 'HEAD^{tree}')
    [[ "$actual_tree" == "$expected_tree" ]] ||
        fail "OpenConnect tree is $actual_tree, expected $expected_tree"

    [[ -z "$(git -C "$source_dir" status --porcelain --untracked-files=all)" ]] ||
        fail "OpenConnect submodule contains local changes"

    recorded_commit=$(git -C "$root" ls-files --stage "$submodule_path" | awk '{print $2}')
    [[ "$recorded_commit" == "$expected_commit" ]] ||
        fail "parent repository records $recorded_commit, expected $expected_commit"
fi

echo "PASS: OpenConnect v9.20 source is pinned to $expected_commit"
