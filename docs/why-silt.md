# Why Silt

Silt grew out of an idea from Bittensor. In that idea, anyone can start a subnet on a shared chain, and the subnet pays people for a kind of work. Silt is built on Subtensor, Bittensor's chain software (Opentensor Foundation, Apache-2.0). It could not exist without it. Silt's main change is an order book for every subnet's token in place of liquidity pools. It also makes subnets permanent, lets anyone stake behind a chain validator and makes a few smaller changes. Silt is also post-quantum by default: accounts, block signing, finality votes and connections between nodes. Each section below shows what Bittensor does, what Silt does instead, and why. For the full details, see [How Silt works](network.md).

## Order books instead of pools

- **Bittensor:** each subnet's token sits in a pool paired with TAO, and staking and unstaking swap through that pool.
- **Silt:** each subnet's token has an order book against SILT. Holding and staking alpha involve no trade. A price exists only where a real buyer and seller meet. There are no liquidity pools.
- **Why:** in a pool, holders can own much more alpha than the pool contains. When that happens, even modest selling pushes the price down sharply, however good the subnet's work is. With an order book, buyers choose how much to offer and at what price. [Alpha Market](alpha-markets.md)

Background: our 2025 research on halvings and thin pools ([article](https://web.archive.org/web/20251002005029/https://docs.learnbittensor.org/research/synchronized-halving), [FAQ](https://web.archive.org/web/20251001230326/https://docs.learnbittensor.org/research/halvings-problem)).

## Permanent subnets and the registration rule

- **Bittensor:** subnets compete for a limited number of slots. When all slots are full, registering a new subnet removes the lowest-ranked one.
- **Silt:** a registered subnet keeps its number, its token and its history for good. There is no limit on how many subnets exist. Registering burns SILT. The price starts at 1 SILT and doubles with each registration. It then eases back to 1 SILT if nobody registers. At most one subnet can register every 24 hours. Nothing is refunded.
- **Why:** real work takes time. People should be able to commit to a subnet knowing it won't vanish. The burn and the daily pace, not a slot limit, stop spam. Each subnet's emission follows a fixed schedule by its age, so no market or vote can move it to another subnet. [Subnets are permanent](network.md#subnets-are-permanent)

## Nominated staking, and no root network

- **Bittensor:** TAO stakers back subnet validators, and how new TAO is shared between subnets depends on each subnet's token market.
- **Silt:** anyone can stake SILT behind a chain validator they trust (nominated proof of stake, modeled on Polkadot). Nominators can't be slashed and can unstake instantly. There is no root network. Each subnet's alpha emission follows a block-height halving schedule by the subnet's age. Prices, stake and votes play no part. SILT block emission never goes to subnets. It goes to chain validators and nominators.
- **Why:** we wanted the chain itself to be decentralized from the start. Bittensor's blocks are made by a fixed set of approved validators (proof of authority, per [Bittensor's chain consensus docs](https://www.bittensor.com/docs/concepts/chain-consensus)). It plans its own move to nominated proof of stake. When mining ended, Silt moved to nominated proof of stake. Anyone can nominate a validator, and nominators can't be slashed. Silt launches with one chain validator. Anyone can bond 1,000 SILT and stand as a validator candidate from the start of staking. More validators join once multi-validator testing is done. From about day 90, the chain grows the set by itself once at least four are ready. [Consensus](silt-consensus.md)

## Post-quantum accounts and consensus

- **Silt:** Accounts, block signing, finality votes and connections between nodes are post-quantum. ML-DSA-65 is the default account type. Bittensor and Polkadot keys don't work on Silt.
- **Why:** nobody's SILT or alpha should depend on classical cryptography holding up. Silt starts this way because changing every account later is much harder. [Security model](security.md)

## Fees only in SILT

- **Silt:** every fee is paid in SILT, and only in SILT. No fee, emission or limit on the chain depends on an alpha price.
- **Why:** a thin market's price is easy to push. A rule that reads a price someone can move is a way to extract value. Keep a little SILT in any account that transacts. [Security model](security.md#fees-are-in-silt)

## 3-second blocks

- **Bittensor:** a new block about every 12 seconds.
- **Silt:** a new block every 3 seconds.
- **Why:** transactions, trades and stakes show up sooner, which matters most for an order book.

## 90 days of stewardship, then fixed rules

- **Bittensor:** a key held by its foundation can upgrade the chain, with no end date.
- **Silt:** for the first 90 days or so, three steward keys can upgrade the chain, and any two must sign. This lets a bug found early be fixed within hours. That power switches off by itself after about 90 days, for good. After that, the rules change only through a new node release. Each operator decides whether to install it, just like Bitcoin.
- **Why:** an end date written into the chain can't slip the way a promise can. After it, nobody can push a change onto the network, including the founder. [Governance](../GOVERNANCE.md)

## What was removed or switched off

Silt left out Subtensor features it doesn't use:

- **EVM.** It uses classical keys and a separate account model. Leaving it out keeps one account system and a smaller attack surface.
- **The root network.** See above.
- **Liquidity pools and pool orders.** Replaced by order books.
- **Subnet removal and pruning.** Subnets are permanent.
- **Leasing and crowdloans.**
- **Child hotkeys:** switched off on the chain.
- **Contracts, shielded transactions (MevShield), Scheduler, Preimage, SafeMode and RandomnessCollectiveFlip:** removed in runtime 513.

## Credits

- **Bittensor and Subtensor** (Opentensor Foundation, Apache-2.0): the idea of subnets and the chain software Silt is forked from. [Subtensor](https://github.com/opentensor/subtensor)
- **Stellar:** the design of Silt's order book. Silt copies none of Stellar's code.
- **Parity Technologies** (polkadot-sdk): Substrate and the block production and finality software Silt builds on.

