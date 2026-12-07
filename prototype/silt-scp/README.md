# SILT SCP prototype

This local experiment tests whether one Mac can collect 100 participation shares and whether consensus can continue after the founding validator stops. It couples an initial-era SILT reward ledger to a standalone implementation of the Stellar Consensus Protocol (SCP). A separate private Stellar Core network tests the process outage against Stellar's own implementation. All balances and keys in these exercises are disposable.

The [working design](DESIGN.md) tracks the transition rules and unresolved protocol choices. The [FRAME pallet prototype](pallet/src/lib.rs) starts with permanent bond registration. Its tests use a storage-backed test currency. Integration requires SILT's native account authentication and balance accounting, production weights, SCP on the node and issuance-backed rewards.

One mining node can launch SILT under PoW. In the proposed design, block 400,000 ends mining permanently regardless of validator count. The next block requires SCP. One configured validator can finalize with a one-of-one quorum. The four-of-five and five-of-seven configurations below belong to specific outage and attendance experiments.

## Findings

| Question | Recorded result |
| --- | --- |
| Can one Mac operate 100 reward accounts? | One native process on an Apple M5 with 32 GB RAM signed, verified and settled 100 distinct ML-DSA-65 receipts per head over 120 synthetic heads. Median processing time was 63 ms, p95 was 101 ms and the slowest was 160 ms. The one-account control had a median of 0.48 ms. |
| How much did a single operator earn? | The 100 accounts locked 1,000 test SILT. Each received 0.0025 per fully participating block. Together they earned all 30 SILT over 120 blocks. |
| Does the application keep paying after the founder disappears? | Seven locally simulated finalizers used authenticated SCP messages to agree on block digests containing the participation evidence hash and resulting ledger state. Six kept finalizing after the founder was isolated. Five also continued. Four stalled, then the same pending value finalized after a fifth returned. |
| What if the founder also takes 100 reward accounts offline? | In a second application run, 110 accounts initially shared the subsidy. When the founder and its 100 accounts stopped signing, each of the 10 remaining accounts received 0.025 SILT for each of the six subsequent settled blocks. The founder earned zero for those blocks. |
| Can separate Stellar Core processes continue? | Five stock Core processes used a four-of-five threshold. The harness killed the founder process and observed the surviving four agree on five later ledgers. Three surviving processes then observed an unchanged ledger over 12 seconds. Restoring the second process brought back progress while the founder remained offline. |
| Do the 100 keys keep up with live ledgers? | A separate native process signed for all 100 accounts as the four surviving Stellar Core processes finalized five consecutive ledgers. Its local SILT reward ledger distributed exactly 1.25 test SILT across those five blocks. The program cross-checked all five hashes against the archived Stellar ledger headers. |

