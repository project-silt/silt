# Security model

This page lists every protection Silt uses against known exploits, with the reason for each. It also lists what you have to trust: the few powers that people hold, and their limits. Mining rules apply now. Everything marked **Silt v2** applies from block 400,001. [The plan](roadmap.md)

## Key facts

| Area | Protection | Applies |
| --- | --- | --- |
| Mining | Reorganizations deeper than 100 blocks are refused | Now (v47) |
| Mining | Fixed checkpoints at blocks 61,233, 80,000, 82,000, 100,000 and 105,000 | Now (v47) |
| Mining | Mining rewards become spendable after 100 blocks | Now |
| Consensus | Equal 10 SILT seats, probation, a growth limit, a random 150-seat committee, 101 of 150 to finalize, double-signing burns the bond. For the first year, a founder safeguard seat that controls finality | Silt v2 |
| Order book | Self-trade prevention, a refundable deposit per offer, a crossing limit per call, a minimum offer size, a cap on open offers per account | Silt v2 |
| Order book | The alpha price drives nothing: no emission, reward, fee or threshold reads it | Silt v2 |
| Fees | Every fee is in SILT | Now and Silt v2 |
| Subnets | Permanent. Registration burns SILT, doubling with each registration | Silt v2 |
| Accounts | Post-quantum signatures (ML-DSA-65) for accounts and consensus. At the switch to Silt v2, your address, key and balance carry over unchanged. Bittensor and Polkadot keys don't work on Silt. No EVM. | Now (accounts), Silt v2 (consensus) |
| Trust | Steward keys (2-of-3 sudo, all held by the founder today) that the chain switches off by itself at v2 block 2,592,000. A founder safeguard seat that controls finality for the first year and ends by itself at v2 block 10,512,000. An emergency key that can only redraw a stalled committee, also ending at that block. [Governance](../GOVERNANCE.md) | Silt v2 |

## Mining

**Reorganizations deeper than 100 blocks are refused.** A v47 node won't switch to a branch that would replace more than its last 100 blocks.

**Why?** In proof of work, the chain with the most work wins. Someone with a lot of rented CPU could mine a longer chain in private and publish it, erasing blocks, rewards and payments that everyone else thought were settled. The limit caps how much recent history a private chain can replace.

**Fixed checkpoints.** v47 rejects any chain that disagrees with blocks 61,233, 80,000, 82,000, 100,000 and 105,000.

**Why?** A checkpoint makes the history up to that height final for every v47 node, whatever anyone mines later. It also protects a node that is syncing from scratch, which hasn't yet seen enough recent blocks for the reorg limit to help.

**Rewards mature after 100 blocks.** A mining reward becomes spendable 100 blocks after its block.

