# Preview an invitation-only mining window

This page reproduces a historical v20, stake-weighted invitation profile. For the current v32 four-validator voting rule, see the [launch guide](../../docs/launch.md). The private Docker network uses a short mining rehearsal. This separate input illustrates more time for invited participants to install the miner, acquire practice SILT and register their own candidacies. It is an offline configuration example. Picking a start date, endpoints and public operating parameters is a later launch decision.

| Event if four candidates fund on time | Earliest block | At a three-second average |
| --- | ---: | ---: |
| First funded election; operators verify the shared election hash | 26,400 | 22 hours |
| Snapshot for the successor committee | 27,600 | 23 hours |
| Final proof-of-work reward | 28,800 | 24 hours |
| First staking reward | 28,801 | About 24 hours |

Mining times vary. A late funded election shifts the later handoff heights. Four equal bonds of 0.15 SILT each meet the rehearsal minimums; three of those keys supply 0.45 SILT and more than two-thirds of the elected backing. These are inherited private-test values. The fixture timestamp and difficulty are fixed to make this preview reproducible.

## Generate the raw specification offline

From the Silt repository root, run these commands with the v20 image available. They generate two copies of the raw specification in a new temporary directory for a byte-for-byte comparison.

```sh
preview_dir=$(mktemp -d)
preview_image=$(docker image inspect --format '{{.Id}}' silt-sdk:subnet-v20)
for attempt in first second; do
  docker run --rm --network none \
    --mount "type=bind,src=$PWD/packages/silt-testnet/sdk-invite-preview.json,dst=/parameters.json,readonly" \
    "$preview_image" silt-sdk-node build-spec --parameters /parameters.json \
    --runtime-wasm /usr/local/share/silt/runtime.wasm > "$preview_dir/$attempt.json" || break
done
test -s "$preview_dir/first.json" && cmp "$preview_dir/first.json" "$preview_dir/second.json" && shasum -a 256 "$preview_dir/first.json"
```

The preview raw-file hash and genesis block hash are different identifiers. The release receipt records both. An isolated observer can read the block-zero hash and runtime version directly from the generated genesis. Checking this first block does not exercise a full day of mining.

## Activate an actual pilot

Agree on the CPU mining measurements, invitation window and timestamp with the operators. Prepare the final parameters, unique discovery settings and authenticated join instructions. Rebuild and sign off the specific raw genesis for that launch before distributing it. Keep the operator election-hash check, quorum requirements, reset policy and persistent signer journals in the test. [Operator and public activation guide](V20-OPERATOR-CANDIDATE.md)
