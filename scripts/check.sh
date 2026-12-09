#!/usr/bin/env bash
# Run the full verification suite: clippy gate, then release tests.
#
# This mirrors what CI runs (.github/workflows/clippy.yml and test.yml), so a
# clean local result means a clean CI result. All tests synthesise their DEX and
# APK fixtures in memory, so no external APK is needed.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

echo "==> clippy"
cargo clippy --release --all-targets --locked

echo "==> tests"
cargo test --release --locked

echo "==> ok"
