# SILT supply and rewards

SILT is Silt's native token. It pays the people who secure the chain, it pays transaction fees, and every subnet token (alpha) trades against it. Every SILT ever issued came from the block subsidy, with no presale and nothing set aside. The first 100,000 or so were mined openly on the first Silt chain, before staking took over after block 400,000. [Why Silt](why-silt.md) Since then, all new SILT goes to the chain validators and nominators who secure the chain.

## Key facts

| Rule | Value |
| --- | --- |
| Supply cap | 21,000,000 SILT |
| Decimals | 9. The smallest unit, one grain, is 0.000000001 SILT. |
| Starting supply | 0 when mining began; Silt began with the SILT mined on the first chain |
| Block subsidy | 0.25 SILT per block |
| Halving | Every 42,000,000 blocks (about 4 years at 3 seconds per block) |
| Who earns new SILT | The chain validators and nominators who secure Silt, by stake |
| Subnet registration | Burns SILT. Starts at 1 SILT, doubles with each registration. The quote then falls back to the last price paid after 7 days and to the 1 SILT floor after at most 14 days. At most one per day. |

## Issuance and halvings

Every block creates a fixed subsidy, starting at 0.25 SILT. The subsidy halves every 42,000,000 blocks: the count includes the first 400,000 blocks of the chain Silt grew from, so on Silt's own block numbers block 41,600,000 is the last to pay 0.25 SILT and block 41,600,001 is the first to pay 0.125 SILT. Each halving rounds down to a whole grain, so issuance stops after 28 halving periods, at 20,999,999.454 SILT, just under the cap. At 3 seconds per block, the first period creates 7,200 SILT a day.

**Why halvings by block height?** The schedule depends only on the block number, which everyone can see and nobody can change. It doesn't depend on how much SILT has been burned, on prices or on any vote. Burning SILT never delays a halving and never frees up room for new SILT to be issued again. Anyone can work out the total supply at any future block.

**Why a fixed schedule?** Silt continues counting from Silt's block height, so the schedule never resets. Only who receives the subsidy changed when staking takes over.

## Staking rewards

In Silt, all new SILT goes to the chain validators and nominators who secure the network: 0.25 SILT per block, about 7,200 SILT a day in the first halving period. Rewards are worked out per era (24 hours). They are paid out every day, and nobody has to claim them. Each chain validator's rewards are shared between it and its nominators by stake, after the chain validator's commission. Silt uses nominated proof of stake, modeled closely on Polkadot's current staking.

Early issuance is high by design, like early Bitcoin and Bittensor, and halvings reduce it over time. Fees are paid in SILT only. Nominators can unstake instantly, forfeiting the unstaked part of the current era's reward; chain validators' own stake has an unbonding delay of 28 eras (28 days). [How Silt staking works](silt-consensus.md)

**Why does SILT only pay for security?** SILT issuance pays for one shared job: keeping the chain honest and running. Subnets pay for their own work in their own alpha tokens, on their own schedules. Keeping the two apart means no subnet can claim a share of new SILT. Every new SILT goes to the people who secure the chain, never to pay one subnet's workers.

## Burns

A burn removes SILT permanently. The main burn is subnet registration.

- The price starts at 1 SILT and never goes below it.
- Each registration doubles the price for the next one: right after someone pays P, the next quote is 2 × P.
- From there the quote falls steadily, by P every 201,600 blocks (7 days). It is back at the last price paid (P) after 7 days and reaches the 1 SILT floor after 7 × (2P − 1) ÷ P days, which is at most 14 days. In full: max(2 × last paid − last paid × blocks since ÷ 201,600, 1 SILT). After a 1 SILT registration, the quote starts at 2 SILT and is back at 1 SILT 7 days later. After a 4 SILT registration, it starts at 8 SILT, is at 4 SILT after 7 days and reaches 1 SILT after 12.25 days.
- At most one new subnet can be registered every 28,800 blocks (about 24 hours), across the whole network. An attempt too early fails, and the chain shows when the next registration is allowed.
- The decay period and the daily limit are constants in the runtime, and no call can change them. Until block 2,592,000 (the chain's own count; Siltapp shows it as #2,992,000) the steward keys could change them only by replacing the runtime.
- The SILT is burned, not locked. It is never refunded, even to the subnet's owner.

Registering a miner or validator on a subnet (a neuron) also burns SILT.

In Silt, SILT slashed from a chain validator that double-signs is also burned, not paid to anyone. [Slashing](silt-consensus.md#slashing)

**Why burn instead of lock?** A lock gives money back to whoever leaves, which rewards churn. A burn is a one-time, honest cost of taking a permanent place. Burned SILT is gone for good, so it also shrinks the total supply.

**Why does the price double and then decay?** The daily limit stops anyone from grabbing many subnets in a burst, and the doubling price makes a busy stretch expensive. Someone who is willing to wait can register at or near the floor price. There is no cap on the total number of subnets, only the pace and the price.

## Subnet tokens (alpha)

Each subnet has its own token, called **alpha**, with its own symbol. Every alpha has 9 decimals and follows a halving schedule like SILT's, counted from the block its subnet is registered. Rewards begin only after the owner starts the subnet, and allowances for blocks before that lapse. It starts at 0.0125 alpha per block and halves every 42,000,000 blocks of the subnet's age, for a lifetime cap of 1,050,000 alpha per subnet. SILT's own schedule is unchanged: a 21,000,000 cap and 0.25 SILT per block to start. The public testnet still uses the earlier alpha numbers: 0.25 per block and a 21,000,000 cap.

By default, a subnet's alpha is split 41% to miners, 41% to validators and 18% to the owner. Owners can choose their own split within limits: at most 33% to the owner, at most 50% to validators, at least 33% to miners, and at most 33% burned or recycled.

**Why does each subnet get its own schedule?** A subnet registered in 2030 starts at the beginning of its own curve, just as an early one did. Late subnets aren't stuck with a tiny, already-halved reward.

**Why no pools?** In Bittensor, each subnet's alpha trades against TAO in a liquidity pool that the protocol feeds. Silt has no pools. Alpha is simply a balance you hold, either free or staked with a validator. Alpha you earn is staked automatically; alpha you buy stays free unless you name or have chosen a validator. To trade it, you use the subnet's order book against SILT, where buyers and sellers set their own prices. [Why Silt uses order books](network.md#why-order-books-instead-of-pools)

## Supply terms

- **Issued supply** is all SILT created so far.
- **Existing supply** is issued supply minus everything burned. It includes spendable SILT, staked SILT and SILT held in open orders.
- A transaction fee moves existing SILT. It doesn't create any.
