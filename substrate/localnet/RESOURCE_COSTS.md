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

The example prints newline-delimited JSON with sample counts, medians, p95s, maxima and encoded live-storage sizes. The measurements can inform a future block resource budget.
