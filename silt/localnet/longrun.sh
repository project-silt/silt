#!/usr/bin/env bash
# Long run (PHASE3.md 12.4): six nodes on silt-local-long (mainnet timing: 30 s rounds) for
# HOURS hours (default 24). Every 2 hours one random node restarts (database kept). Light
# load: one transfer a minute. Writes state/long/:
#   watch.jsonl   every node's best/finalized each second, and finalized-hash conflicts
#   hourly.jsonl  per node and hour: heads, RSS, finality gossip byte counters
#   restarts.txt  which node restarted when
#   summary.txt   end results (lag, slot fill, stored bytes, events, conservation)
# Needs the silt-p3-py container (tx.py copied in). Start it detached; it takes HOURS.
set -uo pipefail
cd "$(dirname "$0")"
HOURS="${HOURS:-24}"
OUT=state/long; mkdir -p "$OUT"
CHAIN=silt-local-long
N1_EXTRA="--state-pruning archive --blocks-pruning archive"
# Substrate's default trie cache and database cache are 1 GiB each and fill as blocks are
# imported; in 1 GB containers that ends in an OOM kill after about 7 hours (first attempt).
NODE_ARGS="${NODE_ARGS:---trie-cache-size 67108864 --db-cache 64}"
unset SEATS_1 SEATS_2 SEATS_3 SEATS_4 SEATS_5 SEATS_6
tx() { docker exec silt-p3-py python /tx.py "$@"; }
hourly() {
  for i in 1 2 3 4 5 6; do
    rss=$(docker stats --no-stream --format '{{.MemUsage}}' "silt-p3-n$i" 2>/dev/null | cut -d/ -f1)
    gossip=$(curl -s "127.0.0.1:$((29610 + i))/metrics" | awk '/^silt_finality_gossip_bytes_total/ {
      match($0, /direction="[a-z]+"/); d=substr($0, RSTART+11, RLENGTH-12);
      match($0, /kind="[a-z_]+"/); k=substr($0, RSTART+6, RLENGTH-7);
      printf "\"%s_%s\":%s,", d, k, $NF }')
    printf '{"t":%s,"hour":%s,"node":%s,"rss":"%s",%s"status":%s}\n' "$(date +%s)" "$1" "$i" "$rss" "$gossip" \
      "$(python3 check.py status 2>/dev/null | sed -n "${i}p")"
  done >> "$OUT/hourly.jsonl"
}

PERSIST=1 EXTRA_1="$N1_EXTRA" ./up.sh "$CHAIN" $NODE_ARGS > /dev/null
date +%s > "$OUT/start"
sleep 60
python3 check.py watch $((HOURS * 3600)) "$OUT/watch.jsonl" > "$OUT/watch.out" 2>&1 &
WATCH=$!
( k=0; while true; do sleep 60; tx transfer $((k % 10)) > /dev/null 2>&1; k=$((k + 1)); done ) &
LOAD=$!
hourly 0
for h in $(seq 1 "$HOURS"); do
  sleep 3600
  hourly "$h"
  if [ $((h % 2)) -eq 0 ] && [ "$h" -lt "$HOURS" ]; then
    i=$((RANDOM % 6 + 1)); extra=""; [ "$i" = 1 ] && extra="$N1_EXTRA"
    echo "$(date +%s) hour $h restart n$i" >> "$OUT/restarts.txt"
    PERSIST=1 NODES="$i" EXTRA_1="$extra" ./up.sh "$CHAIN" $NODE_ARGS > /dev/null
  fi
done
kill "$LOAD" 2>/dev/null
wait "$WATCH"
date +%s > "$OUT/end"

{
  echo "== conflicts: $(tail -1 "$OUT/watch.out")"
  echo "== finality lag (s): $(python3 check.py lag "$OUT/watch.jsonl" "$(($(cat "$OUT/start") + 600))")"
  B0=$(head -1 "$OUT/hourly.jsonl" | python3 -c 'import sys,json; print(json.load(sys.stdin)["status"]["best"])')
  HEAD=$(python3 check.py status | head -1 | python3 -c 'import sys,json; print(json.load(sys.stdin)["best"])')
  echo "== blocks $B0..$HEAD over $(( $(cat "$OUT/end") - $(cat "$OUT/start") )) s"
  echo "== events:"; tx events $((HEAD - B0)) | awk '{print $2}' | sort | uniq -c
  echo "== reward conservation: $(tx conservation "$((B0 + 1))" "$HEAD")"
  for i in 1 2 3 4 5 6; do echo "n$i panics: $(docker logs "silt-p3-n$i" 2>&1 | grep -ci panicked)"; done
  echo "== stored consensus bytes (n1 database; n1 stopped meanwhile):"
  docker stop silt-p3-n1 > /dev/null
  docker run --rm -v silt-subtensor-target:/target:ro -v "$PWD/state:/state:ro" -v silt-p3-data-n1:/data \
    silt-subtensor-toolchain:1.89 /target/release/node-subtensor measure-consensus-bytes \
    --chain "/state/$CHAIN.json" --base-path /data $N1_EXTRA --from "$((B0 + 1))" --to "$HEAD"
  PERSIST=1 NODES=1 EXTRA_1="$N1_EXTRA" ./up.sh "$CHAIN" $NODE_ARGS > /dev/null
} > "$OUT/summary.txt" 2>&1
echo LONGRUN-DONE >> "$OUT/summary.txt"
