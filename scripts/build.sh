#!/usr/bin/env bash
# Build rust_ASC in release mode and print the binary path.
#
# Requirements (see README.md): a stable Rust toolchain with edition 2024
# support, and a C compiler for mimalloc / libdeflate-sys.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# `--locked` keeps Cargo.lock authoritative so a build does not silently drift
# onto newer dependency versions.
cargo build --release --locked "$@"

BIN="$REPO_ROOT/target/release/rust_ASC"
[ -f "$BIN" ] || { echo "error: expected binary not found at $BIN" >&2; exit 1; }
echo "binary: $BIN"
