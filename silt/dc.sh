#!/bin/bash
# run a command in the subtensor toolchain container
exec docker run --rm -m ${DC_MEM:-5500m} -v "$(cd "$(dirname "$0")/.." && pwd):/src" -v silt-subtensor-cargo:/usr/local/cargo/registry -v silt-subtensor-git:/usr/local/cargo/git -v silt-subtensor-target:/target -v silt-subtensor-rustup:/usr/local/rustup -e CARGO_TARGET_DIR=/target -e WASM_BUILD_WORKSPACE_HINT=/src -e CARGO_BUILD_JOBS=${JOBS:-4} ${SKIP_WASM_BUILD:+-e SKIP_WASM_BUILD=1} -w /src silt-subtensor-toolchain:1.89 bash -c "$*"
