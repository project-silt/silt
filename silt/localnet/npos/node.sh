#!/usr/bin/env bash
# Start one node of the single-validator NPoS test chain (silt-npos-single) in Docker.
# Only containers silt-npos-*, network silt-npos and volumes silt-npos-{data,keys}-* are ever
# created or removed here.
#
# Usage: node.sh NAME [extra node args...]
#   NAME: v1, v2 or v3 (RPC on 127.0.0.1:2995{1,2,3}).
# Env: KEY=dev     insert the dev seat key One (a "generated" key: watermark starts at 0)
#      KEY=none    no key action (use whatever is in the keys volume)
#      MEM=1g
set -euo pipefail
cd "$(dirname "$0")"
NAME="$1"; shift
N="${NAME#v}"
IMAGE="${IMAGE:-silt-subtensor-toolchain:1.89}"
BIN=/target/release/node-subtensor
CHAIN=silt-npos-single
STATE="$PWD/state"; mkdir -p "$STATE"
docker network inspect silt-npos >/dev/null 2>&1 || docker network create silt-npos >/dev/null
if [ ! -s "$STATE/$CHAIN.json" ]; then
  docker run --rm -v silt-npos-target:/target:ro "$IMAGE" \
    $BIN build-spec --chain "$CHAIN" --raw --disable-default-bootnode 2>/dev/null > "$STATE/$CHAIN.json"
fi
node_key() { printf '%064x' "$((40 + $1))"; }
peer_id() {
  docker run --rm -v silt-npos-target:/target:ro "$IMAGE" sh -c \
    "printf '$(node_key "$1")' > /tmp/k && $BIN key inspect-node-key --file /tmp/k"
}
RESERVED=""
for j in 1 2 3; do
  [ -s "$STATE/peer-$j" ] || peer_id "$j" > "$STATE/peer-$j"
  RESERVED="$RESERVED /dns4/silt-npos-v$j/tcp/30333/p2p/$(cat "$STATE/peer-$j")"
done
insert=""
[ "${KEY:-none}" = dev ] && insert="$BIN seat-key insert-dev --seat-keystore-path /keys --name One >/dev/null &&"
docker rm -f "silt-npos-$NAME" >/dev/null 2>&1 || true
docker run -d --name "silt-npos-$NAME" --network silt-npos --hostname "silt-npos-$NAME" -m "${MEM:-1g}" --cpus 1 \
  -p "127.0.0.1:$((29950 + N)):9944" \
  -v silt-npos-target:/target:ro -v "$STATE:/state:ro" \
  -v "silt-npos-data-$NAME:/data" -v "silt-npos-keys-$NAME:/keys" \
  --entrypoint sh "$IMAGE" -c "mkdir -p /data /keys && $insert exec $BIN \
    --chain /state/$CHAIN.json --base-path /data --validator --name $NAME \
    --node-key $(node_key "$N") --seat-keystore-path /keys \
    --reserved-only --reserved-nodes $RESERVED \
    --rpc-external --rpc-methods unsafe --rpc-cors all \
    --trie-cache-size 67108864 --db-cache 64 \
    --no-telemetry --sync full $*" >/dev/null
echo "started silt-npos-$NAME"
