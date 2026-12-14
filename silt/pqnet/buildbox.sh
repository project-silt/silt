#!/usr/bin/env bash
# N1 build-box run (silt/PQNET-N1.md §7): build the release node, run the node-crate pqnet
# tests and the litep2p N1 tests, check the pin test vector, then the PQ-only localnet.
# Run on the build box (e.g. silt-repro-tmp, 16 GB) from a checkout of silt/pqnet-n1:
#     bash silt/pqnet/buildbox.sh            # everything
#     STEPS="build nodetests" bash silt/pqnet/buildbox.sh
# Needs Docker and network. Output: silt/pqnet/out/<step>.log and a summary at the end.
# Only touches: images silt-subtensor-toolchain:1.89, volumes silt-pqn-*, containers silt-pqn-*.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"; cd "$ROOT"
OUT="$ROOT/silt/pqnet/out"; mkdir -p "$OUT"
IMAGE=silt-subtensor-toolchain:1.89
STEPS="${STEPS:-openssl build nodetests litep2p vector localnet}"
JOBS="${JOBS:-$(nproc)}"
SUMMARY="$OUT/summary.txt"; : > "$SUMMARY"
note() { echo "$(date -u +%FT%TZ) $*" | tee -a "$SUMMARY"; }
cargo_run() { # cargo_run LOG SUBDIR ARGS...
  local log="$1" sub="$2"; shift 2
  docker run --rm --name silt-pqn-cargo -m "${CARGO_MEM:-12g}" \
    -v "$ROOT:/src" -v silt-pqn-cargo:/usr/local/cargo/registry -v silt-pqn-git:/usr/local/cargo/git \
    -v ${TARGET_VOL:-silt-pqn-target}:/target -e CARGO_TARGET_DIR=/target -e WASM_BUILD_WORKSPACE_HINT=/src -e CARGO_BUILD_JOBS="$JOBS" \
    -w "/src/$sub" "$IMAGE" "$@" > "$OUT/$log.log" 2>&1
}
step() { case " $STEPS " in *" $1 "*) return 0;; *) return 1;; esac; }

note "commit $(git rev-parse HEAD 2>/dev/null || cat .commit 2>/dev/null) jobs $JOBS"
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -t "$IMAGE" -f silt/toolchain.Dockerfile silt

if step openssl; then # fills vendor/openssl-src/openssl from the signed tarball and proves it
  sh silt/openssl/verify-openssl.sh --fetch > "$OUT/openssl.log" 2>&1 && note "PASS openssl: $(grep -c . "$OUT/openssl.log") lines, $(grep '^signature' "$OUT/openssl.log")" \
    || { note "FAIL openssl (see out/openssl.log)"; exit 1; }
fi
if step build; then
  cargo_run build . cargo build --locked --release -p node-subtensor \
    && note "PASS build: $(docker run --rm -v ${TARGET_VOL:-silt-pqn-target}:/target alpine sha256sum /target/release/node-subtensor)" \
    || { note "FAIL build (out/build.log)"; exit 1; }
fi
if step nodetests; then
  cargo_run nodetests . cargo test --locked --release -p node-subtensor pqnet \
    && note "PASS nodetests: $(grep 'test result' "$OUT/nodetests.log" | head -3 | tr '\n' ' ')" \
    || note "FAIL nodetests (out/nodetests.log)"
fi
if step litep2p; then
  cp Cargo.lock vendor/litep2p/Cargo.lock
  cargo_run litep2p vendor/litep2p cargo test --release --features websocket silt_pq \
    && note "PASS litep2p: $(grep 'test result' "$OUT/litep2p.log" | tr '\n' ' ')" \
    || note "FAIL litep2p (out/litep2p.log)"
fi
if step vector; then # shared pin test vector: seed 00..1f
  want=b8b62131bfbe84433efb2273d7f5b87f7a22854a2cfd366fc2aead86d837c52d
  mkdir -p "$OUT/vector"; python3 -c "import sys;sys.stdout.buffer.write(bytes(range(32)))" > "$OUT/vector/peer-ml-dsa-65.seed"
  chmod 600 "$OUT/vector/peer-ml-dsa-65.seed"
  got=$(docker run --rm -v ${TARGET_VOL:-silt-pqn-target}:/target:ro -v "$OUT/vector:/v:ro" "$IMAGE" sh -c \
    "mkdir -p /tmp/n && cp /v/peer-ml-dsa-65.seed /tmp/n/ && chmod 600 /tmp/n/peer-ml-dsa-65.seed \
     && /target/release/node-subtensor pq-pin --chain local --base-path /tmp/b --network-dir /tmp/n 2>/dev/null")
  [ "$got" = "$want" ] && note "PASS pin test vector" || note "FAIL pin test vector: got $got want $want"
fi
if step localnet; then
  bash silt/localnet/pqnet/run.sh all > "$OUT/localnet.log" 2>&1 && note "PASS localnet" || note "FAIL localnet"
  sed 's/^/    /' silt/localnet/pqnet/state/results.txt >> "$SUMMARY" || true
  bash silt/localnet/pqnet/run.sh down || true
fi
echo; cat "$SUMMARY"
