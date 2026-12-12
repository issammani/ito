#!/usr/bin/env bash

set -euo pipefail

cd "$(dirname "$0")/.."

exec cargo run \
    --quiet \
    --release \
    --manifest-path tools/benchmark/Cargo.toml \
    -- "$@"