# SILT supply and rewards

SILT is Silt's native token. It pays the people who secure the chain, it pays transaction fees, and every subnet token (alpha) trades against it. SILT started at zero on December 4, 2026. There was no presale and there is no founder allocation. Today the only way to get SILT is to mine it. [Mine SILT](join.md)

## Key facts

| Rule | Value |
| --- | --- |
| Supply cap | 21,000,000 SILT |
| Decimals | 9. The smallest unit, one grain, is 0.000000001 SILT. |
| Starting supply | 0 |
| Block subsidy | 0.25 SILT per block, from block 1 |
| Halving | Every 42,000,000 blocks (about 4 years at 3 seconds per block) |
| Mined before Silt v2 | About 100,000 SILT (blocks 1 to 400,000) |
| Who earns new SILT | Miners until block 400,000. Then the chain validators and nominators who secure Silt v2, by stake. If v2 isn't live at 400,001, the v47 bridge pays no block reward until it is. |
| Subnet registration | Burns SILT. Starts at 1 SILT, doubles with each registration. The quote then falls back to the last price paid after 7 days and to the 1 SILT floor after at most 14 days. At most one per day. |

## Issuance and halvings

Every block creates a fixed subsidy, starting at 0.25 SILT. The subsidy halves every 42,000,000 blocks: block 42,000,000 pays 0.25 SILT and block 42,000,001 pays 0.125 SILT. Each halving rounds down to a whole grain, so issuance stops after 28 halving periods, at 20,999,999.454 SILT, just under the cap. At 3 seconds per block, the first period creates 7,200 SILT a day. [Subsidy code](../substrate/runtime/src/lib.rs)

**Why halvings by block height?** The schedule depends only on the block number, which everyone can see and nobody can change. It doesn't depend on how much SILT has been burned, on prices or on any vote. Burning SILT never delays a halving and never frees up room for new SILT to be issued again. Anyone can work out the total supply at any future block.

**Why the same schedule through the switch?** Silt v2 continues counting from mainnet's block height. Moving from miners to staking doesn't reset or change the schedule. Only who receives the subsidy changes.

## Mining (blocks 1 to 400,000)

Each node hashes with SHA-384 on one CPU thread until it finds a block that meets the current difficulty. The miner who finds an accepted block earns its 0.25 SILT subsidy plus its fees. The reward becomes spendable after 100 more blocks. Difficulty is recalculated every 16 blocks to keep the average at 3 seconds. One adjustment can raise or lower it by up to a factor of four.

Mining ends permanently after block 400,000. By then miners will have earned about 100,000 SILT (400,000 × 0.25). [Why mining ends](roadmap.md#at-block-400000-mining-ends)

**Why CPU mining first?** A fair start. Anyone with an ordinary computer could earn the first SILT, without buying in or being chosen. Silt v2 needs SILT to be spread among many people before staking can secure the chain. Mining does that.

## Staking rewards (from block 400,001)

In Silt v2, all new SILT goes to the chain validators and nominators who secure the network: 0.25 SILT per block, about 7,200 SILT a day in the first halving period. Rewards are paid per era (24 hours). Each chain validator's rewards are shared between it and its nominators by stake, after the chain validator's commission. Silt v2 uses nominated proof of stake, modeled closely on Polkadot's current staking. Being built.

Early issuance is high by design, like early Bitcoin and Bittensor, and halvings reduce it over time. Fees are paid in SILT only. Nominators can unstake instantly, forfeiting the current era's reward; chain validators' own stake has an unbonding delay (being built). [How Silt v2 staking works](silt-consensus.md)

**Why does SILT only pay for security?** SILT issuance pays for one shared job: keeping the chain honest and running. Subnets pay for their own work in their own alpha tokens, on their own schedules. Keeping the two apart means no subnet can claim a share of new SILT. Every new SILT goes to the people who secure the chain, never to pay one subnet's workers.

## Burns

A burn removes SILT permanently. The main burn is subnet registration.

- The price starts at 1 SILT and never goes below it.
- Each registration doubles the price for the next one: right after someone pays P, the next quote is 2 × P.
- From there the quote falls steadily, by P every 201,600 blocks (7 days). It is back at the last price paid (P) after 7 days and reaches the 1 SILT floor after 7 × (2P − 1) ÷ P days, which is at most 14 days. In full: max(2 × last paid − last paid × blocks since ÷ 201,600, 1 SILT). After a 1 SILT registration, the quote starts at 2 SILT and is back at 1 SILT 7 days later. After a 4 SILT registration, it starts at 8 SILT, is at 4 SILT after 7 days and reaches 1 SILT after 12.25 days.
- At most one new subnet can be registered every 28,800 blocks (about 24 hours), across the whole network. An attempt too early fails, and the chain shows when the next registration is allowed.
- The decay period and the daily limit are fixed at genesis. Sudo can't lower them.
- *Being built* (runtime rc11): the daily limit and this exact price curve.
- The SILT is burned, not locked. It is never refunded, even to the subnet's owner.

Registering a miner or validator on a subnet (a neuron) also burns SILT. [Registration pricing code](../substrate/runtime/src/subnets.rs)

In Silt v2, SILT slashed from a chain validator that double-signs is also burned, not paid to anyone. [Slashing](silt-consensus.md#slashing)

**Why burn instead of lock?** A lock gives money back to whoever leaves, which rewards churn. A burn is a one-time, honest cost of taking a permanent place. Burned SILT is gone for good, so it also shrinks the total supply.

**Why does the price double and then decay?** The daily limit stops anyone from grabbing many subnets in a burst, and the doubling price makes a busy stretch expensive. Someone who is willing to wait can register at or near the floor price. There is no cap on the total number of subnets, only the pace and the price.

## Subnet tokens (alpha)

Each subnet has its own token, called **alpha**, with its own ticker. Every alpha has the same rules as SILT, counted from the block its subnet was registered: a 21,000,000 cap, 9 decimals, 0.25 per block to start and a halving every 42,000,000 blocks.

By default, a subnet's alpha is split 41% to miners, 41% to validators and 18% to the owner. Owners can choose their own split, including a zero owner share.

**Why does each subnet get its own schedule?** A subnet registered in 2030 starts at the beginning of its own curve, just as an early one did. Late subnets aren't stuck with a tiny, already-halved reward.

**Why no pools?** In Bittensor, each subnet's alpha trades against TAO in a liquidity pool that the protocol feeds. Silt v2 has no pools. Alpha is simply a balance you hold, either free or staked with a validator (staked is the default). To trade it, you use the subnet's order book against SILT, where buyers and sellers set their own prices. [Why Silt uses order books](network.md#why-order-books-instead-of-pools)

## Supply terms

- **Issued supply** is all SILT created so far.
- **Existing supply** is issued supply minus everything burned. It includes spendable SILT, staked SILT and SILT held in open orders.
- A transaction fee moves existing SILT. It doesn't create any.
