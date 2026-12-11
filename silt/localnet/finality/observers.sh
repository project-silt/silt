#!/usr/bin/env bash
# Finality reaches full nodes that are NOT reserved peers (silt/NPOS.md 6.5; W6, Dec 10).
#
# One validator (silt-npos-single, dev seat key One) and three observers that know it only
# through --bootnodes: no --reserved-nodes anywhere. After DURATION seconds every observer must
# have finalized close to the validator, and the script prints each node's Silt finality
# gossip bandwidth (silt_finality_gossip_bytes_total, by direction and kind).
#
# Only containers silt-fin-*, network silt-fin and volumes silt-fin-* are created or removed.
# Usage: observers.sh            Env: DURATION=180  MEM=512m  BIN_VOLUME=silt-npos-target  BIN=/target/release/node-subtensor
set -euo pipefail
cd "$(dirname "$0")"
IMAGE="${IMAGE:-silt-subtensor-toolchain:1.89}"
VOL="${BIN_VOLUME:-silt-npos-target}"
BIN="${BIN:-/target/release/node-subtensor}"   # a volume with the binary at its root: BIN=/target/node-subtensor
DURATION="${DURATION:-180}"
MEM="${MEM:-512m}"
NODES="v o1 o2 o3"
cleanup() {
  for n in $NODES; do docker rm -f "silt-fin-$n" >/dev/null 2>&1 || true; docker volume rm "silt-fin-$n" >/dev/null 2>&1 || true; done
  docker network rm silt-fin >/dev/null 2>&1 || true
}
cleanup
trap cleanup EXIT
docker network create silt-fin >/dev/null
STATE="$(mktemp -d)"
docker run --rm -v "$VOL:/target:ro" "$IMAGE" $BIN build-spec --chain silt-npos-single --raw \
  --disable-default-bootnode 2>/dev/null > "$STATE/spec.json"
KEY=$(printf '%064x' 71)
PEER=$(docker run --rm -v "$VOL:/target:ro" "$IMAGE" sh -c "printf $KEY > /tmp/k && $BIN key inspect-node-key --file /tmp/k")
common="--chain /state/spec.json --base-path /data --no-telemetry --prometheus-external --prometheus-port 9615 \
  --unsafe-rpc-external --rpc-methods safe --rpc-cors all --db-cache 32 --trie-cache-size 16777216"
start() { # name, extra shell prefix, node args
  docker run -d --name "silt-fin-$1" --network silt-fin --hostname "silt-fin-$1" -m "$MEM" --cpus 1 \
    -v "$VOL:/target:ro" -v "$STATE:/state:ro" -v "silt-fin-$1:/data" \
    --entrypoint sh "$IMAGE" -c "mkdir -p /data/ks && $2 exec $BIN $common $3" >/dev/null
}
start v "$BIN seat-key insert-dev --seat-keystore-path /data/ks --name One >/dev/null &&" \
  "--validator --name v --node-key $KEY --seat-keystore-path /data/ks"
for o in o1 o2 o3; do
  start "$o" "" "--name $o --bootnodes /dns4/silt-fin-v/tcp/30333/p2p/$PEER"
done
echo "validator + 3 bootnode-only observers started; waiting ${DURATION}s"
sleep "$DURATION"
rpc() { docker run --rm --network silt-fin curlimages/curl -s -m 5 -H 'Content-Type: application/json' \
  -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$2\",\"params\":[${3:-}]}" "http://silt-fin-$1:9944"; }
num() { python3 -c 'import json,sys; print(int(json.load(sys.stdin)["result"]["number"],16))'; }
fin_of() { local h; h=$(rpc "$1" chain_getFinalizedHead | python3 -c 'import json,sys; print(json.load(sys.stdin)["result"])'); rpc "$1" chain_getHeader "\"$h\"" | num; }
best_of() { rpc "$1" chain_getHeader | num; }
VF=$(fin_of v); ok=1
echo "node  best  finalized  gossip bytes (per minute: in / out, by kind)"
for n in $NODES; do
  f=$(fin_of "$n"); b=$(best_of "$n")
  m=$(docker run --rm --network silt-fin curlimages/curl -s -m 5 "http://silt-fin-$n:9615/metrics" \
    | grep '^silt_finality_gossip_bytes_total' | python3 -c "
import re,sys
d={}
for l in sys.stdin:
    m=re.match(r'.*direction=\"(\w+)\",kind=\"(\w+)\".* (\d+)',l) or re.match(r'.*kind=\"(\w+)\",direction=\"(\w+)\".* (\d+)',l)
    if m: d[(m.group(1),m.group(2))]=int(m.group(3))
mins=$DURATION/60
tot=lambda k: sum(v for (a,b),v in d.items() if k in (a,b))
print('in %.0f KB/min, out %.0f KB/min; ' % (tot('in')/1024/mins, tot('out')/1024/mins)
      + ', '.join('%s %s %.0f KB/min' % (a,b,v/1024/mins) for (a,b),v in sorted(d.items()) if v))")
  echo "$n  #$b  #$f  $m"
  if [ "$n" != v ] && { [ "$f" -lt 5 ] || [ $((VF - f)) -gt 3 ]; }; then ok=0; fi
done
[ "$ok" = 1 ] && echo "PASS: every observer follows finality without being a reserved peer" \
  || { echo "FAIL: an observer lags on finality (validator finalized #$VF)"; exit 1; }
