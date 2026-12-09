# Silt v2 consensus: nominated proof of stake

**Status: decided, being built.**

From block 400,001, Silt is secured by **nominated proof of stake (NPoS)** instead of miners. The design is modeled closely on Polkadot. Validators run nodes and bond SILT. Anyone can back validators with their own SILT by nominating them. Regular elections pick the validator set. The new SILT from each block goes to the validators and nominators who secure the network. Every consensus signature is post-quantum. [The plan and timeline](roadmap.md)

## Key facts

| Rule | Value |
| --- | --- |
| Model | Nominated proof of stake, modeled closely on Polkadot |
| Validators | Run a node, bond SILT and set a commission. Details being built. |
| Nominators | Back one or more validators with any amount of SILT. Minimums being built. |
| Elections | Sequential Phragmén picks the validator set from bonds and nominations |
| Validator set at launch | 1 validator, run by the founder. It grows through elections as people stake. Exact numbers being built. |
| Rewards | All new SILT: 0.25 per block, about 7,200 per day, halving by block height, 21 million cap. Shared by stake after the validator's commission. |
| Fees | Paid in SILT only |
| Unbonding | 28 days |
| Double-signing | Slashed. Rules for nominators are modeled on Polkadot; final rules being built. |
| Block time | 3 seconds |
| Signatures | ML-DSA-65 (FIPS 204) for blocks and finality votes |

## Validators and nominators

**Validators** run a node that produces and finalizes blocks. Each bonds SILT of its own and sets a **commission**, the share of its rewards it keeps before paying its nominators.

**Nominators** don't run a node. They bond SILT and choose validators they trust. Their stake counts toward those validators in the election, and they share the rewards of the validators they back.

**Why NPoS?** It lets everyone take part in security. People who can't or don't want to run a node can still back the validators they trust and share the rewards. The election spreads backing across many validators, so no single large holder can easily take over the set. It's a well-tested model: Polkadot has run it since 2020.

## Elections

The validator set is chosen by **sequential Phragmén**, the same election method Polkadot uses. It picks validators so that backing is spread as evenly as possible across the set, and it reflects every nominator's choices, including small ones.

**Why Phragmén?** A simple "most stake wins" election lets one large holder fill many seats. Phragmén balances backing across the chosen validators, which makes it harder for any one party to control a large share of the set.

## Launch: one validator first

Silt v2 starts at block 400,001 with **one validator, run by the founder**. As people bond and nominate, elections add more validators, and the set grows over time. The exact sizes and timing are being built.

**What this means for trust.** Until other validators are elected, the founder's validator alone produces and finalizes blocks. Every node still checks every block. The founder can't forge signatures, move anyone else's funds, create extra SILT or change the rules outside the steward window. [Governance](../GOVERNANCE.md)

## Rewards

All new SILT goes to the validators and nominators who secure the network: 0.25 SILT per block, about 7,200 SILT a day. It halves by block height on the same schedule as mining, up to the 21 million cap. Each validator's rewards are shared between the validator and its nominators by stake, after the validator's commission. [SILT supply](tokenomics.md)

**Why is early issuance high?** By design. Early Bitcoin and Bittensor also paid the most in their first years, when security depends most on bringing people in. Halvings then reduce issuance over time.

Fees are paid in SILT only. How fees are shared is being built.

## Unbonding

Bonded SILT can be unbonded. It becomes spendable **28 days** after you ask, and it earns nothing during that time.

**Why 28 days?** A validator that misbehaves must still have its stake at risk when the proof arrives. A long unbonding period means nobody can misbehave and withdraw before they can be slashed. Polkadot uses the same period.

## Slashing

A validator that signs two different blocks for the same slot, or two conflicting finality votes, can be proven to have done so, and its stake is **slashed**. How much nominators lose with a slashed validator is modeled on Polkadot; the final rules are being built.

Until v2 block 2,592,000 (about 90 days), the stewards can cancel a slash that was made by mistake. After that, nobody can. [Governance](../GOVERNANCE.md)

**Why slash double-signing?** Signing two conflicting things is the actual attack on safety. With correct software it never happens by accident, and it can be proven.

## Post-quantum keys

Block production and finality use **ML-DSA-65**, the post-quantum signature standardized as FIPS 204, instead of the classical keys Polkadot uses for BABE and GRANDPA. Silt accounts already use ML-DSA-65.

**Why?** A large enough quantum computer could forge classical signatures. In consensus, that would mean forging blocks or votes, which breaks the chain whatever the account keys use. Silt aims to be quantum-resistant end to end.

## Before Silt v2: don't bond

**You don't need to do anything before Silt v2.** Balances and accounts carry over unchanged at block 400,001. Don't use `siltcli participate` or bond on the current chain. It isn't needed and won't carry over as anything special. Stake or nominate after v2 launches.

## Why not the Stellar Consensus Protocol?

Earlier Silt plans used the Stellar Consensus Protocol (SCP) after mining. Silt v2 doesn't. SCP asks each validator to choose which other validators it trusts. That works for Stellar's known institutions, but it is hard to combine with open entry. An audit of the earlier design also found that an open validator set could let a single newcomer stall the chain. NPoS is well understood and lets anyone take part. Silt still credits Stellar for the design of its order book. [How the order book works](alpha-markets.md)

## Credits

Silt v2 is a fork of [Subtensor](https://github.com/opentensor/subtensor) by the Opentensor Foundation (Apache-2.0). Its staking, elections and rewards are modeled on Polkadot's NPoS in Parity's [polkadot-sdk](https://github.com/paritytech/polkadot-sdk), adapted for post-quantum keys.
