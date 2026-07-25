#!/bin/sh
set -eu

echo "verifying $(rustc -vV | sed -n 's/^host: //p') on $(uname -m)"

cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo check --workspace --all-features --locked

# A shared OpenConnect build needs its Cargo OUT_DIR on the runtime loader
# path. Build once, locate that directory, then execute the same smoke tests.
cargo test --workspace --no-default-features --locked --no-run
native_dir=$(find "$CARGO_TARGET_DIR/debug/build" \
    -type d -path '*/out/native/build/.libs' -print | tail -n 1)
test -n "$native_dir"
LD_LIBRARY_PATH="$native_dir${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
    cargo test --workspace --no-default-features --locked
