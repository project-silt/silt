#!/bin/sh
set -eu
cd "$(dirname "$0")"
out=../../../tools/silt-wallet/apps/extension/public/silt-pq/scp.wasm
GOOS=js GOARCH=wasm CGO_ENABLED=0 go build -mod=readonly -trimpath -buildvcs=false -ldflags='-s -w' -o "$out" wallet_js.go handoff_types.go handoff_wire.go handoff_header.go bonded_wallet.go
