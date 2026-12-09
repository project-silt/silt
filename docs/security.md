# Security model

This page lists every protection Silt uses against known exploits, with the reason for each. It also lists what you have to trust: the few powers that people hold, and their limits. Mining rules apply now. Everything marked **Silt v2** applies from block 400,001. [The plan](roadmap.md)

## Key facts

| Area | Protection | Applies |
| --- | --- | --- |
| Mining | Reorganizations deeper than 100 blocks are refused | Now (v47) |
| Mining | Fixed checkpoints at blocks 61,233, 80,000, 82,000, 100,000 and 105,000 | Now (v47) |
| Mining | Mining rewards become spendable after 100 blocks | Now |
| Consensus | Equal 10 SILT seats, probation, a growth limit, a random 150-seat committee, 101 of 150 to finalize, double-signing burns the bond | Silt v2 |
| Order book | Self-trade prevention, a refundable deposit per offer, a crossing limit per call, a minimum offer size, a cap on open offers per account | Silt v2 |
| Order book | The alpha price never sets emissions, rewards or fees | Silt v2 |
| Fees | Every fee is in SILT | Now and Silt v2 |
| Subnets | Permanent. Registration burns SILT, doubling with each registration | Silt v2 |
| Accounts | Post-quantum signatures (ML-DSA-65) for accounts and consensus. No EVM. | Now (accounts), Silt v2 (consensus) |
| Trust | A founder's emergency key that can only redraw a stalled committee. A 2-of-3 steward sudo key for the first 3 months of Silt v2. | Silt v2 |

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

**The alpha price never sets emissions, rewards or fees.** Subnet emissions follow each subnet's block-height schedule. Seat rewards are the SILT subsidy plus fees, split equally. Fees are set in SILT. None of them reads the order-book price.

**Why?** A thin market is easy to push. Someone can trade with a second account they own, or place and cancel large offers. If emissions or rewards followed the price, moving the price would move money. Keeping the price out of every payout means manipulating it gains nothing beyond the trades themselves. Wallets and explorers still show the price, for information.

## Fees are in SILT

Every transaction fee is set and paid in SILT. An account that holds only alpha can still act: the chain sells just enough of its alpha into the best funded bids to raise the SILT fee, within a price limit. If there are no bids, the transaction doesn't go through.

**Why?** One fee currency means one price for block space, which nobody can push by trading a thin alpha market. Fees also go to the seats that secure the chain, so they must be paid in the token seats are paid in. [Fees without holding SILT](network.md#fees-without-holding-silt)

## Subnets (Silt v2)

**Subnets are permanent.** A subnet can never be dissolved, deregistered or pruned, and there is no limit on the number of subnets.

**Why?** If subnets can be removed, someone can try to get a rival removed, or a subnet's users can lose their alpha and stake overnight. Permanent subnets remove that whole class of attack. Anyone building on a subnet knows it will still exist next year.

**Registration burns SILT, doubling each time.** The first registration costs 1 SILT. Each registration doubles the next price, which then falls back toward 1 SILT over 14 days. The SILT is burned, not locked, and is never refunded.

**Why?** Subnets are unlimited and permanent, so something has to stop someone registering thousands of them. A doubling price makes a burst of registrations very expensive while keeping a single registration cheap. Burning instead of locking means there is no deposit to reclaim, so creating a subnet is a real, one-way cost.

**Planned: a maximum price.** Because the price can double between signing and inclusion, registration will take an optional maximum. If the burn is higher when the transaction runs, it fails and nothing is burned.

**Why?** Without a limit, someone could register just ahead of you and double your cost without warning.

## Post-quantum accounts

Silt accounts sign with ML-DSA-65 (FIPS 204), a post-quantum signature. In Silt v2, block seals, finality votes, check-ins and seat keys use it too. Every existing address and balance carries over unchanged. Silt has no EVM.

**Why?** A large enough quantum computer could forge classical signatures, which would let someone take over accounts, forge blocks or forge votes. Using one post-quantum scheme everywhere means no part of the chain depends on classical cryptography holding up. Leaving out the EVM keeps one account system and one signature scheme, with a smaller attack surface. Networking and RPC encryption are still classical and will follow. [Accounts are post-quantum](network.md#accounts-are-post-quantum)

## Trust assumptions

These are the places where Silt relies on people instead of rules. Each one is limited and public.

**The founder's emergency key.** One offline key, held by the founder, can sign exactly one kind of message: redraw the finality committee from seats that produced blocks in the last 2 hours. The chain accepts it only after 24 hours with nothing finalized, and at most once per 24 hours of stall. The key can't move funds, change seats, change settings or do anything else. Only a chain upgrade can change it. **What you trust:** that the founder uses it only to restart a stalled chain. Misuse is limited to choosing when to redraw during a stall, and every use is visible on the chain. [Emergency fallback](silt-consensus.md#emergency-fallback)

**Sudo: a 2-of-3 steward multisig for the first 3 months.** Silt v2 starts with a sudo key, which can make any change to the chain, including runtime upgrades. It is a multisig of three stewards, and any two must sign. The stewards will remove it after 3 months (by v2 block 2,592,000). **What you trust:** that two of the three stewards act honestly, and that they remove the key on time. The removal is a promise. The chain doesn't yet enforce it.

**Why have sudo at all?** A new chain can hit a bug that needs a fix within hours. In the first months, sudo is the fastest safe way to ship one. Two of three signatures mean no single person can use it alone. Removing it after 3 months leaves upgrades to the chain's own governance.

**The founding-seat phase.** Between block 300,000 and the end of the 7-day key window, founding seats skip probation and the growth limit. Anyone who bonds many accounts early gets many seats at once. **What you trust:** that enough independent people bond founding seats to keep any single party's share low. [The founding-seat risk, in numbers](silt-consensus.md#the-founding-seat-risk-in-numbers)

**The founder mined a large share of the first 100,000 SILT.** Mining was open to anyone with a CPU, with no presale and no founder allocation. But the founder ran a miner from the first block, when few others were mining, so the founder holds a large share of the SILT that exists at the switch. That SILT could bond many founding seats. **What you trust:** that the founder doesn't use it to bond a large share of the seats. Every bond is public on the chain, so anyone can count the seats each account holds. [Live network status](https://siltapp.io/#explorer)

**The bridge.** If Silt v2 isn't live at block 400,001, the founding validator alone finalizes blocks until it is, with no block reward paid. **What you trust:** the founding validator, for that period only. [The plan](roadmap.md)
