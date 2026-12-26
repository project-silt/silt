# Silt

Silt is a universal incentive layer for any kind of task. Anyone can create a subnet, define the work they want to reward, and issue a token to the people who do it. We call each subnet’s token **alpha**. Each has its own symbol. A subnet can check results automatically or ask reviewers to exercise judgment. Each sets its own rules for earning its token. All share the security of one blockchain and trade against the same native currency, SILT.

Silt grew out of a liquidity question raised in a 2025 analysis of Bittensor. Contributors earned a subnet token called alpha and could sell it for TAO in the subnet’s pool. The analysis described how a TAO halving could slow additions to the pool while participant rewards continued at the subnet’s own rate. Holders’ balances could then grow faster than the pool’s reserves. [2025 halving analysis](https://web.archive.org/web/20251002005029/https://docs.learnbittensor.org/research/synchronized-halving) and its [FAQ](https://web.archive.org/web/20251001230326/https://docs.learnbittensor.org/research/halvings-problem)

As of December 2026, Bittensor caps how much alpha the protocol adds to a subnet’s pool alongside new TAO. When the cap binds, the protocol uses the remaining TAO allocated for that purpose to buy alpha from the same pool. [Bittensor’s current emissions rules](https://www.bittensor.com/docs/concepts/emissions#alpha-emission)

The size of a pool still matters when people sell. Suppose holders own ten times as much alpha as the pool contains. If they sell just 1% of their holdings, the pool has to absorb an amount equal to 10% of its alpha reserve. As alpha goes in and TAO comes out, the price sellers receive falls. A subnet can be doing valuable work, and its contributors can be selling the same modest share of their earnings, yet it becomes harder for them to sell near the quoted price.

That’s why Silt has one exchange built into the chain, the **Alpha Market**. Each subnet token trades against SILT on its own order book. A supporter or market maker can offer to buy a full day’s worth of subnet rewards at a price they choose and back that offer with their own SILT. While the bid is open, contributors can sell at that price up to the quantity the buyer committed to. Once it’s filled, the next sale depends on the bids that remain. Buyers decide how much liquidity to provide and at what price. Newly issued SILT pays the people securing the chain, and each subnet is free to reward the work it was created for.

## Each subnet sets its own rules

Different kinds of work need different kinds of evidence. A subnet that asks workers to perform a calculation can publish a program that checks the answer. If the answer passes, the worker can receive the entire reward. A subnet that asks people to translate a difficult passage may care about meaning, tone, and choices that several fluent speakers could reasonably make differently. That subnet might pay translators and reviewers a share each. Requiring both groups to use the same scoring system would make at least one of them worse at its job.

On Silt, the subnet owner publishes the rules for joining, what qualifies for a reward, and how its alpha is divided among workers, reviewers, and the owner. The owner sets the subnet's parameters and can change them later, within limits the chain enforces. Changes are blocked for a short window before each scoring round. There is no way to lock the rules permanently.

A subnet can also score participants over a fixed number of blocks, called an epoch. With Yuma, several validators score miners and the chain combines those scores according to the stake behind each validator. With Null, the highest-stake registered validator supplies the miner scores. A holder can back a subnet validator using that subnet’s alpha and earn a share of its validator dividends after commission. The people who secure the shared chain earn SILT separately.

Research is a good example of why that freedom matters. Suppose a group wants to know whether anyone can reproduce a published result. If it rewards only people who reach the same conclusion as the original authors, it gives researchers a reason to bury a failed replication. The group could instead reward anyone who follows an agreed procedure and publishes enough evidence for someone else to check the attempt. A successful replication and a carefully documented failure could both qualify. Reviewers could earn a share for examining the evidence. The chain can verify who signed the review and whether the payout followed the published rules. The scientific judgment belongs to the people doing the review.

## Starting a subnet and keeping it

A group like that could build its own blockchain. Then it would have to recruit validators, distribute a currency, and keep a network running before anyone could earn a reward for the first experiment. On Silt, the group runs the parts specific to its work. The shared chain already handles accounts, transfers, trades, and final settlement.

Anyone can register a subnet. The chain gives each subnet a symbol from its fixed list, and the owner can switch to another unused one (`siltcli hparams set-symbol`). Choosing your own ticker (1–8 capital letters or digits, starting with a letter; SILT reserved) is being built. There is no fixed number of slots, but the whole network accepts at most one new subnet every 28,800 blocks (about 24 hours), and an attempt too early fails. Registration also burns SILT. The price starts at 1 SILT, doubles when someone registers (the next quote is twice the last price paid), and then falls by the last price paid every 7 days. It is back at the last price paid after 7 days and reaches the 1 SILT floor after at most 14 days. Both the daily limit and the 7-day decay are constants in the runtime, and no call can change them. Someone who can wait gets a lower price.

Once registered, the subnet keeps its place. A research group can spend six months on an experiment and return with a result. A quiet order book during those six months affects what contributors can sell. It leaves them free to carry on with the work.

## How the chain is secured

Every SILT ever issued came from the block subsidy. The first 100,000 or so were mined openly on the first Silt chain, before staking took over after block 400,000. [Why Silt](https://siltnetwork.org/docs/why-silt.html)

The chain is secured by **nominated proof of stake**, modeled closely on Polkadot's current staking, after its 2026 reforms. Chain validators run nodes and bond SILT of their own. Anyone can nominate them with their SILT, and Phragmén elections pick the chain validator set. All new SILT goes to the chain validators and nominators who secure the network, paid per 24-hour era and shared by stake after each chain validator's commission. Nominators aren't slashable and can unstake instantly; a chain validator's own stake is slashed for double-signing. All consensus signatures are post-quantum. It starts with one chain validator, run by the founder; more are added after multi-validator testing, target early January 2027. [How staking works, and why](docs/silt-consensus.md)

Earlier versions of this paper proposed the Stellar Consensus Protocol for this phase. Silt dropped that plan. SCP's model of each validator choosing whom to trust is hard to reconcile with open entry. Nominated proof of stake lets anyone take part and is well understood.

## Issuance, burns, and what a reward can buy

SILT follows a Bitcoin-style halving schedule measured in produced blocks. At the three-second block target, the initial reward is 0.25 SILT per block and halves every 42 million blocks, roughly every four years. The schedule counts the first 400,000 blocks of the chain Silt grew from, so on Silt's own block numbers block 41,600,000 is the last to pay 0.25 SILT and block 41,600,001 is the first to pay 0.125 SILT. Burning SILT to register a subnet reduces the amount that exists. The burned coins never go back into the reward budget, and the burn cannot push the next halving further away.

SILT has a 21-million ceiling. Each subnet’s alpha has its own ceiling of 1,050,000, issued at 0.0125 per block to start and halving every 42 million blocks of the subnet’s age. Both have nine decimal places. A subnet starts at zero, and its halving schedule counts from the block it is registered. Each subnet adds up the scheduled allowances across a scoring period and distributes them once. Rewards begin only after the owner starts the subnet, and allowances for blocks before that lapse. Unused allowances lapse. A new subnet can therefore start rewarding contributors on the same terms as an early one, even if it launches years later.

A worker can also use what they earn directly. Subnet services can be priced and paid in the subnet’s own alpha: a worker who earned SCI can pay a provider in SCI, down to **one SCI grain**, one billionth of the token. The network fee for that payment is separate and is always paid in SILT, so the worker keeps a little SILT too. An earlier design let an account with no SILT pay its fee by selling alpha, but that relied on an alpha price that a thin market makes easy to push, so Silt dropped it. No fee, reward or rule reads the alpha price. [Fees are paid in SILT](docs/network.md#fees-are-paid-in-silt)

## Running Silt

Silt starts with one chain validator, run by the founder. More are added after multi-validator testing (target early January 2027), and then through elections as people stake. Blocks are final once more than two-thirds of the finality committee (up to 100 elected chain validators) agree. [The plan](docs/roadmap.md) · [Run a node](docs/launch.md)

A Bittensor subnet can bring its task protocol and scoring logic to Silt. Because Silt is built on Subtensor, registration, weights, staking and payouts map over closely. The main differences are permanent subnets, order books in place of pools, and post-quantum accounts. The migration guide follows one subnet through a real grading round and an independent staker's exit. [Bring a Bittensor subnet](docs/bittensor-pilot.md)

## Credits

Silt builds on [Bittensor and Subtensor](https://github.com/opentensor/subtensor) by the Opentensor Foundation, which pioneered subnets that reward different kinds of work. Silt is a fork of Subtensor. The Alpha Market's order book is modelled on [Stellar's decentralized exchange](https://developers.stellar.org/docs/learn/fundamentals/liquidity-on-stellar-sdex-liquidity-pools). Block production and finality build on Parity's Substrate, Aura and GRANDPA.
