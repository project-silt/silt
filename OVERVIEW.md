# Silt

Silt is a universal incentive layer for any kind of task. Anyone can create a subnet, define the work they want to reward, and issue a token to the people who do it. We call each subnet’s token **alpha**. Each has its own ticker, such as VEC or SCI. A subnet can check results automatically or ask reviewers to exercise judgment. Each sets its own rules for earning its token. All share the security of one blockchain and trade against the same native currency, SILT.

Silt grew out of a liquidity question raised in a 2025 analysis of Bittensor. Contributors earned a subnet token called alpha and could sell it for TAO in the subnet’s pool. The analysis described how a TAO halving could slow additions to the pool while participant rewards continued at the subnet’s own rate. Holders’ balances could then grow faster than the pool’s reserves. [2025 halving analysis](https://web.archive.org/web/20251002005029/https://docs.learnbittensor.org/research/synchronized-halving)

As of December 2026, Bittensor caps how much alpha the protocol adds to a subnet’s pool alongside new TAO. When the cap binds, the protocol uses the remaining TAO allocated for that purpose to buy alpha from the same pool. [Bittensor’s current emissions rules](https://www.bittensor.com/docs/concepts/emissions#alpha-emission)

The size of a pool still matters when people sell. Suppose holders own ten times as much alpha as the pool contains. If they sell just 1% of their holdings, the pool has to absorb an amount equal to 10% of its alpha reserve. As alpha goes in and TAO comes out, the price sellers receive falls. A subnet can be doing valuable work, and its contributors can be selling the same modest share of their earnings, yet it becomes harder for them to sell near the quoted price.

That’s why Silt has one exchange built into the chain, the **Alpha Market**. Each subnet token trades against SILT on its own order book. A supporter or market maker can offer to buy a full day’s worth of subnet rewards at a price they choose and back that offer with their own SILT. While the bid is open, contributors can sell at that price up to the quantity the buyer committed to. Once it’s filled, the next sale depends on the bids that remain. Buyers decide how much liquidity to provide and at what price. Newly issued SILT pays the people securing the chain, and each subnet is free to reward the work it was created for.

## Each subnet sets its own rules

Different kinds of work need different kinds of evidence. A subnet that asks workers to perform a calculation can publish a program that checks the answer. If the answer passes, the worker can receive the entire reward. A subnet that asks people to translate a difficult passage may care about meaning, tone, and choices that several fluent speakers could reasonably make differently. That subnet might pay translators and reviewers a share each. Requiring both groups to use the same scoring system would make at least one of them worse at its job.

On Silt, the subnet owner publishes the rules for joining, what qualifies for a reward, and how its alpha is divided among workers, reviewers, and the owner. The owner can take a share or set it to zero. A subnet can fix its rules at registration, so contributors know exactly what they are joining. It can also allow changes between rounds, while keeping the terms of work already underway intact. An editable subnet can later freeze its rules permanently.

A subnet can also score participants over a fixed number of blocks, called an epoch. With Yuma, several validators score miners and the chain combines those scores according to the stake behind each validator. With Null, the highest-stake registered validator supplies the miner scores. A holder can back a subnet validator using that subnet’s alpha and earn a share of its validator dividends after commission. SILT staking continues to reward the people securing the chain.

Research is a good example of why that freedom matters. Suppose a group wants to know whether anyone can reproduce a published result. If it rewards only people who reach the same conclusion as the original authors, it gives researchers a reason to bury a failed replication. The group could instead reward anyone who follows an agreed procedure and publishes enough evidence for someone else to check the attempt. A successful replication and a carefully documented failure could both qualify. Reviewers could earn a share for examining the evidence. The chain can verify who signed the review and whether the payout followed the published rules. The scientific judgment belongs to the people doing the review.

## Starting a subnet and keeping it

A group like that could build its own blockchain. Then it would have to recruit validators, distribute a currency, and keep a network running before anyone could earn a reward for the first experiment. On Silt, the group runs the parts specific to its work. The shared chain already handles accounts, transfers, trades, and final settlement.

Subnet registration opens after the elected chain validators finalize the first staking block. From then on, anyone can register a subnet under an unused ticker. There is no fixed number of slots and no waiting period between registrations. Instead, registration burns SILT. The price starts at 1 SILT, rises when someone registers, and decays toward the 1 SILT floor as blocks pass. Starting at the floor, three registrations in the same block cost 1, 2, and 4 SILT. Someone who can wait can let the price come back down.

Once registered, the subnet keeps its place. A research group can spend six months on an experiment and return with a result. A quiet order book during those six months affects what contributors can sell. It leaves them free to carry on with the work.

## Why mine first, then switch to nominated proof of stake?

A new proof-of-stake chain has a basic problem. Before anyone can stake the currency, somebody has to own it. A presale gives the first buyers that position. A founder allocation gives it to a chosen set of accounts. We want SILT to start at zero and give people an open way to earn the first coins.

During the initial proof-of-work phase, anyone can create a Silt account and mine to its address. The miner who finds a block on the accepted chain earns its SILT reward. Once that reward matures, the miner can spend it, stake it or send it to someone else. A newcomer can receive SILT that way without running a node. More computing power gives a miner more chances to win, so mining lasts only long enough to distribute coins and prepare a funded set of validators. [Create an account and start mining](docs/siltcli.md#mine-during-the-pow-window)

During mining, a holder can already **bond** SILT, which means locking some of their balance to stand as a validator candidate. A holder who prefers not to run a node can **nominate** candidates by backing them with SILT. Under nominated proof of stake, or **NPoS**, the chain uses those bonds and nominations to elect its validators. Each elected validator has one vote. Signing validators and their nominators share SILT rewards according to stake. The first staking block follows a funded election and certified mining checkpoints. Each network sets its launch heights and required signing stake in its chain specification. [SILT tokenomics](docs/tokenomics.md) · [Network launch](docs/launch.md)

Each staking block carries proof of who signed the previous checkpoint. The validators in that proof and their nominators share the entire reward and transaction fees in proportion to their backing. If your validator goes offline, the others and their backers earn a larger share. Your stake stays yours, and your own wallet can stay closed. A later producer can retrieve a signature missing from the first count before payment. A signature that fails to reach the chain in time can still miss its reward.

Chain decentralization matters to us just as much as economic decentralization. Bittensor lets people participate in subnet economies, while its base chain currently relies on approved authorities to produce and finalize blocks. Bittensor has NPoS on its roadmap. We chose to make an open mining launch and stake-based validator elections part of Silt’s design from the beginning. A subnet reviewer can earn alpha for grading work. A chain validator can earn SILT for confirming the ledger everyone relies on. A participant can do either job or both. [Bittensor’s chain consensus](https://www.bittensor.com/docs/concepts/chain-consensus)

## Issuance, burns, and what a reward can buy

SILT follows a Bitcoin-style halving schedule measured in produced blocks. At the three-second block target, the initial reward is 0.25 SILT per block and halves every 42 million blocks, roughly every four years. Mining and staking share that schedule. Burning SILT to register a subnet reduces the amount that exists. The burned coins never go back into the reward budget, and the burn cannot push the next halving further away.

SILT and each subnet’s alpha have their own 21-million ceiling and nine decimal places. A subnet starts at zero, and its halving schedule begins when it registers. Task-based subnets can earn the allowance for the block when work is accepted. Epoch subnets add up the scheduled allowances across each scoring period and distribute them once. A period with no enrolled participants issues nothing. Unused allowances lapse. A new subnet can therefore start rewarding contributors on the same terms as an early one, even if it launches years later.

A worker can also use what they earn directly. In one local test, a worker with zero SILT bought a service for **one SCI grain**, one billionth of the research subnet’s token. The service price went to the provider. To cover the separate network fee, the worker authorized the sale of 0.001 SCI into a funded bid for 0.001 SILT. The worker received the service, and the buyer who posted the bid received the tokens. If the book has too little demand, that route cannot cover the fee. A provider can also choose to sponsor it. [Recorded service payment](https://github.com/project-silt/silt/blob/main/dist/sdk-testnet-rc1-review/README.md)

## Running Silt

A miner can start the chain alone. To finish mining, at least four funded validator candidates must qualify and operators must agree on the first election checkpoint. A late election extends mining. This gives early participants time to earn SILT and organize independent validators before subnets open. [Mining and staking schedule](docs/tokenomics.md) · [Operator guide](docs/launch.md)

A Bittensor subnet can bring its task protocol and scoring logic to Silt. The chain integration covers accounts, participant registration, endpoints, weights and payouts. The migration guide follows one subnet through a real grading round and an independent staker’s exit. [Bring a Bittensor subnet](docs/bittensor-pilot.md)
