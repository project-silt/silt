#!/bin/sh
# Build the Silt runtime wasm reproducibly from the checkout this script is in.
#   silt/repro/build.sh [linux/amd64] [out-dir] [node]
# With "node", the node binary is built too, in the same environment (it embeds this runtime).
# Prints the SHA-256 of node_subtensor_runtime.compact.compressed.wasm: the bytes stored
# under :code, which verify_v2.py --expected-code-sha256 compares.
set -eu
# linux/amd64 is the canonical platform; linux/arm64 builds differ (silt/REPRODUCIBLE.md 2).
PLATFORM="${1:-linux/amd64}"
OUT="${2:-$PWD/silt-runtime-out}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TAG="silt-repro:1.89.0-$(echo "$PLATFORM" | tr / -)"
ARCH="$(echo "$PLATFORM" | cut -d/ -f2)"
docker build --platform "$PLATFORM" -t "$TAG" "$ROOT/silt/repro"
mkdir -p "$OUT"
# A fresh cargo home and target dir per platform: nothing from another build is reused.
docker run --rm --platform "$PLATFORM" ${REPRO_MEM:+-m "$REPRO_MEM"} \
    -e CARGO_BUILD_JOBS="${JOBS:-2}" \
    ${WASM_BUILD_TYPE:+-e WASM_BUILD_TYPE="$WASM_BUILD_TYPE"} \
    -v "$ROOT:/build:ro" \
    -v "silt-repro-cargo-$ARCH:/cargo/registry" -v "silt-repro-git-$ARCH:/cargo/git" \
    -v "silt-repro-target-$ARCH:/target" \
    -v "$OUT:/out" \
    "$TAG" ${3:-}
