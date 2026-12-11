#!/usr/bin/env bash
# Start one node of the local silt-testnet rehearsal in Docker (silt/NPOS.md 5.6, 6.4).
# Only containers silt-testnet-*, network silt-testnet and volumes silt-testnet-{data,keys}-*
# are ever created or removed here.
#
# Usage: node.sh NAME [extra node args...]
#   NAME: v1, v2 or v3 (RPC on 127.0.0.1:2996{1,2,3}).
#   The spec is state/silt-testnet.raw.json (genesis.py build --out-dir state/).
#   The validator key lives only in the volume silt-testnet-keys-v1 (seat-key generate);
#   other nodes start keyless unless their keys volume was given a key.
# Env: MEM=1g, VALIDATOR=1 (default 1 for v1, 0 otherwise)
# Syncing the long-running silt-testnet from genesis needs 4 GB with default settings, or 3 GB
# with --db-cache 256 --trie-cache-size 268435456 (or --state-pruning archive): its old blocks
# have justifications only at #8, #2758 and #4741, and a node holds every unfinalized block's
# state in memory until one finalizes it (silt/RC8-UPGRADE.md).
set -euo pipefail
cd "$(dirname "$0")"
NAME="$1"; shift
N="${NAME#v}"
IMAGE="${IMAGE:-silt-subtensor-toolchain:1.89}"
BIN=/target/release/node-subtensor
STATE="$PWD/state"
SPEC=silt-testnet.raw.json
[ -s "$STATE/$SPEC" ] || { echo "missing $STATE/$SPEC" >&2; exit 1; }
docker network inspect silt-testnet >/dev/null 2>&1 || docker network create silt-testnet >/dev/null
node_key() { printf '%064x' "$((60 + $1))"; }
peer_id() {
  docker run --rm -v silt-npos-target:/target:ro "$IMAGE" sh -c \
    "printf '$(node_key "$1")' > /tmp/k && $BIN key inspect-node-key --file /tmp/k"
}
RESERVED=""
for j in 1 2 3; do
  [ -s "$STATE/peer-$j" ] || peer_id "$j" > "$STATE/peer-$j"
  RESERVED="$RESERVED /dns4/silt-testnet-v$j/tcp/30333/p2p/$(cat "$STATE/peer-$j")"
done
VALIDATOR="${VALIDATOR:-$([ "$NAME" = v1 ] && echo 1 || echo 0)}"
role=""
[ "$VALIDATOR" = 1 ] && role="--validator"
docker rm -f "silt-testnet-$NAME" >/dev/null 2>&1 || true
docker run -d --name "silt-testnet-$NAME" --network silt-testnet --hostname "silt-testnet-$NAME" \
  -m "${MEM:-1g}" --cpus 1 -p "127.0.0.1:$((29960 + N)):9944" \
  -v silt-npos-target:/target:ro -v "$STATE:/state:ro" \
  -v "silt-testnet-data-$NAME:/data" -v "silt-testnet-keys-$NAME:/keys" \
  --entrypoint sh "$IMAGE" -c "mkdir -p /data /keys && exec $BIN \
    --chain /state/$SPEC --base-path /data $role --name $NAME \
    --node-key $(node_key "$N") --seat-keystore-path /keys \
    --reserved-only --reserved-nodes $RESERVED \
    --rpc-external --rpc-methods unsafe --rpc-cors all \
    --trie-cache-size 67108864 --db-cache 64 \
    --no-telemetry --sync full $*" >/dev/null
echo "started silt-testnet-$NAME"
