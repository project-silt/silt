#!/bin/sh
# Build the same worker image as the Stocktensor v11 localnet rehearsal.
set -eu
revision=0bd6b6913620322c631a12f8c22701c486b299c2
case "$#:${1:-}" in
    0:|1:--test-upstream) ;;
    *) echo "usage: $0 [--test-upstream]" >&2; exit 2 ;;
esac
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
checkout=$(mktemp -d)
trap 'rm -rf "$checkout"' EXIT
git -C "$checkout" init --quiet
git -C "$checkout" -c credential.helper= fetch --quiet --depth=1 \
    https://github.com/stocktensor/stocktensor-subnet.git "$revision"
git -C "$checkout" checkout --quiet --detach FETCH_HEAD
test "$(git -C "$checkout" rev-parse HEAD)" = "$revision"
dockerfile="$root/packages/silt-testnet/docker/StocktensorWorker.Dockerfile"
docker build -f "$dockerfile" --target worker \
    -t silt-stocktensor-worker:0bd6b69 "$checkout"
if [ "$#" -eq 1 ]; then
    docker build -f "$dockerfile" --target tests -t silt-stocktensor-upstream-tests:0bd6b69 "$checkout"
    docker run --pull=never --rm --network none --read-only --cap-drop ALL \
        --tmpfs /tmp:rw,nosuid,noexec silt-stocktensor-upstream-tests:0bd6b69
fi
