#!/usr/bin/env bash
# A node that falls behind and imports slowly still finalizes (rc9b; W6's val8, Dec 11).
#
# val8 restarted on rc9 about 150 rounds behind and never finalized again: the validator's
# commits and catch-ups target the block it has just produced, a commit is gossiped in one hop
# while the block needs an announcement, a request and an import, so on val8 they arrived
# before their blocks; rc8c/rc9 dropped such commits for good, and the voter rejected the
# catch-ups. rc9b holds them until the blocks are imported.
#
# One validator (silt-npos-single) and a second node with only a quarter of a CPU, so its
# imports lag behind gossip. The second node runs, is stopped for DOWN seconds (it falls
# behind by rounds and blocks), then restarts. Within FOLLOW seconds it must finalize within
# 3 blocks of the validator, and keep up.
#
# Only containers silt-sync-*, network silt-sync and volumes silt-sync-* are created or removed.
# NETEM_MS=2000 also delays everything the slow node sends (after its restart) by that much,
# from a sidecar container sharing its network (alpine + iproute2-tc, NET_ADMIN on the
# sidecar only): its block requests go out late, a gossiped commit does not wait for one, so
# commits reliably arrive before their blocks. SLOW_VALIDATOR=1 runs it as val8 was: with
# --validator and a seat key that is not seated (Two).
# Usage: restart_behind.sh   Env: WARMUP=120 DOWN=180 FOLLOW=240 MEM=512m SLOW_CPUS=0.25
#                                 NETEM_MS=0 SLOW_VALIDATOR=0
#                                 BIN_VOLUME=silt-npos-target BIN=/target/release/node-subtensor
set -euo pipefail
cd "$(dirname "$0")"
IMAGE="${IMAGE:-silt-subtensor-toolchain:1.89}"
VOL="${BIN_VOLUME:-silt-npos-target}"
BIN="${BIN:-/target/release/node-subtensor}"
WARMUP="${WARMUP:-120}"
DOWN="${DOWN:-180}"
SLOW_CPUS="${SLOW_CPUS:-0.25}"
NETEM_MS="${NETEM_MS:-0}"
SLOW_VALIDATOR="${SLOW_VALIDATOR:-0}"
FOLLOW="${FOLLOW:-240}"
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
start() { # name, extra shell prefix, node args  (CPUS: cpu share)
  docker run -d --name "silt-sync-$1" --network silt-sync --hostname "silt-sync-$1" -m "$MEM" --cpus "${CPUS:-1}" \
    -v "$VOL:/target:ro" -v "$STATE:/state:ro" -v "silt-sync-$1:/data" \
    --entrypoint sh "$IMAGE" -c "mkdir -p /data/ks && $2 exec $BIN $common $3" >/dev/null
}
rpc() { docker run --rm --network silt-sync curlimages/curl -s -m 5 -H 'Content-Type: application/json' \
  -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$2\",\"params\":[${3:-}]}" "http://silt-sync-$1:9944"; }
num() { python3 -c 'import json,sys; print(int(json.load(sys.stdin)["result"]["number"],16))'; }
fin_of() { local h; h=$(rpc "$1" chain_getFinalizedHead | python3 -c 'import json,sys; print(json.load(sys.stdin)["result"])'); rpc "$1" chain_getHeader "\"$h\"" | num; }
best_of() { rpc "$1" chain_getHeader | num; }
# From the node's own log (its RPC answers late under NETEM_MS): the last informant line.
log_num() { docker logs --tail 50 "silt-sync-$1" 2>&1 | grep -oE "$2 #[0-9]+" | tail -1 | grep -oE "[0-9]+"; }

start v "$BIN seat-key insert-dev --seat-keystore-path /data/ks --name One >/dev/null &&" \
  "--validator --name v --node-key $KEY --seat-keystore-path /data/ks"
if [ "$SLOW_VALIDATOR" = 1 ]; then
  CPUS=$SLOW_CPUS start s "$BIN seat-key insert-dev --seat-keystore-path /data/ks --name Two >/dev/null 2>&1;" \
    "--name s --validator --node-key $(printf %064x 74) --seat-keystore-path /data/ks --bootnodes /dns4/silt-sync-v/tcp/30333/p2p/$PEER"
else
  CPUS=$SLOW_CPUS start s "" "--name s --bootnodes /dns4/silt-sync-v/tcp/30333/p2p/$PEER"
fi
echo "validator and a slow node (${SLOW_CPUS} CPU) started; running ${WARMUP}s"
sleep "$WARMUP"
echo "slow node finalized #$(log_num s finalized) (validator #$(fin_of v)); stopping it for ${DOWN}s"
docker stop silt-sync-s >/dev/null
sleep "$DOWN"
docker start silt-sync-s >/dev/null
if [ "$NETEM_MS" != 0 ]; then
  docker run --rm --net container:silt-sync-s --cap-add NET_ADMIN alpine:3 \
    sh -c "apk add -q iproute2-tc >/dev/null && tc qdisc replace dev eth0 root netem delay ${NETEM_MS}ms" \
    && echo "slow node: outgoing traffic delayed ${NETEM_MS} ms"
fi
echo "restarted the slow node; validator at best #$(best_of v), finalized #$(fin_of v)"
sleep "$FOLLOW"

ok=1
if [ "$(docker inspect -f '{{.State.Running}}' silt-sync-s)" != true ]; then
  echo "FAIL: the slow node exited"; ok=0
fi
LOG="$(docker logs silt-sync-s 2>&1)"
if [ "$ok" = 1 ]; then
  VB=$(best_of v); VF=$(fin_of v); SB=$(log_num s best:); SF=$(log_num s finalized)
  echo "validator best #$VB finalized #$VF; slow node best #$SB finalized #$SF"
  if [ $((VF - SF)) -gt 3 ]; then echo "FAIL: the slow node's finality is stuck or lags"; ok=0; fi
fi
[ "$ok" = 1 ] && echo "PASS: a slow node restarted behind finalizes again" \
  || { echo "--- last finality lines of the slow node:"; grep -iE "finality|commit" <<<"$LOG" | tail -10; exit 1; }
