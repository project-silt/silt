#!/bin/sh
# Runs inside the silt-repro image: the source is mounted read-only at /build, the build
# goes to /target (a volume), and the results to /out. See silt/REPRODUCIBLE.md.
set -eu
SYSROOT="$(rustc --print sysroot)"
# Every absolute path the compiler could embed (panic locations, debug strings) is mapped to
# a fixed, host-independent prefix. The sysroot differs by host triple
# (1.89.0-x86_64-unknown-linux-gnu vs 1.89.0-aarch64-unknown-linux-gnu): that alone made two
# builds of the same commit differ (rc9c vs rc9d).
export WASM_BUILD_RUSTFLAGS="--remap-path-prefix=/build=/silt --remap-path-prefix=/cargo=/cargo --remap-path-prefix=${SYSROOT}=/rustc/1.89.0"
rustc --version
cargo --version
echo "sysroot ${SYSROOT}"
cd /build
cargo build --locked --release -p node-subtensor-runtime
W=/target/release/wbuild/node-subtensor-runtime
mkdir -p /out
cp "$W/node_subtensor_runtime.compact.compressed.wasm" /out/
cp "$W/node_subtensor_runtime.compact.wasm" /out/
cd /out
sha256sum node_subtensor_runtime.compact.compressed.wasm node_subtensor_runtime.compact.wasm | tee SHA256SUMS
echo "arch $(uname -m)" >> SHA256SUMS
