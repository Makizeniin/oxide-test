#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
export CFLAGS="${CFLAGS:--std=gnu17}"
export RUSTFLAGS="${RUSTFLAGS:--C target-feature=+crt-static}"
export CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO:-false}"
cargo build --release --offline --locked --target x86_64-unknown-linux-gnu --bin game_server_test -j "${JOBS:-5}"
mkdir -p target/release
install -m 0755 "${CARGO_TARGET_DIR:-target}/x86_64-unknown-linux-gnu/release/game_server_test" target/release/game_server_test
file target/release/game_server_test
