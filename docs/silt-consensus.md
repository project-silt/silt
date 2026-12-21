# Consensus: nominated proof of stake

**Status: built and tested locally.**

Silt is secured by **nominated proof of stake (NPoS)**. The design is modeled closely on Polkadot's current staking, after its 2026 reforms. Chain validators run nodes and bond SILT. Anyone can back chain validators with their own SILT by nominating them. Regular elections pick the chain validator set. The new SILT from each block goes to the chain validators and nominators who secure the network. Every consensus signature is post-quantum. [The plan and timeline](roadmap.md)

## Key facts

| Rule | Value |
| --- | --- |
| Model | Nominated proof of stake, modeled closely on Polkadot's current staking (after its 2026 reforms) |
| Chain validators | Run a node, bond at least **1,000 SILT** of their own and set a commission from 0% to 100% |
| Nominators | Back one or more chain validators with at least 1 SILT. Not slashable. Unstake instantly. |
| Elections | Sequential Phragmén picks the chain validator set from bonds and nominations |
| Chain validators at launch | 1, run by the founder, backed at genesis by exactly the 1,000 SILT minimum self-stake. More are added after multi-validator testing, target early January 2027. |
| Rewards | All new SILT: 0.25 per block, about 7,200 per day, halving every 42 million blocks, 21 million cap. Worked out per era (24 hours), shared by stake after the chain validator's commission. Paid out every day, with nothing you need to claim. The chain doesn't pay by itself: Silt runs a service that pays every era. If it ever stopped, anyone could send the payout. Rewards not paid within 84 eras go to the stakers of a later era instead. |
| Fees | Paid in SILT only |
| Unstaking | Nominators: instant, but the part you unstake earns nothing for the current era. Chain validators: an unbonding delay of 28 eras (28 days). |
| Double-signing | A chain validator's own stake is slashed by Polkadot's formula, min((3(k−1)/n)², 1), so a lone mistake costs nothing. Slashed SILT is burned. Nominators are never slashed. |
| Block time | 3 seconds |
| Signatures | ML-DSA-65 (FIPS 204) for blocks and finality votes |

**Chain validators vs. subnet validators.** *Chain validators* secure the Silt chain itself: they produce and finalize blocks. *Subnet validators* score miners inside a subnet. They are separate roles, and these docs always say which one they mean.

## Chain validators and nominators

**Chain validators** run a node that produces and finalizes blocks. Each bonds at least 1,000 SILT of its own and sets a **commission** from 0% to 100%: the share of its rewards it keeps before paying its nominators. A chain validator's own stake can be slashed for double-signing.

**Nominators** don't run a node. They stake SILT and choose chain validators they trust. Their stake counts toward those validators in the election, and they share the rewards of the validators they back. Nominators are **not slashable** and can **unstake instantly**, like staking TAO on Bittensor.

**Why NPoS?** It lets everyone take part in security. People who can't or don't want to run a node can still back the chain validators they trust and share the rewards. The election spreads backing across many chain validators, so no single large holder can easily take over the set. It's a well-tested model: Polkadot has run it since 2020.

## Elections

The chain validator set is chosen by **sequential Phragmén**, the same election method Polkadot uses. It picks chain validators so that backing is spread as evenly as possible across the set, and it reflects every nominator's choices, including small ones.

**Why Phragmén?** A simple "most stake wins" election lets one large holder fill many places. Phragmén balances backing across the chosen chain validators, which makes it harder for any one party to control a large share of the set.

**When a new chain validator is picked.** A chain validator is chosen at the next era's election. An era is 24 hours, made of six 4-hour sessions, and the election runs 20 hours into the era. So the bond, the validator key, the "validate" call and any change to the validator count must all be on chain before that point. If they aren't, the validator waits a whole extra era. The new set takes effect 4 hours after the election.

