# Run a node

This page is for people who run a Silt mainnet node: an observer that follows the chain, a miner, or a node that serves RPC. To start mining from scratch, follow [Mine SILT](join.md). It covers download, verification and the first sync step by step.

## Use an AI agent

You can have an AI coding agent, such as [Claude Code](https://claude.com/claude-code), walk through running and upgrading your node with you. It can run the commands, read the output and fix problems as they come up. Point it at [siltnetwork.org/llms.txt](https://siltnetwork.org/llms.txt) first. That file lists Silt's key facts and pages in plain text.

**Never paste a seed phrase, password or key file into an agent**, or into any chat. When a step asks for a password, type it yourself at the prompt in your own terminal. An agent never needs your secrets to help, and anything you paste can be stored or logged.

## Key facts

| Item | Value |
| --- | --- |
| Current release | v46 (`silt-mainnet-v46-linux`), runtime `silt-pq` spec 46, source commit `36a10339f2d50b22ee6be32064044894ca36cdeb` |
| Platforms | Linux x86-64 and ARM64. The launcher picks the right binary. |
| Launcher | `python3 artifacts/run-scp-node.py --base-path DB --state STATE [--mine-to ADDRESS]` |
| Requirements | Python 3.9 or later. OpenSSL 3.5 or later to verify the release. |
| Database | Archive mode (full state history and all block bodies) |
| Ports | TCP 30333 for peers. RPC on loopback port 9944. |
| Upgrade deadline | Block 300,000, around December 15, 2026 |
| Checkpoints | Blocks 61,233, 80,000 and 82,000 |

## Kinds of node

- **Observer.** Follows and checks the chain and serves RPC on your machine. Start the launcher without `--mine-to`.
- **Miner.** An observer that also mines until block 400,000. Add `--mine-to ADDRESS`.
- **Founding validator.** In v46, only the founding validator votes after block 400,001. Joining is closed until a later upgrade. In v46, `--join` and new bonds don't add a voter.
- **Founding seat.** From block 300,000, any account can permanently bond 10 SILT. It gives no vote under v46, but carries over as an eligible Silt v2 seat at block 400,001. Bond with `siltcli participate` against a synced v46 node. [How to bond](join.md#bond-a-founding-seat-from-block-300000) · [Why founding seats](roadmap.md#founding-seats-from-block-300000)

**The founding validator bonds the same way.** Its account must already be on the v46 roster. From block 300,000 it bonds 10 SILT with `siltcli participate`, like any founding seat, and its node keeps running with the founding key. Joining stays closed, so after block 400,001 it is the only voter until Silt v2. This flow was rehearsed on a local copy of the chain running the real v46 runtime: the founder and an ordinary account both bonded, the founder finalized past block 400,012, and the ordinary bond stayed recorded with no vote.

**Why is joining closed in v46?** An audit found that, with joining open, a single newcomer could stall finality on the current chain permanently. Closing it keeps the handoff safe. Open participation arrives with Silt v2's seats, which were designed for it. [Silt v2 consensus](silt-consensus.md)

## What v46 does at each height

| Height | What the node does |
| --- | --- |
| Up to 299,999 | Normal proof-of-work mining |
| 300,000 | The bridge: the chain installs the v46 runtime. Nodes on older releases stop following the chain here. |
| 400,000 | The last mined block. The launcher reads this block's hash from your own node, checks its proof of work and the founding commitment, then saves it. |
| 400,001 onward | Blocks are finalized by validators instead of being mined, on the same database. The plan is for Silt v2 to take over here. If v2 isn't live yet, v47 (in preparation) has the founding validator finalize as a bridge with no block reward. [The plan](roadmap.md) |

## Upgrade an older node

1. Verify the v46 release as in [Step 1 of the mining guide](join.md#step-1-download-and-verify-the-release).
2. Stop your old node cleanly. Keep its database.
3. Start v46 with the same database folder: `python3 artifacts/run-scp-node.py --base-path "$OLD_DB" --state "$STATE"`. Add `--mine-to` with your existing address if you mine.
4. Check that the genesis hash and peer count are right, as shown in [Step 3](join.md#step-3-sync-the-chain).

If you move a database to a new machine and the node is a bootnode, keep its network identity so others can still reach it.

## Mined-history checkpoints

v46 rejects any chain that disagrees with blocks 61,233, 80,000 and 82,000.

**Why?** In proof of work, the chain with the most work wins. Someone with a lot of rented CPU could mine a longer chain in private and publish it, which would erase blocks and rewards that everyone else considered settled. Checkpoints make the history up to those heights final for every v46 node.

## Restarts and backups

The launcher restarts the node if it crashes. Keep `--base-path` and `--state` on persistent storage and use the same folders each time. To back up, stop the node, copy both folders together, then start it again. A fresh node can always resync from peers, so the database is a convenience, not a secret. Your wallet key is the thing that must be backed up. [Wallet backups](join.md#step-2-get-a-payout-address)

## How upgrades are approved

The chain's rules (its runtime) change only through signed upgrades. Two of three steward keys must approve the exact runtime code, and the upgrade activates at a fixed height announced in advance. That is how block 300,000 installs v46. Node releases are signed separately by the release key. Before installing one, check its signature and manifest hash. [v46 release notes](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v46-linux)

**Why stewards?** An unscheduled or unsigned change to the rules would be a way to take over the chain. Requiring a signed, published, scheduled upgrade gives every operator time to check the code and decide before it runs.

## History

Mainnet's genesis, its original launch procedure and the founding release (v1) are kept for reference. [Original launch procedure](https://github.com/project-silt/silt/blob/182fb6f6ba62049ae593bd4d335210d4679f2ebf/docs/launch.md) · [All releases](https://github.com/project-silt/silt/releases)
