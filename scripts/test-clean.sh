#!/usr/bin/env bash
# Run the workspace suite without leaving a Cargo target directory behind.
set -euo pipefail
cd "$(dirname "$0")/.."

target=$(mktemp -d "${TMPDIR:-/tmp}/rscrapper-test.XXXXXXXX")
trap 'rm -rf -- "$target"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
# Chromium can leave socket directories behind when a render is cancelled.
# Keep test scratch files inside the same per-run cleanup boundary as Cargo.
mkdir -- "$target/tmp"
TMPDIR=$(cd -- "$target/tmp" && pwd -P)
export TMPDIR
export CARGO_TARGET_DIR="$target"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo test --workspace --all-features --locked "$@"
