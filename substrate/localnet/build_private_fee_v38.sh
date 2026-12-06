#!/bin/sh
# Build an opt-in private Wasm. The shipped v37 runtime and launcher defaults stay separate.
set -eu
if [ "$#" -ne 1 ]; then
    echo "usage: $0 OUTPUT.wasm" >&2
    exit 2
fi
runtime=$(cd "$(dirname "$0")/../runtime" && pwd)
target_dir=${CARGO_TARGET_DIR:-"$runtime/target"}
RUSTFLAGS="--cfg substrate_runtime" cargo rustc --locked --release \
    --target wasm32v1-none --target-dir "$target_dir" --manifest-path "$runtime/Cargo.toml" \
    --no-default-features --features private-fee-v38 --crate-type cdylib -- \
    -C link-arg=--export=__heap_base -C link-arg=--strip-all
mkdir -p "$(dirname "$1")"
cp "$target_dir/wasm32v1-none/release/silt_runtime.wasm" "$1"