**Why?** Two miners sometimes find a block at almost the same moment, and the network drops one of them. The wait means nobody can spend a reward from a block that is later dropped. [Run a node](launch.md#mined-history-checkpoints-and-the-reorg-limit)

## Consensus (Silt v2)

From block 400,001, seats secure the chain instead of miners. Each rule below has its own reason on the consensus page:

- equal 10 SILT seats, one per account, so extra SILT buys no extra power;
- about 1 hour of probation and a growth limit of 10% per hour, so nobody can flood the committee at once;
- a random 150-seat committee, redrawn every hour, that needs 101 votes to finalize;
- for the first year, a founder safeguard seat with 450 finality votes, so no number of attacker seats can take over;
- the leader draw is seeded from the last finalized block, so a leader can't steer future draws;
- double-signing burns the 10 SILT bond and removes the seat;
- post-quantum signatures for block seals, votes and check-ins.

[Silt v2 consensus, with the reasons](silt-consensus.md) · [The founding-seat risk, in numbers](silt-consensus.md#the-founding-seat-risk-in-numbers)

## Order book (Silt v2)

Each alpha has one order book against SILT, modelled on Stellar's decentralized exchange. [How order books work](network.md#why-order-books-instead-of-pools)

**Self-trade prevention.** An incoming order never trades with an offer from the same account. The resting offer is cancelled instead, and matching continues.

**Why?** Trading with yourself creates fake volume and fake prices at no cost. Different accounts can still share an owner, so volume alone doesn't prove independent demand. That is one more reason nothing important depends on the price (see below).

**A refundable deposit per offer.** Each open offer holds 0.01 SILT, returned when the offer fills or is cancelled. An account can hold at most 64 open offers.

**Why?** Every offer takes space in the chain's state, which every node stores. A deposit makes spamming the book with thousands of tiny offers cost real money, and the cap stops one account from filling it. Honest traders get the deposit back.

**A crossing limit per call.** One order can match at most 32 resting offers in a single transaction. What fills stands. The rest of the order either rests on the book or is refunded, as the trader chooses.

**Why?** Matching costs computation, and a block has a fixed budget. Without a limit, one order against a book of thousands of tiny offers could take more work than a block can hold. Filling what fits, instead of rejecting the whole order, means a busy book can't be used to block traders.

**A minimum offer size.** An offer must commit at least 0.001 SILT (to buy) or 0.001 alpha (to sell).

**Why?** Dust offers cost the network almost as much as real ones and are mainly useful for spam or for cluttering the top of the book.

**The alpha price drives nothing.** Subnet emissions follow each subnet's block-height schedule. Seat rewards are the SILT subsidy plus fees, split equally. Fees are set and paid in SILT. Thresholds, such as the smallest stake a validator keeps for a staker, are fixed alpha amounts, not SILT values converted at the market price. No chain rule reads the price at all.

**Why?** A thin market is easy to push. Someone can trade with a second account they own, or place and cancel large offers. If emissions, rewards or thresholds followed the price, moving the price would move money or other people's stake. Keeping the price out of every rule means manipulating it gains nothing beyond the trades themselves. Wallets and explorers still show the price, for information.

## Fees are in SILT

Every transaction fee is set and paid in SILT. There is no paying a fee by selling alpha and no fee sponsor. An account that holds only alpha needs a little SILT before it can transact, and Silt Wallet v2 and siltcli v2 warn when SILT is too low for fees.

**Why?** An earlier design let the chain sell an account's alpha to cover its fee, with a price floor read from the market. A thin alpha market's price is easy to push, so that floor could be gamed. Removing alpha-funded fees takes the alpha price out of every rule. One fee currency also means one price for block space, and fees go to the seats that secure the chain, which are paid in SILT. [Fees are paid in SILT](network.md#fees-are-paid-in-silt)

## Subnets (Silt v2)

**Subnets are permanent.** A subnet can never be dissolved, deregistered or pruned, and there is no limit on the number of subnets.

**Why?** If subnets can be removed, someone can try to get a rival removed, or a subnet's users can lose their alpha and stake overnight. Permanent subnets remove that whole class of attack. Anyone building on a subnet knows it will still exist next year.

**Registration burns SILT, doubling each time.** The first registration costs 1 SILT. Each registration doubles the next price, which then falls back toward 1 SILT over 14 days. The SILT is burned, not locked, and is never refunded.

**Why?** Subnets are unlimited and permanent, so something has to stop someone registering thousands of them. A doubling price makes a burst of registrations very expensive while keeping a single registration cheap. Burning instead of locking means there is no deposit to reclaim, so creating a subnet is a real, one-way cost.

**Planned: a maximum price.** Because the price can double between signing and inclusion, registration will take an optional maximum. If the burn is higher when the transaction runs, it fails and nothing is burned.

**Why?** Without a limit, someone could register just ahead of you and double your cost without warning.

## Post-quantum accounts

Silt accounts sign with ML-DSA-65 (FIPS 204), a post-quantum signature. In Silt v2, block seals, finality votes, check-ins and seat keys use it too. At the switch to Silt v2, your address, key and balance carry over unchanged, so there is nothing to migrate. Bittensor and Polkadot keys use classical signatures and don't work on Silt. Post-quantum networking and RPC are planned to follow. Silt has no EVM.

**Why?** A large enough quantum computer could forge classical signatures, which would let someone take over accounts, forge blocks or forge votes. Using one post-quantum scheme everywhere means no part of the chain depends on classical cryptography holding up. Leaving out the EVM keeps one account system and one signature scheme, with a smaller attack surface. Networking and RPC encryption are still classical and will follow. [Accounts are post-quantum](network.md#accounts-are-post-quantum)

## Trust assumptions

These are the places where Silt relies on people instead of rules. Each one is limited and public.

**The founder's power ends quickly by design.** Every special power below either expires at a fixed block or can only do one narrow thing. After about 90 days of Silt v2, nobody, including the founder, can change the rules on the chain. After about 1 year, the founder has no special say over finality either. [Governance: who controls Silt's future?](../GOVERNANCE.md)

**Steward keys (sudo): can change the rules; switch off by themselves after about 90 days.**

Silt v2 starts with a sudo key, which can make any change to the chain, including runtime upgrades. It is a multisig of three steward keys, and any two must sign. **The chain removes it by itself** at v2 block 2,592,000, about 90 days after Silt v2 starts. Nobody has to act, and nobody can delay it except by a sudo upgrade, which would be public. After that block, the power is gone for good: no call can create a new sudo key.

**Today, the founder holds all three steward keys.** So for now, 2-of-3 protects against one key being lost or stolen, not against the founder. Until v2 block 2,592,000, you are trusting the founder not to misuse sudo. Because sudo can change the runtime, a dishonest key holder could also change the removal rule before it runs, so this trust lasts the full 90 days. Every sudo call is public on the chain.

**Why have sudo at all?** A new chain can hit a bug that needs a fix within hours. In the first months, sudo is the fastest way to ship one. Removing it automatically at a fixed block, instead of relying on a promise, means the end date can't slip.

**The emergency key: can only restart a stalled jury; can't touch money or rules.**

One offline key, held by the founder, can sign exactly one kind of message: redraw the finality committee (the "jury" that confirms blocks) from seats that produced blocks in the last 2 hours. The chain accepts it only after 24 hours with nothing finalized, and at most once per 24 hours of stall. The key can't move funds, change seats, change settings or do anything else. It ends by itself at v2 block 10,512,000 (about 1 year). **What you trust:** that the founder uses it only to restart a stalled chain. Misuse is limited to choosing when to redraw during a stall, and every use is visible on the chain. [Emergency fallback](silt-consensus.md#emergency-fallback)

**The founder safeguard seat: controls finality for the first year; ends by itself.**

For the first year of Silt v2, one founder seat has 450 finality votes next to the 150 drawn votes, so it alone can finalize blocks, and no number of attacker seats can take over. It earns one normal reward share. It ends by itself at v2 block 10,512,000 (about 1 year). Until then, 2 of the 3 offline steward keys can switch off or replace its voting key, and do nothing else with it. In plain terms, finality works like proof of authority for that year. **What you trust:** that the founder finalizes only the honest chain. In that year the founder could stall finality, or finalize a history that drops the founder's own recent transactions that weren't final yet. The founder can't forge signatures, move anyone else's funds, create SILT or change the rules, because every node still checks every block. Also, that the founder keeps the seat's key safe: a thief would hold the same power until the key is revoked. Every finality vote is public. [The founder safeguard seat](silt-consensus.md#the-founder-safeguard-seat-first-year)

**The founding-seat phase.** Between block 300,000 and the end of the 7-day key window, founding seats skip probation and the growth limit. Anyone who bonds many accounts early gets many seats at once. **What you trust:** that enough independent people bond founding seats to keep any single party's share low. During the first year the founder safeguard seat blocks a takeover even if few people do. After it ends, this trust applies in full. [The founding-seat risk, in numbers](silt-consensus.md#the-founding-seat-risk-in-numbers)

**The founder has mined most of the SILT so far.** Mining was open to anyone with a CPU, with no presale and no founder allocation. But the founder ran a miner from the first block, when few others were mining. **As of block 117,861, the founder's miner had mined 111,582 of the 117,861 blocks (about 95%), or about 27,900 SILT.** Mining continues to block 400,000, when about 100,000 SILT will exist, so this share will change. At 10 SILT per seat, 27,900 SILT could bond about 2,790 founding seats. **What you trust:** that the founder doesn't use it to bond a large share of the seats. The founder's mining address is `5EPaWFdCGgWT3hmSVRZvguH5PtpwhhqvjrEFpxCnEs3kA3Yo`. Anyone can check its total with the history API (`GET /history/v1/accounts/{address}`). Every bond is public on the chain, so anyone can count the seats each account holds. [Live network status](https://siltapp.io/#explorer)

**The bridge.** If Silt v2 isn't live at block 400,001, the founding validator alone finalizes blocks until it is, with no block reward paid. **What you trust:** the founding validator, for that period only. [The plan](roadmap.md)
