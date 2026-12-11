# How Silt works

Silt is a universal incentive layer: a shared blockchain on which anyone can create a **subnet** that pays people for a kind of work. Each subnet pays in its own token, called **alpha**. The native token, **SILT**, pays the people who secure the chain, and every alpha trades against it. The idea comes from Bittensor, and Silt v2 is built on Bittensor's chain software, Subtensor. Silt makes a few deliberate changes, explained below.

**Today:** mainnet is a live CPU-mined chain. You can mine SILT, hold it and send it. **From block 400,001:** Silt v2 adds staking, subnets and the order book described here. [The plan](roadmap.md) · [Mine SILT](join.md)

## Key facts

| Topic | Silt v2 rule |
| --- | --- |
| Base | A fork of Subtensor (Bittensor's chain), keeping all Silt mainnet history |
| Consensus | Nominated proof of stake, modeled closely on Polkadot: chain validators and nominators, elections, rewards by stake. Starts with one chain validator, run by the founder. Being built. [Why](silt-consensus.md) |
| Subnets | Unlimited and permanent. Registering one burns SILT. |
| Alpha | One token per subnet, held free or staked (staked by default) |
| Trading | One order book per alpha against SILT. No liquidity pools. |
| Fees | Paid in SILT only. Keep a little SILT in any account that transacts. |
| Accounts | Post-quantum signatures (ML-DSA-65) since launch. At the switch to Silt v2, your address, key and balance carry over unchanged. Bittensor and Polkadot keys don't work on Silt. |
| Not included | EVM, root network, liquidity pools, subnet removal |

## Who earns what

| Activity | How it earns | Paid in |
| --- | --- | --- |
| Mine (until block 400,000) | Find a valid proof of work for a block | SILT |
| Chain validator or nominator (from block 400,001) | Chain validators run a node and bond SILT; nominators back them with SILT and can unstake instantly. New SILT is paid per 24-hour era, shared by stake after commission. | SILT |
| Do subnet work (subnet miner) | Meet the subnet's task and scoring rules | That subnet's alpha |
| Grade subnet work (subnet validator) | Score miners under the subnet's rules | That subnet's alpha |
| Stake alpha | Stake with a subnet validator and share its dividends | That subnet's alpha |
| Own a subnet | Receive the owner's share, 18% by default and adjustable down to zero | That subnet's alpha |

A chain validator secures the whole chain. A subnet validator grades work for one subnet. They are different jobs, and one person can do both.

## Subnets are permanent

Once a subnet is registered, it can never be removed. There is no deregistration, no pruning of low-ranked subnets, and no limit on the number of subnets. Registration is paced, though: the whole network accepts at most one new subnet every 28,800 blocks (about 24 hours). Registering burns SILT: 1 SILT at first, doubling with each registration and with a price that starts at twice the last price paid, is back at the last price paid after 7 days and reaches the 1 SILT floor after at most 14 days. The pace and the decay are fixed at genesis (being built). [Registration pricing](tokenomics.md#burns)

**Why?** Real work takes time. A research group might spend six months on an experiment before it has anything to show. In Bittensor, subnets compete for a limited number of slots, and a quiet subnet can be pruned and lose everything its contributors built. On Silt, a subnet keeps its number, its token and its history for good. People can commit to a subnet knowing it won't vanish under them. The daily pace and the registration burn, not a slot limit, keep registrations from being spammed.

## Each subnet sets its own rules

The owner of a subnet decides what work counts, how it is graded and how the alpha is split among miners, validators and the owner. The default split is 41% / 41% / 18%. Rules can be fixed at registration, editable, or editable and then frozen for good. Scoring can use Yuma, where several validators score and the chain combines their views by stake, or Null, where a single validator scores. Subnets can also pay per completed task.

**Why?** Different work needs different evidence. A calculation can be checked by a program. A translation needs human judgment. Forcing every subnet to use one scoring system would make some of them worse at their job.

## Alpha: free or staked

Alpha is a balance you hold. It is either **free**, which earns nothing and is ready to spend or sell, or **staked** to a subnet validator, where it earns a share of that validator's dividends. New alpha is staked by default. Unstaking is instant. Auto-restaking and automatic alpha buys are decided for Silt v2 and being built.

**Why no pools?** In Bittensor, each subnet's alpha sits in a pool paired with TAO, and staking means swapping through that pool. When holders own much more alpha than the pool contains, even modest selling pushes the price down sharply, however good the subnet's work is. Silt removes the pools. Holding and staking alpha don't involve any trade. A price exists only where a real buyer and seller meet. [The litepaper explains this in detail](../OVERVIEW.md)

## Why order books instead of pools

Each alpha has one order book against SILT, for example GAMMA/SILT. A **bid** commits SILT to buy alpha at a price you choose. An **ask** commits alpha for sale. When prices cross, the orders match at the resting order's price. Orders that can only partly fill are partly filled, and the rest stays on the book.

The design is modelled on the decentralized exchange built into Stellar (the SDEX): offers held on the ledger, price-time priority and a small refundable deposit per open offer. Silt credits Stellar for this design and uses none of its code. One difference: if an order would cross more resting offers than one block can handle, Silt fills what fits instead of rejecting the whole order.

**Why?** With an order book, buyers decide how much liquidity to offer and at what price. A supporter can post a bid to buy a day's worth of a subnet's rewards at a price they choose, and contributors can sell into it. Nobody is forced to trade against a protocol-run pool. There is no trading fee, only the normal transaction fee. [Using the Alpha Market](alpha-markets.md)

## Fees are paid in SILT

Every transaction pays a small fee in SILT, and only in SILT. An account that holds only alpha needs a little SILT before it can stake, trade or send. It can get some by selling alpha in the Alpha Market from an account that has SILT, or by receiving a SILT transfer. Silt Wallet v2 and siltcli v2 warn you when an account's SILT is too low to cover fees.

**Why?** An earlier design let an account with no SILT pay its fee by having the chain sell some of its alpha. That relied on the alpha price, and a thin market's price is easy to push with a second account or a large order placed and cancelled. A fee rule that reads a price someone can move is a way to extract value. Paying fees in SILT keeps the alpha price out of every chain rule. [Security model](security.md#fees-are-in-silt)

## Accounts are post-quantum

Silt accounts have signed with ML-DSA-65 (FIPS 204), a post-quantum signature, since launch. Bittensor and Polkadot keys use classical signatures, so they don't work on Silt. At the switch to Silt v2 you don't need to do anything: your address, key and balance carry over unchanged (these are "v1 accounts", and keep their address that starts with `5`). Accounts made with Silt Wallet 4 have an address that starts with `silt_`. [Two kinds of Silt address](browser-wallet.md#two-kinds-of-silt-address) In Silt v2, consensus keys are post-quantum too. Post-quantum networking and RPC are planned to follow. Silt has no EVM.

**Why?** A future quantum computer could forge classical signatures and take over accounts. Silt's goal is to be quantum-resistant end to end, so that nobody's SILT or alpha depends on classical cryptography holding up.

**Why no EVM?** The EVM uses classical keys and a separate account model. Leaving it out keeps one account system, one signature scheme and a much smaller attack surface.

## What is public

Balances, transfers, open orders, scores and payouts are public on the chain. Your wallet signs each transaction, and anyone can check the signature without learning your private key. Subnets can choose private, encrypted connections for their own work traffic. Validators can hide scores until a reveal period using commit/reveal. [Subnet guide](subnet-guide.md)

## Credits

- **Bittensor and Subtensor** (Opentensor Foundation, Apache-2.0): the idea of subnets that reward different kinds of work, and the chain software Silt v2 is forked from. [Subtensor](https://github.com/opentensor/subtensor)
- **Stellar**: the design of Silt's order book, including offers held on the ledger and offer reserves. Silt copies none of Stellar's code. [Stellar's decentralized exchange](https://developers.stellar.org/docs/learn/fundamentals/liquidity-on-stellar-sdex-liquidity-pools)
- **Parity Technologies** (polkadot-sdk): Substrate, Aura-style block production and the GRANDPA finality voter.
