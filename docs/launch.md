# How a Silt network launches

A Silt network starts with a shared first block and zero SILT. Miners earn the first coins. Once enough stake is bonded, the chain elects validators. They confirm the last mining block and secure the next block through nominated proof of stake (NPoS). Accounts, balances and transaction history carry across the switch.

During proof-of-work mining, participants can earn SILT, bond it or nominate a validator. **Subnet registration opens after the first NPoS block is finalized.** From then on, anyone can register a subnet by paying the registration burn. Each registered subnet gets its own alpha/SILT order book. [Starting a subnet](subnet-guide.md)

**Block 400,000 is the earliest end of proof of work (PoW) on the mainnet candidate.** The countdown starts when the chain elects at least four validators with enough SILT backing them. With only three eligible candidates, mining continues even past block 400,000.

The earliest qualifying election is at block 371,200. Miners then produce another 28,800 blocks while validators begin signing checkpoints. If the fourth operator joins later, their node can sync while they prepare their bond. The countdown begins at the block where the election qualifies. For example, if that happens at **410,000**, mining ends at **438,800**. Once validators certify that block, **438,801** is the first NPoS block.

On v28 and v29, three of four elected validators can keep finalizing blocks if their signatures represent **strictly more than two-thirds of all elected backing** and meet the network’s minimum signing stake. With four equally backed validators, the other three represent 75%. If they fall short of either stake requirement, finality waits for enough signing stake to return.

On a five-node v28 localnet, one validator held exactly one-third of the elected backing. When that operator stopped, the other three held at finalized block 49. When it returned, all five nodes agreed through block 55. Each of the six new blocks paid 0.25 SILT once. [One-third outage and recovery receipt](../substrate/localnet/verified-sdk-v28-exact-third-recovery.json)

