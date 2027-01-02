# Network upgrades

Silt's rules change only through signed runtime upgrades. This page lists the upgrades that are planned and the ones that have happened. For each one it says what changes and whether you need to do anything. How upgrades are approved is in [Governance](../GOVERNANCE.md).

Dates for upcoming upgrades are plans, and they can move. A date moves when testing or review needs more time, never to save time. An upgrade takes effect at a block, so no time of day is promised. The notice for each upgrade appears here before it goes live.

Block numbers on this page are the chain's own count. Siltapp shows them 400,000 higher, because it continues the numbering of the first Silt chain.

## Upcoming

### Upgrade 514: January

The exact night is announced once testnet and tool checks pass. There is no separate upgrade 513. Everything planned for it comes in 514, on testnet first and then on mainnet. Anything else 514 changes is added here before it goes live.

**Do I need to do anything?** Most people don't. Two groups should read on: anyone who has given a **Trading** or **NonTransfer** proxy to someone, and anyone who wants to **swap a coldkey**. Wallets and tools that support the new features will offer them once the chain is on 514.

**What changes**

- **Coldkey swaps work again.** Until this upgrade, wallets and siltcli 2.0.5 show "announce coldkey swap" as temporarily unavailable. Don't announce a swap before the upgrade: an announcement locks the account for about 6 days without completing, and it can only be cleared after that waiting period. The upgrade fixes it, and the clients show it again once the chain is on 514. **Unstake and stop validating before you swap a coldkey.** A swap doesn't move your SILT stake, your nominations or your validator role; they stay with the old coldkey. Do it before you announce the swap, because an announcement locks the account. A validator's bond takes 28 eras to unbond.
- **A Trading proxy can no longer sell staked alpha.** It trades free SILT and free alpha only. A new proxy type, **TradingStaked**, keeps the old power for anyone who wants it. The new limit can be read from the chain with no transaction. If you gave someone a Trading proxy and you need them to sell staked alpha, grant TradingStaked. In either case, grant a trading proxy only to someone you trust: a dishonest delegate can trade away what the proxy covers at a loss.
- **A NonTransfer proxy can do less.** The upgrade removes some calls from it. Existing NonTransfer grants follow the new rule automatically, and nobody has to grant again. Until the upgrade, grant NonTransfer only to someone you trust.
- **In siltcli, market orders fill now and return the rest.** From runtime 514, a market order placed without `--rest` fills what it can immediately and returns the unfilled part. It no longer rests on the book. An order placed with `--rest` still rests on the book as before.
- **More on-chain events** for indexers and explorers.
- **Unused built-in modules are removed** in runtime 514: Contracts, shielded transactions (MevShield), Scheduler, Preimage, SafeMode and RandomnessCollectiveFlip, along with the calls and stored data that go with them. Past blocks and events from those modules stay readable. From 514, `siltcli query mev-shield-next-key` stops working (it returns an error).
- **Fixes found in review.** We describe them here in full once the upgrade is live.

### The first Silt chain's public node stops: January 9, 2027 at the earliest

**Do I need to do anything?** Most people don't. Your SILT, your address and today's network are not affected. Read on only if you have a tool or a script that uses `v1-rpc.siltnetwork.org` or `/history/v1`, or if you want your own copy of the first chain.

**What changes.** The first Silt chain ended at block 400,000. Silt has kept one public node running so its history could still be read. That node, at `v1-rpc.siltnetwork.org`, is being retired. Its JSON-RPC and WebSocket addresses stop answering, and other nodes can no longer sync from it. The `/history/v1` address stops too, on both `v1-rpc.siltnetwork.org` and `rpc.siltnetwork.org`. Everything else on `rpc.siltnetwork.org` carries on.

**What stays.** The first chain's blocks, transactions and mining rewards stay readable at [siltapp.io/v1](https://siltapp.io/v1/). Those pages are being moved to saved files, so they no longer need the node. The node stops only after they have moved.

**If you use that address.** Save what you need before January 9. This is not a runtime upgrade, so it has no block.

### Node software update: later, no date

**Do I need to do anything?** Only if you run a chain validator, and then we contact you. Wallet users, nominators and everyone else do nothing.

**What changes.** Finality improvements in the node software. This is a node update, not a runtime upgrade, so it has no block and no on-chain step.

## Past

### Upgrade 512

Upgrade 512 went live on testnet and mainnet on January 1, 2027 (US Central time). Most people don't need to do anything. If you use siltcli 2.0.4, update to 2.0.5: from upgrade 512 on, 2.0.4 no longer stops a coldkey swap announcement. We describe the upgrade in full once 514 is live.

### Upgrade 511

**Do I need to do anything?** No. Node operators install nothing, and wallets and tools keep working without an update.

**What changed**

- **Coldkey-swap disputes expire after 7 days.** A dispute freezes the disputed coldkey for 7 days (201,600 blocks). After that the dispute lapses and the pending key change is cancelled. The account can then announce a new key change, with the full waiting period, and can dispute again. A dispute that was open when the upgrade landed follows the same rule.
- **Within those 7 days the stewards can act.** They can clear the dispute and the pending key change, or keep the coldkey frozen until they lift it. A freeze they keep never lapses on its own.
- **A dispute is a pause, not a recovery.** Whoever holds the coldkey can move its funds as soon as the freeze ends.
- **After block 2,592,000 there is no steward key.** The chain removes it at that block, so a freeze kept in place before then stays in place unless it is lifted first. The stewards do not keep a freeze without a plan to lift it before that block. After that block the 7-day limit is final.

Smaller items needed no action: a one-block correction in how the alpha issuance schedule measured a subnet's age (no balances changed, because there were no subnets at the cut), the removal of unused internal code, and a test-only fix. The transaction format version stayed 3.

| | |
| --- | --- |
| Took effect | block 286,424 (chain count), Dec 29 2026, 20:26:33 UTC. The first block run by the new version is 286,425, where the migration ran. It replaced version 510. |
| Upgrade file sha256 (the compressed code) | `59e306d86b79194b2b1f49f42a95f6a0c0fbd964fdf02d9601e95cefad90c5fe` |

### Upgrade 510

**Do I need to do anything?** No.

**What changed.** Each subnet's alpha mints 0.0125 per block in its first era, halving every 42,000,000 blocks counted from that subnet's registration, with a lifetime cap of 1.05M alpha. SILT is unchanged. The public testnet keeps its earlier alpha schedule (0.25 per block, 21M cap).

| | |
| --- | --- |
| Took effect | block 63,964 (chain count), Dec 22 2026, 03:00 UTC. The upgrade ran at the start of block 63,965. It replaced version 508. |
| Upgrade file sha256 (the compressed code) | `ef14601d1959704ed1a53accdaabc4724a17695f1ceb1660b7c2a9d994b15101` |

Each upgrade is added to this section when it goes live, with the block, the date and the fingerprint of the upgrade file.
