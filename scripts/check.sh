#!/usr/bin/env bash

set -euo pipefail

cd "$(dirname "$0")/.."

echo "==> Formatting"
cargo fmt --all -- --check

echo "==> Clippy"
cargo clippy --all-targets --all-features -- -D warnings

echo "==> Tests"
cargo test --all-features

echo "==> Embedded compatibility"
cargo check --target thumbv7em-none-eabihf

echo "==> All checks passed"