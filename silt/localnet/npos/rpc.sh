#!/usr/bin/env bash
# rpc.sh N METHOD [PARAMS_JSON]: JSON-RPC to silt-npos-vN from the host.
curl -s -H 'Content-Type: application/json' \
  -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$2\",\"params\":${3:-[]}}" "127.0.0.1:$((29950 + $1))"
