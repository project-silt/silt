# Archive: the v1 to v2 plan

> **Archive: this describes the first chain, which ended at block 400,000.** This is the plan for moving from the mined first chain to Silt v2, kept for reference. Silt v2 is now the chain this handbook describes. [All archived v1 pages](archive-v1.md)

Silt starts as a proof-of-work chain so that SILT is spread fairly from zero. It then switches to **Silt v2**, a chain built on Bittensor's Subtensor, secured by nominated proof of stake: anyone can stake SILT to help run the network. This page lists what happens and when, and explains why. Heights are fixed. Dates are estimates that assume blocks keep their 3-second pace.

## Timeline

| Block | Around | What happens |
| --- | --- | --- |
| 0 | December 4, 2026 | Mainnet starts with zero SILT. CPU mining opens to everyone. |
| 300,000 | December 15, 2026 | The v47 rules switch on. Nodes on v46 or older stop following the chain. **Install v47 before this block.** |
| 400,000 | December 19, 2026 | The last mined block. About **100,000 SILT** has been mined in total (400,000 blocks × 0.25 SILT). |
| 400,001 | right after | The first block of **Silt v2**. Mining never resumes. If v2 isn't live yet, the v47 bridge runs with no block reward until it is. |

The current height is on the [explorer](https://siltapp.io/#explorer). If miners slow down or speed up, difficulty adjusts every 16 blocks to pull the average back to 3 seconds, so the dates move only a little.

## Now: mine with v47

**Why by block 300,000?** At block 300,000 the chain installs the v47 rules on itself, and a node running older software, including v46, can't follow those rules, so it leaves the chain at that block.

v47 is the release everyone should run today. It replaces v46, which was never activated. It runs on Linux x86-64 and ARM64, so most PCs and cloud servers can mine. It has fixed checkpoints at blocks 61,233, 80,000, 82,000, 100,000 and 105,000, and it refuses any reorganization deeper than 100 blocks, so nobody can replace mined history with a private chain. [Mine SILT step by step](join.md)

## Before Silt v2: nothing to do

Balances and accounts carry over to Silt v2 unchanged. **Don't bond on the current chain**, and don't use `siltcli participate`. It isn't needed and won't carry over as anything special. Stake or nominate after Silt v2 launches.

## At block 400,000: mining ends

**Why end mining at all?** Proof of work was chosen to hand out the first coins fairly: anyone with a CPU could earn them, with no presale and no founder allocation. It is a poor long-term way to secure a small chain. Whoever rents the most CPU can rewrite recent blocks, and energy goes into hashing instead of useful work. Once enough SILT is spread among many holders, staking can secure the chain more cheaply and give faster, final confirmations.

**Why a fixed height?** Everyone can see exactly when mining ends, from the first block. Nobody can extend mining for their own benefit, and miners can plan around a known end.

**Why about 100,000 SILT?** That is 0.48% of the 21 million cap. It is spread widely enough for many people to stake, and small enough that most SILT is still earned later by the people who secure the network.

## At block 400,001: Silt v2

Silt v2 is Silt's next chain software. It is a fork of [Subtensor](https://github.com/opentensor/subtensor), the chain that runs Bittensor. It keeps all of Silt's mainnet history: every address, balance and mined block carries over. It changes three things.

- **Consensus.** Miners are replaced by **nominated proof of stake**, modeled closely on Polkadot's current staking, after its 2026 reforms. Chain validators run nodes and bond SILT, anyone can nominate them, and elections pick the chain validator set. All new SILT goes to the chain validators and nominators who secure the network. v2 starts with one chain validator, run by the founder; more are added after multi-validator testing, target early January. [How Silt v2 consensus works](silt-consensus.md)
- **Markets.** Subtensor's liquidity pools are removed. Each subnet token (alpha) trades against SILT on its own order book, modelled on Stellar's. [How Silt works](network.md)
- **Subnets.** Subnet registration opens, at most one new subnet per day across the network. Subnets are permanent: once registered, a subnet is never removed.

The v2 code is in development and is not public yet. It will be published, with a signed release and its own tests, before it runs on mainnet.

| Part of Silt v2 | Status (December 9, 2026) |
| --- | --- |
| Remove Subtensor features Silt doesn't use (root network, EVM, leasing, crowdloans, pool orders) | Done, tested locally |
| Remove pools, add the order book, Silt's halvings and 3-second blocks | Done, tested locally |
| Permanent subnets with a SILT burn to register | Done, tested locally |
| Nominated proof of stake (chain validators, nominators, Phragmén elections, per-era rewards, instant unstaking for nominators, unbonding delay and slashing for chain validators) with post-quantum keys | Decided, being built |
| More chain validators, after multi-validator testing | Target early January |
| Migration that keeps all mainnet history | To do |
| Updated wallets, CLI and docs | To do |

## v47: the safety release (required before block 300,000)

v47 is the safety release for the current chain. **Every node and miner must install it before block 300,000.** The zero block reward after mining is a change to the chain's rules, and on this chain new rules arrive only with a node release at a fixed height. So v47 takes v46's place at block 300,000 instead of arriving later. It does three things:

- **Mining ends at block 400,000, as planned.** Nothing about the cutoff changes.
- **A bridge if Silt v2 is late.** If v2 isn't live at block 400,001, the founding validator finalizes blocks as a bridge until it is. **No block reward is paid during the bridge**, so the supply stays at about 100,000 SILT until v2 takes over. Silt v2 then arrives as an upgrade that keeps all history.
- **Stronger protection during the rest of mining.** v47 refuses deep reorganizations (attempts to replace more than the last 100 blocks with a privately mined chain) and adds checkpoints at 100,000 and 105,000 to those at 61,233, 80,000 and 82,000.

**Why no reward during the bridge?** The bridge relies on a single founding validator. Paying it the block subsidy would hand new SILT to one party, which goes against the fair, mined start. With no reward, nobody gains from the bridge lasting longer than necessary.

**Why have a safety release?** Switching consensus is the riskiest moment in a chain's life. A fixed deadline shouldn't force untested code into production. With v47 in place, the deadline is never a reason to rush v2.

[Signed v47 release](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v47-linux) · [Install steps](join.md) · [The detailed plan](https://github.com/project-silt/silt/blob/main/packages/mainnet/V47-PLAN.md)

## What this means for you

| You are… | What to do |
| --- | --- |
| A miner | Install v47 before block 300,000 and keep mining until 400,000. [Mining guide](join.md) |
| A SILT holder | Nothing. Your address and balance carry over to Silt v2. |
| Planning to stake or run a chain validator | Nothing yet, and don't bond on the current chain. Stake, nominate or run a chain validator after Silt v2 launches. [Silt v2 consensus](silt-consensus.md) |
| Planning a subnet | Registration opens in Silt v2. It costs at least 1 SILT, which is burned, and the network accepts one new subnet per day. Practice on a local network now. [Subnet guide](subnet-guide.md) |
| Running a Bittensor subnet | Read how subnets, alpha and staking map over. [Bring a Bittensor subnet](bittensor-pilot.md) |


## How mining worked (blocks 1 to 400,000)

Each node hashes with SHA-384 on one CPU thread until it finds a block that meets the current difficulty. The miner who finds an accepted block earns its 0.25 SILT subsidy plus its fees. The reward becomes spendable after 100 more blocks. Difficulty is recalculated every 16 blocks to keep the average at 3 seconds. One adjustment can raise or lower it by up to a factor of four.

Mining ends permanently after block 400,000. By then miners will have earned about 100,000 SILT (400,000 × 0.25). [Why mining ends](archive-plan.md#at-block-400000-mining-ends)

**Why CPU mining first?** A fair start. Anyone with an ordinary computer could earn the first SILT, without buying in or being chosen. Silt v2 needs SILT to be spread among many people before staking can secure the chain. Mining does that.


## Why mine first, then switch to staking?

Silt started with zero SILT. Until block 400,000, anyone can mine to a Silt address with an ordinary CPU. The miner who finds an accepted block earns its 0.25 SILT subsidy, which becomes spendable 100 blocks later. Mining hands out the first coins, about 100,000 SILT in total, without a presale or a founder allocation. [Mine SILT](join.md)

The endpoint is fixed. **Block 400,000 is the last mined block**, and mining never resumes. From block 400,001, Silt runs **Silt v2**, a fork of Bittensor's Subtensor that keeps all of Silt's mainnet history. Proof of work is a fair way to start a currency but a poor way to secure a small chain over the long run, because whoever rents the most CPU can rewrite recent blocks. Once SILT is spread among many holders, staking can secure the chain more cheaply and finalize blocks for good. [The plan](archive-plan.md)

In Silt v2, the chain is secured by **nominated proof of stake**, modeled closely on Polkadot's current staking, after its 2026 reforms. Chain validators run nodes and bond SILT of their own. Anyone can nominate them with their SILT, and Phragmén elections pick the chain validator set. All new SILT goes to the chain validators and nominators who secure the network, paid per 24-hour era and shared by stake after each chain validator's commission. Nominators aren't slashable and can unstake instantly; a chain validator's own stake is slashed for double-signing. All consensus signatures are post-quantum. Silt v2 starts with one chain validator, run by the founder; more are added after multi-validator testing, target early January. Being built. [How Silt v2 staking works, and why](silt-consensus.md)

Earlier versions of this paper proposed the Stellar Consensus Protocol for this phase. Silt dropped that plan. SCP's model of each validator choosing whom to trust is hard to reconcile with open entry. Nominated proof of stake lets anyone take part and is well understood.


## The founding README notice

The README carried this notice before the switch: "v47 is required before block 300,000 (around December 15, 2026). Every node and miner must install it. v47 replaces v46: a node still on v46 or older at block 300,000 stops following the chain. Don't install v46." It is kept here for the record.
