# Subnet reward scheduling

## SDK v20 testnet capacity

The old scheduler measured a subnet and chain staking separately. At full load each could fit on its own and the two could exceed the block budget together. The scheduler then retried the same unpaid round on every block. V19 let holders withdraw their existing alpha during that delay. V20 also makes room for the round itself.

The SDK meters up to 2.5 seconds of declared execution weight and 16 MiB of proof per block. Its consensus target is three seconds. Within that envelope the scheduler takes up to 800 milliseconds and 10 MiB for subnet work. It reserves room for the validator certificate, ordinary transactions and recurring chain work before selecting subnets. Every allowed roster shape fits an ordinary service block even with the largest supported signing committee and funded staking population. A session election or a queue of other due subnets can still delay a round. Each round keeps its original closing height, score inputs and issuance allowance. [Block reservations](../runtime/src/sdk/weights.rs) · [Whole-roster and cleanup bounds](../runtime/src/epochs/tests/scheduler.rs)

This implementation still processes one whole subnet round at a time. The testnet caps funded **chain** staking positions at 1,024. One self-bond and one nomination count as two positions, even if both belong to one wallet. When capacity is full, existing holders can top up, retarget or exit. The runtime leaves room for the configured validator seats as nominators join. The cap applies to native SILT staking. Subnet registrations and alpha stakers do not consume these slots. A larger electorate needs new measurements or paged chain elections and rewards. Continuously scheduling more subnet work than the chain processes can still grow a backlog. [Chain position accounting](../runtime/src/accounting.rs)

