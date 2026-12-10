#!/usr/bin/env bash
# add_key.sh RPC_PORT STASH_URI KEYSTORE_VOLUME [IMAGE]: give a validator stash its ML-DSA-65
# session key. Generates a key in the node's seat keystore volume (test chains only), signs
# the proof of possession for the stash, and submits Seats.set_validator_key from the stash.
# Network/hosts are W6's; this only reads the chain over RPC and writes the named volume.
# Run it before starting (or restart) the node that uses KEYSTORE_VOLUME: the node loads its
# seat keys at start. Env: SPEC=raw chain spec file (required), BINVOL=binary volume
# (default silt-a13-bin-rc4, holding /node-subtensor and /silt_pq). STASH_URI is a dev URI
# (//A13-3): the stash is its fixed ML-DSA-65 dev key (silt/localnet/PQ-SIGNING.md).
set -euo pipefail
PORT="$1"; STASH_URI="$2"; VOL="$3"; IMAGE="${4:-silt-subtensor-toolchain:1.89}"
BINVOL="${BINVOL:-silt-a13-bin-rc4}"
BIN=/bin-vol/node-subtensor
rpc() { curl -s -H 'Content-Type: application/json' -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$1\",\"params\":${2:-[]}}" "127.0.0.1:$PORT"; }
GEN=$(rpc chain_getBlockHash '[0]' | python3 -c 'import sys,json; print(json.load(sys.stdin)["result"])')
SPEC="${SPEC:?SPEC=path to the raw chain spec}"
STASH=$(docker run --rm -v "$BINVOL:/bin-vol:ro" "$IMAGE" /bin-vol/silt_pq address "$STASH_URI" \
  | python3 -c 'import sys,json; print(json.load(sys.stdin)["ss58"])')
read -r PUB POP < <(docker run --rm -v "$BINVOL:/bin-vol:ro" -v "$VOL:/keys" -v "$SPEC:/spec.json:ro" "$IMAGE" sh -c "
  KS='--seat-keystore-path /keys --chain /spec.json'
  KH=\$($BIN seat-key generate \$KS | sed -n 's/key_hash: //p')
  echo \$($BIN seat-key inspect \$KS --key-hash \$KH) \$($BIN seat-key sign-pop \$KS --key-hash \$KH --account $STASH --genesis $GEN)")
docker run --rm -v "$(cd "$(dirname "$0")/.." && pwd):/w:ro" -v "$BINVOL:/bin-vol:ro" -e STASH_URI="$STASH_URI" silt-sg-py:1 \
  python /w/a13/set_key.py "${WS:-ws://host.docker.internal:$PORT}" "$PUB" "$POP"
