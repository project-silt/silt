#!/usr/bin/env bash
# PQ-only localnet for N1 (silt/PQNET-N1.md §7). Runs on the build box after
# silt/pqnet/buildbox.sh has built the release node into the volume ${TARGET_VOL:-silt-pqn-target}.
#
# Chain `local` (seats One, Two, Three): validators v1..v3, and full nodes that know only the
# chain spec (bootnode v1 + its pin in `siltPqPeerPins`). Validators reserve each other with
# --pq-peer-pin. Only containers silt-pqn-*, network silt-pqn and volumes silt-pqn-data-* are
# created or removed here.
#
# Usage: run.sh [all | up | down | <test name>...]
# Tests: links wire refuse wrongpin restarts offline standby freshsync bootnode rotate rollback
# Env: OLD_BIN=/path/in/volume (previous PQ-only node build, for `rollback`),
#      PRE_N1_BIN=/path (a node without N1, e.g. rc12: must get no peers), IMAGE, MEM=1g.
# Results: state/results.txt (one PASS/FAIL/SKIP line per check).
set -uo pipefail
cd "$(dirname "$0")"
IMAGE="${IMAGE:-silt-subtensor-toolchain:1.89}"
BIN=/target/release/node-subtensor
MEM="${MEM:-1g}"
STATE="$PWD/state"; mkdir -p "$STATE/pq"
RES="$STATE/results.txt"
SEED_FILE=peer-ml-dsa-65.seed
ACK=i-have-fenced-the-primary

say() { echo "$(date -u +%T) $*"; }
result() { echo "$1 $2 ${3:-}" | tee -a "$RES"; }
dk() { docker run --rm -v ${TARGET_VOL:-silt-pqn-target}:/target:ro -v "$STATE:/state:ro" "$IMAGE" "$@"; }

# ---- identities: node key i = 0x60+i; PQ seed i = sha256("silt-pqn-localnet-<i>") -------------
node_key() { printf '%064x' "$((96 + $1))"; }
peer_id() {
  [ -s "$STATE/peer-$1" ] || dk sh -c "printf '$(node_key "$1")' > /tmp/k && $BIN key inspect-node-key --file /tmp/k" > "$STATE/peer-$1"
  cat "$STATE/peer-$1"
}
seed() { # seed NAME -> state/pq/seed-NAME (32 bytes, 0600)
  local f="$STATE/pq/seed-$1"
  [ -s "$f" ] || python3 -c "import hashlib,sys;sys.stdout.buffer.write(hashlib.sha256(b'silt-pqn-localnet-$1').digest())" > "$f"
  chmod 600 "$f"
}
pin() { # pin NAME -> pin of seed NAME, via the node's own pq-pin command
  seed "$1"
  [ -s "$STATE/pq/pin-$1" ] || dk sh -c "mkdir -p /tmp/n && cp /state/pq/seed-$1 /tmp/n/$SEED_FILE && chmod 600 /tmp/n/$SEED_FILE \
      && $BIN pq-pin --chain local --base-path /tmp/b --network-dir /tmp/n 2>/dev/null" > "$STATE/pq/pin-$1"
  cat "$STATE/pq/pin-$1"
}
addr() { echo "/dns4/silt-pqn-$1/tcp/30333/p2p/$(peer_id "$2")"; }

# ---- chain spec: raw `local`, bootnode v1, its pin in the spec -------------------------------
spec() { # spec OUT BOOT_NAME BOOT_INDEX [extra PEER=PIN ...]
  local out="$1" bname="$2" bi="$3"; shift 3
  [ -s "$STATE/local-raw.json" ] || dk $BIN build-spec --chain local --raw --disable-default-bootnode 2>/dev/null > "$STATE/local-raw.json"
  python3 - "$STATE/local-raw.json" "$STATE/$out" "$(addr "$bname" "$bi")" <<'PY'
import json, sys
spec = json.load(open(sys.argv[1])); spec["bootNodes"] = [sys.argv[3]]
json.dump(spec, open(sys.argv[2], "w"))
PY
  local pins=(--pin "$(peer_id "$bi")=$(pin "$bname")")
  for p in "$@"; do pins+=(--pin "$p"); done
  python3 -I ../../pqnet/spec-pins.py "$STATE/$out" "${pins[@]}" >/dev/null || { echo "spec-pins failed"; exit 1; }
}
chain_id() { python3 -c "import json;print(json.load(open('$STATE/spec.json'))['id'])"; }

