# Archive: how mining worked on the first Silt chain

> **Archive: this describes the first chain, which ended at block 400,000.** Mining ended there and can't be done any more. If you mined SILT, it carried over to Silt: see [Use your mining account](use-mining-account.md). New users: see [Staking](stake-day-1.md). [All pages for the first Silt chain](archive-v1.md)

The first Silt chain ran from December 4, 2026 to block 400,000. It was a CPU proof-of-work chain that anyone could mine, on a Linux computer (x86-64 or ARM64) or in Docker on a Mac or Windows PC, with the signed **v47** release. There was no presale and there is no founder allocation. Mining was the only way new SILT was created. [Explorer](https://siltapp.io/#explorer) · [v47 release](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v47-linux)

**v47 was required from block 300,000.** At block 300,000 the chain installed the v47 rules on itself, and nodes on v46 or older stopped following the chain there.

## Key facts of the first chain

| Item | Value |
| --- | --- |
| Release | v47, tag `silt-mainnet-v47-linux`, runtime `silt-pq` spec 47. It was required from block 300,000. |
| Platforms | Linux x86-64 and Linux ARM64 (native programs). Mac and Windows through Docker. |
| Genesis hash | `0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b` |
| Release manifest SHA-256 | `5611970d4afeffc6f22ec03bbe8e865c94771827cf3d0fedebd750cf7f5da24c` |
| Release key fingerprint | `f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f` |
| Block reward | 0.25 SILT per mined block, spendable after 100 more blocks |
| Block target | 3 seconds on average |
| Last mined block | 400,000. Mining stopped there permanently. |

## How it worked

A miner downloaded the signed v47 release and checked its signature, chose a payout address, synced the chain, and started the node with that address. Each block it found paid 0.25 SILT, spendable after 100 more blocks. The wait meant a reward became spendable only once its block was safely buried, because two miners sometimes found a block at nearly the same moment and the network kept only one. v47 also had fixed checkpoints at blocks 61,233, 80,000, 82,000, 100,000 and 105,000. Difficulty adjusted every 16 blocks to keep the average block time near 3 seconds. A miner's key file stayed on the miner's own computer.

## After mining ended

Block 400,000 was the last mined block. After it, Silt is secured by nominated proof of stake: chain validators run nodes, anyone can nominate them with SILT, and new SILT goes to the chain validators and nominators who secure the network. Mined SILT and its address carried over unchanged. [The plan](roadmap.md) · [How Silt consensus works](silt-consensus.md)

If you still hold a mining account, add it to Silt Wallet or siltcli: [Use your mining account](use-mining-account.md). Keep your recovery phrase or backup file safe. Nobody legit will DM you first asking for it.
