#!/usr/bin/env bash
# T3: a flood of new seats. Funds //Flood1 … //Flood60 from Alice, restarts n1–n3 with 20
# Flood keys each (so their nodes run probation check-ins), then bonds all 60 seats at once.
# Needs state/flood.txt ("NAME PUBHEX POPHEX" per line, made with `seat-key sign-pop`) and
# the silt-p3-py helper container (tx.py).
set -euo pipefail
cd "$(dirname "$0")"
N="${N:-60}"
docker cp tx.py silt-p3-py:/tx.py
docker cp pq.py silt-p3-py:/pq.py  # and the silt_pq binary at $SILT_PQ (PQ-SIGNING.md)
docker cp state/flood.txt silt-p3-py:/flood.txt
docker exec silt-p3-py python /tx.py fund Flood "$N" 20
names() { seq "$1" "$2" | sed 's/^/Flood/' | tr '\n' ' '; }
per=$(( N / 3 ))
SEATS_1="Node1-Seat1 Node1-Seat2 Node1-Seat3 Node1-Seat4 $(names 1 $per)" \
SEATS_2="Node2-Seat1 Node2-Seat2 Node2-Seat3 Node2-Seat4 $(names $((per + 1)) $((2 * per)))" \
SEATS_3="Node3-Seat1 Node3-Seat2 Node3-Seat3 Node3-Seat4 $(names $((2 * per + 1)) "$N")" \
NODES="${FLOOD_NODES:-1 2 3}" ./up.sh silt-local-fast
# Bond once the restarted nodes serve RPC again.
until docker exec silt-p3-py python /tx.py genesis >/dev/null 2>&1; do sleep 2; done
head -n "$N" state/flood.txt > state/flood-n.txt
docker cp state/flood-n.txt silt-p3-py:/flood-n.txt
docker exec silt-p3-py python /tx.py bond-file /flood-n.txt
