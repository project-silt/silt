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

Subnet registration hasn’t launched on mainnet yet. The founding release gates registration on post-mining finality. From then on, anyone can register a subnet under an unused ticker. There is no fixed number of slots and no waiting period between registrations. Instead, registration burns SILT. The price starts at 1 SILT, rises when someone registers, and decays toward the 1 SILT floor as blocks pass. Starting at the floor, three registrations in the same block cost 1, 2, and 4 SILT. Someone who can wait can let the price come back down.

Once registered, the subnet keeps its place. A research group can spend six months on an experiment and return with a result. A quiet order book during those six months affects what contributors can sell. It leaves them free to carry on with the work.

## Why mine first, then switch to SCP?

Silt started with zero SILT. During proof of work, anyone can mine to a Silt receiving address. The miner who finds an accepted block earns its subsidy. After 100 more blocks the reward is spendable. Mining distributes the first coins without a presale or founder allocation. [Join mainnet and mine](docs/join.md)

The plan fixes the endpoint. Under the proposed Silt Consensus Protocol, **400,000 would be the last mined block**. Starting at 400,001, validators would use the Stellar Consensus Protocol (SCP) to agree on each block. With one validator configured as its own quorum, that validator can start the SCP chain alone. If it goes offline, the chain waits. As other operators join, progress depends on which groups of validators can meet their agreed trust requirements. Mining never resumes.

Silt chose SCP so operators can decide whose agreement they need to accept a block. Buying more SILT does not automatically buy that trust. Under the earlier nominated proof-of-stake (NPoS) design, holders backed candidates with SILT, and the chain used that backing to elect validators. The signed founding release still implements NPoS. SCP needs a compatible upgrade before the fixed cutoff can take effect. [Consensus and handoff](docs/tokenomics.md#what-triggers-the-switch)

Silt also plans to pay for running a node. Anyone could register an account with a permanent 10 SILT bond. For each block, the accounts with verified, timely participation divide its full subsidy equally. Ten qualifying accounts would each receive 0.025 SILT in the first era. One operator could run several accounts on one computer and would need a separate bond and verified participation for each. These are Silt’s reward rules. Stellar itself pays no validator subsidy. [Silt’s reward design](docs/tokenomics.md#how-votes-and-block-rewards-work) · [Stellar Consensus Protocol](https://developers.stellar.org/docs/learn/fundamentals/stellar-consensus-protocol)

## Issuance, burns, and what a reward can buy

SILT follows a Bitcoin-style halving schedule measured in produced blocks. At the three-second block target, the initial reward is 0.25 SILT per block and halves every 42 million blocks, roughly every four years. Silt plans to carry that same schedule through the move to SCP. Burning SILT to register a subnet reduces the amount that exists. The burned coins never go back into the reward budget, and the burn cannot push the next halving further away.

SILT and each subnet’s alpha have their own 21-million ceiling and nine decimal places. A subnet starts at zero, and its halving schedule begins when it registers. Task-based subnets can earn the allowance for the block when work is accepted. Epoch subnets add up the scheduled allowances across each scoring period and distribute them once. A period with no enrolled participants issues nothing. Unused allowances lapse. A new subnet can therefore start rewarding contributors on the same terms as an early one, even if it launches years later.

A worker can also use what they earn directly. In one local test, a worker with zero SILT bought a service for **one SCI grain**, one billionth of the research subnet’s token. The service price went to the provider. To cover the separate network fee, the worker authorized the sale of 0.001 SCI into a funded bid for 0.001 SILT. The worker received the service, and the buyer who posted the bid received the tokens. If the book has too little demand, that route cannot cover the fee. A provider can also choose to sponsor it. [Recorded service payment](https://github.com/project-silt/silt/blob/main/dist/sdk-testnet-rc1-review/README.md)

## Running Silt

One miner can produce the first PoW block. Silt’s planned transition to SCP has a fixed height and can start with a single configured validator. Other validators can keep the chain running through an outage once they form a quorum without the missing operator. [Mining and SCP schedule](docs/tokenomics.md) · [Operator guide](docs/launch.md)

A Bittensor subnet can bring its task protocol and scoring logic to Silt. The chain integration covers accounts, participant registration, endpoints, weights and payouts. The migration guide follows one subnet through a real grading round and an independent staker’s exit. [Bring a Bittensor subnet](docs/bittensor-pilot.md)
