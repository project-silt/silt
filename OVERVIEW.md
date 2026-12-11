# Silt

Silt is a universal incentive layer for any kind of task. Anyone can create a subnet, define the work they want to reward, and issue a token to the people who do it. We call each subnet’s token **alpha**. Each has its own ticker, such as VEC or SCI. A subnet can check results automatically or ask reviewers to exercise judgment. Each sets its own rules for earning its token. All share the security of one blockchain and trade against the same native currency, SILT.

Silt grew out of a liquidity question raised in a 2025 analysis of Bittensor. Contributors earned a subnet token called alpha and could sell it for TAO in the subnet’s pool. The analysis described how a TAO halving could slow additions to the pool while participant rewards continued at the subnet’s own rate. Holders’ balances could then grow faster than the pool’s reserves. [2025 halving analysis](https://web.archive.org/web/20251002005029/https://docs.learnbittensor.org/research/synchronized-halving)

As of December 2026, Bittensor caps how much alpha the protocol adds to a subnet’s pool alongside new TAO. When the cap binds, the protocol uses the remaining TAO allocated for that purpose to buy alpha from the same pool. [Bittensor’s current emissions rules](https://www.bittensor.com/docs/concepts/emissions#alpha-emission)

The size of a pool still matters when people sell. Suppose holders own ten times as much alpha as the pool contains. If they sell just 1% of their holdings, the pool has to absorb an amount equal to 10% of its alpha reserve. As alpha goes in and TAO comes out, the price sellers receive falls. A subnet can be doing valuable work, and its contributors can be selling the same modest share of their earnings, yet it becomes harder for them to sell near the quoted price.

That’s why Silt has one exchange built into the chain, the **Alpha Market**. Each subnet token trades against SILT on its own order book. A supporter or market maker can offer to buy a full day’s worth of subnet rewards at a price they choose and back that offer with their own SILT. While the bid is open, contributors can sell at that price up to the quantity the buyer committed to. Once it’s filled, the next sale depends on the bids that remain. Buyers decide how much liquidity to provide and at what price. Newly issued SILT pays the people securing the chain, and each subnet is free to reward the work it was created for.

## Each subnet sets its own rules

Different kinds of work need different kinds of evidence. A subnet that asks workers to perform a calculation can publish a program that checks the answer. If the answer passes, the worker can receive the entire reward. A subnet that asks people to translate a difficult passage may care about meaning, tone, and choices that several fluent speakers could reasonably make differently. That subnet might pay translators and reviewers a share each. Requiring both groups to use the same scoring system would make at least one of them worse at its job.

On Silt, the subnet owner publishes the rules for joining, what qualifies for a reward, and how its alpha is divided among workers, reviewers, and the owner. The owner can take a share or set it to zero. A subnet can fix its rules at registration, so contributors know exactly what they are joining. It can also allow changes between rounds, while keeping the terms of work already underway intact. An editable subnet can later freeze its rules permanently.

A subnet can also score participants over a fixed number of blocks, called an epoch. With Yuma, several validators score miners and the chain combines those scores according to the stake behind each validator. With Null, the highest-stake registered validator supplies the miner scores. A holder can back a subnet validator using that subnet’s alpha and earn a share of its validator dividends after commission. The people who secure the shared chain earn SILT separately.

Research is a good example of why that freedom matters. Suppose a group wants to know whether anyone can reproduce a published result. If it rewards only people who reach the same conclusion as the original authors, it gives researchers a reason to bury a failed replication. The group could instead reward anyone who follows an agreed procedure and publishes enough evidence for someone else to check the attempt. A successful replication and a carefully documented failure could both qualify. Reviewers could earn a share for examining the evidence. The chain can verify who signed the review and whether the payout followed the published rules. The scientific judgment belongs to the people doing the review.

## Starting a subnet and keeping it

A group like that could build its own blockchain. Then it would have to recruit validators, distribute a currency, and keep a network running before anyone could earn a reward for the first experiment. On Silt, the group runs the parts specific to its work. The shared chain already handles accounts, transfers, trades, and final settlement.

Subnet registration opens on mainnet with Silt v2, at block 400,001. From then on, anyone can register a subnet under an unused ticker. There is no fixed number of slots, but the whole network accepts at most one new subnet every 28,800 blocks (about 24 hours), and an attempt too early fails. Registration also burns SILT. The price starts at 1 SILT, doubles when someone registers (the next quote is twice the last price paid), and then falls by the last price paid every 7 days. It is back at the last price paid after 7 days and reaches the 1 SILT floor after at most 14 days. Both the daily limit and the 7-day decay are fixed at genesis (being built). Someone who can wait gets a lower price.

Once registered, the subnet keeps its place. A research group can spend six months on an experiment and return with a result. A quiet order book during those six months affects what contributors can sell. It leaves them free to carry on with the work.

## Why mine first, then switch to staking?

Silt started with zero SILT. Until block 400,000, anyone can mine to a Silt address with an ordinary CPU. The miner who finds an accepted block earns its 0.25 SILT subsidy, which becomes spendable 100 blocks later. Mining hands out the first coins, about 100,000 SILT in total, without a presale or a founder allocation. [Mine SILT](docs/join.md)

The endpoint is fixed. **Block 400,000 is the last mined block**, and mining never resumes. From block 400,001, Silt runs **Silt v2**, a fork of Bittensor's Subtensor that keeps all of Silt's mainnet history. Proof of work is a fair way to start a currency but a poor way to secure a small chain over the long run, because whoever rents the most CPU can rewrite recent blocks. Once SILT is spread among many holders, staking can secure the chain more cheaply and finalize blocks for good. [The plan](docs/roadmap.md)

In Silt v2, the chain is secured by **nominated proof of stake**, modeled closely on Polkadot's current staking, after its 2026 reforms. Chain validators run nodes and bond SILT of their own. Anyone can nominate them with their SILT, and Phragmén elections pick the chain validator set. All new SILT goes to the chain validators and nominators who secure the network, paid per 24-hour era and shared by stake after each chain validator's commission. Nominators aren't slashable and can unstake instantly; a chain validator's own stake is slashed for double-signing. All consensus signatures are post-quantum. Silt v2 starts with one chain validator, run by the founder; more are added after multi-validator testing, target early January. Being built. [How Silt v2 staking works, and why](docs/silt-consensus.md)

Earlier versions of this paper proposed the Stellar Consensus Protocol for this phase. Silt dropped that plan. SCP's model of each validator choosing whom to trust is hard to reconcile with open entry. Nominated proof of stake lets anyone take part and is well understood.

## Issuance, burns, and what a reward can buy

SILT follows a Bitcoin-style halving schedule measured in produced blocks. At the three-second block target, the initial reward is 0.25 SILT per block and halves every 42 million blocks, roughly every four years. Silt v2 continues the same schedule, counted from mainnet's block height. Burning SILT to register a subnet reduces the amount that exists. The burned coins never go back into the reward budget, and the burn cannot push the next halving further away.

SILT and each subnet’s alpha have their own 21-million ceiling and nine decimal places. A subnet starts at zero, and its halving schedule begins when it registers. Task-based subnets can earn the allowance for the block when work is accepted. Epoch subnets add up the scheduled allowances across each scoring period and distribute them once. A period with no enrolled participants issues nothing. Unused allowances lapse. A new subnet can therefore start rewarding contributors on the same terms as an early one, even if it launches years later.

A worker can also use what they earn directly. Subnet services can be priced and paid in the subnet’s own alpha: a worker who earned SCI can pay a provider in SCI, down to **one SCI grain**, one billionth of the token. The network fee for that payment is separate and is always paid in SILT, so the worker keeps a little SILT too. An earlier design let an account with no SILT pay its fee by selling alpha, but that relied on an alpha price that a thin market makes easy to push, so Silt v2 dropped it. No fee, reward or rule reads the alpha price. [Fees are paid in SILT](docs/network.md#fees-are-paid-in-silt)

## Running Silt

One miner was enough to produce the first block. The move to staking happens at a fixed height. Silt v2 starts with one chain validator, run by the founder. More are added after multi-validator testing (target early January), and then through elections as people stake. Blocks are final once more than two-thirds of the chain validators agree. v47, the safety release required before block 300,000, adds deep-reorg protection and fresh checkpoints for the rest of mining. If Silt v2 isn't live at block 400,001, the founding validator finalizes blocks as a bridge, with no block reward paid, so supply stays at about 100,000 SILT until v2 arrives. [The plan](docs/roadmap.md) · [Run a node](docs/launch.md)

A Bittensor subnet can bring its task protocol and scoring logic to Silt. Because Silt v2 is built on Subtensor, registration, weights, staking and payouts map over closely. The main differences are permanent subnets, order books in place of pools, and post-quantum accounts. The migration guide follows one subnet through a real grading round and an independent staker's exit. [Bring a Bittensor subnet](docs/bittensor-pilot.md)

## Credits

Silt builds on [Bittensor and Subtensor](https://github.com/opentensor/subtensor) by the Opentensor Foundation, which pioneered subnets that reward different kinds of work. Silt v2 is a fork of Subtensor. The Alpha Market's order book is modelled on [Stellar's decentralized exchange](https://developers.stellar.org/docs/learn/fundamentals/liquidity-on-stellar-sdex-liquidity-pools). Block production and finality build on Parity's Substrate, Aura and GRANDPA.