The **v30 localnet candidate** gives each elected chain validator one checkpoint vote. SILT backing still helps decide who is elected and how signing rewards are shared. In a four-seat committee, a validator with half the backing has one of the four votes. The other three can finalize when they sign and meet the minimum signing stake. Two of the four cannot finalize. If an election seats only three validators, all three signatures are needed. This rule counts elected keys. Running several keys on the same machine still makes those seats vulnerable to the same outage. [Election and signing rules](tokenomics.md#mainnet-candidate)

In two localnet runs, three nominators gave one validator 78.57% of the elected backing. The validator went offline at block 50 in both runs. The v29 chain stayed at 50 until it returned. The other three v30 validators finalized through block 68, including an election at 64. All five nodes agreed through block 74 after it returned. Every nominator kept their full stake. [Stake-weighted run](../substrate/localnet/verified-sdk-v29-concentrated-outage.json) · [Equal-vote run](../substrate/localnet/verified-sdk-v30-equal-votes.json) · [Run the comparison](../packages/silt-testnet/SDK-OPERATORS.md#test-a-popular-validator-going-offline)

A public mainnet release still needs a genesis hash, stake requirements, mining parameters and join information. [SILT tokenomics and handoff parameters](tokenomics.md)

## What a node does

A **node** is a running copy of the Silt software. It connects to other nodes, checks their blocks and keeps its own record of the chain.

| Role | What it does |
| --- | --- |
| Full node or observer | Checks and relays blocks. It can also answer wallet queries and relay signed transactions. |
| Bootnode | Gives new nodes a known address to dial so they can discover peers. |
| Miner | Searches for a valid proof of work and names the address that will receive the block reward. |
| Chain validator | Produces blocks and signs checkpoints when elected. A checkpoint finalizes a block and its history. Nodes require later blocks to extend that history. |
| Wallet user or nominator | Uses a wallet to send transactions or back a candidate with SILT. A nominator's wallet can be offline while the elected validator signs. |

For example, a new operator starts a full node and connects it to a published bootnode. It discovers peers, downloads blocks and checks the history for itself. Once nodes are connected, they can exchange new blocks directly. A second reachable bootnode gives newcomers another way to join. [How bootnodes work in the Polkadot SDK](https://docs.polkadot.com/infrastructure/running-a-node/setup-bootnode/)

A wallet connects to a node to read balances and send signed transactions. Most users can participate this way without running a node themselves.

One operator can provide a bootnode, mine, and later run an elected validator. Subnet validators have a separate job grading subnet work for alpha. [Subnet roles](subnet-guide.md)

## From genesis to the first staking block

1. **Announce the network.** Before mining opens, release the node software, mining start time, raw chain specification, its checksum, the expected genesis hash and reachable bootnode addresses. The specification contains the initial rules. The genesis hash identifies the resulting block zero. Every operator starts from this specification with an empty mainnet database. Testnet balances and validators belong to their own chain.
2. **Start mining.** At least one miner must produce blocks. Others can join with the same specification, sync from a peer and mine to their own addresses. A sole miner earns all mining rewards until another miner wins a block. Publishing the start in advance gives others the opportunity to mine from day one.
3. **Fund the first election.** A candidate locks some of its own matured SILT as a bond. A nominator can add backing without running a signing node. At or after the earliest election height, the runtime uses stake to elect candidates and checks the resulting signer count and backing. If funding is insufficient, mining continues and a later change in stake can qualify the election. The bond establishes eligibility. Staking rewards begin after the handoff.
4. **Agree on the mining history.** With the current node, each operator independently checks the first funded election and compares its height, block hash and elected backing over an authenticated channel. Operators configure that agreed height and hash as the **election anchor**. Two groups of miners can see different valid elections before the first checkpoint. Operators who see different hashes reconcile their histories before enabling finality. The anchor identifies the agreed history. Stake determines who is elected on it.
5. **Certify the handoff.** Elected validators begin signing checkpoints while miners still produce blocks. A snapshot of stake determines the committee for the final mining checkpoint. Once it certifies the last mined block, the next block requires an NPoS certificate and earns the staking subsidy. [Operator procedure](../packages/silt-testnet/SDK-OPERATORS.md)

## Rehearsal and invitation testnet examples

The **invitation testnet preview** has four seats. A candidate must bond at least 0.15 SILT. The first election needs at least three elected candidates with at least 0.45 SILT of combined backing. A valid checkpoint then requires three distinct elected signers, at least 0.45 SILT of their backing, and **strictly more than two-thirds** of all elected backing. With four equal bonds, three can sign when the fourth is offline. With exactly three elected candidates, all three must sign.

If the election is funded at block 26,400, the successor snapshot is at 27,600, mining ends at 28,800 and the first staking block is 28,801. At the target rate, the mining window is about one day. An election funded 100 blocks later shifts each subsequent milestone by 100 blocks. The mainnet candidate has a separate schedule and a four-validator founding requirement. [Invitation profile](../packages/silt-testnet/INVITATION-PILOT.md) · [Issuance across the switch](tokenomics.md)

In a separate five-node test of the four-validator launch rule, mining continued past the short profile’s nominal cutoff with only three funded candidates. The fourth qualified the election at block 35. Mining ended at block 47 and staking began at block 48. One signer then went offline. The three remaining validators and an observer agreed on finalized block 66. [Localnet results](../substrate/localnet/verified-sdk-v28-launch-quorum.json) · [Run the same test](../packages/silt-testnet/SDK-OPERATORS.md#rehearse-the-mainnet-handoff-rules)

## Availability as operators join

**During mining**, the network can begin with one operator. If the only miner goes offline, block production and issuance pause. The miner can resume from its saved chain database. Another connected miner can keep producing blocks during the outage. An observer can preserve a copy of the history.

**At the handoff**, a qualifying election fixes the final mining height. If too few validators are online to certify that block, mining stops at the cutoff and the chain waits there for the required signatures. Four validators running on one machine can all go offline together.

**During staking**, the equal-vote candidates from v30 onward require more than two-thirds of elected seats to sign. Each seat gets one vote. Each signing validator and its nominators earn SILT in proportion to their elected backing. Earlier profiles count signing stake toward finality. Observers can help others sync. New candidates can sign once elected. A node joining at this stage needs the network's authenticated election anchor as well as its specification and a reachable peer. Wallets use a node's RPC endpoint to read balances and submit signed transactions. Public wallet access can use HTTPS on a separate observer so validator RPC stays private. [Joining from separate machines](../packages/silt-testnet/SEPARATE-HOSTS.md)

**Three seconds is a target.** Bittensor schedules 12-second Aura slots. Finney blocks 9,640,558 and 9,640,559 were 24 seconds apart, with one empty slot between them. For Silt we propose three-second proposal slots during NPoS. When a slot is missed, the next opportunity uses the next slot, and only an actual block earns a reward. A shared slot schedule still requires implementation and multi-host testing. Validators that have already locked a block must be able to finish certifying it even after its slot passes. [Bittensor runtime constant](https://guides.learnbittensor.org/subtensor-api/constants#aura) · [Finney parent](https://taostats.io/block/9640558/extrinsics) · [Finney child](https://taostats.io/block/9640559/extrinsics)

During mining, the next block arrives when someone finds a valid proof of work. During staking, a block becomes final when enough elected validators have signed it. If too few are reachable, the chain waits. A wallet reports finality when its node receives and checks the proof.

The v31 validator starts a three-second timer when it first sees the next staking height. After that wait, the leader proposes the block and collects votes. An experimental node counted time spent on the previous block toward the next interval. The previous block still had to be final and the new block still needed its own signatures.

| Four validators on local Docker | Average time between finalized blocks on v31 | Average with the experimental timer |
| --- | ---: | ---: |
| No added delay | 3.39 seconds | 3.06 seconds |
| 40 ms of added outgoing delay per validator | 3.84 seconds | 3.06 seconds |

Each average covers 24 consecutive intervals. All five nodes agreed at the end of each sample. The experimental node paid the scheduled reward at every sampled height. Network loss, busy blocks and independent machines can produce different results. [Current node measurements](../substrate/localnet/verified-sdk-v31-best-finality.json) · [Experimental measurements](../substrate/localnet/cadence_rehearsal/verified-v31-pacer.json) · [Reproduce the experiment](../substrate/localnet/cadence_rehearsal/README.md) · [Four- and seven-seat timing](../packages/silt-testnet/TRANSPORT-SECURITY.md#measure-finalized-block-times)

Earlier v30 runs provide reference timings at two committee sizes. [Four-seat sample](../substrate/localnet/verified-sdk-v30-four-seat-timing.json) · [Seven-seat sample](../substrate/localnet/verified-sdk-v30-seven-seat-timing.json)

## Publishing and approving upgrades

The Silt GitHub organization is a place to publish the source, signed release tag, reproducible build instructions, runtime Wasm, its hash and the migration rehearsal. Anyone can use these to review the proposed change. Nodes recognize the upgrade authorization encoded in their existing runtime. A change to GitHub organization membership has no effect on those permissions. Existing compatible nodes execute an approved runtime upgrade from the chain itself. A release that changes the networking software or requires new host functions also needs operators to install a compatible node binary before activation.

**For a chain launched with release stewards**, genesis names three ML-DSA accounts. Once NPoS is running, two current stewards can sign a proposal committing to the chain, current roster generation, current and successor runtime versions, exact Wasm hash and earliest activation block. Publish the source and Wasm before collecting approvals so people can review them. The production-policy runtime requires at least 57,600 produced blocks of notice from inclusion, about 48 hours at three seconds per block. After the delay, anyone can deliver the approved bytes. The same threshold and notice apply to replacing stewards. Each incoming signer must prove control of their own key for that specific proposal. Two current stewards can cancel a pending proposal before activation. [Offline signing and rotation guide](../substrate/clients/RELEASE-STEWARDS.md)

The power to approve code extends to future balances, issuance and governance. A solo founder can initially hold three separately stored offline keys. Losing one leaves two keys for recovery, while one stolen key alone cannot authorize a change. Losing access to two seats would leave the chain running its current rules and prevent the remaining steward from replacing them. The founder still controls releases until independent people take custody of seats. To hand over two seats, the new stewards each generate a fresh key. After the required approvals, acceptances and notice, the chain replaces both seats together. Only public identities and signed approvals need to change hands. Before publishing genesis, verify the addresses of the three initial keys and confirm each can sign after restoring its own backup.

Choose the authorization model when preparing the chain specification. The steward-enabled runtime is an opt-in release. Earlier localnets used a one-use successor commitment. A GitHub update or an upgrade to code with optional steward support cannot appoint signers retroactively on an existing chain that has no such authority configured. [How Subtensor approves upgrades](../substrate/localnet/SUBTENSOR_UPGRADE_AUTHORITY.md) · [One-use upgrade procedure](../substrate/localnet/LIVE_RUNTIME_UPGRADE.md)

## Keeping history locally

A synchronized node validates the next block using the current chain state, including balances, open orders, stake and the runtime. A pruning node can discard old block bodies and historical versions of that state. A position created in an old block stays in current state as long as it is outstanding. Historical balance queries and rebuilding a node from an empty database have different requirements. Silt’s tested full sync replays blocks from peers that still have the history. Keep a reachable archive if new nodes must be able to replay from genesis. An authenticated snapshot bootstrap would need its own implementation and verification.

The personal localnet keeps archive history by default. In the bounded-history rehearsal an observer with 256-block retention reopened from disk with networking disabled. Its local market query reported 1,023 bids and 1,023 asks at finalized block 470. The same database had discarded block 40’s body and state. A validator must also keep its key, election anchor and durable signing journal across restarts. The handoff needs a retention window long enough to cover its election snapshot. [Offline restart receipt](../substrate/localnet/verified-sdk-v24-pruned-restart.json) · [Operator retention settings](../packages/silt-testnet/SDK-OPERATORS.md) · [Disk growth measurements](../substrate/localnet/MARKET_DISK.md)

## Launch readiness

A single-host rehearsal demonstrated a split during mining, reconnection to one finalized history and a single reward at the first staking block. Before mainnet, publish the founding authority and genesis, verify recovery of the production signing keys, measure each proposed migration against the chain it will upgrade, and repeat the handoff and recovery on independent hosts using the published release and election anchor. [Live upgrade procedure](../substrate/localnet/LIVE_RUNTIME_UPGRADE.md) · [Stake migration rehearsal](../substrate/localnet/STAKE_LAYOUT_UPGRADE.md) · [Audit and readiness](review.md)

For a local rehearsal, the personal node and the four-validator network each have stop and resume commands that preserve their data. Back up a stopped validator's database, signing key and vote journal together. Restore only one live signer per key. [Personal node commands](../packages/silt-testnet/PERSONAL-LOCALNET.md) · [Four-validator practice network](../packages/silt-testnet/PRIVATE-NETWORK.md) · [Mining and staking with siltcli](siltcli.md)
