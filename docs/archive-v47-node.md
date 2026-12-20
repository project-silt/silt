# Node notes (v47)

> **Archive: this describes the first chain, which ended at block 400,000.** [All pages for the first Silt chain](archive-v1.md)

These notes are for operators of the first Silt chain. A node for Silt v2 is described on [Run a node](launch.md).

## Key facts

| Item | Value |
| --- | --- |
| Last release | v47 (`silt-mainnet-v47-linux`), runtime `silt-pq` spec 47, source commit `f6e9248b1289ce44056b0a1a029842596264f07a`. Required from block 300,000. It replaced v46. |
| Platforms | Linux x86-64 and ARM64. The launcher picks the right binary. |
| Launcher | `python3 artifacts/run-scp-node.py --base-path DB --state STATE [--mine-to ADDRESS]` |
| Requirements | Python 3.9 or later. OpenSSL 3.5 or later to verify the release. |
| Database | Archive mode (full state history and all block bodies) |
| Ports | TCP 30333 for peers. RPC on loopback port 9944. |
| Upgrade deadline | Block 300,000 (it has passed) |
| Checkpoints | Blocks 61,233, 80,000, 82,000, 100,000 and 105,000. Reorganizations deeper than 100 blocks are refused. |

## Kinds of node

- **Observer.** Follows and checks the chain and serves RPC on your machine. Start the launcher without `--mine-to`.
- **Miner.** An observer that also mines until block 400,000. Add `--mine-to ADDRESS`.
- **Founding validator.** In v47, only the founding validator voted after block 400,001. Joining was closed, and `--join` and new bonds didn't add a voter.
- **Bonds.** Bonds made on the first Silt chain gave no vote under v47 and didn't carry over. To stake or nominate, see [Staking](stake-day-1.md).

**The founding validator** was on the v46 roster, and its node ran with the founding key. Joining stayed closed, so after block 400,001 it was the only voter until Silt took over. This was rehearsed on a local copy of the chain running the real v46 runtime: the founder finalized past block 400,012.

**Why was joining closed in v47?** An audit found that, with joining open, a single newcomer could stall finality on that chain permanently. Closing it kept the handoff safe. Open participation came with nominated proof of stake. [Silt consensus](silt-consensus.md)

## What v47 does at each height

| Height | What the node does |
| --- | --- |
| Up to 299,999 | Normal proof-of-work mining |
| 300,000 | The bridge: the chain installs the v47 runtime. Nodes on v46 or older stop following the chain here. |
| 400,000 | The last mined block. The launcher reads this block's hash from your own node, checks its proof of work and the founding commitment, then saves it. |
| 400,001 onward | A v47 node doesn't follow Silt after this block. To run a node now, see [Run a node](launch.md). |

## Upgrade an older node

1. Verify the v47 release against the key facts in [how mining worked](join.md).
2. Stop your old node cleanly. Keep its database.
3. Start v47 with the same database folder: `python3 artifacts/run-scp-node.py --base-path "$OLD_DB" --state "$STATE"`. Add `--mine-to` with your existing address if you mine.
4. Check that the genesis hash and peer count are right (the genesis hash is in [how mining worked](join.md)).

If you move a database to a new machine and the node is a bootnode, keep its network identity so others can still reach it.

## Mined-history checkpoints and the reorg limit

v47 rejects any chain that disagrees with blocks 61,233, 80,000, 82,000, 100,000 and 105,000. It also refuses any branch that would replace more than its last 100 blocks.

**Why?** In proof of work, the chain with the most work wins. Someone with a lot of rented CPU could mine a longer chain in private and publish it, which would erase blocks and rewards that everyone else considered settled. Checkpoints make the history up to those heights final for every v47 node, and the reorg limit caps how much recent history a private chain could replace.

**If your node was cut off.** 100 blocks is about 5 minutes. A node that was cut off for longer while it kept mining, or while it followed a small group of peers, can end up on its own branch, and it will then refuse the network's branch. To recover, stop it and run `silt-sdk-node revert --chain <spec> --base-path <db> <N>`, with N larger than the number of blocks it added on its own. Then start it again. It resyncs from peers.

## Restarts and backups

The launcher restarts the node if it crashes. Keep `--base-path` and `--state` on persistent storage and use the same folders each time. To back up, stop the node, copy both folders together, then start it again. A fresh node can always resync from peers, so the database is a convenience, not a secret. Your wallet key is the thing that must be backed up.

## How upgrades are approved

The chain's rules (its runtime) change only through signed upgrades. Two of three steward keys must approve the exact runtime code (today the founder holds all three, and in Silt v2 the keys switch off at v2 block 2,592,000; [Governance](../GOVERNANCE.md)), and the upgrade activates at a fixed height announced in advance. Block 300,000 is the exception: during mining, the signed node release itself carries the new runtime and installs it at that height, which is why every node must run v47 before then. Node releases are signed by the release key. Before installing one, check its signature and manifest hash. [v47 release notes](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v47-linux)

**Why stewards?** An unscheduled or unsigned change to the rules would be a way to take over the chain. Requiring a signed, published, scheduled upgrade gives every operator time to check the code and decide before it runs.

## History

Mainnet's genesis, its original launch procedure and the founding release (v1) are kept for reference. [Original launch procedure](https://github.com/project-silt/silt/blob/182fb6f6ba62049ae593bd4d335210d4679f2ebf/docs/launch.md) · [All releases](https://github.com/project-silt/silt/releases)
