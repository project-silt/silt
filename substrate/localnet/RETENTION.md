# Retained history and observer recovery

Run at least one archival node with the default settings to serve history from genesis. A session-enabled node can bound recent history by adding `--retain-blocks 256` to its direct `silt-node run` command. The setting persists in its private data directory. `GET /history` on the local operator interface reports the oldest retained state, signing floor and number of resident states and block bodies.

## What the node keeps

Before the first staking block, the operator needs the unsettled mining history to verify the election and compare forks. Retained mode defaults to a budget of 4,096 mining blocks. Use `--retain-blocks N --bootstrap-limit M` to choose a different budget. This constrains pre-handoff height and the normal sync importer limits each fork download to the larger of 128 blocks and the chosen retention depth. A fresh node that reaches the mining budget keeps its verified prefix on disk. A larger approved budget can continue that replay. A shallow node confronted with a deep competing pre-finality fork can start a fresh replay from an archival peer. The archival profile can compare the complete competing fork itself.

After the handoff, the node periodically snapshots the locally executed FRAME state at a finalized height. The snapshot includes all live native and subnet balances, stake, open orders and escrow. It preserves a small set of launch headers and their summaries, replaces obsolete checkpoint journals with a durable signing floor, and retains the active signing records above that floor. After an import completes, the historical block window contains fewer than twice the requested number of bodies once regular pruning has begun. A catch-up batch temporarily uses additional memory while it is verified. The amount of storage required for the current live state depends on actual accounts, assets and open work.

Look up expired historical receipts and order books on the archival node. A fresh normal observer replays from genesis through an archival peer and verifies signatures, execution and the resulting state root. A lagging retained node can fetch missing blocks from an archive beginning at its own finalized tip. Snapshots received over the network are never part of normal peer sync.

## Optional reviewed state transfer for an observer

An operator can initialize a **new read-only observer** at an explicitly reviewed finalized hash. This can be useful when the past PoW phase exceeds that observer's resource budget. The exporting operator uses a stopped archive or another node that originally verified the chain from genesis. Exporting reopens the database and checks its locally verified history. The exported file contains public chain state. It contains no signing files or credentials.

```sh
silt-node checkpoint export --spec testnet-spec.json --base-path /path/to/stopped/archive/data \
  --height 57 --retain-blocks 256 --out checkpoint.scale
```

The exporter prints the height, header hash, genesis hash, byte count and BLAKE2-256 digest of the whole file. Obtain the finalized header hash, agreed launch manifest and file digest through separately authenticated operator channels. The receiving operator explicitly trusts that finalized checkpoint and the reviewed file. This option skips verification of the earlier block-by-block history on the receiving machine.

```sh
silt-node checkpoint import --spec testnet-spec.json --base-path /path/to/new-observer-data \
  --file checkpoint.scale --launch-manifest agreed-launch.json \
  --trusted-finalized "57:$reviewed_block_hash" --snapshot-digest "$reviewed_file_digest"
```

The target directory must be new. Import checks the reviewed file digest, header hash, genesis, launch election, consensus phase and the state root rebuilt from trie entries. Start the observer with its new base path, peer list and local control token. It verifies every subsequent certificate and block. Such a home rejects `--key`, including an old validator’s key, across restarts and later pruning. This is an observer recovery method. To restore a signing validator, use its own intact current database and durable signing records or the documented key-rotation process.

The local drill prunes through live VEC bids, asks and task escrow, reopens the node offline, verifies interrupted snapshot publication, releases funded collateral under the restored quorum, and compares the result to an archive. It also exercises an intentionally small pre-election budget and explicit observer-only imported state. [Rehearsal](retained_history.py) · [Recorded run](verified-retained-history.json)
