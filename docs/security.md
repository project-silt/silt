# Security model

This page lists every protection Silt uses against known exploits, with the reason for each. It also lists what you have to trust: the few powers that people hold, and their limits. Mining rules apply now. Everything marked **Silt v2** applies from block 400,001. [The plan](roadmap.md)

## Key facts

| Area | Protection | Applies |
| --- | --- | --- |
| Mining | Reorganizations deeper than 100 blocks are refused | Now (v47) |
| Mining | Fixed checkpoints at blocks 61,233, 80,000, 82,000, 100,000 and 105,000 | Now (v47) |
| Mining | Mining rewards become spendable after 100 blocks | Now |
| Consensus | Nominated proof of stake modeled on Polkadot: chain validators and nominators, Phragmén elections, more than two-thirds of chain validators to finalize, a chain validator's own stake slashed for double-signing, nominators not slashable. Starts with one chain validator, run by the founder. Being built | Silt v2 |
| Order book | Self-trade prevention, a refundable deposit per offer, a crossing limit per call, a minimum offer size, a cap on open offers per account | Silt v2 |
| Order book | The alpha price drives nothing: no emission, reward, fee or threshold reads it | Silt v2 |
| Fees | Every fee is in SILT | Now and Silt v2 |
| Subnets | Permanent. Registration burns SILT, doubling with each registration, and is limited to one per day | Silt v2 |
| Accounts | Post-quantum signatures (ML-DSA-65) for accounts and consensus. At the switch to Silt v2, your address, key and balance carry over unchanged. Bittensor and Polkadot keys don't work on Silt. No EVM. | Now (accounts), Silt v2 (consensus) |
| Trust | Steward keys (2-of-3 sudo, all held by the founder today) that the chain switches off by itself at v2 block 2,592,000. The founder's single chain validator at launch, until more are added (target early January). [Governance](../GOVERNANCE.md) | Silt v2 |

## Mining

**Reorganizations deeper than 100 blocks are refused.** A v47 node won't switch to a branch that would replace more than its last 100 blocks.

**Why?** In proof of work, the chain with the most work wins. Someone with a lot of rented CPU could mine a longer chain in private and publish it, erasing blocks, rewards and payments that everyone else thought were settled. The limit caps how much recent history a private chain can replace.

**Fixed checkpoints.** v47 rejects any chain that disagrees with blocks 61,233, 80,000, 82,000, 100,000 and 105,000.

**Why?** A checkpoint makes the history up to that height final for every v47 node, whatever anyone mines later. It also protects a node that is syncing from scratch, which hasn't yet seen enough recent blocks for the reorg limit to help.

**Rewards mature after 100 blocks.** A mining reward becomes spendable 100 blocks after its block.

