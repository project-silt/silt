# Subnet accounting costs

## SDK v20 combined chain and subnet check

The combined regression funds 16 chain validators and 1,008 nominators, each backing all 16 validators. A separate Null subnet has 512 occupied UIDs and one non-mining alpha holder. Every UID retains its full 513-target grade history. The current validator signs a grade awarding the miner allocation to UID 1. All 1,024 chain reward recipients have a newly configured automatic purchase plan to fund at the first cutoff. All 16 chain validators sign each measured checkpoint, a signed SILT transfer runs each block, and the alpha holder signs a withdrawal at the first cutoff. The regression checks the holder’s exact dividend, miner pay, alpha custody, the SILT issuance schedule and the next two scheduled rounds.

On the final v20 guest, all 26 imported blocks matched their authored state root. The rounds closed and paid at 34, 46 and 58, issuing 3 alpha each. The separate holder withdrew 5,859,375 grains of principal plus the 2,929,687-grain closing dividend at 34. On the same first-block inputs, v19 returned the principal and its last paid round remained 22. The 26 imports took 134–522 ms. Five additional imports of the first cutoff took 407–1,425 ms. The largest execution proof was 1,174,909 bytes. The test used a warm in-memory trie on one Mac while other tasks shared the machine. Peers, disk synchronization and distributed finality are outside those timings. A real election in the measured sequence changed positive voter allocations from 16,144 to 7,072 while preserving 16 signers and 1,024 reward recipients. [Signed-block results and v19 comparison](verified-sdk-v20-combined-capacity.json)

To replay this workload, set `SILT_MIXED_WASM` to the v20 runtime Wasm path, `SILT_V19_WASM` to the v19 runtime Wasm path, and choose a fresh fixture path. The first command below writes the complete public synthetic checkpoint and 26 signed blocks. The second uses a separate state trie, compares the native and compiled state roots after every block and measures each block’s storage proof and import time. It repeats the first mixed-load cutoff five more times from the same state. To check the earlier behavior too, pass the v19 Wasm as the final argument. The verifier runs the same signed inputs through v19 on a separate copy of the checkpoint. Run both commands from the same checkout. The release guest is read from the supplied file.

```sh
export SILT_MIXED_FIXTURE=/tmp/silt-mixed-capacity.scale
cargo test --locked --manifest-path substrate/runtime/Cargo.toml --features sdk --lib large_subnet_pays_each_round
cargo run --locked --manifest-path substrate/replay/Cargo.toml --features sdk --example sdk_runtime -- \
  "$SILT_MIXED_WASM" --mixed-import "$SILT_MIXED_FIXTURE" "$SILT_V19_WASM"
```

The [SDK v18 scheduling measurements](SUBNET_SCHEDULING.md) cover simultaneous subnet payouts and the change to separately stored primary Null grades. The v17 figures below are the historical baseline.

## Grading and child delegation in SDK v20

Every secondary scoring mechanism stores its own grades and bond history. A signed secondary grade or reveal can read and rewrite that history while the primary roster stays the same size. An edit to a validator's children reads and rewrites the subnet's proposed child graph. V20 reserves both the primary roster and the additional records each call can touch. Manual and timed commitments also reserve space for the commitment queue and an encrypted envelope. A Yuma burn grade before the first issuance accounts for the check of enrolled validators' backing.

The native trie recorder measured 277,582 bytes for a secondary grade on a 256-UID, two-mechanism Null subnet with dense historical grades. V18 and v19 would have reserved 76,907 bytes on that roster. V20 reserved 494,187 bytes. A child delegation on the same roster, with five children per parent, used 72,414 proof bytes against its v20 reservation of 146,539. This sample also fit the earlier allowance, although that allowance ignored the graph entirely. The independent SDK tests fill the ordinary and mandatory proof budgets to the last byte, verify that a call exceeding its budget leaves the counter intact, and check that transaction-pool admission uses the next block's individual allowance. [Proof and admission tests](../runtime/src/epochs/tests/grading_cost.rs)

The release-Wasm replay includes the chain signature and block accounting alongside the signed grading and child calls. It imports each block into a separate trie and checks the resulting roots and submitted values. The synthetic subnet is added to a real local PoW-to-NPoS history. Timings cover warm in-memory imports on one machine. [Grading block results](verified-sdk-v20-grading-costs.json)

