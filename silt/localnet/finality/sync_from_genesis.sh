#!/usr/bin/env bash
# A fresh node syncs from genesis past set changes and justification jumps without its
# finality task dying (rc8; W6's sync-from-genesis crash, Dec 11).
#
# The crash: a node syncing silt-testnet finalized only through the sparse justifications that
# block sync imports. One finalized ~2,700 blocks at once; the database pruned the old
# finalized block's state while the finality worker was reading it, the worker returned
# ("no finality state at #8; finality stops"), and the essential task took the node down.
# Before that its observer voter restarted every second on commits for blocks it had not
# imported ("voter stopped: chain: unknown block").
#
# Here one validator (silt-npos-single: 20-slot sessions and epochs, so a committee change and
# a stored justification about every 20 blocks) runs for WARMUP seconds. Then a fresh full node
# joins through --bootnodes with --state-pruning 8, smaller than the distance between
# justifications, so every justification it imports during sync prunes the state of the block
# finalized before it. It must sync, keep running, finalize close to the validator, and never
# log the crash or the restart loop.
#
# Only containers silt-sync-*, network silt-sync and volumes silt-sync-* are created or removed.
# Usage: sync_from_genesis.sh   Env: WARMUP=600  FOLLOW=180  MEM=768m  BIN_VOLUME=silt-npos-target
#                                    BIN=/target/release/node-subtensor
set -euo pipefail
cd "$(dirname "$0")"
IMAGE="${IMAGE:-silt-subtensor-toolchain:1.89}"
VOL="${BIN_VOLUME:-silt-npos-target}"
BIN="${BIN:-/target/release/node-subtensor}"
WARMUP="${WARMUP:-600}"
FOLLOW="${FOLLOW:-180}"
MEM="${MEM:-768m}"
NODES="v s"
cleanup() {
  for n in $NODES; do docker rm -f "silt-sync-$n" >/dev/null 2>&1 || true; docker volume rm "silt-sync-$n" >/dev/null 2>&1 || true; done
  docker network rm silt-sync >/dev/null 2>&1 || true
}
cleanup
trap cleanup EXIT
docker network create silt-sync >/dev/null
STATE="$(mktemp -d)"
docker run --rm -v "$VOL:/target:ro" "$IMAGE" $BIN build-spec --chain silt-npos-single --raw \
  --disable-default-bootnode 2>/dev/null > "$STATE/spec.json"
KEY=$(printf '%064x' 73)
PEER=$(docker run --rm -v "$VOL:/target:ro" "$IMAGE" sh -c "printf $KEY > /tmp/k && $BIN key inspect-node-key --file /tmp/k")
common="--chain /state/spec.json --base-path /data --no-telemetry --unsafe-rpc-external --rpc-methods safe \
  --rpc-cors all --db-cache 32 --trie-cache-size 16777216"
start() { # name, extra shell prefix, node args
  docker run -d --name "silt-sync-$1" --network silt-sync --hostname "silt-sync-$1" -m "$MEM" --cpus 1 \
    -v "$VOL:/target:ro" -v "$STATE:/state:ro" -v "silt-sync-$1:/data" \
    --entrypoint sh "$IMAGE" -c "mkdir -p /data/ks && $2 exec $BIN $common $3" >/dev/null
}
rpc() { docker run --rm --network silt-sync curlimages/curl -s -m 5 -H 'Content-Type: application/json' \
  -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$2\",\"params\":[${3:-}]}" "http://silt-sync-$1:9944"; }
num() { python3 -c 'import json,sys; print(int(json.load(sys.stdin)["result"]["number"],16))'; }
fin_of() { local h; h=$(rpc "$1" chain_getFinalizedHead | python3 -c 'import json,sys; print(json.load(sys.stdin)["result"])'); rpc "$1" chain_getHeader "\"$h\"" | num; }
best_of() { rpc "$1" chain_getHeader | num; }

start v "$BIN seat-key insert-dev --seat-keystore-path /data/ks --name One >/dev/null &&" \
  "--validator --name v --node-key $KEY --seat-keystore-path /data/ks"
echo "validator started; building ${WARMUP}s of chain"
sleep "$WARMUP"
echo "validator at best #$(best_of v), finalized #$(fin_of v); starting a fresh node with --state-pruning 8"
start s "" "--name s --state-pruning 8 --bootnodes /dns4/silt-sync-v/tcp/30333/p2p/$PEER"
sleep "$FOLLOW"

ok=1
if [ "$(docker inspect -f '{{.State.Running}}' silt-sync-s)" != true ]; then
  echo "FAIL: the syncing node exited ($(docker inspect -f '{{.State.ExitCode}}' silt-sync-s))"; ok=0
fi
LOG="$(docker logs silt-sync-s 2>&1)"
if grep -qE "Essential task|finality stops" <<<"$LOG"; then
  echo "FAIL: the finality task stopped:"; grep -E "Essential task|finality stops" <<<"$LOG" | head -3; ok=0
fi
restarts=$(grep -c "voter stopped" <<<"$LOG" || true)
if [ "$restarts" -gt 3 ]; then
  echo "FAIL: the voter restarted $restarts times while syncing"; ok=0
fi
if [ "$ok" = 1 ]; then
  VB=$(best_of v); VF=$(fin_of v); SB=$(best_of s); SF=$(fin_of s)
  echo "validator best #$VB finalized #$VF; synced node best #$SB finalized #$SF; voter restarts $restarts"
  if [ $((VB - SB)) -gt 3 ] || [ $((VF - SF)) -gt 3 ]; then echo "FAIL: the synced node lags"; ok=0; fi
fi
[ "$ok" = 1 ] && echo "PASS: a fresh node synced from genesis past set changes and justification jumps" \
  || { echo "--- last lines of the syncing node:"; tail -20 <<<"$LOG"; exit 1; }
