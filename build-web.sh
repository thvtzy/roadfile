#!/usr/bin/env bash
# Compiles the reader to web/roadfile.wasm.
set -euo pipefail
cd "$(dirname "$0")"
cargo build -p roadfile-web --profile web --target wasm32-unknown-unknown
cp "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/web/roadfile_web.wasm" web/roadfile.wasm
