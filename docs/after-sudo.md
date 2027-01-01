# How Silt changes after sudo ends

For about its first 90 days, Silt has a steward key that can change the chain's rules. Any two of its three keys must sign, and today the founder holds all three. At block 2,592,000 the chain removes the steward key by itself. This page explains what can still change after that, who decides, and what is left for node operators to add if they want it.

Block 2,592,000 is the chain's own count. Siltapp shows it as #2,992,000. It is expected around March 19, 2027, or a little later if the chain misses blocks.

## What ends at that block

- **The steward key (sudo).** The chain deletes it at the start of the block. Nobody has to act, and no call can create a new one.
- **Upgrades pushed onto the chain.** Until then, two of the three steward keys can replace the chain's rules for every node at once. After it, no account can.
- **Cancelling a slash.** The stewards can cancel a slash made by mistake until that block. After it, nobody can.
- **Changing settings.** Every setting that only the stewards can change stays at its last value, unless a later node release changes it.

Your accounts, SILT, subnet tokens, stake and open offers are not affected. Blocks, rewards, elections and trading carry on as before.

## How a change happens after that

A change to Silt then works like a change to Bitcoin. It comes as new node software, and each operator decides whether to run it.

1. Someone writes the change in public.
2. It ships as a signed node release. If it changes the rules, the release names the block where the new rules start.
3. Each operator reads the notes and decides whether to install it.
4. The new rules take hold only if enough chain validators run them. A block is final only with votes from more than two-thirds of the finality committee.

Operators who don't install it keep the old rules. If chain validators disagree, the chain can split, as Bitcoin can.

A node release that switches rules at a set block is planned, with a rehearsal before the steward key ends.

**Why do it this way?** Any key that can change the rules is a target. It can be stolen, pressured or misused. A fixed end block limits that trust to the first 90 days. The cost is speed: a critical fix is only as fast as the operators who install it. [Governance](../GOVERNANCE.md) explains releases and signing in detail.

## What is left to node operators

Two features are deliberately not built before the steward key ends. Operators can add either one later, through a node release they choose to install.

**Nomination pools.** A pool lets many people with small amounts nominate as one. They matter once more than 2,000 accounts nominate, because an election counts at most 2,000 voters. There were 6 on December 31, 2026, so there is nothing to solve yet.

**Surge pricing.** Fees on Silt are fixed. They don't rise when blocks are busy. Surge pricing would raise them at busy times, so that urgent transactions can pay to go first. There isn't enough real use yet to design that well, and a bad design is worse than a fixed fee. [Fees](fees.md)

## What no release can do to you

Nobody can force an install. The software you run is the software you chose.

## Related

- [Governance: who controls Silt's future?](../GOVERNANCE.md)
- [Network upgrades](network-upgrades.md)
- [Security model](security.md)
- [Consensus](silt-consensus.md)