The measurements and block hashes are available for the [100-account benchmark](participation/mac-100.json), [one-account control](participation/mac-1.json), [SILT application](integrated-run.json), [founder's 100-account outage](fleet-outage.json), [stock Core process outage](stellar-core/founder-outage.json) and [100 accounts following live Core ledgers](live-run.json).

## How a block pays

Each account starts with 10 test SILT, signs a registration, and permanently moves exactly 10 from its free balance into its bond. The fixture closes registration when settlement starts. The reward key signs the chain ID, parent, height and specific block hash. Its public key is already in the registry, so a block can identify the signer with a four-byte index.

Block H+1 carries and settles the receipts for H. Each available application replica checks the signatures against its own registry, rejects repeats and calculates the same resulting balances. The adapter nominates a digest committing the parent, evidence and balances to SCP. Once consensus externalizes that value, those balances take effect. A paused slot credits nothing twice. The last finalized head has one subsidy awaiting its child.

Each nonempty settlement distributes exactly 250,000,000 grains. Each listed account gets one share. When division leaves spare grains, a rotating position in the sorted receipt list determines who gets one extra grain. At 100 signers each gets exactly 2,500,000 grains. In the application rehearsal one account misses a block, receives zero for that block and resumes earning on the next one.

The 100 reward accounts share a single synchronized head. The finality group has separate keys and a fixed test trust configuration. Owning more reward keys increases the operator's share of issuance without automatically changing that configuration.

### A validator ignores the home node

The [home-node rehearsal](home-node-rehearsal.mjs) starts a separate home signer process, seven validator application processes and the Go SCP runner on the same Mac. Ten accounts each bonded 10 test SILT. After SCP finalized a parent block, the home signer signed its hash. Each validator verified the receipts in its own inbox and proposed its own payout. The experimental local rule rejects a proposal that omits an account for which that validator received a valid receipt by the cutoff. The harness scheduled delivery through process-to-process IPC using logical arrival times. The five-of-seven trust configuration belongs to this experiment.

| Home receipt delivery | Result on the next finalized block |
| --- | --- |
| One validator discarded it. A second received it on time and relayed it to five peers. | The ignoring validator signed a proposal excluding home. The other six rejected it and finalized the complete payout. Home received 0.025 SILT, including when one peer received its receipt twice. |
| The only copy went to the ignoring validator. | Nine accounts shared the full 0.25 SILT. Home earned zero. |
| The peers received the receipt after the simulated cutoff. | They omitted it from their proposals. Nine accounts shared 0.25 SILT and home earned zero. |

The program applied each payout only after finality and checked that the finalizing replicas agreed on balances. This demonstrates inclusion for the specified delivery paths. With a five-of-seven quorum at least three enforcing witnesses are needed to block every possible omission quorum. Reaching a single honest peer is useful when it can relay to others. A block signature does not prove to a third party when it was received. Validators with different mandatory receipt sets may also stall until an acceptable candidate includes them all. Production gossip, timing and safe agreement under partitions still need testing. [Recorded run](home-node-results.json) · [Local attendance checks](participation/home-attendance.test.mjs)

### Where the receipts would live

A block can commit to the exact signed receipts with a fixed-size hash. Peers still need the receipt file to verify and apply the payout before voting. Archive operators can group the verified files by block range and publish them to object storage, or serve them from disks on an archive server. A node can verify a downloaded copy against finalized chain data. If all copies of an old file disappear, the hash alone cannot recreate it or support a full audit of that payout.

The [binary block experiment](participation/thin-block.mjs) wrote three reward-only blocks to a temporary directory and stored their receipts separately, indexed by block hash. Each block used 68 bytes, consisting of a four-byte height, a 32-byte parent hash and one 32-byte hash covering the resulting ledger state and the exact receipt file. This spends zero additional header bytes on receipt data beyond the existing space for a state commitment in this fixture. The reader replayed payouts for 100, 99 and 100 accounts. It rejected a missing file, a corrupted signature, an incorrect payout commitment and a wrong parent. This experiment uses its own header encoding and omits transactions and SCP finality certificates. A production FRAME implementation would need to preserve the native state-root semantics, for example by committing the receipt digest within authenticated state, and support peer delivery before finalization.

At 100 signers and one block every three seconds, retaining every original receipt costs about 3.48 TB per year per archive copy. An 8 TB disk could hold about two years of those receipts at that rate, with space for filesystem and indexing overhead. A home validator could retain a recent window while multiple independent operators keep full archives. Stellar describes a similar separation between the live validator database and history published to external storage. [Stellar storage guide](https://developers.stellar.org/docs/validators/admin-guide/prerequisites#storage)

## How large is the proof?

| Per reward block with 100 participating accounts | Bytes |
| --- | ---: |
| 100 ML-DSA-65 signatures | 330,900 |
| 100 registry indices plus a count | 404 |
| Compact proof | 331,304 |

For finality traffic, the [compact vote experiment](participation/compact-votes.mjs) encodes four ML-DSA-65 signatures on a common statement against five known validator keys. SILT's current public-key-plus-signature vector encoding takes 21,061 bytes for four votes. A signer bitmap plus the same four signatures takes 13,237 bytes when the correct registry is known. The experiment checked every four-of-five signer combination and rejected a wrong registry, changed block and damaged signature. These sizes cover only the vote bundle. Actual SCP messages also carry ballot and quorum information.

At one block every three seconds, the compact proof alone consumes **0.88 Mbit/s** for one copy, **9.54 GB/day**, or **3.48 TB/year** retained uncompressed. These are decimal units. Transfer over a 10 Mbit/s link would take about **0.27 seconds** under ideal conditions. Relaying to peers, SCP envelopes, application transactions and database storage add overhead. The native SILT commit encoding also transmits public keys; reusing registered keys here saves 195,200 bytes per 100 receipts.

For a blockchain comparison, an Ethereum EIP-4844 blob is 131,072 bytes. SILT's 100-account proof is about 2.53 blobs worth of data. At 1,000 participating accounts, the same encoding would produce 3,313,004 bytes per block and about 95.4 GB per day at the three-second target. The 1,000-account figure is calculated from the encoding. [Ethereum blob specification](https://eips.ethereum.org/EIPS/eip-4844#parameters)

### A smaller retained reward record

The [compact-record experiment](participation/compact-record.mjs) keeps one bit per registered account for attendance and a 32-byte hash committing to the exact receipts and block context. For 100 registered accounts, this is **45 bytes per block** of retained reward data, or **473 MB/year** at three-second blocks. The local experiment verified three blocks with 100, 99 and 100 signers, distributed the full subsidy each time and rejected a modified attendance list and a corrupted receipt. This format assumes the account ordering is already known from chain history.

Each live verifier still processes the full receipts. A historical audit needs a copy of those receipts from an archive. The experiment measures the reward record only. Headers, SCP messages, storage of the receipts themselves and actual network traffic are separate. The SCP adapter continues to use its original evidence path.

### Recording attendance across 64 blocks

The [window experiment](participation/archive-window.mjs) records changes in attendance across up to 64 blocks and commits to their individually verified receipts with one SHA-256 digest. Payouts still accrue separately on every block. Each group starts with a five-byte header and ends with a 32-byte digest. The account order is fixed across the test. A reader can reconstruct the attendance on every block. A reader who wants to independently verify the signatures also needs the original receipts and a trusted checkpoint.

| Attendance across 64 blocks | Earlier archive | New archive | Projected annual size at 3 s if repeated |
| --- | ---: | ---: | ---: |
| All 100 sign every block | 2,880 B | 37 B | 6.08 MB |
| One account misses a block and returns | 2,880 B | 42 B | 6.90 MB |
| Two different groups of 50 alternate | 2,880 B | 869 B | 142.73 MB |

The verifier reproduced balances and the 16-SILT total for each 64-block run and rejected altered attendance and missing, corrupted or reordered receipts. It also replayed a three-block partial group. The trial computes the checkpoint locally. Publishing it through SCP and keeping receipts available during and after the open window still require protocol integration. The sizes cover the compact attendance archive only. [Recorded sizes and payouts](participation/archive-window-results.json)

### Sending a smaller check-in

The [TLS experiment](participation/checkin-wire.mjs) measures encrypted record bytes on in-memory connections. One validator received check-ins for a known block from 100 authenticated sessions. A 32-byte block hash took 5,400 bytes across the connections. A 16-byte tag derived from each session key and the block hash took 3,800 bytes, including TLS framing. A one-byte acknowledgment cost 7,700 bytes in both directions when the validator also sent the block hash as a dedicated challenge to every account.

When one Mac controlled all 100 accounts, it could send 100 independently keyed tags on a single connection. With the fixed 100-account registry, one TLS record contained a 13-byte attendance bitmap and the tags. The measured sizes were 1,635 bytes with 16-byte tags and 3,235 bytes with 32-byte tags. The verifier identified a missing account and rejected swapped tags or check-ins referring to a different block. Independent home connections each pay their own record overhead.

The check-in scheme changes who can verify attendance. The receiving validator shares a session key with each account. Other parties need to trust the agreed attendance or obtain a separately verifiable proof. The native TLS test uses pre-shared keys. It excludes connection setup, IP/TCP, block distribution, other validators and SCP. It does not implement a post-quantum bonded login or establish the same assurance as a transferable ML-DSA signature. Validator omission and disagreement remain open.

### What the block interval changes

The table assumes exactly 100 accounts check in on every produced block, one copy of each receipt reaches a verifier, and the initial subsidy stays at 0.25 SILT. With those assumptions, the full receipts always occupy 331,304 bytes per block and the earlier compact history always occupies 45 bytes per block. The daily estimates multiply each measured size by the number of blocks. Blocks that accumulate more transactions over a longer interval can carry more transaction data.

| Block interval | Blocks per day | Full reward receipts per day | 16-byte check-ins on 100 connections per receiving validator per day | 45-byte reward history per year | SILT issued per day |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 3 s | 28,800 | 9.54 GB | 109.44 MB | 473 MB | 7,200 |
| 5 s | 17,280 | 5.72 GB | 65.66 MB | 284 MB | 4,320 |
| 6 s | 14,400 | 4.77 GB | 54.72 MB | 237 MB | 3,600 |
| 10 s | 8,640 | 2.86 GB | 32.83 MB | 142 MB | 2,160 |
| 12 s | 7,200 | 2.39 GB | 27.36 MB | 118 MB | 1,800 |

The same rate reduction applies to compact check-ins and fixed per-block consensus data at the same participation level. With the existing 42-million-block halving interval, a move from three to six seconds would stretch the first era from about four to eight years if applied from genesis. Payments would also wait longer on average for the next block. [SILT issuance schedule](../../docs/tokenomics.md#issuance-per-block)

I also tried ordinary lossless compression on three freshly signed 100-account blocks. Gzip produced 330,675–330,785 bytes from each 331,304-byte payload. Default Zstandard and Brotli at quality 5 produced slightly larger records than the original. All decoded byte for byte. These three samples saved under 0.2% with gzip.

### What Stellar stores

Stellar's operator guide estimates a typical mainnet validator working set of 30–60 GB and recommends a 100 GB local NVMe drive under its assumed 30-day retention policy. The hardware recommendation was checked against production in April 2024. Live state, recent history and temporary database space share the local disk. Basic validators participate in consensus. Full validators also publish complete history to separate storage, which Stellar describes as multiple terabytes. Other nodes use the archives to catch up. [Stellar storage guidance](https://developers.stellar.org/docs/validators/admin-guide/prerequisites#storage) · [Validator roles](https://developers.stellar.org/docs/validators#types-of-validator-nodes)

In a similar SILT design, a home node could keep current balances, the bond registry, recent validation evidence and a verified checkpoint. Independent archive operators would need to retain old receipts for later audits. At three seconds, keeping one day of original 100-account evidence alone would use 9.54 GB. A 30-day local window of that evidence would use about 286 GB. Total SILT node storage would also include ledger state, transactions and database overhead.

## Run from the repository root

The recorded environment used native Node.js 26 with ML-DSA-65 support, Go 1.27, Python 3, and Docker for the stock Core test. The Go module pins the standalone SCP implementation. The Python harness runs stock Core from a pinned image inside an isolated container.

```sh
cargo test --locked --manifest-path prototype/silt-scp/pallet/Cargo.toml
cargo check --locked --manifest-path prototype/silt-scp/pallet/Cargo.toml --release --target wasm32v1-none --no-default-features
node --test prototype/silt-scp/participation/ledger.test.mjs
node --test prototype/silt-scp/participation/home-attendance.test.mjs
node prototype/silt-scp/participation/compact-record.mjs
node prototype/silt-scp/participation/compact-votes.mjs
node prototype/silt-scp/participation/archive-window.mjs
node prototype/silt-scp/participation/checkin-wire.mjs
node prototype/silt-scp/participation/thin-block.mjs
node prototype/silt-scp/participation/bench.mjs --accounts 1 --rounds 120
node prototype/silt-scp/participation/bench.mjs --accounts 100 --rounds 120
go -C prototype/silt-scp/consensus test ./...
go -C prototype/silt-scp/consensus build -o /tmp/silt-scp-slots .
node prototype/silt-scp/home-node-rehearsal.mjs --engine /tmp/silt-scp-slots
node prototype/silt-scp/rehearse.mjs --engine /tmp/silt-scp-slots
node prototype/silt-scp/rehearse.mjs --engine /tmp/silt-scp-slots --founder-fleet
python3 prototype/silt-scp/stellar-core/rehearse.py --output /tmp/silt-stellar-outage.json --heads /tmp/silt-stellar-heads.jsonl
node prototype/silt-scp/live-rehearsal.mjs
```

## What remains open

The integrated run uses in-memory peer delivery, one common valid proposal and fixed, overlapping trust choices. The stock run uses loopback inside Docker and Stellar's own ledger and signing scheme. Both share one physical machine. The tests exercise a founder **process or identity outage**. An outage of the host itself would take down the entire lab. The 100-key benchmark measures cryptographic work against one head; a receipt shows that the key responded, and can be produced using another process's view of the ledger.

The baseline application receives a supplied set of receipts. The home-node rehearsal adds local inclusion checks for receipts each validator observed before its cutoff and permits competing proposals. Wide-area dissemination, delayed inclusion and incentives to omit other earners need a protocol and tests. An empty evidence set is rejected, so the present application cannot settle that block until a valid receipt is available. Durable restart, adversarial or changing trust configurations, a production FRAME pallet, and the one-way PoW handoff are outside this local prototype.

The positive result is specific to the trust graph exercised. A graph that makes the founder essential would stall on founder loss. The engineering decision is whether reliable home nodes can receive fair inclusion at an affordable data rate, and whether the founding operators' actual trust choices survive the loss of any one operator.

References: [Stellar Consensus Protocol paper](https://stellar.org/papers/stellar-consensus-protocol.pdf), [standalone Go implementation](https://github.com/bobg/scp), [SILT's current reward-proof encoding](../../substrate/runtime/src/sdk/participation.rs).