Mainnet Silt starts with a validator count of 1 (the founder's). More are added after multi-validator testing.

## Launch: one chain validator first

Silt launches with **one chain validator, run by the founder**, backed at genesis by exactly the 1,000 SILT minimum self-stake. More chain validators are added after multi-validator testing, with a target of early January 2027. After that, the set grows through elections as people bond and nominate.

**The founder's seat.** The founder's chain validator keeps one seat while the network is small, so nobody can take over the network while it has few validators. It makes blocks and votes on finality like any other validator, with the same weight: one seat, one vote, whatever its stake. While it is the only validator, it makes every block and its vote alone finalizes them. It follows the same slashing rule as every chain validator, so while it is the only one, a double-sign costs it nothing. The seat is guaranteed at launch. The guarantee is planned to end at day 90, or later once at least 4 validators are eligible, through an upgrade before day 90. It does not end automatically yet. The founder can also give it up earlier. Once given up, it can't be restored, and the seat is elected like any other. No call lets anyone but the founder end it.

**What this means for trust.** Until other chain validators join, the founder's chain validator alone produces and finalizes blocks. Every node still checks every block. The founder can't forge signatures, move anyone else's funds, create extra SILT or change the rules outside the steward window. [Governance](../GOVERNANCE.md)

## Starting a new validator

To put your own account forward as a chain validator, see [Become a validator candidate](become-validator.md).

*Being built.* A new chain validator's node has to catch up to the tip before it can take part. Follow these rules so it catches up quickly:

- **Sync from nodes at the tip.** Nodes sync over peer-to-peer connections, not over RPC. Sync a new node from the bootnodes carried in the published chain spec (see [Run a node](launch.md)), not from other new validators. Bootnodes are written as peer-to-peer addresses, for example `/dns/boot.siltnetwork.org/tcp/30333/p2p/<peer id>`.
- **Don't start many new validators from genesis at the same moment.** If you must, give each one the tip nodes as reserved peers.
- **Lock peers once you're at the tip.** Restart with `--validator --reserved-only --reserved-nodes …`, listing the nodes you trust.
- **If a node sits "Idle" far behind the tip, recreate it.** Start a fresh container or process instead of just restarting the old one.

**Why?** A node's sync target is the median of its peers' best blocks. New nodes that peer mostly with each other see a low median, so they crawl and can stay stuck far behind the tip.

## Archive, RPC and indexer nodes

Archive, RPC and indexer nodes need a runtime cache of at least 8; the Silt node already keeps 8 and enforces this minimum, so you don't need to set `--runtime-cache-size`. With a smaller cache, a node that replays blocks past runtime upgrades can slow down badly. On the testnet, an archive node used 740% CPU with a smaller cache and 6% with 8.

## Rewards

All new SILT goes to the chain validators and nominators who secure the network: 0.25 SILT per block, about 7,200 SILT a day. It halves every 42 million blocks, up to the 21 million cap. Rewards are worked out **per era**, which lasts 24 hours, and split between chain validators by era points exactly as Polkadot does it. Your stake counts from the next era (eras are 24 hours). If you stake in an era's last 4 hours, it counts from the era after that. Unstaking during an era reduces that era's reward by the share of your stake you remove; the rest of your stake earns normally. If you unstake in an era's last 4 hours, the next era's reward is reduced the same way. Staking again doesn't win it back. Rewards cut by unstaking, or not paid out within 84 eras, aren't lost: they're added to the rewards of an era about 84 eras later, for everyone staking then. There are no extra era points for finality votes. Each chain validator's rewards are shared between the validator and its nominators by stake, after the validator's commission. Rewards are paid in SILT, with nothing diverted. [SILT supply](tokenomics.md)

**Why is early issuance high?** By design. Early Bitcoin and Bittensor also paid the most in their first years, when security depends most on bringing people in. Halvings then reduce issuance over time.

Fees are paid in SILT only. All fees and the block subsidy go to the staking reward pot, `5EYCAe5jKsDA3X2atoBzbT87dDYmh3X4sSmYH47LZon349UL`, and are paid from there to chain validators and nominators. No fees are burned. No one holds a key to the pot; see [Trust assumptions](security.md#trust-assumptions) for what the steward keys can and can't do with it.

## Unstaking

**Nominators** can unstake instantly. Rewards are worked out per era (24 hours), so if you unstake partway through an era, the part you unstaked earns nothing for that era. An account that was recently a chain validator keeps the 28-day delay.

**Chain validators** have an **unbonding delay** of 28 eras (28 days) on their own stake. Their stake stays at risk of slashing for a while after they stop.

**Why the difference?** Only a chain validator can double-sign, so only its own stake needs to stay locked long enough for the proof to arrive. Nominators can't cause a double-sign, so they aren't slashed and don't need to wait. Polkadot's 2026 staking reforms made the same change.

## Slashing

A chain validator that signs two different blocks for the same slot, or two conflicting finality votes, can be proven to have done so, and **its own stake is slashed**. Slashed SILT is burned, not paid to anyone.

The share slashed uses Polkadot's formula: **min((3(k−1)/n)², 1)**, where *k* is the number of chain validators that misbehave in the same period and *n* is the number of chain validators. One chain validator on its own (*k* = 1) loses nothing. The share rises quickly as more misbehave together, and reaches all of their own stake once about a third of the set does. Nominators are never slashed: backing a chain validator that misbehaves costs you its rewards, not your SILT.

Until block 2,592,000 (about 90 days; Siltapp shows it as #2,992,000), the stewards can cancel a slash that was made by mistake. After that, nobody can. [Governance](../GOVERNANCE.md)

**Why this formula?** Signing two conflicting things is the actual attack on safety, and it can be proven. A single chain validator doing it is almost always a setup mistake, such as running the same key on two machines, and can't break finality alone. Many doing it at once looks like a coordinated attack, so the penalty grows with the number involved.

## Post-quantum keys

Block production and finality use **ML-DSA-65**, the post-quantum signature standardized as FIPS 204, instead of the classical keys Polkadot uses for BABE and GRANDPA. Silt accounts use ML-DSA-65 by default.

**Why?** A large enough quantum computer could forge classical signatures. In consensus, that would mean forging blocks or votes, which breaks the chain whatever the account keys use. Silt aims to be quantum-resistant end to end.

## Why not the Stellar Consensus Protocol?

Earlier Silt plans used the Stellar Consensus Protocol (SCP). Silt doesn't. SCP asks each validator to choose which other validators it trusts. That works for Stellar's known institutions, but it is hard to combine with open entry. An audit of the earlier design also found that an open validator set could let a single newcomer stall the chain. NPoS is well understood and lets anyone take part. Silt still credits Stellar for the design of its order book. [How the order book works](alpha-markets.md)

## Credits

Silt is a fork of [Subtensor](https://github.com/opentensor/subtensor) by the Opentensor Foundation (Apache-2.0). Its staking, elections and rewards are modeled on Polkadot's NPoS in Parity's [polkadot-sdk](https://github.com/paritytech/polkadot-sdk), adapted for post-quantum keys.
