#!/bin/sh
# Build Silt's authenticated Stocktensor distribution on the pinned upstream source.
set -eu
revision=0bd6b6913620322c631a12f8c22701c486b299c2
case "$#:${1:-}" in
    0:|1:--test-upstream) ;;
    *) echo "usage: $0 [--test-upstream]" >&2; exit 2 ;;
esac
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
if [ "$#" -eq 1 ] || ! docker image inspect silt-stocktensor-worker:0bd6b69 >/dev/null 2>&1; then
    checkout=$(mktemp -d)
    trap 'rm -rf "$checkout"' EXIT
    git -C "$checkout" init --quiet
    git -C "$checkout" -c credential.helper= fetch --quiet --depth=1 \
        https://github.com/stocktensor/stocktensor-subnet.git "$revision"
    git -C "$checkout" checkout --quiet --detach FETCH_HEAD
    test "$(git -C "$checkout" rev-parse HEAD)" = "$revision"
    dockerfile="$root/packages/silt-testnet/docker/StocktensorWorker.Dockerfile"
    docker build -f "$dockerfile" --target worker -t silt-stocktensor-worker:0bd6b69 "$checkout"
    if [ "$#" -eq 1 ]; then
        docker build -f "$dockerfile" --target tests -t silt-stocktensor-upstream-tests:0bd6b69 "$checkout"
        docker run --pull=never --rm --network none --read-only --cap-drop ALL \
            --tmpfs /tmp:rw,nosuid,noexec silt-stocktensor-upstream-tests:0bd6b69
    fi
fi
docker build --network=none --pull=false \
    --build-arg "SILT_OPERATOR=${SILT_TESTNET_IMAGE:-silt-sdk:private-pq-v37}" \
    -f "$root/packages/silt-testnet/docker/StocktensorPQ.Dockerfile" \
    -t silt-stocktensor-worker:pq-v38-0bd6b69 "$root"
