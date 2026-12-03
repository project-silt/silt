# SILT tokenomics

SILT is the native currency used to secure the Silt chain. Genesis starts with zero SILT. The first supply enters circulation through proof-of-work (PoW) mining. Once an elected set of validators can take responsibility for the chain, the same block reward goes to participants securing it through nominated proof of stake (NPoS). Subnets reward their contributors in their own alpha tokens.

**The earliest final mining block for the mainnet candidate is 400,000.** By then, miners will have earned 100,000 newly issued SILT over about 13 days and 21 hours at the three-second target. A later handoff means miners earn additional block rewards. The countdown begins when a funded election yields at least four validators. The start time, mining difficulty, maturity and stake requirements still need a public genesis release. [Mainnet candidate parameters](../substrate/sdk-node/chain-specs/mainnet-candidate.json)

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

## How votes and block rewards work

**On v29, voting power followed elected SILT backing. On a fresh v32 chain, each elected validator has one vote.** With four elected seats, three validators signing the same checkpoint can finalize it. Two cannot. A validator can have most of the elected stake and still cast only one vote. Stake influences who gets elected and how the signing validators and their nominators share SILT rewards.

In a fresh v32 four-validator localnet, one validator had 1.65 of the 2.10 SILT backing the committee. At block 50 all four signed. Of the 0.25 SILT reward, that validator earned 0.017857143 SILT for its own 0.15 SILT bond. Its three nominators received another 0.178571428 SILT between them. Together they earned 78.57% of the reward and the validator cast one of the four votes. When it went offline, the other three continued finalizing and received the whole reward. [Reward accounting](../substrate/runtime/src/sdk/participation.rs) · [v32 reward and outage test](../substrate/localnet/verified-sdk-v32-stake-rewards.json)

## What triggers the switch

1. **Miners distribute SILT.** A miner names a receiving account and earns the subsidy and included transaction fees. Its payout becomes spendable after the maturity period set at genesis. Holders can then lock some SILT as a validator's own bond or nominate a candidate with their SILT. Nominators keep ownership of their stake.
2. **The first funded election sets the handoff heights.** At the configured earliest election block, the runtime elects candidates using their bonds and nominated backing. The elected set must meet the founding validator count and the minimum total backing. If the election falls short on either count, mining continues. A later bond or nomination can trigger a qualifying election. The mining window ends a configured number of blocks after that first funded election.
3. **Validators begin signing while miners still produce blocks.** Operators compare their independently observed first-election block height and hash and configure that shared checkpoint. This identifies the mining history on which the voters were elected. Their first checkpoint vote concerns the block two heights after the election. At a later snapshot the chain selects the committee for the handoff. If the successor election falls below the funding requirements, the existing funded set carries forward.
4. **The terminal mining block receives the last PoW subsidy.** A certificate requires the configured minimum number of distinct elected signers, the configured minimum signing stake, and **strictly more than two-thirds of the elected seats** on v32. Once the terminal mining block is certified, its child is the first NPoS block. Without a quorum, the chain can reach its final mining height and wait there. Mining cannot extend that branch past the cutoff.

The first NPoS block pays the validators whose signatures are verified for the terminal mining checkpoint and the nominators backing them. The miner keeps the reward for the preceding block. Each produced height has exactly one subsidy. Subsequent staking blocks also distribute their subsidy and included fees according to the verified signatures for the parent block. [NPoS election](../substrate/election/src/lib.rs) · [Checkpoint sequence](../substrate/sdk-node/src/consensus.rs) · [Signing rewards](../substrate/runtime/src/sdk/participation.rs)

## Mainnet candidate

The mainnet candidate starts the countdown when at least four validators are elected with the required backing. The node’s connection time has no effect on the cutoff. The **last PoW block is the height of the first qualifying election plus 28,800 blocks**. At the midpoint of that window, the chain checks the successor committee. When the elected signers certify the last PoW block, its child is the first NPoS block.

| First qualifying election | Last PoW block | First NPoS block | SILT issued through mining |
| --- | ---: | ---: | ---: |
| 371,200 (earliest) | 400,000 | 400,001 | 100,000 |
| 410,000 (fourth validator elected later) | 438,800 | 438,801 | 109,700 |

If block 400,000 arrives before any election has qualified, miners keep earning SILT and the countdown has yet to start. The fourth candidate must qualify for election and the elected set must meet the backing requirement to start the countdown.

The v32 checkpoint also checks a fixed minimum amount of signing stake. For committees of four or more, a new chain configuration must let the minimum required signers cover that floor with their own minimum bonds. In the four-seat rehearsal the floor was 0.45 SILT and each validator bonded at least 0.15 SILT. Any three elected validators could meet it even if every nominator backed the fourth. These are practice amounts. Final mainnet amounts belong in the published genesis. Earlier v28 and v29 chains required signers to control more than two-thirds of the elected *stake*. [Checkpoint code](../substrate/consensus/src/checkpoint.rs) · [Genesis check](../substrate/runtime/src/sdk/participation.rs)

