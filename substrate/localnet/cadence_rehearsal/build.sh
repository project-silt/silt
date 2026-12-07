#!/bin/sh
# Build an experimental host over an existing v31 operator. Changes live in a temporary checkout.
set -eu
fixture=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
repo=${SILT_SOURCE_REPO:-$(git -C "$fixture" rev-parse --show-toplevel)}
base=${SILT_CONTROL_IMAGE:-silt-sdk:key-migration-v31-reviewed}
candidate=${SILT_TRIAL_IMAGE:-silt-sdk:cadence-trial-v31}
test "$base" != "$candidate"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
source_rev=eecde9610978361151379075625f3e2d9c1082b1
git -C "$repo" archive --output="$tmp/source.tar" "$source_rev" substrate/consensus substrate/election substrate/runtime substrate/sdk-node packages/silt-testnet/docker/SDK.Dockerfile
tar -xf "$tmp/source.tar" -C "$tmp"
rm "$tmp/source.tar"
(cd "$tmp" && git apply --no-index --unidiff-zero "$fixture/pacer.patch")
cp "$fixture/cadence_trial.rs" "$tmp/substrate/sdk-node/src/cadence_trial.rs"
# Use the exact toolchain stage of this snapshot, then link only the host executable.
sed '/^FROM toolchain AS build/,$d' "$tmp/packages/silt-testnet/docker/SDK.Dockerfile" > "$tmp/toolchain"
{ echo 'ARG CONTROL'; cat "$tmp/toolchain" "$fixture/host.Dockerfile.in"; } > "$tmp/Dockerfile"
control_id=$(docker image inspect --format '{{.Id}}' "$base")
if [ "${SILT_BUILD_OFFLINE:-0}" = 1 ]; then
    set -- --network=none
else
    set --
fi
docker build "$@" --progress plain --build-arg CONTROL="$base" --tag "$candidate" "$tmp"
# The clone has exactly one extra filesystem layer containing the node executable.
python3 - "$base" "$candidate" "$control_id" <<'PY'
import json, subprocess, sys
control, trial = json.loads(subprocess.check_output(['docker','image','inspect',*sys.argv[1:3]]))
original = control['RootFS']['Layers']
derived = trial['RootFS']['Layers']
if control['Id'] != sys.argv[3] or len(derived) != len(original)+1 or derived[:-1] != original:
    raise SystemExit('The source image moved or the trial contains unexpected layers')
print('Trial image',trial['Id'])
PY