**Why?** Two miners sometimes find a block at almost the same moment, and the network drops one of them. The wait means nobody can spend a reward from a block that is later dropped. [Run a node](archive-v47-node.md#mined-history-checkpoints-and-the-reorg-limit)

## Consensus (Silt v2)

From block 400,001, nominated proof of stake secures the chain instead of miners. It is modeled closely on Polkadot and is being built:

- chain validators run nodes and bond at least 1,000 SILT of their own (being finalized); anyone can nominate them with their SILT;
- Phragmén elections pick the chain validator set, spreading backing as evenly as possible;
- a block is final with votes from more than two-thirds of the chain validators;
- a chain validator's own stake is slashed for double-signing, by Polkadot's formula min((3(k−1)/n)², 1) (*k* offenders out of *n* chain validators), so a lone mistake costs nothing; its own stake also has an unbonding delay (being built) so it stays at risk long enough to be slashed;
- nominators can't double-sign, so they aren't slashed and can unstake instantly;
- post-quantum ML-DSA-65 signatures for blocks and finality votes.

[Silt v2 consensus, with the reasons](silt-consensus.md)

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

**The alpha price drives nothing.** Subnet emissions follow each subnet's block-height schedule. Staking rewards are the SILT subsidy, shared by stake. Fees are set and paid in SILT. Thresholds, such as child-key and nomination minimums, are fixed amounts, not values converted at the market price. Staking rewards are never spent on alpha automatically. No chain rule reads the price at all, so Silt v2 needs no on-chain price average; price history and statistics come from siltapp's off-chain indexer.

**Why?** A thin market is easy to push. Someone can trade with a second account they own, or place and cancel large offers. If emissions, rewards or thresholds followed the price, moving the price would move money or other people's stake. Keeping the price out of every rule means manipulating it gains nothing beyond the trades themselves. Wallets and explorers still show the price, for information.

## Fees are in SILT

Every transaction fee is set and paid in SILT. There is no paying a fee by selling alpha and no fee sponsor. An account that holds only alpha needs a little SILT before it can transact, and Silt Wallet v2 and siltcli v2 warn when SILT is too low for fees.

**Why?** An earlier design let the chain sell an account's alpha to cover its fee, with a price floor read from the market. A thin alpha market's price is easy to push, so that floor could be gamed. Removing alpha-funded fees takes the alpha price out of every rule. One fee currency also means one price for block space, and the people who secure the chain are paid in SILT. [Fees are paid in SILT](network.md#fees-are-paid-in-silt)

## Subnets (Silt v2)

**Subnets are permanent.** A subnet can never be dissolved, deregistered or pruned, and there is no limit on the number of subnets.

**Why?** If subnets can be removed, someone can try to get a rival removed, or a subnet's users can lose their alpha and stake overnight. Permanent subnets remove that whole class of attack. Anyone building on a subnet knows it will still exist next year.

**Registration burns SILT, doubling each time.** The first registration costs 1 SILT. Each registration doubles the next price, which starts at twice the last price paid, is back at the last price paid after 7 days (201,600 blocks), and reaches the 1 SILT floor after at most 14 days. Only one subnet can be registered every 28,800 blocks (about 24 hours) across the whole network. An attempt too early fails, and the chain shows when the next one is allowed. Both values are fixed at genesis, and sudo can't lower them. The SILT is burned, not locked, and is never refunded. *Being built.*

**Why?** Subnets are unlimited and permanent, so something has to stop someone registering thousands of them. The daily limit caps how fast anyone can register, and a doubling price makes a burst very expensive while keeping a single registration cheap. Burning instead of locking means there is no deposit to reclaim, so creating a subnet is a real, one-way cost.

**Check the price right before you register.** The registration call takes no maximum price, and someone else's registration just ahead of yours can double your cost. Check the price (`subnetInfo_getLockCost`) and the next allowed block (`subnetInfo_getNextRegistrationBlock`) right before you send, and use a short-lived (mortal) transaction.

**Why?** The price changes with every registration and every block, so a stale quote can be wrong by the time your transaction runs.

## Post-quantum accounts

Silt accounts sign with ML-DSA-65 (FIPS 204), a post-quantum signature. In Silt v2, block production and finality votes use it too. At the switch to Silt v2, your address, key and balance carry over unchanged, so there is nothing to migrate. Bittensor and Polkadot keys use classical signatures and don't work on Silt. Post-quantum networking and RPC are planned to follow. Silt has no EVM.

**Why?** A large enough quantum computer could forge classical signatures, which would let someone take over accounts, forge blocks or forge votes. Using one post-quantum scheme everywhere means no part of the chain depends on classical cryptography holding up. Leaving out the EVM keeps one account system and one signature scheme, with a smaller attack surface. Networking and RPC encryption are still classical and will follow. [Accounts are post-quantum](network.md#accounts-are-post-quantum)

## Trust assumptions

These are the places where Silt relies on people instead of rules. Each one is limited and public.

**The founder's power ends quickly by design.** Every special power below either expires at a fixed block or can only do one narrow thing. After about 90 days of Silt v2, nobody, including the founder, can change the rules on the chain. [Governance: who controls Silt's future?](../GOVERNANCE.md)

**Steward keys (sudo): can change the rules; switch off by themselves after about 90 days.**

Silt v2 starts with a sudo key, which can make any change to the chain, including runtime upgrades. It is a multisig of three steward keys, and any two must sign. **The chain removes it by itself** at v2 block 2,592,000, about 90 days after Silt v2 starts. Nobody has to act, and nobody can delay it except by a sudo upgrade, which would be public. After that block, the power is gone for good: no call can create a new sudo key.

**Today, the founder holds all three steward keys.** So for now, 2-of-3 protects against one key being lost or stolen, not against the founder. Until v2 block 2,592,000, you are trusting the founder not to misuse sudo. Because sudo can change the runtime, a dishonest key holder could also change the removal rule before it runs, so this trust lasts the full 90 days. Every sudo call is public on the chain.

**Why have sudo at all?** A new chain can hit a bug that needs a fix within hours. In the first months, sudo is the fastest way to ship one. Removing it automatically at a fixed block, instead of relying on a promise, means the end date can't slip.

**One chain validator at launch: the founder's.**

Silt v2 starts at block 400,001 with one chain validator, run by the founder. More chain validators are added after multi-validator testing, with a target of early January, and then through elections. **What you trust:** until other chain validators join, the founder alone produces and finalizes blocks. The founder could stall finality, or leave transactions out of blocks. The founder can't forge signatures, move anyone else's funds, create SILT or change the rules outside the steward window, because every node still checks every block. [Silt v2 consensus](silt-consensus.md#launch-one-chain-validator-first)

**The founder has mined most of the SILT so far.** Mining was open to anyone with a CPU, with no presale and no founder allocation. But the founder ran a miner from the first block, when few others were mining. **As of block 117,861, the founder's miner had mined 111,582 of the 117,861 blocks (about 95%), or about 27,900 SILT.** Mining continues to block 400,000, when about 100,000 SILT will exist, so this share will change. In Silt v2, staked SILT elects validators, so a holder this large could decide much of the validator set. **What you trust:** that the founder doesn't use that stake to control the validator set as it grows. The founder's mining address is `5EPaWFdCGgWT3hmSVRZvguH5PtpwhhqvjrEFpxCnEs3kA3Yo`. Anyone can check its total with the history API (`GET /history/v1/accounts/{address}`). Every bond and nomination is public on the chain. [Live network status](https://siltapp.io/#explorer)

**The bridge.** If Silt v2 isn't live at block 400,001, the founding validator alone finalizes blocks until it is, with no block reward paid. **What you trust:** the founding validator, for that period only. [The plan](roadmap.md)
