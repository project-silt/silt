# Alpha Market disk growth on a running node

Open orders occupy current state. Fills and cancellations release the funds and remove completed orders from current state. The node also stores blocks, receipts, indexing data and older state. Its database can keep previously allocated space for reuse. A block explorer's order count therefore measures something different from the space occupied by a node on disk.

## Observed growth

The run followed 423 finalized blocks in about 23 minutes 30 seconds and confirmed 2,824 signed transactions from 65 accounts. Of these, 2,689 were market instructions. At the upgrade, the book held 1,024 funded bids and 1,024 funded asks. The figures below measure allocated ParityDB space. MiB means 1,048,576 bytes. [Disk and retention receipt](verified-sdk-v23-v24-market-disk.json)

| Phase | Finalized height range | Signed actions | Elapsed | Archive growth | Pruned growth |
| --- | --- | ---: | ---: | ---: | ---: |
| Quiet before trading | 40–72 | 0 | 1m 46s | 1 MiB | 1 MiB |
| Place bids and asks | 72–328 | 2,048 | 14m 13s | 35 MiB | 28 MiB |
| Replace, cancel, fill and replenish | 328–424 | 640 | 5m 21s | 12 MiB | 11 MiB |
| Quiet with both sides populated | 425–457 | 0 | 1m 47s | 1 MiB | 1 MiB |

Placement averaged 2.46 MiB per minute on the archive node and 1.97 on the pruned node. During turnover, the rates were 2.24 and 2.05 MiB per minute. The comparatively small current book accounted for 603,917 encoded key and value bytes across its five market storage maps. Physical storage also includes trie overhead, history and the signed block bodies.

At finalized height 226 both nodes still served block 40 and its historical state. At height 310 the archive node still served them. The pruned node returned an empty result for the old body and explicitly reported that it had discarded the old state. Both served identical data for block 310. That confirms the configured 256-block horizon took effect during the test.

### What changed on shutdown

At block 470, the Docker guest and the host reported identical allocation for each node. We stopped both cleanly and measured their database files twice, two seconds apart. The stopped readings agreed.

| Node | Running, MiB | Stopped, MiB | Files running → stopped |
| --- | ---: | ---: | ---: |
| Archive validator | 267.06 | 282.07 | 75 → 137 |
| Pruned observer | 49.06 | 329.65 | 3 → 229 |

The pruned observer's database directory contained only three files during the run. Its first clean shutdown materialized 226 more files and added 280.59 MiB of allocated space. The archive validator had already reopened its database during the consensus handoff and started with more files. These different points in ParityDB's write and allocation cycle explain how a node that discards old state can occupy more disk in this snapshot. We did not measure how much of the new allocation will be reused. Daily or monthly storage budgets need a longer run with repeated flushes and compactions. [Filesystem readings before and after shutdown](verified-sdk-v23-v24-market-disk.json)

## What the rehearsal measures

A fresh Docker validator runs ParityDB with archived blocks and states. A separate Docker observer follows the same finalized chain with 256-block retention for blocks and state. Both databases use host-backed directories on the same machine. The bridge publishes only loopback RPC. One elected signer lets the rehearsal measure storage and exercise a live upgrade without requiring another operator.

The validator mines the original SILT, bonds it, and enters NPoS. It funds 64 separate ML-DSA maker accounts. An objective dot-product task issues SOAK to its worker. That account distributes SOAK to the makers. One holder nominates the chain signer, another sets a subnet validator commission and two holders stake SOAK with that validator. Subnet stake and token issuance stay steady throughout the market phases.

- **Quiet before trading.** Both peers follow 32 produced blocks with the accounts and stakes already in place.
- **Open orders.** Each maker signs 16 bids and 16 asks, spread across prices. Both sides of SOAK/SILT reach 1,024 individual orders.
- **Turnover.** Makers sign 128 replacements and 128 cancellations. A separate taker account buys and sells against 128 standing orders across both sides. Makers post 256 funded orders and bring the book back to its original depth. An additional maker replaces one existing ask with an identifiable best ask for the later upgrade check.
- **Quiet with funded orders.** Both peers follow another 32 blocks. The driver seals one holder's signed bid cancellation locally. The driver can later submit that exact transaction after the runtime has changed.

Every counted workload transaction must appear in a finalized block with the expected signer, nonce and successful receipt. The driver reads the full order book through bounded pages. Disk samples follow each batch and every eight blocks in the quiet phases. Each sample records the finalized height and hash before and after walking the database directory. [Market workload and measurements](sdk_market_soak.py) · [Disposable node launcher](sdk_market_soak_node.py)

Each offer covered four lots of 1,000 SOAK grains each. Bids spanned 89–120 SILT grains per lot and asks spanned 300–331. The signers paid the normal transaction fee for every transaction. These deliberately small funded quotes make storage and matching measurable with little test currency. Neither the prices nor the trade sizes estimate real demand.

## Reading the byte counts

**Allocated bytes** count the filesystem blocks underlying regular files within the ParityDB directory. **Apparent bytes** sum file lengths, which can include sparse regions. A file moving during a live directory walk can introduce a small difference between repeat measurements. Node logs, wallets, images, the signing journal outside ParityDB, and the overall Docker virtual disk use separate space.

ParityDB creates files in chunks and flushes its write-ahead log. An observer newly synced into an empty directory may have a different starting layout from a validator that reopened its database during the mining handoff. Compare the start and end of each phase on the same node. A quiet phase can grow and an active phase can reuse space. A sustained deployment needs measurements over longer compaction and retention cycles on its intended filesystem.

## Inspect the measurements

The live upgrade guide includes the complete node, market and upgrade procedure. For this storage comparison keep the archive and 256-block observer on distinct data directories. Supply the observer's RPC and data directory to the market driver. Its JSON receipt contains phase boundaries, transaction counts, byte deltas, measured elapsed seconds and every interval sample. [Reproduce the local procedure](LIVE_RUNTIME_UPGRADE.md#reproduce-the-local-procedure)

After the older block falls outside the observer's retention window, the following read-only check compares the actual block bodies and historical state on both peers. Set the paths and RPC endpoint to those in the local procedure. For the recorded chain, block 40 held the funded accounts and staking positions.

```sh
python3 substrate/localnet/sdk_market_soak.py retention --home "$market_run/chain" \
  --wallet "$market_run/tools/release/silt-wallet" --observer-rpc "$(jq -er .rpc "$market_run/observer.json")" \
  --old-height 40 --output "$market_run/retention.json"
```

For a shutdown measurement, wait for both peers to agree at a recent finalized height. Stop both nodes gracefully before measuring their ParityDB directories again. Take two size readings while both nodes are stopped to verify a stable result. An unclean forced stop leaves a different write-ahead log and cannot provide a comparable measurement.
