# SILT tokenomics

SILT is the native currency used to secure the Silt chain. Genesis starts with zero SILT. The first supply enters circulation through proof-of-work (PoW) mining. Once an elected set of validators can take responsibility for the chain, the same block reward goes to participants securing it through nominated proof of stake (NPoS). Subnets reward their contributors in their own alpha tokens.

**Mainnet launch parameters are pending.** The node implements the handoff. A mainnet chain specification will set its earliest election height, mining window, validator count and stake thresholds.

## Issuance per block

| Property | SILT |
| --- | --- |
| Smallest unit | 1 grain = 0.000000001 SILT |
| Initial subsidy | 0.25 SILT per produced block, starting at block 1 |
| Target block interval | 3 seconds in both phases, averaging 28,800 blocks and 7,200 new SILT per day in the first era at target |
| Halving interval | Every 42,000,000 produced blocks, about 4 years at target |
| Lifetime ceiling | 21,000,000 SILT |
| Scheduled lifetime issuance | 20,999,999.454 SILT if all paying heights are reached |

Block 42,000,000 still earns 0.25 SILT. Block 42,000,001 earns 0.125. Each halving rounds the subsidy down to a whole number of grains. There are 28 paying eras, which explains the 0.546 SILT difference between the ceiling and scheduled issuance. A pause in block production pauses issuance. Mining and staking use the same height counter. A halving occurs when the chain reaches its scheduled height. [Subsidy and cumulative issuance](../substrate/runtime/src/lib.rs)

## What triggers the switch

1. **Miners distribute SILT.** A miner names a receiving account and earns the subsidy and included transaction fees. Its payout becomes spendable after the maturity period set at genesis. Holders can then lock some SILT as a validator's own bond or nominate a candidate with their SILT. Nominators keep ownership of their stake.
2. **The first funded election sets the handoff heights.** At the configured earliest election block, the runtime elects candidates using their bonds and nominated backing. The elected set must meet both the minimum number of signing keys and the minimum total backing. If it falls short, mining continues. A subsequent bond or nomination can trigger a qualifying election. The mining window ends a configured number of blocks after that first funded election.
3. **Validators begin signing while miners still produce blocks.** Operators compare their independently observed first-election block height and hash and configure that shared checkpoint. This identifies the mining history on which the voters were elected. Their first checkpoint vote concerns the block two heights after the election. At a later snapshot the chain selects the committee for the handoff. If the successor election falls below the funding requirements, the existing funded set carries forward.
4. **The terminal mining block receives the last PoW subsidy.** A certificate requires the configured minimum number of distinct elected signers, the configured minimum signing stake, and **strictly more than two-thirds** of total elected backing. Once the terminal mining block is certified, its child is the first NPoS block. Without a quorum, the chain can reach its final mining height and wait there. Mining cannot extend that branch past the cutoff.

The first NPoS block pays the validators whose signatures are verified for the terminal mining checkpoint and the nominators backing them. The miner keeps the reward for the preceding block. Each produced height has exactly one subsidy. Subsequent staking blocks also distribute their subsidy and included fees according to the verified signatures for the parent block. [NPoS election](../substrate/election/src/lib.rs) · [Checkpoint sequence](../substrate/sdk-node/src/consensus.rs) · [Signing rewards](../substrate/runtime/src/sdk/participation.rs)

## Worked transition heights

| Milestone | Four-validator rehearsal | Invitation preview |
| --- | ---: | ---: |
| Earliest funded election | 20 | 26,400 |
| First checkpoint vote | 22 | 26,402 |
| Successor committee snapshot | 24 | 27,600 |
| Last PoW block | 32 | 28,800 |
| First NPoS block | 33 | 28,801 |
| SILT issued by mining through that cutoff | 8 | 7,200 |

These heights assume funding arrives at the earliest election. Both profiles allow four seats, require at least three elected signing keys, set a 0.15 SILT minimum self-bond per candidate and require at least 0.45 SILT of signing stake. With four equal 0.15 SILT bonds, three signatures represent 75% of the backing and can finalize a block. With exactly three elected validators, all three must sign. Unequal backing can change which combinations qualify.

In the invitation preview the last mining block is **2,400 blocks after the actual funded election**. If that election occurs at 27,000 instead of 26,400, the last PoW block becomes 29,400 and the first NPoS block becomes 29,401. The 28,800 figure describes the earliest case, roughly one day at target. The short profile has been exercised on a partitioned local network. The day-long profile is a configuration example. [Rehearsal parameters](../packages/silt-testnet/sdk-testnet-spec.json) · [Invitation parameters](../packages/silt-testnet/sdk-invite-preview.json) · [Handoff results](../substrate/localnet/verified-sdk-v20-dec02-audit.json)

An earlier JavaScript reference model used 400,000 mining blocks, an earliest staking block of 400,001, a 10 SILT self-bond and readiness thresholds of four keys and 25,000 SILT of backing. At the initial rate, those mining blocks represent 100,000 SILT and about 13.9 days at target. The native node uses the height and election rules above. Mainnet launch parameters will come from its own chain specification. [Historical reference defaults](../src/chain.mjs) · [Network launch guide](launch.md)

## Issued supply, existing supply and alpha

**Issued supply** counts every SILT the chain has minted. **Existing supply** is issued supply less all SILT burned. It includes coins held in wallets, bonded stake and funds reserved for orders. Fees transfer existing SILT to reward recipients. They do not create new SILT.

Registering a subnet burns SILT. The opening price and permanent floor are 1 SILT. Immediately after registration the next price is twice the amount just paid. Over the next 9,600 blocks it falls by one previous registration price, continuing at that rate down to the floor if there are no intervening registrations. A new registration resets the calculation using its actual burn. A burn removes existing coins permanently and leaves future subsidies and halving heights intact. [Registration pricing](../substrate/runtime/src/subnets.rs)

Each subnet's alpha starts at zero, has nine decimals and its own 21-million ceiling. Its allowance follows the same curve measured from that subnet's registration. A task subnet can issue an allowance when work is accepted. An epoch subnet can accumulate allowances over a scoring period and distribute them under its reward rules. Empty epochs can expire without issuance. Alpha changes hands in the Alpha Market, where each subnet token has its own trading pair against SILT. Orders are funded by participants. [Subnet rewards](subnet-guide.md) · [Alpha market](alpha-markets.md)
