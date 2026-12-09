#!/usr/bin/env bash
# Undo partition.sh: every running node gets all six nodes back as reserved peers.
set -uo pipefail
cd "$(dirname "$0")"
rpc() { curl -s -H 'Content-Type: application/json' -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$2\",\"params\":[\"$3\"]}" "127.0.0.1:$((29940 + $1))" >/dev/null || true; }
for i in 1 2 3 4 5 6; do for j in 1 2 3 4 5 6; do
  [ "$i" = "$j" ] || rpc "$i" system_addReservedPeer "/dns4/silt-p3-n$j/tcp/30333/p2p/$(cat state/peer-$j)"
done; done
echo "healed"
