# Migrating subnet stake on a running chain

A subnet delegator owns shares in a validator’s alpha stake. Their position also records cumulative deposits and withdrawals. The v25 rehearsal moves each position to a new storage key and writes those three fields using SCALE compact integers. The public position query still identifies it by subnet, validator and holder. Open orders, their funding and the chain’s native staking records use their existing layouts.

## Docker result

Two local nodes followed a chain with 16 funded subnet staking positions and 128 funded SOAK/SILT orders. One holder had already made a partial withdrawal before the upgrade. The successor Wasm had SHA-256 `50bbc931f08b6080f97b25b47100f39ac579d188989e1390daef107350431037`. [Finalized block and balance comparisons](verified-sdk-v24-v25-stake-migration.json)

| Finalized block | What happened |
| --- | --- |
| 87–89 | V24 held all 16 positions in the old table. Block 88 installed v25. Block 89 converted the first position. |
| 90–91 | A holder withdrew their full 299,987 SOAK grains from a position still in the old table. The validator stopped with 13 old rows and three new ones, then reopened its database and finalized block 91. |
| 103–104 | All 16 records occupied the new table at 103. Block 104 marked the migration complete. The encoded position values in this sample went from 768 bytes to 264 bytes, including the holder’s updated withdrawal history. |
| 106–108 | A bid cancellation signed on v24 released its SILT. A buyer filled a pre-upgrade ask, and a second holder withdrew 400,000 SOAK grains. |

The archive validator and a restarted pruning observer independently checked each height from 87 through 104. They agreed on position ownership, shares, cumulative deposits and withdrawals, spendable balances, all 64 bids and 64 asks and their funding, native bonds and nominations. They reconciled SILT signing rewards and the signed withdrawal fee at the grain. Both produced the same report. The 768 and 264 bytes measure just the values in the stake table. They exclude keys, indexes and database history.

## How a holder can withdraw during the change

The v24 genesis for this disposable network commits to one exact v25 Wasm. The activation block installs the code. Starting with the first block it executes, v25 converts up to one outstanding legacy position per NPoS block as background work. A holder can also change a position before that background pass reaches it. The runtime reads the position under either layout, applies the requested change, and writes the new record and removes the old one atomically. A successful full withdrawal retains the holder’s deposit and withdrawal history. Finalized storage records the conversion progress, including a marker once the old table is empty. [Position migration](../runtime/src/delegation/member_layout.rs) · [Upgrade path](LIVE_RUNTIME_UPGRADE.md)

Migration duration depends on how many older records exist and how often holders touch them. At one per produced block and a three-second block target, one million untouched records would take about 35 days. For a public release, count the actual rows at a finalized block, estimate the time to completion, and rehearse the largest due subnet reward period while migration is in progress. Pruning a node’s historical states does not remove outstanding positions from the current state.

## What happens to a large reward period

A release-mode runtime test filled a 512-UID Null subnet and scheduled a change to its commit/reveal rules. While both stake layouts were active, settlement reserved 10,636,347 proof bytes against a 10,485,760-byte epoch limit. The window waited. A holder withdrew the full principal during the wait. Once migration finished, the window fit its budget and paid its original four-block allowance once. Operators should check how long this pause could last on a proposed production snapshot before approving that release. [Large-subnet regression test](../runtime/src/epochs/tests/scheduler.rs)

A separate test converted one position in a trie containing 16,384 records across both layouts. Its encoded proof used 3,375 bytes against a 24,576-byte allowance. The release suite also exercises maximum integer values, interrupted progress, duplicate positions, and malformed legacy records. Run `cargo test --release --locked --manifest-path substrate/runtime/Cargo.toml --lib --features stake-layout-v25 -- --nocapture` to reproduce these checks. [Migration and proof tests](../runtime/src/delegation/member_layout.rs)

For this release, all 156 successor runtime tests and all 152 predecessor compatibility tests passed. The compact encoding saves space for typical small amounts. How much space a node uses on disk also depends on its historical states, block bodies, indexes and database compaction. [Database retention and measurements](MARKET_DISK.md)

## Reproducing the Docker rehearsal

Use an archived copy of the exact v24 runtime as the predecessor. Its SHA-256 is `8e79b5c60ec89b356e2a483242610ee8cd588c26177d27420ecefb1e79bc4777`. Place it in an otherwise empty directory as `runtime.wasm`. The Docker target checks this hash and packages the actual v25 successor. The following commands use the previous release image already available on the local Docker engine. The host needs Python 3 and the Rust toolchain.

```sh
run_dir=$(mktemp -d)
mkdir "$run_dir/v24"
docker run --rm --pull=never --network none silt-sdk:scheduled-upgrade-v24 \
  cat /usr/local/share/silt/runtime.wasm > "$run_dir/v24/runtime.wasm"
docker build --provenance=false --target stake-migration \
  --build-context "silt-v24-release=$run_dir/v24" \
  -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:stake-layout-reviewed-v25 .
cargo build --locked --release --bins --manifest-path substrate/clients/wallet/Cargo.toml \
  --target-dir "$run_dir/tools"
python3 substrate/localnet/sdk_stake_migration.py --image silt-sdk:stake-layout-reviewed-v25 \
  --home "$run_dir/network" --wallet "$run_dir/tools/release/silt-wallet" \
  --decoder "$run_dir/tools/release/silt-custody" --output "$run_dir/result.json"
```

The harness creates its own disposable accounts and uses ordinary signed transactions. It records local keys below the private run directory and stops the test nodes after collecting their results. [Rehearsal driver and economic checks](sdk_stake_migration.py)
