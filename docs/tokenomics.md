# SILT tokenomics

SILT pays the people who secure the shared chain. Mainnet began with proof-of-work mining. Under the planned upgrade, mining ends permanently after block 400,000. Under the proposed Silt Consensus Protocol, validators would use the Stellar Consensus Protocol (SCP) to agree on each block. Silt’s reward rules would determine who earns that block’s SILT subsidy. The signed founding release still contains the earlier nominated proof-of-stake (NPoS) handoff. The fixed cutoff and new reward rules require a compatible node and network upgrade.

## Issuance per block

| Rule | SILT |
| --- | --- |
| Smallest unit | One grain, or 0.000000001 SILT |
| Initial subsidy | 0.25 SILT per produced block, beginning at height 1 |
| Halving interval | 42,000,000 produced blocks, about four years at the target pace |
| Lifetime ceiling | 21,000,000 SILT |
| Total scheduled issuance | 20,999,999.454 SILT across all paying heights |

Block 42,000,000 earns 0.25 SILT and block 42,000,001 earns 0.125. Each halving rounds the subsidy down to a whole grain. That produces 28 paying eras and accounts for the 0.546 SILT difference between scheduled issuance and the ceiling. Mining and the planned SCP phase use the same height counter. [Subsidy arithmetic](../substrate/runtime/src/lib.rs)

## Mining and block times

Each miner’s CPU tries SHA-384 hashes until one meets the current difficulty. A node runs one mining thread. Faster hardware makes more attempts and has a higher chance of winning. One person can also mine to several different payout addresses. The proposer of an accepted mining block receives its subsidy and included transaction fees. On mainnet a mining reward becomes spendable after 100 additional blocks. Before the first checkpoint, a competing mining history can replace a provisional balance. [First mainnet reward and unlock height](https://siltapp.io/#explorer/1)

PoW targets a three-second average. The first recalculation affects block 19. Every 16 blocks thereafter, the runtime compares 16 observed intervals with a 48-second target. One adjustment can raise or lower difficulty by up to a factor of four, within integer limits. If every miner stops, observers can still serve existing blocks. New blocks and subsidies resume when someone mines the next block.

Three seconds per block is also the design target for SCP. At that pace, 28,800 produced blocks distribute 7,200 SILT in the first era. A pause in block production also pauses issuance. [Mining and handoff guide](launch.md)

## What triggers the switch

**Block 400,000 is the last mined block. Block 400,001 must use SCP.** Under the plan, miners earn 100,000 SILT across the 400,000 mining blocks. The cutoff applies however many validators have joined. If nobody can finalize the next block, the chain waits at 400,000. Mining ends permanently.

In SCP, each validator chooses which other validators it relies on and how many must agree. A **quorum** is a group large enough to satisfy the trust requirements of every member of that group. A network can start with one validator configured to trust its own signature. If it goes offline, the chain pauses. With several validators, the chain can keep going without the founder if the remaining validators form a quorum. To avoid conflicting histories, different quorums need to overlap in validators that follow the protocol. The initial trust configuration and the procedure for changing it are still being designed. [Stellar’s consensus protocol](https://developers.stellar.org/docs/learn/fundamentals/stellar-consensus-protocol)

## How votes and block rewards work

Anyone would be able to register a reward account by bonding **10 SILT permanently**, then run a node using that account. Each account can register once. An account qualifies for a block when the network verifies its timely participation in that block. A missed block earns zero for that account. When it participates again, it can earn again using the same bond. Simply holding SILT or nominating someone else earns no share.

Eligible accounts divide the **entire block subsidy equally**. In the first era, one eligible account earns 0.25 SILT. Ten earn 0.025 SILT each. Splits use whole grains and distribute any rounding remainder. The production rules for proving timely participation and handling a block with no qualifying receipts still need to be specified.

One operator can register multiple accounts, even on one machine. A hundred registrations require 1,000 SILT in permanent bonds. They can earn a hundred shares if each account qualifies for that block. A receipt identifies a participating key. It cannot tell who owns the key or which machine ran it. Consensus influence depends on whom other validators trust. Buying more reward accounts does not automatically give their owner more say over which blocks finalize.

The founding release uses a different system. Its bond and nomination calls enter a stake-based election. Its existing CLI cannot register a permanent SCP bond. How existing bonds and nominations will be treated at migration remains open. [Founding-release operator procedure](launch.md#bond-compare-the-election-and-switch-to-staking) · [Released CLI](siltcli.md)

## Issuance, burns and subnet alpha

**Issued supply** counts all SILT minted so far. **Existing supply** subtracts all burns, and includes spendable SILT, bonds and funds reserved for orders. Burning SILT never postpones its halvings. A fee transfers existing SILT. It does not increase supply.

Registering a subnet permanently burns SILT. The price starts at 1 SILT and can fall back to that floor. When a registration costs 4 SILT, for example, the next quote starts at 8. Over the next 9,600 blocks it falls by 4 SILT, then continues falling at the same rate toward the floor. A new registration resets the decay using its actual burn. [Registration pricing](../substrate/runtime/src/subnets.rs)

Each subnet’s alpha begins at zero, has nine decimals, and follows its own 21-million ceiling and halving schedule from registration. A task subnet can issue an allowance on accepted work. A scoring subnet can accumulate allowances over an epoch. An empty or expired allowance can result in less issuance. Owners choose how alpha is divided among miners, validators and the owner. A validator’s stakers can earn a share of its dividends. Trading takes place in each alpha token’s funded order book against SILT. [Subnet rewards](subnet-guide.md) · [Alpha Market](alpha-markets.md)