# ---- nodes -------------------------------------------------------------------------------------
# start NAME INDEX SEED_NAME SPEC "SEAT|-" "EXTRA ARGS" [BIN] [PERSIST=1]
start() {
  local name="$1" i="$2" sname="$3" sp="$4" seat="$5" extra="$6" bin="${7:-$BIN}" persist="${8:-1}"
  local net="/data/chains/$(chain_id)/network" ks="" k="${KEY_IDX:-$i}"
  seed "$sname"
  [ "$seat" != "-" ] && ks="rm -rf /data/seat-keys && $bin seat-key insert-dev --seat-keystore-path /data/seat-keys --name $seat >/dev/null && " \
    && extra="--validator --seat-keystore-path /data/seat-keys $extra"
  docker rm -f "silt-pqn-$name" >/dev/null 2>&1
  local vol=""; [ "$persist" = 1 ] && vol="-v silt-pqn-data-$name:/data"
  docker run -d --name "silt-pqn-$name" --hostname "silt-pqn-$name" --network silt-pqn -m "$MEM" \
    -p "127.0.0.1:$((29970 + i)):9944" -p "127.0.0.1:$((29670 + i)):9615" \
    -v ${TARGET_VOL:-silt-pqn-target}:/target:ro -v "$STATE:/state:ro" $vol --entrypoint sh "$IMAGE" -c \
    "mkdir -p $net && cp /state/pq/seed-$sname $net/$SEED_FILE && chmod 600 $net/$SEED_FILE && $ks \
     exec $bin --chain /state/$sp --base-path /data --name $name --node-key $(node_key "$k") \
     --rpc-external --rpc-methods unsafe --rpc-cors all --prometheus-external --no-telemetry $extra" >/dev/null
}
# Validator i reserves the other two, pinned on the command line (v1 is also pinned by the spec).
vargs() {
  local out="" j
  for j in 1 2 3; do
    [ "$j" = "$1" ] && continue
    out="$out --reserved-nodes $(addr v$j $j) --pq-peer-pin $(peer_id $j)=$(pin v$j)"
  done
  echo "$out ${EXTRA_PINS:-}"
}
seat_of() { case "$1" in 1) echo One;; 2) echo Two;; 3) echo Three;; esac; }
start_v() { start "v$1" "$1" "${SEEDNAME:-v$1}" spec.json "$(seat_of "$1")" "$(vargs "$1")"; }

rpc() { curl -s -m 5 -H 'Content-Type: application/json' -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$2\",\"params\":${3:-[]}}" "http://127.0.0.1:$((29970 + $1))"; }
fin() { # finalized height of node i (or -1)
  local h; h=$(rpc "$1" chain_getFinalizedHead | python3 -c "import json,sys;print(json.load(sys.stdin)['result'])" 2>/dev/null) || { echo -1; return; }
  rpc "$1" chain_getHeader "[\"$h\"]" | python3 -c "import json,sys;print(int(json.load(sys.stdin)['result']['number'],16))" 2>/dev/null || echo -1
}
metric() { # metric i NAME [LABEL="v" ...] -> value (0 if absent). Matches *NAME{...} with
  # every given label, whatever the prefix (substrate_) and extra labels (chain=...).
  curl -s -m 5 "http://127.0.0.1:$((29670 + $1))/metrics" | python3 -c '
import re, sys
name, labels = sys.argv[1], sys.argv[2:]
for line in sys.stdin:
    m = re.match(r"([a-zA-Z_:][\w:]*)(\{[^}]*\})?\s+(\S+)", line)
    if m and m.group(1).endswith(name) and all(l in (m.group(2) or "") for l in labels):
        print(int(float(m.group(3)))); break
else:
    print(0)' "${@:2}"
}
wait_fin() { # wait_fin NODE ABOVE SECONDS -> 0 if finalized > ABOVE in time
  local t=0; while [ $t -lt "$3" ]; do [ "$(fin "$1")" -gt "$2" ] && return 0; sleep 3; t=$((t + 3)); done; return 1
}
hash_at() { rpc "$1" chain_getBlockHash "[$2]" | python3 -c "import json,sys;print(json.load(sys.stdin)['result'])" 2>/dev/null; }
no_conflict() { # every running node agrees on the block at height $1
  local h="$1" first="" i x
  for i in 1 2 3 4; do x=$(hash_at "$i" "$h"); [ -z "$x" ] || [ "$x" = null ] && continue
    [ -z "$first" ] && first="$x"; [ "$x" = "$first" ] || return 1; done; return 0
}
pq_links_ok() { # node i: >= N PQ peers, zero Noise links ever opened
  local pq noise; pq=$(metric "$1" silt_pqnet_peers 'transport="pq"'); noise=$(metric "$1" silt_pqnet_links_opened_total 'transport="noise"')
  [ "$pq" -ge "$2" ] && [ "$noise" = 0 ]
}

