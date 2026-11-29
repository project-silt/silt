# Native mining experiments

The default localnet profiles retain their original fixed difficulty. A chain specification with `economy: true`, `anchored_launch: true` and a positive `mining_start_ms` opts into the v9 mining rules. The last value is the agreed Unix launch time in milliseconds. Changing it changes genesis. Use a fresh local database for a new genesis.

## What nodes verify

- A mining header carries an increasing timestamp and the exact difficulty computed from its parent history. Both fields are in the hashed header before the nonce search. A verifier rejects missing, reordered or extra fields.
- The target interval is three seconds. The first 18 blocks use the genesis difficulty. For block 19 and every 16 blocks afterward, the node measures 16 intervals between the middle timestamps of two three-block windows. It multiplies the previous difficulty by 48,000 milliseconds and divides by elapsed milliseconds, rounding down. Elapsed time is clamped to 12,000–192,000 milliseconds. Difficulty stays between 1 and the largest 32-bit unsigned integer. Short-run samples can vary substantially.
- A node temporarily declines headers more than six seconds ahead of its local clock. The same header can become eligible later. Historical retargets depend only on the validated timestamp history. An accurate clock matters during live synchronization.
- Before a certificate or configured election anchor settles a fork, a node compares the sum of the verified work of each block. A greater sum wins. Equal-work branches use the smaller header hash as a deterministic tie-breaker. The proof accepts a 64-bit digest prefix below the integer target. The credited work is the integer part of the number of possible prefixes divided by the number that satisfy that target.
- The test independently mines branches with 104 units of work in 20 blocks and 82 units in 28 blocks, imports each against the other, checks balances after the reorganization, and replays retargets from disk. Finalized checkpoints and the agreed election anchor continue to constrain fork choice. [Native mining tests](../node/src/chain/pow_timing/tests.rs)

## Reproduce the CPU comparison

The recorded machine is an Apple M5 with ten CPU cores and 32 GB of unified memory. The SHA-384 example calls SILT's release nonce loop and checks each winning nonce. The RandomX benchmark comes from the upstream v1.2.3 release. The release archive's SHA-256 is `096af0bbe9d0dfeed6962c8541cd8f705a7ee2cfc2a6f433bcecc56941b720b8`. [RandomX source](https://github.com/tevador/RandomX/releases/tag/v1.2.3) · [SHA-384 bench](../consensus/examples/miner_benchmark.rs)

Build the reference project outside the SILT checkout. On this Mac, its default AArch64 build enables hardware AES. The reference tests passed with three architecture-specific skips. Mining used secure JIT, small pages and a 2,080 MiB dataset. Light verification used the same algorithm with a 256 MiB cache. The throughput measurement excludes dataset initialization. The receipt records initialization time separately.

```sh
cmake -S /path/to/RandomX-1.2.3 -B /tmp/randomx-build -DCMAKE_BUILD_TYPE=Release
cmake --build /tmp/randomx-build --target randomx-benchmark randomx-tests -j 4
/tmp/randomx-build/randomx-tests
cargo build --release --locked --manifest-path substrate/consensus/Cargo.toml --example miner_benchmark
python3 substrate/localnet/mining_benchmark.py \
  --sha-miner substrate/consensus/target/release/examples/miner_benchmark \
  --randomx-benchmark /tmp/randomx-build/randomx-benchmark \
  --cpu 'your processor model and memory' --report /tmp/mining-cpu.json
```

| Workload | One worker | Four workers |
|---|---:|---:|
| SILT SHA-384 | 6.81 million H/s | 25.28 million H/s |
| RandomX fast-mode mining | 659 H/s | 2,603 H/s |
| RandomX light verification | 14.35 ms/hash | |

The two algorithms assign different costs to each trial. A worker's expected share within either system depends on its fraction of network hash rate. A single host cannot establish hardware concentration, resistance to specialized hardware, or a safe public starting difficulty. RandomX remains a candidate. The node's implemented work function uses SHA-384. [CPU receipt](verified-mining-benchmark.json)

## Measure mining with peers

```sh
cargo build --locked --manifest-path substrate/node/Cargo.toml
python3 substrate/localnet/mining_retarget.py \
  --node substrate/node/target/debug/silt-node --initial-difficulty 120000 \
  --report /tmp/mining-localnet.json
```

The harness runs two independent mining processes and an observer on loopback. Its controller adds the second miner after the observer sees 18 blocks and withdraws it after 36. An in-flight job can finish at a boundary. The harness checks each canonical difficulty and cumulative-work total independently. It counts successful solutions the canonical chain retained, stale solutions and searches canceled when another miner advanced the chain. Detection samples peer tips every 50 milliseconds plus RPC and scheduling time. Observation spread includes that polling delay. The debug node's performance is separate from the release nonce benchmark.

The pinned 56-block run saw 56 accepted solutions, zero stale solutions and 20 canceled searches. Median observer intervals across the three stages were 0.22, 0.61 and 4.31 seconds. The final stage included a 23.72-second interval. The p95 spread between peer observations was 112 milliseconds across 55 blocks observed on every peer. Initial difficulty 120,000 rose to 480,000, 1,920,000 and 2,222,436. The last adjustment still reflected the preceding fast blocks. A short window after a miner leaves can produce long waits. In a separate timed-profile drill, three peers certified block 33 with exactly 0.25 SILT of staking issuance, then settled both subnet economies through block 48. [Mining receipt](verified-v9-mining-retarget.json) · [Timed handoff receipt](verified-v9-timed-handoff.json)

Wide-area propagation, mining on other ordinary CPUs, sustained hash-rate changes and operator clock behavior still need geographically distributed tests. These measurements leave public mining duration, initial difficulty, maturity, minimum bond and handoff thresholds open.