```sh
SILT_GRADING_FIXTURE=/tmp/silt-grading.scale cargo test --locked \
  --manifest-path substrate/runtime/Cargo.toml --features sdk --lib secondary_grade_and_child_call
cargo run --locked --manifest-path substrate/replay/Cargo.toml --features sdk --example sdk_runtime -- \
  "$SILT_RUNTIME_WASM" --grading-import /tmp/silt-grading.scale
```

## UID capacity in SDK v17

The runtime admits **256 UIDs per Yuma subnet** and **512 per Null subnet**. A UID can grade every participant and include the explicit burn target. Null uses one winning validator's row at settlement. Former winners keep their grades, so a full Null roster can still have 512 rows with 513 entries each. The storage proof grows with this history.

The production Wasm experiment builds a real PoW-to-NPoS test history with one chain signer, seeds a synthetic populated subnet at block 25, and authors block 26 with a valid parent certificate and an ordinary signed SILT transfer. Each row below covers 12 independent imports of the identical block from a warm in-memory trie. The miner and validator proceeds, owner credit and explicit burn reconcile to the issued alpha. Compiled Wasm checks the resulting state root on every import. Measurements use a 10-core Apple M5 with 32 GiB RAM on macOS 27.2.1, a release Wasm guest and development-profile host. Other jobs used the same machine during the run.

| Subnet at capacity | Median block import | Slowest import | Encoded execution proof |
| --- | ---: | ---: | ---: |
| Yuma, 256 UIDs | 194 ms | 209 ms | 822,849 bytes |
| Liquid-alpha Yuma, 256 UIDs | 261 ms | 453 ms | 822,863 bytes |
| Null, 512 UIDs | 354 ms | 359 ms | 1,671,996 bytes |

Each UID has separate work and custody keys, maximum commission, and a miner reward destination on another validator. The fixture fills all weight rows, includes a burn vote, and seeds ten pending commitments per participant before an owner-scheduled cleanup. This includes deliberately conservative historical state for Null. The signed block contains two extrinsics. The reported proof measures storage touched while executing them. Node database writes, peer propagation, distributed finality, maximum chain staking load, and competing subnets need their own measurements. The automatic scheduler services one subnet per block. A single-subnet import does not establish that every subnet will settle on the same block when many are due. [Measured results and production Wasm digest](verified-sdk-v17-uid-capacity.json)

To reproduce, extract `/usr/local/share/silt/runtime.wasm` from the corresponding local node image. Use an available Rust toolchain, its `wasm32v1-none` target and Cargo dependencies. From the repository root run the following command with the extracted file.

```sh
python3 substrate/localnet/subnet_cost/capacity.py --linked --samples 12 \
  --full-block-wasm /path/to/silt-runtime.wasm
```

The command prints the output directory containing machine-readable results. The isolated epoch tests build an extra measurement export in a temporary source copy. The complete block imports use the production Wasm supplied by the operator. Use `--offline` for cached dependencies and `--cache PATH` to reuse separate `native`, `wasm` and `replay` Cargo targets.

### Larger candidate rosters

The same harness lifted the caps in an isolated build and retained the full weight history for every UID. These figures cover the epoch scheduler alone. The 512-UID liquid Yuma candidate produced a 2,423,154-byte proof. Null candidates at 640, 768 and 1,024 UIDs produced 2,326,597, 3,183,446 and 5,288,211 bytes respectively. At 2,500 Null UIDs, native execution reconciled the payouts, but compiled Wasm trapped requesting a memory allocation. That candidate produced no valid Wasm settlement. Raising the ceiling further calls for moving historical rows out of the single roster storage value and measuring the revised cost of payout and proof generation. [Candidate measurements and allocator failure](verified-sdk-uid-capacity-explorations.json)

```sh
python3 substrate/localnet/subnet_cost/capacity.py --linked --explore-limits 512 1024 \
  --cases liquid:512:512:513,null:640:1:641,null:768:1:769,null:1024:1:1025
python3 substrate/localnet/subnet_cost/capacity.py --linked --explore-limits 256 2500 \
  --cases null:2500:1:2501 --samples 3
```

### Reproduce the live roster test

Each command starts its own Docker localnet, mines through the transition to NPoS, and funds a separate signing key for each participant. Supply a local v17 node image and the path to the host's v17 `silt-wallet` executable. Use a fresh output path for each run.