The sustained test combined 512 Null UIDs, 513 historical grade targets per UID, 16 chain signers, 1,024 chain reward recipients, automatic purchase plans and ordinary signed transactions. The three rounds ending at blocks 34, 46 and 58 paid exactly 3 alpha each. The holder retained the dividend earned before unstaking. Earlier benchmarks measured large subnets with one signer, or large staking populations without a large subnet. The v19 combined check stopped once the principal was withdrawable. [Wasm results and reproduction](SUBNET_COSTS.md#sdk-v20-combined-chain-and-subnet-check) · [Signed-block receipt](verified-sdk-v20-combined-capacity.json)

A separate Docker run exercised the slower case in which 100 subnets closed together. The selected holder's 3 alpha became spendable at finalized block 58 and the 1.5 alpha dividend arrived at block 63. Raw custody reconciled at both heights. [Signed v20 Docker withdrawal](verified-sdk-v20-live-cutoff.json)

## SDK v18 scheduling baseline

Every registered epoch subnet has a next payout height. Silt indexes that height and can pay up to 16 different subnets in one staking block. Subnets with older unpaid windows have priority. Equal-height entries use the encoded ticker as a deterministic tie-breaker. An epoch keeps its original closing height and issuance allowance even when several subnets fall due together. A caller can also sign `Settle` to advance the same deadline. The automatic scheduler and signed callers use the same checks and accounting.

The per-block limit also depends on work. The runtime measures roster size, scoring mode, number of scoring mechanisms, outstanding policy changes, child-key processing and storage. It reserves space for chain staking, the configured signing committee and ordinary transactions before selecting subnet windows. Automatic settlement uses up to 600 milliseconds of declared execution weight and a 6 MiB storage-proof allowance. The bounded deadline probes also consume this budget while work is selected. If part of the block can still pay a small subnet, a bounded rotating search can find eligible windows behind older expensive ones. Once an older large window fits again it regains priority. If a population continually schedules more work than the chain can execute, the backlog grows. A large subnet whose settlement never fits the remaining automatic budget needs a signed settlement or a protocol cost reduction. The choice of tempo affects this directly.

An upgrade from v17 indexes at most eight legacy deadlines per staking block. Already-due entries are eligible in the same block in which the scheduler discovers them. A signed settlement, tempo change or deactivation updates the same index atomically. On a fresh network an epoch subnet enters the index during registration.

The v19 exit regression put a 512-UID Null subnet beside 16 chain validators and 1,024 SILT reward recipients, with each of 1,008 nominators backing all 16 validators. All 16 signed the measured block. Even before deadline-index probes, the two workloads respectively need 492.8 ms of declared settlement weight and leave at most 73.4 ms available. The scheduler deferred the completed subnet round. An ordinary signed SILT transfer and a signed full withdrawal of 5,859,375 alpha grains nevertheless succeeded in that block. Alpha custody reconciled. That v19 test left the dividend outstanding. The v20 test above verifies the next three deadlines under combined load. The regression seeds the population in the native SDK runtime and uses the real transaction signatures, accounting and block meter. [Joint-load regression](../runtime/src/sdk/tests/overdue_exit.rs)

## Local and replay checks

The live Docker rehearsal creates a single-signer NPoS chain from PoW mining, pays the 1, 2 and 4 SILT registration burns for three subnets in one block, enrolls their miners, submits a Yuma grade and checks each role's exact payment. The initial window pays 1.64 alpha to the miner and 0.36 to the owner while validator stake is zero. The second pays 0.82 to miners, 0.82 to validators and 0.36 to the owner. The Yuma subnet and two Null subnets each earn their own alpha. To repeat, use the v18 Docker image and a host build of `silt-wallet`. The adjacent `silt-custody` executable checks raw balances at the final height.

```sh
python3 substrate/localnet/sdk_epoch_scheduler.py \
  --image "$SILT_IMAGE" --wallet "$SILT_WALLET" --output three-subnet-windows.json
```

A separate load test starts with a real NPoS parent and seeds 100 already-enrolled, single-miner Null subnets with an identical 50-block tempo. The fixture supplies their historical subnet records. The original VECTOR Yuma subnet, its activity and chain staking remain in the parent state. The release Wasm authors 107 certified blocks, each including a signed SILT transfer. A second state trie independently imports every block and compares state roots. In each burst of 100 subnets, the last payment arrived six blocks after the due height. Every subnet received its full 12.5 alpha for each window. All 200 payments reconciled across the 100 custody audits. These measurements cover a single chain signer and small subnet rosters. [Signed localnet and certified load-test results](verified-sdk-v18-subnet-scheduler.json) · [Full roster benchmark](SUBNET_COSTS.md)

```sh
SILT_SCHEDULE_FIXTURE=/tmp/silt-scheduler.fixture cargo test \
  --locked --manifest-path substrate/runtime/Cargo.toml --features sdk --lib build_multi_subnet_replay_fixture
cargo run --locked --manifest-path substrate/replay/Cargo.toml --features sdk --example sdk_runtime -- \
  "$SILT_RUNTIME_WASM" --scheduler-import /tmp/silt-scheduler.fixture
```

## Withdraw during an overdue round in SDK v19

On a fresh Docker node, 100 test subnets had rounds closing at block 57. A holder on LOAD099 signed a withdrawal and received all 3 alpha at finalized block 58. The round paid at block 63. The holder's spendable balance then rose to 4.5 alpha, with the extra 1.5 coming from the closed round's staking dividend. The same account also earned 1.5 alpha separately as the subnet's miner. The custody checker reconciled the raw on-chain balances at both heights. The rosters were seeded at genesis, and the node ran the ordinary mining, election, signing and transaction paths. [Finalized balances, transaction hash and audited state roots](verified-sdk-v19-live-cutoff.json)

To repeat on a fresh network, build the matching host wallet and custody decoder, then pass the wallet binary and the local v19 Docker image to the rehearsal. The rehearsal creates and removes its own chain directory.

```sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/substrate/clients/wallet/target}"
cargo build --locked --manifest-path substrate/clients/wallet/Cargo.toml --bins
python3 substrate/localnet/sdk_cutoff_withdrawal.py \
  --image silt-sdk:subnet-v19 --wallet "$CARGO_TARGET_DIR/debug/silt-wallet" --output live-cutoff.json
```

A separate compiled-Wasm replay uses 100 subnets with a disposable signer enrolled on the last subnet. It submits a signed full withdrawal after that subnet’s second round closes, restores the independent verifier from the post-withdrawal state and checks the balance again when the dividend arrives. The receipt records both state transitions. The other 99 subnets and the existing VECTOR subnet continue operating. [Withdrawal and settlement receipt](verified-sdk-v19-cutoff-withdrawal.json)

```sh
SILT_SCHEDULE_EXIT=1 SILT_SCHEDULE_FIXTURE=/tmp/silt-cutoff.fixture cargo test \
  --locked --manifest-path substrate/runtime/Cargo.toml --features sdk --lib build_multi_subnet_replay_fixture
cargo run --locked --manifest-path substrate/replay/Cargo.toml --features sdk --example sdk_runtime -- \
  "$SILT_RUNTIME_WASM" --cutoff-import /tmp/silt-cutoff.fixture
```

Unit tests also synchronize five consecutive windows across the 100 subnets, mix heavy and light jobs under deliberate overload, exercise a signed catch-up and change a subnet while the legacy index is partially built. The roster size and 50-block tempo in the load test are Silt configuration choices. Bittensor documents a 360-block default tempo and a ceiling of two subnet epochs per block. [Bittensor tempo](https://www.bittensor.com/docs/hyperparameters/tempo)

## Historical Null grades

Silt stores each primary Null validator's historical grades under its own UID. The metagraph can still read every row. Ordinary settlement reads the elected validator's row and uses a small directory to retain virtual burn-column semantics. As a v17 subnet runs, each write moves up to four previously inline rows into this storage. Checks compare the old and new representation grain for grain, inspect the actual Substrate execution proof, switch to Yuma, retire a UID and clean up the old votes. Secondary scoring mechanisms retain individual mechanism histories under their tighter shared roster limits.

In the 512-UID full-history test, the storage proof for the certified block went from 1,671,996 bytes in v17 to 643,160 in v18. All 512 UIDs were paid. Over 12 imports the median was 635 ms and the maximum was 782 ms with other jobs sharing the machine. These are observed times for a whole block on one host. The scheduler's 600 ms reservation is a declared weight for automatic settlement. Neither figure guarantees a wall-clock time on other hardware. [Final runtime proof and timing](verified-sdk-v18-null-storage.json)

The full-history 2,500-UID Null experiment that exhausted the v17 Wasm allocator now completes in an isolated v18 build with the ceiling and scheduler budget lifted. With 2,501 historical targets in each row, the epoch hook produced a 2,748,246-byte proof and took 1.80 seconds at the median of three runs. Those measurements exclude chain-signature checks, ordinary transactions, disk and network finality. The production limit remains 512. Thousands of actual payouts require less accounting work per block or payout processing staged over multiple blocks. [Candidate results](verified-sdk-v18-null-2500-experiment.json)
