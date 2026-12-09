#!/usr/bin/env bash
# Start a 6-node Silt network in Docker: containers silt-p3-n1 … silt-p3-n6 on network
# silt-p3, each holding 4 seats (//Node{i}-Seat{j}). Only containers and networks named
# silt-p3* are ever created or removed by these scripts.
#
# Usage: up.sh [chain] [extra node args...]
#   chain: silt-local-fast (default) or silt-local-long
# Env: NODES="1 2 3 4 5 6" (which nodes to start), SEATS_<i>="Node1-Seat1 …" (override a
#      node's seats; the keystore is rebuilt from this list on every start, so no test key
#      lingers on a node), EXTRA_<i>="--flag" (extra args for one node), MEM=1g, CPUS=1,
#      PERSIST=1 (keep each node's database and vote journal in the Docker volume
#      silt-p3-data-n<i> across restarts, as a real node does; default: a restart starts
#      from an empty database, the harder case).
set -euo pipefail
cd "$(dirname "$0")"
CHAIN="${1:-silt-local-fast}"; shift || true
IMAGE="${IMAGE:-silt-subtensor-toolchain:1.89}"
# Nodes run in silt-p3-node:1 (the toolchain image plus iptables, for partition.sh) when it
# exists: docker build -t silt-p3-node:1 - <<< $'FROM silt-subtensor-toolchain:1.89\nRUN apt-get update && apt-get install -y iptables'
NODE_IMAGE="$IMAGE"; docker image inspect silt-p3-node:1 >/dev/null 2>&1 && NODE_IMAGE=silt-p3-node:1
NODES="${NODES:-1 2 3 4 5 6}"
MEM="${MEM:-1g}"; CPUS="${CPUS:-1}"
BIN=/target/release/node-subtensor
STATE="$PWD/state"
mkdir -p "$STATE"

docker network inspect silt-p3 >/dev/null 2>&1 || docker network create silt-p3 >/dev/null

# Raw chain spec, built once per chain.
if [ ! -s "$STATE/$CHAIN.json" ]; then
  docker run --rm -v silt-subtensor-target:/target:ro "$IMAGE" \
    $BIN build-spec --chain "$CHAIN" --raw --disable-default-bootnode 2>/dev/null > "$STATE/$CHAIN.json"
fi

# Fixed node keys so peer ids are stable: node i uses 32 bytes of 0x0i.
node_key() { printf '%064x' "$1"; }
peer_id() {
  docker run --rm -v silt-subtensor-target:/target:ro "$IMAGE" sh -c \
    "printf '$(node_key "$1")' > /tmp/k && $BIN key inspect-node-key --file /tmp/k"
}
# Every node peers only with the six fixed nodes (reserved-only), so partition.sh and heal.sh
# can split and join the network over RPC while every node stays reachable.
RESERVED=""
for j in 1 2 3 4 5 6; do
  [ -s "$STATE/peer-$j" ] || peer_id "$j" > "$STATE/peer-$j"
  RESERVED="$RESERVED /dns4/silt-p3-n$j/tcp/30333/p2p/$(cat "$STATE/peer-$j")"
done

for i in $NODES; do
  name="silt-p3-n$i"
  docker rm -f "$name" >/dev/null 2>&1 || true
  seats_var="SEATS_$i"; extra_var="EXTRA_$i"
  seats="${!seats_var:-Node$i-Seat1 Node$i-Seat2 Node$i-Seat3 Node$i-Seat4}"
  extra="${!extra_var:-}"
  inserts=""
  for s in $seats; do
    inserts="$inserts $BIN seat-key insert-dev --seat-keystore-path /data/seat-keys --name $s >/dev/null &&"
  done
  docker run -d --name "$name" --network silt-p3 --hostname "$name" -m "$MEM" --cpus "$CPUS" --cap-add NET_ADMIN \
    -p "127.0.0.1:$((29940 + i)):9944" -p "127.0.0.1:$((29610 + i)):9615" \
    -v silt-subtensor-target:/target:ro -v "$STATE:/state:ro" ${PERSIST:+-v "silt-p3-data-n$i:/data"} \
    --entrypoint sh "$NODE_IMAGE" -c "mkdir -p /data && rm -rf /data/seat-keys && $inserts exec $BIN \
      --chain /state/$CHAIN.json --base-path /data --validator --name n$i \
      --node-key $(node_key "$i") --seat-keystore-path /data/seat-keys \
      --reserved-only --reserved-nodes $RESERVED \
      --rpc-external --rpc-methods unsafe --rpc-cors all --prometheus-external \
      --no-telemetry --sync full $extra $*" >/dev/null
  echo "started $name (seats: $seats)"
done