```sh
python3 substrate/localnet/sdk_uid_capacity.py --image "$SILT_IMAGE" --wallet "$SILT_WALLET" \
  --mode Yuma --members 256 --expect-full --output yuma-256.json
python3 substrate/localnet/sdk_uid_capacity.py --image "$SILT_IMAGE" --wallet "$SILT_WALLET" \
  --mode Null --members 512 --expect-full --output null-512.json
```

The receipt identifies the finalized blocks for the highest UID's grade, miner payout, resignation and replacement. The test checks that the departing miner keeps its share claim, the replacement starts without grades or credit, and issued alpha reconciles with on-chain balances, stake, escrow and permanent burns. [Recorded localnet runs](verified-sdk-v17-uid-localnets.json)

## Earlier 32-UID reference

The local SDK v11 check runs 13 accounting fixtures through the native Rust runtime and compiled Wasm. Each pair must produce the same V1 trie root. The table gives elapsed Wasm time and encoded storage-proof size from one arm64 macOS run with Rust 1.100.0, a release guest and the development-profile Substrate host.

| Operation | p95 ms | Max ms | Proof bytes |
| --- | ---: | ---: | ---: |
| Null, 32 participants | 37.60 | 66.88 | 16,301 |
| Yuma, 32 participants | 42.39 | 58.04 | 22,317 |
| Yuma with Liquid Alpha, 32 participants | 15.64 | 15.90 | 22,331 |
| One purchase fills 256 asks from different sellers | 9.17 | 9.18 | 15,778 |
| 32 PoS recipients, no purchase plans | 1.63 | 1.64 | 1,735 |
| 32 PoS recipients, first credit to all plans | 4.17 | 4.19 | 5,975 |
| 32 PoS recipients, all plans already funded | 2.87 | 2.90 | 9,602 |
| 256 PoS recipients, no plans | 23.88 | 24.43 | 10,696 |
| 256 PoS recipients, first credit to all plans | 44.89 | 46.36 | 43,868 |
| 256 PoS recipients, all plans already funded | 24.93 | 27.51 | 71,088 |
| 1,024 PoS recipients, no plans | 79.07 | 90.12 | 41,418 |
| 1,024 PoS recipients, first credit to all plans | 151.53 | 164.47 | 173,906 |
| 1,024 PoS recipients, all plans already funded | 122.32 | 126.60 | 282,010 |

The Yuma fixtures submit a different dense row for every permitted UID, retain preceding consensus and bonds, and settle again at block 26. An assertion counts 992 adaptive exponential evaluations, one for each of the 32 × 31 eligible non-self edges. The Null fixture uses its single permitted scorer. The purchase consumes every funded ask in a full book. The PoS fixtures put the indicated number of rewarded accounts behind one elected validator.

Each operation runs once to warm the executor, then 24 times against the same committed in-memory state. The p95 is the 23rd sorted sample. The timer includes guest execution and host storage accesses. Fixture setup, trie commit, rollback, proof creation, disk reads, signature verification, block construction, propagation and finality are outside the interval. The proof column measures the SCALE-encoded Substrate execution proof against the fixture trie. A larger live trie and a different database or machine can change both figures.

An earlier run of the same fixtures reached 97.51 ms for Yuma, 16.35 ms for the purchase and 189.34 ms for the 1,024 first credits. The v11 runtime reserved 0.35 ms and 2,048 proof bytes per recipient, plus 256 ms and 512 KiB for a scheduled epoch and 128 ms and 256 KiB for a due book. Production calibration still needs whole-block measurements against representative on-disk state and validator hardware. [Runtime weight accounting](../runtime/src/sdk/weights.rs)

## SDK v13 signer payments

SDK v13 calculates each owner's entitlement from the full elected backing. Four additional fixtures start with 1,024 owners and 16 validators. Every owner has an unfunded automatic-purchase plan. In the single-allocation cases, each owner backs one validator. In the dense cases, each owner backs all 16. Payout uses a 250,000,001-grain budget and either 12 or 16 authenticated signer identities. Signature verification, the election and network collection are outside this measurement.

| Allocation and signer count | p95 ms | Max ms | Proof bytes |
| --- | ---: | ---: | ---: |
| One validator per owner, 12 signatures | 144.06 | 144.69 | 152,718 |
| One validator per owner, 16 signatures | 310.84 | 392.77 | 174,476 |
| All 16 validators per owner, 12 signatures | 152.06 | 156.28 | 788,876 |
| All 16 validators per owner, 16 signatures | 155.89 | 157.32 | 788,876 |

