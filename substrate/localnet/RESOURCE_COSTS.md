# Local runtime costs and registry access

One native release build ran on an Apple M5 with 32 GB of unified memory. The fixture commits the FRAME trie between operations. It starts at a synthetic funded height, registers each idle subnet using the real burn, and runs an active subnet alongside the idle ones. Every matched order is funded. The example checks the live book and token supply after each matching sample. [Benchmark implementation](../runtime/examples/resource_benchmark.rs) · [Raw samples and binary digest](verified-runtime-costs-paged.json)

| Median time | No idle subnets | 128 idle subnets | 2,048 idle subnets |
|---|---:|---:|---:|
| Execute one empty runtime block | 53.00 µs | 50.67 µs | 50.67 µs |
| Check 127 program instructions and settle the reward | 6.38 µs | 8.58 µs | 9.71 µs |
| Read one subnet | 1.38 µs | 1.83 µs | 2.04 µs |
| Read up to 16 tickers | 1.71 µs | 6.54 µs | 6.42 µs |
| Build complete economy snapshot | 10.00 µs | 0.72 ms | 12.86 ms |
| Match one funded maker | 9.17 µs | 10.63 µs | 11.21 µs |
| Match 32 distinct funded makers | 97.54 µs | 106.67 µs | 118.13 µs |
| Match 256 distinct funded makers | 0.77 ms | 0.87 ms | 0.96 ms |

Verification of a genesis-bound ML-DSA-65 signature on a 320-byte payload took a median 74.96 µs over 256 samples. The idle-subnet records increased the live SCALE key/value total from 1,173 to 288,834 bytes. Actual trie, database, signing journal, process memory and historical block storage require their own measurements. The fixture holds native accounts approximately constant when adding idle subnets. Native account/stake iteration, elections, the distribution of live balances, and storage contention can change block cost independently. These timings cover the runtime operation, excluding key generation, networking, external database commits, serialization to HTTP, and consensus votes.

## Bounded public lookups

- `GET /subnets/HEIGHT/LIMIT/-` reads the first page of tickers at a retained, finalized height. Choose 1–64 entries. The JSON `ids` field holds each ticker's ASCII bytes. If `next_after` is present, decode its bytes to ASCII and send `GET /subnets/HEIGHT/LIMIT/TICKER` using the same height. A null cursor marks the end. Ordering follows the storage keys.
- `GET /holding/HEIGHT/TICKER/ACCOUNT` reads one subnet, its public policy, the selected account's balance in grains, and whether that account has a registered miner slot. Supply the 32-byte account as hex. Open admission permits work without an occupied slot.
- Both bounded routes accept requests on the peer listener. The loopback `/economy` endpoint still supplies the complete state for local audits. On a pruned node an unavailable historical height returns an error. An archive peer can answer retained older heights. The live drill paged both registered tickers, checked the worker’s VEC balance and rejected an oversized page and a full-state request through the peer listener. [Public listener receipt](verified-public-subnet-lookups.json)

```sh
cargo run --release --locked --manifest-path substrate/runtime/Cargo.toml --example resource_benchmark
```

The example prints newline-delimited JSON with sample counts, medians, p95s, maxima and encoded live-storage sizes.

## SDK runtime and staking load

The SDK profile meters signed transactions and the initial stage inherent through FRAME's block weight accounting. A block accepts at most 64 signed transactions and 512 KiB of encoded signed payloads. Weight can fill a block sooner. Each transaction reserves time for signature verification. Each market leg, including a sale to cover the fee, reserves work for up to 256 makers. Parallel round actions and stake evidence have separate reservations. PoS blocks reserve work for reward recipients and scheduled elections. These are conservative scheduling parameters for the testnet rehearsal. Measuring the worst permitted combination of calls and database proof sizes on independent hardware remains a mainnet requirement. [Weight declarations](../runtime/src/sdk/weights.rs) · [Block admission and rollback tests](../runtime/src/sdk/tests.rs)

