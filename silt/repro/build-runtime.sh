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
# RB-1: what was built. The lines starting with "#" are skipped by `sha256sum -c`.
echo "# commit ${SILT_COMMIT:-unknown}" >> SHA256SUMS
echo "# Cargo.lock $(sha256sum /build/Cargo.lock | cut -d' ' -f1)" >> SHA256SUMS
echo "# wasm-build-type ${WASM_BUILD_TYPE}" >> SHA256SUMS
# `build-runtime node`: also build the node, in this same environment, so the runtime it
# embeds (and writes into a genesis :code) is this wasm. A node built elsewhere embeds a wasm
# built with other paths, and genesis.py would refuse its :code against runtime_code_sha256.
if [ "${1:-}" = "node" ]; then
  cd /build
  cargo build --locked --release -p node-subtensor
  cmp "$W/node_subtensor_runtime.compact.compressed.wasm" /out/node_subtensor_runtime.compact.compressed.wasm
  cp /target/release/node-subtensor /out/
  cd /out
  sha256sum node-subtensor | tee -a SHA256SUMS
fi
echo "# arch $(uname -m)" >> SHA256SUMS
