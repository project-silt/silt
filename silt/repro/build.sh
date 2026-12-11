#!/bin/sh
# Build the Silt runtime wasm reproducibly from the checkout this script is in.
#   silt/repro/build.sh [linux/arm64|linux/amd64] [out-dir]
# Prints the SHA-256 of node_subtensor_runtime.compact.compressed.wasm: the bytes stored
# under :code, which verify_v2.py --expected-code-sha256 compares.
set -eu
PLATFORM="${1:-linux/$(uname -m | sed 's/x86_64/amd64/;s/aarch64/arm64/')}"
OUT="${2:-$PWD/silt-runtime-out}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TAG="silt-repro:1.89.0-$(echo "$PLATFORM" | tr / -)"
ARCH="$(echo "$PLATFORM" | cut -d/ -f2)"
docker build --platform "$PLATFORM" -t "$TAG" "$ROOT/silt/repro"
mkdir -p "$OUT"
# A fresh cargo home and target dir per platform: nothing from another build is reused.
docker run --rm --platform "$PLATFORM" ${REPRO_MEM:+-m "$REPRO_MEM"} \
    -e CARGO_BUILD_JOBS="${JOBS:-2}" \
    -v "$ROOT:/build:ro" \
    -v "silt-repro-cargo-$ARCH:/cargo/registry" -v "silt-repro-git-$ARCH:/cargo/git" \
    -v "silt-repro-target-$ARCH:/target" \
    -v "$OUT:/out" \
    "$TAG"
