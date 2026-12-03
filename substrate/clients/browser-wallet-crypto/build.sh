#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --locked --release --target wasm32v1-none
artifact="${CARGO_TARGET_DIR:-target}/wasm32v1-none/release/silt_browser_wallet_crypto.wasm"
install -m 644 "$artifact" ../../../tools/browser-extension/wallet-crypto.wasm
