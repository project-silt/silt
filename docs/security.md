# Security model

This page lists every protection Silt uses against known exploits, with the reason for each. It also lists what you have to trust: the few powers that people hold, and their limits. [The plan](roadmap.md)

## Key facts

| Area | Protection |
| --- | --- |
| Consensus | Nominated proof of stake modeled on Polkadot: chain validators and nominators, Phragmén elections, more than two-thirds of the finality committee (up to 100 elected chain validators) to finalize, a chain validator's own stake slashed for double-signing, nominators not slashable. Starts with one chain validator, run by the founder. |
| Order book | Self-trade prevention, a refundable deposit per offer, a crossing limit per call, a minimum offer size, a cap on open offers per account |
| Order book | The alpha price drives nothing: no emission, reward, fee or threshold reads it |
| Fees | Every fee is in SILT |
| Subnets | Permanent. Registration burns SILT, doubling with each registration, and is limited to one per day |
| Accounts | Post-quantum signatures (ML-DSA-65) for accounts and consensus. Bittensor and Polkadot keys don't work on Silt. No EVM. |
| Trust | Steward keys (2-of-3 sudo, all held by the founder today) that the chain switches off by itself at block 2,592,000 (the chain's own count; Siltapp shows it as #2,992,000). The founder's single chain validator at launch, until more are added (target early January 2027). [Governance](../GOVERNANCE.md) |

## Consensus

Nominated proof of stake secures the chain. It is modeled closely on Polkadot:

- chain validators run nodes and bond at least 1,000 SILT of their own; anyone can nominate them with their SILT;
- Phragmén elections pick the chain validator set, spreading backing as evenly as possible;
- a block is final with votes from more than two-thirds of the finality committee: up to 100 elected chain validators that recently produced blocks, redrawn every 4 hours;
- a chain validator's own stake is slashed for double-signing, by Polkadot's formula min((3(k−1)/n)², 1) (*k* offenders out of *n* chain validators), so a lone mistake costs nothing; its own stake also has an unbonding delay of 28 eras (28 days) so it stays at risk long enough to be slashed;
- nominators can't double-sign, so they aren't slashed and can unstake instantly;
- post-quantum ML-DSA-65 signatures for blocks and finality votes.

[Silt consensus, with the reasons](silt-consensus.md)

## Order book

Each alpha has one order book against SILT, modelled on Stellar's decentralized exchange. [How order books work](network.md#why-order-books-instead-of-pools)

**Self-trade prevention.** An incoming order never trades with an offer from the same account. The resting offer is cancelled instead, and matching continues.

**Why?** Trading with yourself creates fake volume and fake prices at no cost. Different accounts can still share an owner, so volume alone doesn't prove independent demand. That is one more reason nothing important depends on the price (see below).

**A refundable deposit per offer.** Each open offer holds 0.01 SILT, returned when the offer fills or is cancelled. An account can hold at most 64 open offers.

**Why?** Every offer takes space in the chain's state, which every node stores. A deposit makes spamming the book with thousands of tiny offers cost real money, and the cap stops one account from filling it. Honest traders get the deposit back.

**A crossing limit per call.** One order can match at most 32 resting offers in a single transaction. What fills stands. The rest of the order either rests on the book or is refunded, as the trader chooses.

**Why?** Matching costs computation, and a block has a fixed budget. Without a limit, one order against a book of thousands of tiny offers could take more work than a block can hold. Filling what fits, instead of rejecting the whole order, means a busy book can't be used to block traders.

**A minimum offer size.** An offer must commit at least 0.001 SILT (to buy) or 0.001 alpha (to sell).

**Why?** Dust offers cost the network almost as much as real ones and are mainly useful for spam or for cluttering the top of the book.

**The alpha price drives nothing.** Subnet emissions follow each subnet's block-height schedule. Staking rewards are the SILT subsidy, shared by stake. Fees are set and paid in SILT. Thresholds, such as nomination minimums, are fixed amounts, not values converted at the market price. Staking rewards are never spent on alpha automatically. No chain rule reads the price at all, so Silt needs no on-chain price average; price history and statistics come from siltapp's off-chain indexer.

**Why?** A thin market is easy to push. Someone can trade with a second account they own, or place and cancel large offers. If emissions, rewards or thresholds followed the price, moving the price would move money or other people's stake. Keeping the price out of every rule means manipulating it gains nothing beyond the trades themselves. Wallets and explorers still show the price, for information.

## Fees are in SILT

Every transaction fee is set and paid in SILT, by the account that signs. Two exceptions: an account can agree to pay for calls its proxy makes, and some subnet calls signed by a hotkey are charged to its coldkey. There is no paying a fee by selling alpha. An account that holds only alpha needs a little SILT before it can transact, and Silt Wallet and siltcli warn when SILT is too low for fees.

**Why?** An earlier design let the chain sell an account's alpha to cover its fee, with a price floor read from the market. A thin alpha market's price is easy to push, so that floor could be gamed. Removing alpha-funded fees takes the alpha price out of every rule. One fee currency also means one price for block space, and the people who secure the chain are paid in SILT. [Fees are paid in SILT](network.md#fees-are-paid-in-silt)

## Subnets

**Subnets are permanent.** A subnet can never be dissolved, deregistered or pruned, and there is no limit on the number of subnets.

**Why?** If subnets can be removed, someone can try to get a rival removed, or a subnet's users can lose their alpha and stake overnight. Permanent subnets remove that whole class of attack. Anyone building on a subnet knows it will still exist next year.

**Registration burns SILT, doubling each time.** The first registration costs 1 SILT. Each registration doubles the next price, which starts at twice the last price paid, is back at the last price paid after 7 days (201,600 blocks), and reaches the 1 SILT floor after at most 14 days. Only one subnet can be registered every 28,800 blocks (about 24 hours) across the whole network. An attempt too early fails, and the chain shows when the next one is allowed. Both values are constants in the runtime, and no call can change them. Until block 2,592,000, the steward keys could change them only by replacing the runtime. The SILT is burned, not locked, and is never refunded.

**Why?** Subnets are unlimited and permanent, so something has to stop someone registering thousands of them. The daily limit caps how fast anyone can register, and a doubling price makes a burst very expensive while keeping a single registration cheap. Burning instead of locking means there is no deposit to reclaim, so creating a subnet is a real, one-way cost.

**Check the price right before you register.** The registration call takes no maximum price, and someone else's registration just ahead of yours can double your cost. Check the price (`subnetInfo_getLockCost`) and the next allowed block (`subnetInfo_getNextRegistrationBlock`) right before you send, and use a short-lived (mortal) transaction.

**Why?** The price changes with every registration and every block, so a stale quote can be wrong by the time your transaction runs.

## Post-quantum accounts

Silt accounts sign with ML-DSA-65 (FIPS 204), a post-quantum signature. In Silt, block production and finality votes use it too. Bittensor and Polkadot keys use classical signatures and don't work on Silt. Every link between Silt nodes is encrypted with post-quantum key exchange (X25519MLKEM768). Silt has no EVM.

**Why?** A large enough quantum computer could forge classical signatures, which would let someone take over accounts, forge blocks or forge votes. Using post-quantum signatures for accounts, blocks and votes means none of them depends on classical cryptography holding up. Leaving out the EVM keeps one account system and one signature scheme, with a smaller attack surface. [Accounts are post-quantum](network.md#accounts-are-post-quantum)

## Trust assumptions

These are the places where Silt relies on people instead of rules. Each one is limited and public.

**The founder's power ends quickly by design.** Every special power below either expires at a fixed block or can only do one narrow thing. After about 90 days of Silt, nobody, including the founder, can change the rules on the chain. [Governance: who controls Silt's future?](../GOVERNANCE.md)

**The founder's guaranteed seat.** The founder's chain validator keeps one seat at launch, without needing to win an election. It makes blocks and votes on finality like any other validator, with the same weight: one seat, one vote, whatever its stake. While it is the only validator, it makes every block and its vote alone finalizes them. The guarantee is planned to end at day 90, or later once at least 4 validators are eligible, through an upgrade before day 90. It does not end automatically yet. The founder can give it up at any time and can't take it back.

**Steward keys (sudo): can change the rules; switch off by themselves after about 90 days.**

Silt has a sudo key, which can make any change to the chain, including runtime upgrades. It is a multisig of three steward keys, and any two must sign. **The chain removes it by itself** at block 2,592,000, about 90 days after Silt started. Nobody has to act, and nobody can delay it except by a sudo upgrade, which would be public. After that block, the power is gone for good: no call can create a new sudo key.

**Today, the founder holds all three steward keys.** So for now, 2-of-3 protects against one key being lost or stolen, not against the founder. Until block 2,592,000, you are trusting the founder not to misuse sudo. Because sudo can change the runtime, a dishonest key holder could also change the removal rule before it runs, so this trust lasts the full 90 days. Every sudo call is public on the chain.

**The staking reward pot.** Block rewards and fees collect in one account, the staking reward pot: `5EYCAe5jKsDA3X2atoBzbT87dDYmh3X4sSmYH47LZon349UL`. Staking payouts are taken from it. No one has a private key for it. Its address comes from a fixed ID in the runtime ("silt/sts"), and only the runtime's reward and payout code can move SILT out of it. The steward keys can't empty it with a direct call either, because the calls that could (`force_transfer`, `force_set_balance`, `sudo_as` and raw storage writes) are refused even to sudo. But until block 2,592,000 (Siltapp shows it as #2,992,000), the steward keys can replace the runtime, and a new runtime could change how the pot pays out. This is the same trust described above, not an extra one. After that block, only a new node release that operators choose to install could change it.

> **What we checked (December 21, 2026).**
>
> - In the runtime source for spec version 508: the pot's address, the code that pays into and out of it, the calls refused even to sudo, and the block where sudo ends.
> - On the live chain: the genesis hash; spec version 508; that the runtime code on chain is exactly the code in the signed genesis, unchanged since launch; that the sudo key is the 2-of-3 steward multisig; and that no transaction has ever been signed from the pot (its nonce is 0).
> - Not yet checked independently: that the runtime code on chain was built from that exact source, which needs a reproducible build.

**Why have sudo at all?** A new chain can hit a bug that needs a fix within hours. In the first months, sudo is the fastest way to ship one. Removing it automatically at a fixed block, instead of relying on a promise, means the end date can't slip.

**One chain validator at launch: the founder's.**

Silt runs with one chain validator, run by the founder. More chain validators are added after multi-validator testing, with a target of early January 2027, and then through elections. **What you trust:** until other chain validators join, the founder alone produces and finalizes blocks. The founder could stall finality, or leave transactions out of blocks. The founder can't forge signatures, move anyone else's funds, create SILT or change the rules outside the steward window, because every node still checks every block. [Silt consensus](silt-consensus.md#launch-one-chain-validator-first)
