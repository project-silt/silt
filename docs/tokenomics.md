# SILT tokenomics

SILT pays for securing the shared chain. It starts at zero. Mining distributes the first coins. Once nominated proof of stake (NPoS) takes over, elected chain validators and their nominators earn the block subsidy. Subnets issue their own alpha tokens to reward work.

## Issuance per block

| Rule | SILT |
| --- | --- |
| Smallest unit | One grain, or 0.000000001 SILT |
| Initial subsidy | 0.25 SILT per produced block, beginning at height 1 |
| Halving interval | 42,000,000 produced blocks, about four years at the target pace |
| Lifetime ceiling | 21,000,000 SILT |
| Total scheduled issuance | 20,999,999.454 SILT across all paying heights |

Block 42,000,000 earns 0.25 SILT and block 42,000,001 earns 0.125. Each halving rounds the subsidy down to a whole grain. That produces 28 paying eras and accounts for the 0.546 SILT difference between scheduled issuance and the ceiling. Mining and staking use the same height counter. [Subsidy arithmetic](../substrate/runtime/src/lib.rs)

## Mining and block times

Each miner’s CPU tries SHA-384 hashes until one meets the current difficulty. A node runs one mining thread. Faster hardware makes more attempts and has a higher chance of winning. One person can also mine to several different payout addresses. The proposer of an accepted mining block receives its subsidy and included transaction fees. On mainnet a mining reward becomes spendable after 100 additional blocks. Before the first checkpoint, a competing mining history can replace a provisional balance. [First mainnet reward and unlock height](https://siltapp.io/#explorer/1)

PoW targets a three-second average. The first recalculation affects block 19. Every 16 blocks thereafter, the runtime compares 16 observed intervals with a 48-second target. One adjustment can raise or lower difficulty by up to a factor of four, within integer limits. If every miner stops, observers can still serve existing blocks. New blocks and subsidies resume when someone mines the next block.

During NPoS, validators take turns on a shared three-second clock. A missed turn pays zero. At the target pace, 28,800 produced blocks distribute 7,200 SILT per day during the first era. Network latency and missed turns affect how long that takes on a clock. [Mining and handoff instructions](launch.md)

## What triggers the switch

Miners can bond their own matured SILT to become candidates. Holders can nominate candidates while keeping ownership of their SILT. At or after block 371,200, a stake-funded election must fill all four mainnet seats. If the fourth candidate joins late, mining continues until the election qualifies. After the first funded election, the final mining height equals its height plus 28,800. Halfway through that window a second snapshot selects the committee for the terminal checkpoint.

| First funded election | Last PoW block | First NPoS block | Newly issued through mining |
| ---: | ---: | ---: | ---: |
| 371,200 | 400,000 | 400,001 | 100,000 SILT |
| 410,000 | 438,800 | 438,801 | 109,700 SILT |

Four hundred thousand blocks takes about 13 days and 21 hours at the target pace. Reaching 100,000 issued SILT does not by itself trigger the switch. Operators independently compare and pin the first election’s height and hash. Elected validators then sign checkpoints alongside mining. If a quorum cannot certify the final mining block, the chain waits for its signatures before staking blocks can begin. [Mainnet election and cutover](launch.md#bond-compare-the-election-and-switch-to-staking)

## How votes and block rewards work

The Polkadot SDK’s sequential Phragmén algorithm elects validators from their self-bonds and nominations. Each elected validator gets one vote. Three of four can finalize when their signatures meet the fixed signing-stake minimum. The mainnet preparation procedure sets that minimum to three minimum self-bonds. A large nominator can influence elections and reward shares, but adding stake to an elected validator gives its vote the same weight as before. [Election code](../substrate/election/src/lib.rs)

A staking block pays its subsidy and fees according to the eligible signatures for its finalized parent. Paying the preceding signatures lets every node calculate the same balances while executing the block. The signing seats and their nominators share the reward according to their elected backing. A validator that stops signing and its backers stop earning once its last eligible signature is paid. The other signing seats receive the reward. Downtime does not slash a nominator’s principal. [Reward accounting](../substrate/runtime/src/sdk/participation.rs)

Chain-staking earnings credit the recipient’s free SILT by default. For example, if you nominate 100 SILT and earn 10, you have 100 nominated and 10 free before fees. You can nominate the 10 in a separate transaction. Mainnet does not currently compound SILT automatically. An optional purchase plan can reserve a share of future rewards for alpha buys. [Reward distribution](../substrate/runtime/src/reward_buy.rs)

A nominator’s unstaked SILT becomes spendable in the transaction that unstakes it. The transaction still needs a block and a fee. Rewards use the backing recorded when the committee was elected. A nominator who unstakes during that committee’s term can still receive payments for its eligible signatures. The next election uses the updated stake. A validator can remove its self-bond when the network’s funded successor and handoff checks allow the exit. Unstaking alpha returns that subnet token directly to the holder’s free balance. A trade is needed only to convert it to another currency. [Staking commands](siltcli.md)

## Issuance, burns and subnet alpha

**Issued supply** counts all SILT minted so far. **Existing supply** subtracts all burns, and includes spendable SILT, bonds and funds reserved for orders. Burning SILT never postpones its halvings. A fee transfers existing SILT. It does not increase supply.

Registering a subnet permanently burns SILT. The price starts at 1 SILT and can fall back to that floor. When a registration costs 4 SILT, for example, the next quote starts at 8. Over the next 9,600 blocks it falls by 4 SILT, then continues falling at the same rate toward the floor. A new registration resets the decay using its actual burn. [Registration pricing](../substrate/runtime/src/subnets.rs)

Each subnet’s alpha begins at zero, has nine decimals, and follows its own 21-million ceiling and halving schedule from registration. A task subnet can issue an allowance on accepted work. A scoring subnet can accumulate allowances over an epoch. An empty or expired allowance can result in less issuance. Owners choose how alpha is divided among miners, validators and the owner. A validator’s stakers can earn a share of its dividends. Trading takes place in each alpha token’s funded order book against SILT. [Subnet rewards](subnet-guide.md) · [Alpha Market](alpha-markets.md)