Across 64, 512 and 2,048 active signing accounts, native empty-block medians were 64, 69 and 70 µs. Full blocks of 64 transfers took 7.05, 7.14 and 7.48 ms at the median. The measured blocks check aggregate native custody. The fixture also enumerates the balance and stake records for independent reconciliation. A separate runtime regression exercises immature rewards, pending unlocks, order escrows, fee deposits and burns. [Native measurements and command](verified-sdk-active-accounts.json) · [Custody regression](../runtime/src/sdk/tests.rs)

A second fixture funds all stake with mined SILT, submits signed bonds and nominations, and executes each block on two separate in-memory tries. One builds the block natively and the other imports it in release Wasm. Every state root matches. Each profile also exercises an underfunded election height and a paid, failed bond before a successful bond triggers the election. The SDK retries a previously underfunded election on a successful change in stake. Aggregate backing and candidate counts rule out an impossible election before reading every stake position. A funded election still verifies the complete NPoS result against the configured thresholds. [Workload](../replay/examples/support/stake_load.rs) · [All measured samples and reproduction command](verified-sdk-staking-load.json)

| Funded candidates / nominators | Elected seats | Distinct reward accounts | First funded election | Ordinary PoS block p95 | Session turnover max | 64 transfers plus PoS payout p95 |
|---|---:|---:|---:|---:|---:|---:|
| 4 / 16 | 4 | 20 | 1.24 ms | 0.62 ms | 0.46 ms | 27.33 ms |
| 16 / 64 | 4 | 68 | 2.21 ms | 2.55 ms | 1.72 ms | 18.18 ms |
| 64 / 256 | 4 | 260 | 3.09 ms | 1.79 ms | 4.59 ms | 20.55 ms |
| 128 / 512 | 4 | 516 | 6.25 ms | 18.09 ms | 23.53 ms | 84.20 ms |
| 64 / 256 | 16 | 272 | 12.69 ms | 4.01 ms | 7.17 ms | 25.93 ms |

Times are Wasm block import on the Apple M5. Each row covers one initial election, 22 ordinary payouts, two session turnovers and eight blocks of transfers. With eight samples p95 equals the maximum. Nominators approve up to 16 candidates. These populations establish a measured envelope for an independent-operator rehearsal. Durable database writes, peer propagation, sealing, finality and operator hardware still need end-to-end timing against the three-second target.

### Mainnet scaling decision

Staking remains open to new participants. The synchronous Phragmén election reads all funded stake positions, and every PoS block sorts beneficiaries and credits their spendable reward. The current combined exposure record is also decoded for an individual position lookup, a withdrawal, certain key rotations, or the final unbond of a candidate. Per-call indexing of each owner's active backing and of the elected stashes belongs in the mainnet scaling work. A large electorate or a large active exposure can occupy the block's available processing time, and conservative mandatory reservations can squeeze out signed transactions. The measurements above establish no population-independent bound.

For a larger release, a fixed snapshot and deterministic computation resumed across bounded pages can preserve eligibility and the election rule. This requires an index for both funded candidates and voters, a defined snapshot cutoff, and a rule for an election unfinished at turnover. The SDK multi-block election provider already pages voter snapshots and submitted solutions, but its target snapshot is unpaged. Selecting a verified off-chain submission would also change the guarantee that the on-chain solver reproduces Silt’s exact deterministic result. [SDK multi-block election provider](https://paritytech.github.io/polkadot-sdk/master/pallet_election_provider_multi_block/index.html)

Paged reward settlement could record entitlements against a fixed exposure and pay them later. Before adopting it, specify when participants can spend their rewards, how changes in stake affect each height, and how rounding residues are allocated across pages so total paid equals the allowance. The SDK's per-page staking payout is an implementation reference. It pays an era of rewards and has its own expiry rule. [SDK staking payout by page](https://docs.rs/pallet-staking/latest/pallet_staking/dispatchables/fn.payout_stakers_by_page.html)
