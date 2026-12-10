#!/usr/bin/env bash
# heads.sh N: "best finalized" block numbers of silt-npos-vN.
cd "$(dirname "$0")"
best=$(./rpc.sh "$1" chain_getHeader | python3 -c 'import sys,json; print(int(json.load(sys.stdin)["result"]["number"],16))' 2>/dev/null || echo -)
fh=$(./rpc.sh "$1" chain_getFinalizedHead | python3 -c 'import sys,json; print(json.load(sys.stdin)["result"])' 2>/dev/null || echo)
fin=$(./rpc.sh "$1" chain_getHeader "[\"$fh\"]" | python3 -c 'import sys,json; print(int(json.load(sys.stdin)["result"]["number"],16))' 2>/dev/null || echo -)
echo "$best $fin"
