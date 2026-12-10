#!/usr/bin/env bash
# Review P-1 (C1 takeover), live on silt-npos-single (silt/localnet/npos/node.sh v1 running
# with KEY=dev). Test keys and dev accounts only. Takes about 30 minutes (5 eras of 6 min).
#   Phase 1: richer candidates, one with session keys and one without, plus 10 nominators,
#            ValidatorCount 1: One (the guaranteed validator) must stay the only validator.
#   Phase 2: the keyed candidate chills, One ends its guarantee: the richer keyless
#            candidate must still not be elected (option c), so the set stays [One].
set -euo pipefail
cd "$(dirname "$0")"
IMAGE="${IMAGE:-silt-subtensor-toolchain:1.89}"
BIN=/target/release/node-subtensor
STATE="$PWD/../npos/state"
GEN=$(../npos/rpc.sh 1 chain_getBlockHash '[0]' | python3 -c 'import sys,json; print(json.load(sys.stdin)["result"])')
PQ=/target/release/examples/silt_pq  # cargo build --release -p bittensor-core --example silt_pq
KEYED=$(docker run --rm -v silt-npos-target:/target:ro "$IMAGE" $PQ address //Keyed \
  | python3 -c 'import sys,json; print(json.load(sys.stdin)["ss58"])')
# The keyed candidate's ML-DSA-65 seat key is the public dev key //Two, in a throwaway keystore.
read -r PUB POP < <(docker run --rm -v silt-npos-target:/target:ro -v "$STATE:/state:ro" "$IMAGE" sh -c "
  KS='--seat-keystore-path /tmp/ks --chain /state/silt-npos-single.json'
  KH=\$($BIN seat-key insert-dev \$KS --name Two | sed 's/key_hash: //')
  echo \$($BIN seat-key inspect \$KS --key-hash \$KH) \$($BIN seat-key sign-pop \$KS --key-hash \$KH --account $KEYED --genesis $GEN)")
docker run --rm --network silt-npos -v "$PWD/..:/w:ro" -v silt-npos-target:/target:ro -e SILT_PQ=$PQ silt-sg-py:1 \
  python /w/attacks/c1_takeover.py ws://silt-npos-v1:9944 "$PUB" "$POP"
