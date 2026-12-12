# Silt v2 consensus: nominated proof of stake

**Status: decided, being built.**

From block 400,001, Silt is secured by **nominated proof of stake (NPoS)** instead of miners. The design is modeled closely on Polkadot's current staking, after its 2026 reforms. Chain validators run nodes and bond SILT. Anyone can back chain validators with their own SILT by nominating them. Regular elections pick the chain validator set. The new SILT from each block goes to the chain validators and nominators who secure the network. Every consensus signature is post-quantum. [The plan and timeline](roadmap.md)

## Key facts

| Rule | Value |
| --- | --- |
| Model | Nominated proof of stake, modeled closely on Polkadot's current staking (after its 2026 reforms) |
| Chain validators | Run a node, bond at least **1,000 SILT** of their own (being finalized) and set a commission from 0% to 100% |
| Nominators | Back one or more chain validators with at least 1 SILT. Not slashable. Unstake instantly. |
| Elections | Sequential Phragmén picks the chain validator set from bonds and nominations |
| Chain validators at launch | 1, run by the founder, backed at genesis by exactly the 1,000 SILT minimum self-stake. More are added after multi-validator testing, target early January. |
| Rewards | All new SILT: 0.25 per block, about 7,200 per day, halving by block height, 21 million cap. Paid per era (24 hours), shared by stake after the chain validator's commission. |
| Fees | Paid in SILT only |
| Unstaking | Nominators: instant, but you forfeit the current era's reward. Chain validators: an unbonding delay (being built). |
| Double-signing | A chain validator's own stake is slashed by Polkadot's formula, min((3(k−1)/n)², 1), so a lone mistake costs nothing. Slashed SILT is burned. Nominators are never slashed. |
| Block time | 3 seconds |
| Signatures | ML-DSA-65 (FIPS 204) for blocks and finality votes |

**Chain validators vs. subnet validators.** *Chain validators* secure the Silt chain itself: they produce and finalize blocks. *Subnet validators* score miners inside a subnet. They are separate roles, and these docs always say which one they mean.

## Chain validators and nominators

**Chain validators** run a node that produces and finalizes blocks. Each bonds at least 1,000 SILT of its own (the exact minimum is being finalized) and sets a **commission** from 0% to 100%: the share of its rewards it keeps before paying its nominators. A chain validator's own stake can be slashed for double-signing.

**Nominators** don't run a node. They stake SILT and choose chain validators they trust. Their stake counts toward those validators in the election, and they share the rewards of the validators they back. Nominators are **not slashable** and can **unstake instantly**, like staking TAO on Bittensor.

**Why NPoS?** It lets everyone take part in security. People who can't or don't want to run a node can still back the chain validators they trust and share the rewards. The election spreads backing across many chain validators, so no single large holder can easily take over the set. It's a well-tested model: Polkadot has run it since 2020.

## Elections

The chain validator set is chosen by **sequential Phragmén**, the same election method Polkadot uses. It picks chain validators so that backing is spread as evenly as possible across the set, and it reflects every nominator's choices, including small ones.

**Why Phragmén?** A simple "most stake wins" election lets one large holder fill many places. Phragmén balances backing across the chosen chain validators, which makes it harder for any one party to control a large share of the set.

**When a new chain validator is picked.** *Being built.* A chain validator is chosen at the next era's election. An era is 24 hours, made of six 4-hour sessions, and the election runs 20 hours into the era. So the bond, the validator key, the "validate" call and any change to the validator count must all be on chain before that point. If they aren't, the validator waits a whole extra era. The new set takes effect 4 hours after the election.

