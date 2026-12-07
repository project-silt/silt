#!/bin/sh
# Experimental chain with a distinct genesis and slot-bearing staking headers.
set -eu
fixture=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
repo=${SILT_SOURCE_REPO:-$(git -C "$fixture" rev-parse --show-toplevel)}
base=${SILT_CONTROL_IMAGE:-silt-sdk:quantum-accounts-v32}
candidate=${SILT_TRIAL_IMAGE:-silt-sdk:shared-slots-v32}
test "$base" != "$candidate"
rev=dbc82bf772be457c03fff4f71c951f03e8936d11
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
git -C "$repo" archive --output="$tmp/source.tar" "$rev" substrate/consensus substrate/election substrate/runtime substrate/sdk-node packages/silt-testnet/docker/SDK.Dockerfile
tar -xf "$tmp/source.tar" -C "$tmp"
rm "$tmp/source.tar"
(cd "$tmp" && git apply --no-index --unidiff-zero "$fixture/slots.patch")
cp "$fixture/shared_slots.rs" "$tmp/substrate/runtime/src/sdk/shared_slots.rs"
toolchain=${SILT_TOOLCHAIN:-silt-sdk-toolchain:snapshot-20261123}
# Seed this tag from the pinned operator Dockerfile's toolchain stage once.
docker image inspect "$toolchain" >/dev/null
cp "$fixture/trial.Dockerfile.in" "$tmp/Dockerfile"
docker build --network=none --progress=plain --build-arg TOOLCHAIN="$toolchain" --build-arg CONTROL="$base" --tag "$candidate" "$tmp"