Two preliminary dense 12-signature runs with different fixture account IDs measured maxima of 527.65 and 364.77 ms. Both exceeded the previous 358.4 ms payout reservation. SDK v13 adds 0.02 ms per recipient per possible extra seat, up to 16 extra seats for the combination of a self-bond and nominations. Sixteen seats and 1,024 owners reserve 665.6 ms. The weight uses the larger of the new and outgoing beneficiary counts at a change of validators. All 17 native and Wasm replay roots matched in the final run, whose benchmark guest SHA-256 was `7460eadaacf8914843960a19d83b135a99de19b63195833b949054881e05bb43`. These are local timing samples.

## Reproduce

Use Python 3, Cargo and the Rust `wasm32v1-none` target. From the repository root, run the following with a fresh output directory.

```sh
python3 substrate/localnet/subnet_cost/measure.py --output /tmp/silt-subnet-costs
```

The runner copies the locked crates and fixture sources to that directory, adds a benchmark-only entry point in the copy, and leaves the native samples, Wasm results, proof sizes and state fixtures there. Use `--cache` for a reusable benchmark build directory and `--offline` when Cargo dependencies are already cached. The guest SHA-256 in this run was `ae11f120560009e983807f33fcaff1b435801ce3f0f29070a29561337122798a`. The benchmark uses its own Wasm artifact. [Fixture setup](subnet_cost/fixtures.rs) · [Wasm executor and proof reader](subnet_cost/runner.rs)

## SDK v20 chain elections and signing

The v20 testnet limits the combined number of funded SILT validator bonds and nominations to 1,024. Each funded position is an input to the next election. Measuring only the accounts that currently receive payouts misses candidates who could win at the next rotation. Existing holders can add stake, change targets and leave when the network is at capacity. New nominations leave room for every configured validator seat during launch. The v19 capacity fixture selected 1,024 recipients for measurement, and the runtime had no matching admission check. [Admission and historical position tests](../runtime/src/sdk/tests/stake_capacity.rs) · [Read-only check before an upgrade rehearsal](../../packages/silt-testnet/SDK-OPERATORS.md#verify-payouts-and-recover)

Three 64-seat fixtures split the 1,024 positions into 64 candidates and 960 nominators, 512 and 512, or 1,024 candidates without nominations. Every nominator chooses 16 distinct candidates. The fixture allocates coins from a test miner’s PoW earnings. It exercises the real founding election and a session turnover with one outgoing signer. It separately verifies 64 ML-DSA parent signatures and the 1,024-recipient SILT payout. Each runtime method runs eight times in the compiled release guest after warming up, with a separate storage proof and a comparison against the native result and state root. These timings exclude collection of signatures over the network, durable signing-journal writes, and on-disk block imports.

Before recalibration, the 64-candidate founding election took up to 459 ms on a shared host. A second run reached 243 ms. Both exceeded its 231 ms election allowance at that population. The prior benchmark featured smaller founding electorates. A large *new* electorate can be expensive even while the *outgoing* set is small. V20 reserves 688 ms at the measured population and 64 seats for blocks eligible to run either election. The usual three-second block target also includes transactions and networking. [Runtime resource accounting](../runtime/src/sdk/weights.rs) · [Measured method timings](verified-sdk-v20-staking-capacity.json)

On the final guest, the dense founding election took up to 1,056 ms while other local builds and tests shared the machine. Once those jobs finished, the same inputs gave a p95 of 228 ms elapsed. A paired repeat gave a p95 of 307 ms elapsed, 176 ms on the calling thread and 2,002 ms of CPU across all process threads. Repeating the identical state again at the end of that run took 112 ms for each measure. All samples returned the same output and state root, with a 166,138-byte proof. Each p95 here is the slowest of eight trials. The shared-host outlier exceeded the reservation. These measurements leave the wall-time margin on operators’ hardware to be established during testnet.

To reproduce, set `SILT_RUNTIME_WASM` to the release guest and run from a matching checkout.

```sh
export SILT_STAKING_CAPACITY="$(mktemp -d)" SILT_CAPACITY_WASM="$SILT_RUNTIME_WASM"
cargo test --locked --manifest-path substrate/runtime/Cargo.toml --features sdk --lib export_chain_staking_capacity_cases
cargo run --locked --manifest-path substrate/replay/Cargo.toml --features sdk --example sdk_runtime -- \
  "$SILT_RUNTIME_WASM" --staking-capacity "$SILT_STAKING_CAPACITY"
```