## Getting staked SILT back

On v32, a nominator can return SILT to their spendable balance in the transaction that unstakes it. The transaction still needs a fee and a block. During mining that block is provisional. After NPoS takes over, wait for the block to finalize before treating it as settled.

Validators secure the next committee with their own bonds. An accepted self-bond exit also pays out in the same transaction. If that bond is still needed for the agreed mining handoff or for a sufficiently funded successor, the validator keeps the bond and can try again once the network is ready. The current committee finishes the checkpoints it was elected to sign. A holder can see a final signing reward from that election after the principal is already spendable. During a fallback that uses only validator self-bonds, nominations can be idle until the next eligible election.

On v28, a native SILT exit requires at least 32 produced blocks before collection. An upgrade to v29 on an existing network needs enough eligible validator self-bonds before instant exits activate. Subnet alpha uses a separate mechanism. Unstaking alpha moves the subnet token directly into its holder’s free balance. [CLI guide](siltcli.md#nominate-and-withdraw-silt) · [Worked alpha example](bittensor-pilot.md#what-the-participants-earned)

A five-node upgrade rehearsal installed v29 at block 55. Only two validators still had sufficient self-bonds, so the old committee continued signing. After a third validator restored its bond, instant exits opened at block 80. A holder collected an earlier 0.4 SILT request at block 81 and unstaked the remaining 0.2 SILT at block 82. All five nodes agreed through block 84. [Upgrade and balance receipt](../substrate/localnet/verified-sdk-v28-v29-instant-exit-upgrade.json)

## Worked testnet transition heights

| Milestone | Short four-validator rehearsal | Historical invitation preview (v20) |
| --- | ---: | ---: |
| Earliest funded election | 20 | 26,400 |
| First checkpoint vote | 22 | 26,402 |
| Successor committee snapshot | 24 | 27,600 |
| Last PoW block | 32 | 28,800 |
| First NPoS block | 33 | 28,801 |
| SILT issued by mining through that cutoff | 8 | 7,200 |

These heights assume funding arrives at the earliest election. Both profiles allow four seats, require at least three elected signing keys, set a 0.15 SILT minimum self-bond per candidate and require at least 0.45 SILT of signing stake. The fresh v32 five-node launcher requires four elected validators to start the handoff. Once elected, any three of the four can finalize. The historical invitation preview could start with three. On that stake-weighted profile, uneven backing could prevent three out of four from finalizing.

In the invitation preview the last mining block is **2,400 blocks after the actual funded election**. If that election occurs at 27,000 instead of 26,400, the last PoW block becomes 29,400 and the first NPoS block becomes 29,401. The 28,800 figure describes the earliest case, roughly one day at target. The short profile has been exercised on a partitioned local network. The day-long profile is a configuration example. [Rehearsal parameters](../packages/silt-testnet/sdk-testnet-spec.json) · [Invitation parameters](../packages/silt-testnet/sdk-invite-preview.json) · [Handoff results](../substrate/localnet/verified-sdk-v20-dec02-audit.json)

An earlier JavaScript reference model used 400,000 mining blocks, an earliest staking block of 400,001, a 10 SILT self-bond and readiness thresholds of four keys and 25,000 SILT of backing. At the initial rate, those mining blocks represent 100,000 SILT and about 13.9 days at target. The native node uses the height and election rules above. The mainnet candidate fixes the earliest cutoff by block height and extends mining when the founding election is late. [Historical reference defaults](../src/chain.mjs) · [Network launch guide](launch.md)

## Issued supply, existing supply and alpha

**Issued supply** counts every SILT the chain has minted. **Existing supply** is issued supply less all SILT burned. It includes coins held in wallets, bonded stake and funds reserved for orders. Fees transfer existing SILT to reward recipients. They do not create new SILT.

Registering a subnet burns SILT. The opening price and permanent floor are 1 SILT. Immediately after registration the next price is twice the amount just paid. Over the next 9,600 blocks it falls by one previous registration price, continuing at that rate down to the floor if there are no intervening registrations. A new registration resets the calculation using its actual burn. A burn removes existing coins permanently and leaves future subsidies and halving heights intact. [Registration pricing](../substrate/runtime/src/subnets.rs)

Each subnet's alpha starts at zero, has nine decimals and its own 21-million ceiling. Its allowance follows the same curve measured from that subnet's registration. A task subnet can issue an allowance when work is accepted. An epoch subnet can accumulate allowances over a scoring period and distribute them under its reward rules. Empty epochs can expire without issuance. Alpha changes hands in the Alpha Market, where each subnet token has its own trading pair against SILT. Orders are funded by participants. [Subnet rewards](subnet-guide.md) · [Alpha market](alpha-markets.md)
