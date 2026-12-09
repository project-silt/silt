#!/usr/bin/env bash
# Split the network: partition.sh "1 2 3" "4 5 6". Nodes run reserved-only (up.sh); each
# node drops the other group from its reserved peers over RPC, which disconnects them.
set -euo pipefail
cd "$(dirname "$0")"
A="$1"; B="$2"
rpc() { curl -s -H 'Content-Type: application/json' -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$2\",\"params\":[\"$3\"]}" "127.0.0.1:$((29940 + $1))" >/dev/null || true; }
for i in $A; do for j in $B; do rpc "$i" system_removeReservedPeer "$(cat state/peer-$j)"; rpc "$j" system_removeReservedPeer "$(cat state/peer-$i)"; done; done
echo "partitioned: [$A] | [$B]"