up() {
  docker network inspect silt-pqn >/dev/null 2>&1 || docker network create silt-pqn >/dev/null
  spec spec.json v1 1
  for i in 1 2 3; do start_v "$i"; done
  start n4 4 n4 spec.json - "" "$BIN" 1
  say "v1..v3 + n4 started; waiting for finality"
  wait_fin 1 2 180 || say "no finality yet"
}
down() {
  docker ps -a --format '{{.Names}}' | grep '^silt-pqn-' | xargs -r docker rm -f >/dev/null
  docker volume ls -q | grep '^silt-pqn-data-' | xargs -r docker volume rm >/dev/null
  docker network rm silt-pqn >/dev/null 2>&1 || true
}

# ---- tests -------------------------------------------------------------------------------------
t_links() {
  sleep 30
  for i in 1 2 3 4; do
    if pq_links_ok "$i" 1; then result PASS "links-n$i" "pq=$(metric $i silt_pqnet_peers 'transport="pq"') noise_opened=0"
    else result FAIL "links-n$i" "pq=$(metric $i silt_pqnet_peers 'transport="pq"') noise_opened=$(metric $i silt_pqnet_links_opened_total 'transport="noise"')"; fi
  done
  # n4 had no --pq-peer-pin: its bootnode pin came from the chain spec alone. It also has no
  # --listen-addr (sc-cli would default a non-validator to /ws; W7 N1-3).
  # (capture first: with pipefail, `docker logs | grep -q` fails when grep exits early)
  local n4log; n4log=$(docker logs silt-pqn-n4 2>&1)
  grep -q "pinned peer $(peer_id 1)" <<< "$n4log" && result PASS spec-pin-learned || result FAIL spec-pin-learned
  grep -q "/ws" <<< "$n4log" && result FAIL default-flags-observer "a /ws address in its log" \
    || { pq_links_ok 4 1 && result PASS default-flags-observer "plain TCP listen, PQ links" || result FAIL default-flags-observer; }
  local f; f=$(fin 1); wait_fin 1 "$f" 60 && result PASS finality-advances "from $f" || result FAIL finality-advances "stuck at $f"
}
t_wire() { # X25519MLKEM768 on the wire: capture v1 while n4 reconnects
  mkdir -p "$STATE/cap"; docker rm -f silt-pqn-cap >/dev/null 2>&1
  docker run -d --name silt-pqn-cap --net container:silt-pqn-v1 -v "$STATE/cap:/cap" nicolaka/netshoot \
    tcpdump -i any -U -w /cap/v1.pcap tcp port 30333 >/dev/null
  sleep 3; docker restart silt-pqn-n4 >/dev/null; sleep 25; docker rm -f silt-pqn-cap >/dev/null
  # The TLS records follow multistream-select on the same stream, so look for the handshake
  # bytes directly. ClientHello supported_groups = exactly [X25519MLKEM768 (0x11ec)]:
  #   00 0a | 00 04 | 00 02 | 11 ec
  # ServerHello key_share chose X25519MLKEM768 with its 1,120-byte share:
  #   00 33 | 04 64 | 11 ec | 04 60
  local found; found=$(python3 - "$STATE/cap/v1.pcap" <<'PY'
import sys
d = open(sys.argv[1], "rb").read()
ch = d.count(bytes.fromhex("000a0004000211ec"))
sh = d.count(bytes.fromhex("0033046411ec0460"))
print(ch, sh)
PY
)
  set -- $found
  if [ "${1:-0}" -gt 0 ] && [ "${2:-0}" -gt 0 ]; then
    result PASS wire-x25519mlkem768 "ClientHellos offering only X25519MLKEM768: $1; ServerHellos choosing it: $2"
  else result FAIL wire-x25519mlkem768 "client=${1:-0} server=${2:-0} (pcap in state/cap)"; fi
}
refuses() { # refuses NAME "ARGS" PATTERN: a node with ARGS must exit, logging PATTERN
  local out; out=$(docker run --rm --network silt-pqn -v ${TARGET_VOL:-silt-pqn-target}:/target:ro -v "$STATE:/state:ro" "$IMAGE" \
    timeout 40 $BIN --chain /state/spec.json --tmp --no-telemetry $2 2>&1); local rc=$?
  if [ $rc -ne 0 ] && [ $rc -ne 124 ] && grep -q "$3" <<< "$out"; then result PASS "refuse-$1"
  else result FAIL "refuse-$1" "rc=$rc; $(echo "$out" | grep -i 'error\|refus' | tail -1)"; fi
}
t_refuse() {
  refuses unpinned-reserved "--reserved-nodes $(addr v2 2)" "needs a post-quantum key pin"
  refuses unpinned-bootnode "--bootnodes $(addr v3 3)" "needs a post-quantum key pin"
  refuses malformed-pin "--pq-peer-pin $(peer_id 2)=xyz" "pq-peer-pin"
  refuses three-pins "--pq-peer-pin $(peer_id 2)=$(printf 'a%.0s' {1..64}) --pq-peer-pin $(peer_id 2)=$(printf 'b%.0s' {1..64}) --pq-peer-pin $(peer_id 2)=$(printf 'c%.0s' {1..64})" "pin"
  refuses ws-listen "--listen-addr /ip4/0.0.0.0/tcp/30333/ws" "/ws is refused"
  refuses libp2p-backend "--network-backend libp2p" "libp2p is refused"
  refuses hybrid-flag "--pq-network hybrid" "pq-network"
}
t_wrongpin() { # a fresh node whose spec has a wrong pin for v1 must not link to v1
  spec spec-wrong.json v1 1
  python3 - "$STATE/spec-wrong.json" "$(peer_id 1)" <<'PY'
import json, sys
s = json.load(open(sys.argv[1])); s["properties"]["siltPqPeerPins"][sys.argv[2]] = ["00" * 32]
json.dump(s, open(sys.argv[1], "w"))
PY
  start n5 5 n5 spec-wrong.json - "" "$BIN" 0; sleep 40
  local mism; mism=$(metric 5 silt_pqnet_refusals_total 'reason="pin_mismatch"')
  if [ "$mism" -gt 0 ] && [ "$(metric 5 silt_pqnet_peer_links "peer_id=\"$(peer_id 1)\"" 'transport="pq"')" = 0 ]; then
    result PASS wrong-pin "pin_mismatch=$mism, no link to v1"
  else result FAIL wrong-pin "pin_mismatch=$mism"; fi
  docker rm -f silt-pqn-n5 >/dev/null
}
t_restarts() { # validators restarted one at a time, finality watched
  local i f t0
  for i in 1 2 3; do
    f=$(fin 4); t0=$(date +%s); docker restart "silt-pqn-v$i" >/dev/null
    if wait_fin 4 "$((f + 2))" 180 && sleep 20 && pq_links_ok "$i" 2; then
      result PASS "restart-v$i" "finality past $((f + 2)) in $(( $(date +%s) - t0 ))s; v$i has 2+ PQ peers"
    else result FAIL "restart-v$i" "finalized $(fin 4), was $f"; fi
  done
}
t_offline() { # one validator offline 2 min, back again; no conflicting finality
  local f; f=$(fin 1); docker stop silt-pqn-v3 >/dev/null; sleep 120
  local during; during=$(fin 1)
  docker start silt-pqn-v3 >/dev/null
  if wait_fin 3 "$during" 180 && wait_fin 1 "$((during + 2))" 180 && no_conflict "$during"; then
    result PASS offline-v3 "finalized $f -> $during while down (2 of 3 seats), resumed, v3 caught up"
  else result FAIL offline-v3 "before $f during $during now v1=$(fin 1) v3=$(fin 3)"; fi
}
t_standby() { # v3 fenced for good; standby v3b (new node key + new PQ key) signs with seat Three
  local f; docker rm -f silt-pqn-v3 >/dev/null; f=$(fin 1)
  KEY_IDX=13 start v3b 3 v3b spec.json Three "$(vargs 3) ${STANDBY_ARGS---first-use-of-key $ACK}" "$BIN" 0
  # v1/v2 reserve the old v3 only; v3b dials them (pinned on its side) and they accept it as an
  # unpinned PQ peer (PQN-2), which is what a standby with a fresh identity looks like.
  if wait_fin 1 "$((f + 3))" 300 && pq_links_ok 3 2; then result PASS standby-v3b "finality resumed past $((f + 3))"
  else result FAIL standby-v3b "finalized $(fin 1), was $f"; fi
  docker rm -f silt-pqn-v3b >/dev/null; start_v 3; wait_fin 3 "$f" 180
}
t_freshsync() { # a node with only the spec syncs from zero to the finalized tip
  local target; target=$(fin 1)
  start n6 6 n6 spec.json - "" "$BIN" 0
  local t=0; while [ $t -lt 300 ]; do [ "$(fin 6)" -ge "$target" ] && break; sleep 5; t=$((t + 5)); done
  if [ "$(fin 6)" -ge "$target" ] && no_conflict "$target"; then result PASS fresh-sync "reached $target in ${t}s"
  else result FAIL fresh-sync "at $(fin 6) of $target"; fi
  docker rm -f silt-pqn-n6 >/dev/null
}
t_bootnode() { # a new spec naming v2 as the bootnode; a fresh node joins through it
  spec spec-boot2.json v2 2
  local target; target=$(fin 1)
  start n7 7 n7 spec-boot2.json - "" "$BIN" 0
  local t=0; while [ $t -lt 300 ]; do [ "$(fin 7)" -ge "$target" ] && break; sleep 5; t=$((t + 5)); done
  [ "$(fin 7)" -ge "$target" ] && result PASS bootnode-change "via v2, ${t}s" || result FAIL bootnode-change "at $(fin 7) of $target"
  docker rm -f silt-pqn-n7 >/dev/null
}
t_rotate() { # rotate v2's PQ key with two pins: peers learn old+new, then v2 switches
  EXTRA_PINS="--pq-peer-pin $(peer_id 2)=$(pin v2-new)"
  local i; for i in 1 3; do start_v "$i"; done; unset EXTRA_PINS; sleep 30
  SEEDNAME=v2-new start_v 2; unset SEEDNAME
  local f; f=$(fin 4)
  if wait_fin 4 "$((f + 2))" 180 && sleep 20 && pq_links_ok 2 2; then result PASS key-rotation "v2 on its new key, linked to v1 and v3"
  else result FAIL key-rotation "v2 pq=$(metric 2 silt_pqnet_peers 'transport="pq"')"; fi
}
t_rollback() {
  if [ -n "${OLD_BIN:-}" ]; then
    local f; f=$(fin 1)
    start v2 2 v2 spec.json Two "$(vargs 2)" "$OLD_BIN"
    if wait_fin 1 "$((f + 2))" 180 && sleep 20 && pq_links_ok 2 2; then result PASS rollback-previous-pq "v2 on $OLD_BIN"
    else result FAIL rollback-previous-pq; fi
    start_v 2
  else result SKIP rollback-previous-pq "set OLD_BIN"; fi
  if [ -n "${PRE_N1_BIN:-}" ]; then # a node without N1 (Noise only) must get no peers
    docker rm -f silt-pqn-old >/dev/null 2>&1
    docker run -d --name silt-pqn-old --network silt-pqn -p 127.0.0.1:29979:9944 -v ${TARGET_VOL:-silt-pqn-target}:/target:ro \
      -v "$STATE:/state:ro" --entrypoint "$PRE_N1_BIN" "$IMAGE" --chain /state/spec.json --tmp --no-telemetry \
      --rpc-external --rpc-methods unsafe --bootnodes "$(addr v1 1)" >/dev/null
    sleep 40
    local peers; peers=$(rpc 9 system_health | python3 -c "import json,sys;print(json.load(sys.stdin)['result']['peers'])" 2>/dev/null)
    [ "${peers:-x}" = 0 ] && result PASS pre-n1-node-isolated || result FAIL pre-n1-node-isolated "peers=${peers:-?}"
    docker rm -f silt-pqn-old >/dev/null
  else result SKIP pre-n1-node-isolated "set PRE_N1_BIN"; fi
}

case "${1:-all}" in
  up) up ;;
  down) down ;;
  all)
    : > "$RES"; down; up
    for t in links wire refuse wrongpin restarts offline standby freshsync bootnode rotate rollback; do say "== $t"; "t_$t"; done
    say "results:"; cat "$RES"; grep -q '^FAIL' "$RES" && exit 1 ;;
  *) for t in "$@"; do say "== $t"; "t_$t"; done ;;
esac