Mainnet Silt v2 starts with a validator count of 1 (the founder's). More are added after multi-validator testing.

## Launch: one chain validator first

Silt v2 starts at block 400,001 with **one chain validator, run by the founder**, backed at genesis by exactly the 1,000 SILT minimum self-stake. More chain validators are added after multi-validator testing, with a target of early January. After that, the set grows through elections as people bond and nominate.

**What this means for trust.** Until other chain validators join, the founder's chain validator alone produces and finalizes blocks. Every node still checks every block. The founder can't forge signatures, move anyone else's funds, create extra SILT or change the rules outside the steward window. [Governance](../GOVERNANCE.md)

## Starting a new validator

*Being built.* A new chain validator's node has to catch up to the tip before it can take part. Follow these rules so it catches up quickly:

- **Sync from nodes at the tip.** Nodes sync over peer-to-peer connections, not over RPC. Sync a new node from the bootnodes listed in the v2 release (published with the release on December 15, being built), not from other new validators. Bootnodes are written as peer-to-peer addresses, for example `/dns/boot.siltnetwork.org/tcp/30333/p2p/<peer id>`.
- **Don't start many new validators from genesis at the same moment.** If you must, give each one the tip nodes as reserved peers.
- **Lock peers once you're at the tip.** Restart with `--validator --reserved-only --reserved-nodes …`, listing the nodes you trust.
- **If a node sits "Idle" far behind the tip, recreate it.** Start a fresh container or process instead of just restarting the old one.

**Why?** A node's sync target is the median of its peers' best blocks. New nodes that peer mostly with each other see a low median, so they crawl and can stay stuck far behind the tip.

## Archive, RPC and indexer nodes

*Being built.* Run archive, RPC and indexer nodes with `--runtime-cache-size 8`. Without it, a node that replays blocks past runtime upgrades can thrash. On the testnet, an archive node used 740% CPU without the flag and 6% with it. The Silt v2 release will list this flag when it is published.

## Rewards

All new SILT goes to the chain validators and nominators who secure the network: 0.25 SILT per block, about 7,200 SILT a day. It halves by block height on the same schedule as mining, up to the 21 million cap. Rewards are paid **per era**, which lasts 24 hours, and split between chain validators by era points exactly as Polkadot does it. There are no extra era points for finality votes. Each chain validator's rewards are shared between the validator and its nominators by stake, after the validator's commission. Rewards are paid in SILT, with nothing diverted. [SILT supply](tokenomics.md)

**No auto-buy.** Silt v2 has no protocol rule that spends staking rewards on alpha. Anyone who wants to buy a subnet's alpha regularly can automate it with their own bot.

**Why is early issuance high?** By design. Early Bitcoin and Bittensor also paid the most in their first years, when security depends most on bringing people in. Halvings then reduce issuance over time.

Fees are paid in SILT only. How fees are shared is being built.

## Unstaking

**Nominators** can unstake instantly. Rewards are paid per era (24 hours), so if you unstake partway through an era, you forfeit that era's reward.

**Chain validators** have an **unbonding delay** on their own stake (the length is being built). Their stake stays at risk of slashing for a while after they stop.

**Why the difference?** Only a chain validator can double-sign, so only its own stake needs to stay locked long enough for the proof to arrive. Nominators can't cause a double-sign, so they aren't slashed and don't need to wait. Polkadot's 2026 staking reforms made the same change.

## Slashing

A chain validator that signs two different blocks for the same slot, or two conflicting finality votes, can be proven to have done so, and **its own stake is slashed**. Slashed SILT is burned, not paid to anyone.

The share slashed uses Polkadot's formula: **min((3(k−1)/n)², 1)**, where *k* is the number of chain validators that misbehave in the same period and *n* is the number of chain validators. One chain validator on its own (*k* = 1) loses nothing. The share rises quickly as more misbehave together, and reaches all of their own stake once about a third of the set does. Nominators are never slashed: backing a chain validator that misbehaves costs you its rewards, not your SILT.

Until v2 block 2,592,000 (about 90 days), the stewards can cancel a slash that was made by mistake. After that, nobody can. [Governance](../GOVERNANCE.md)

**Why this formula?** Signing two conflicting things is the actual attack on safety, and it can be proven. A single chain validator doing it is almost always a setup mistake, such as running the same key on two machines, and can't break finality alone. Many doing it at once looks like a coordinated attack, so the penalty grows with the number involved.

## Post-quantum keys

Block production and finality use **ML-DSA-65**, the post-quantum signature standardized as FIPS 204, instead of the classical keys Polkadot uses for BABE and GRANDPA. Silt accounts already use ML-DSA-65.

**Why?** A large enough quantum computer could forge classical signatures. In consensus, that would mean forging blocks or votes, which breaks the chain whatever the account keys use. Silt aims to be quantum-resistant end to end.

## Before Silt v2: don't bond

**You don't need to do anything before Silt v2.** Balances and accounts carry over unchanged at block 400,001. Don't use `siltcli participate` or bond on the current chain. It isn't needed and won't carry over as anything special. Stake or nominate after v2 launches.

## Why not the Stellar Consensus Protocol?

Earlier Silt plans used the Stellar Consensus Protocol (SCP) after mining. Silt v2 doesn't. SCP asks each validator to choose which other validators it trusts. That works for Stellar's known institutions, but it is hard to combine with open entry. An audit of the earlier design also found that an open validator set could let a single newcomer stall the chain. NPoS is well understood and lets anyone take part. Silt still credits Stellar for the design of its order book. [How the order book works](alpha-markets.md)

## Credits

Silt v2 is a fork of [Subtensor](https://github.com/opentensor/subtensor) by the Opentensor Foundation (Apache-2.0). Its staking, elections and rewards are modeled on Polkadot's NPoS in Parity's [polkadot-sdk](https://github.com/paritytech/polkadot-sdk), adapted for post-quantum keys.
