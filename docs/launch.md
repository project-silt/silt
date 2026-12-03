# How a Silt network launches

A Silt network starts with a shared first block and zero SILT. Miners earn the first coins. Once enough stake is bonded, the chain elects validators. They confirm the last mining block and secure the next block through nominated proof of stake (NPoS). Accounts, balances and transaction history carry across the switch.

During proof-of-work mining, participants can earn SILT, bond it or nominate a validator. **Subnet registration opens after the first NPoS block is finalized.** From then on, anyone can register a subnet by paying the registration burn. Each registered subnet gets its own alpha/SILT order book. [Starting a subnet](subnet-guide.md)

**Block 400,000 is the earliest end of proof of work (PoW) on the mainnet candidate.** The countdown starts when the chain elects at least four validators with enough SILT backing them. With only three eligible candidates, mining continues even past block 400,000.

The earliest qualifying election is at block 371,200. Miners then produce another 28,800 blocks while validators begin signing checkpoints. If the fourth operator joins later, their node can sync while they prepare their bond. The countdown begins at the block where the election qualifies. For example, if that happens at **410,000**, mining ends at **438,800**. Once validators certify that block, **438,801** is the first NPoS block.

**On a fresh v32 network with four elected validators, three can finalize a block.** Each elected validator has one vote, regardless of how much SILT people have nominated to it. The three signers must also meet an absolute minimum amount of backing. The four-seat configuration requires that three minimum validator bonds already cover it. If the biggest validator goes offline, the other three can keep the chain moving. With only two online, the chain waits.

On historical v28 and v29 networks, votes were weighted by backing. In a v29 rehearsal a validator with 78.57% of the backing went offline and finality stopped. The same distribution on an equal-vote chain lets the other three keep signing. On v32 the other three finalized through block 68 while the most-backed validator was offline. Stake still affects elections and SILT rewards. Four voting keys can belong to the same operator, so separate operators and infrastructure matter. [Voting and rewards](tokenomics.md#how-votes-and-block-rewards-work) · [v32 outage and recovery test](../substrate/localnet/verified-sdk-v32-stake-rewards.json) · [Historical outage test](../substrate/localnet/verified-sdk-v29-concentrated-outage.json)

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

The **historical stake-weighted invitation preview** has four seats. A candidate must bond at least 0.15 SILT. The first election needs at least three elected candidates with at least 0.45 SILT of combined backing. A valid checkpoint then requires three distinct elected signers, at least 0.45 SILT of their backing, and **strictly more than two-thirds** of all elected backing. With four equal bonds, three can sign when the fourth is offline. With exactly three elected candidates, all three must sign.

If the election is funded at block 26,400, the successor snapshot is at 27,600, mining ends at 28,800 and the first staking block is 28,801. At the target rate, the mining window is about one day. An election funded 100 blocks later shifts each subsequent milestone by 100 blocks. The mainnet candidate has a separate schedule and a four-validator founding requirement. [Invitation profile](../packages/silt-testnet/INVITATION-PILOT.md) · [Issuance across the switch](tokenomics.md)

In a separate five-node test of the four-validator launch rule, mining continued past the short profile’s nominal cutoff with only three funded candidates. The fourth qualified the election at block 35. Mining ended at block 47 and staking began at block 48. One signer then went offline. The three remaining validators and an observer agreed on finalized block 66. [Localnet results](../substrate/localnet/verified-sdk-v28-launch-quorum.json) · [Run the same test](../packages/silt-testnet/SDK-OPERATORS.md#rehearse-the-mainnet-handoff-rules)

## Availability as operators join

**During mining**, the network can begin with one operator. If the only miner goes offline, block production and issuance pause. The miner can resume from its saved chain database. Another connected miner can keep producing blocks during the outage. An observer can preserve a copy of the history.

**At the handoff**, a qualifying election fixes the final mining height. If too few validators are online to certify that block, mining stops at the cutoff and the chain waits there for the required signatures. Four validators running on one machine can all go offline together.

**During staking**, the v32 candidate requires more than two-thirds of elected seats to sign. Each seat gets one vote. Each signing validator and its nominators earn SILT in proportion to their elected backing. On v29, the share of stake behind those signatures also determined whether the checkpoint could finalize. Observers can help others sync. New candidates can sign once elected. A node joining at this stage needs the network's authenticated election anchor as well as its specification and a reachable peer. Wallets use a node's RPC endpoint to read balances and submit signed transactions. Public wallet access can use HTTPS on a separate observer so validator RPC stays private. [Joining from separate machines](../packages/silt-testnet/SEPARATE-HOSTS.md)

## How long does a block take?

**Silt aims for one block about every three seconds.** During mining, the block arrives when a miner finds the answer. One block might take a second and the next might take five. Both earn the same subsidy at the same stage of issuance.

During NPoS, a validator proposes the next block and the others check and sign it. A wallet shows the block as **final** once its node has verified enough signatures. If a proposal starts at 12:00:03 and enough signatures reach your node at 12:00:04, your payment becomes final there at 12:00:04. Actual network delays vary.

The stock v32 node starts a local timer when it sees the next height. A separate localnet experiment gave all four validators the same clock, with a turn available every three seconds. With everyone online, the observer saw six finalized-block intervals with a median of **3.03 seconds**, compared with **3.40 seconds** on stock v32. When the validator due to propose block 42 was offline, one slot went unused. The other three finalized block 42 after **6.35 seconds** and kept going. The returning validator signed again at block 45. All five nodes agreed at block 49. Block 42 earned one 0.25 SILT subsidy. The unused slot earned zero.

Three seconds is the spacing between opportunities in the experiment. A payment becomes final when enough signatures arrive. These timings came from one Docker host and a lightly loaded chain. The shared clock is experimental. [Missed-turn comparison, reproduction steps and per-block results](../substrate/localnet/cadence_rehearsal/MISSED-TURN.md)

## Publishing and approving upgrades

Publish the node, wallet, runtime and raw genesis together with the signed release manifest. Operators verify its signature with the release-key fingerprint they obtained independently. The Silt GitHub organization can host the files, build instructions and migration rehearsal. Nodes recognize the upgrade authorization encoded in their existing runtime. A change to GitHub organization membership has no effect on those permissions. Existing compatible nodes execute an approved runtime upgrade from the chain itself. A release that changes the networking software or requires new host functions also needs operators to install a compatible node binary before activation. [Verify a signed release](../packages/silt-testnet/RELEASE-MANIFEST.md)

**For a chain launched with release stewards**, genesis names three ML-DSA accounts. Once NPoS is running, two current stewards can sign a proposal committing to the chain, current roster generation, current and successor runtime versions, exact Wasm hash and earliest activation block. Publish the source and Wasm before collecting approvals so people can review them. The production-policy runtime requires at least 57,600 produced blocks of notice from inclusion, about 48 hours at three seconds per block. After the delay, anyone can deliver the approved bytes. The same threshold and notice apply to replacing stewards. Each incoming signer must prove control of their own key for that specific proposal. Two current stewards can cancel a pending proposal before activation. [Offline signing and rotation guide](../substrate/clients/RELEASE-STEWARDS.md)

The power to approve code extends to future balances, issuance and governance. A solo founder can initially hold three separately stored offline keys. Losing one leaves two keys for recovery, while one stolen key alone cannot authorize a change. Losing access to two seats would leave the chain running its current rules and prevent the remaining steward from replacing them. The founder still controls releases until independent people take custody of seats. To hand over two seats, the new stewards each generate a fresh key. After the required approvals, acceptances and notice, the chain replaces both seats together. Only public identities and signed approvals need to change hands. Before publishing genesis, verify the addresses of the three initial keys and confirm each can sign after restoring its own backup.

Choose the authorization model when preparing the chain specification. The steward-enabled runtime is an opt-in release. Earlier localnets used a one-use successor commitment. A GitHub update or an upgrade to code with optional steward support cannot appoint signers retroactively on an existing chain that has no such authority configured. [How Subtensor approves upgrades](../substrate/localnet/SUBTENSOR_UPGRADE_AUTHORITY.md) · [One-use upgrade procedure](../substrate/localnet/LIVE_RUNTIME_UPGRADE.md)

## Keeping history locally

A synchronized node validates the next block using the current chain state, including balances, open orders, stake and the runtime. A pruning node can discard old block bodies and historical versions of that state. A position created in an old block stays in current state as long as it is outstanding. Historical balance queries and rebuilding a node from an empty database have different requirements. Silt’s tested full sync replays blocks from peers that still have the history. Keep a reachable archive if new nodes must be able to replay from genesis. An authenticated snapshot bootstrap would need its own implementation and verification.

The personal localnet keeps archive history by default. In the bounded-history rehearsal an observer with 256-block retention reopened from disk with networking disabled. Its local market query reported 1,023 bids and 1,023 asks at finalized block 470. The same database had discarded block 40’s body and state. A validator must also keep its key, election anchor and durable signing journal across restarts. The handoff needs a retention window long enough to cover its election snapshot. [Offline restart receipt](../substrate/localnet/verified-sdk-v24-pruned-restart.json) · [Operator retention settings](../packages/silt-testnet/SDK-OPERATORS.md) · [Disk growth measurements](../substrate/localnet/MARKET_DISK.md)

## Launch readiness

A single-host rehearsal demonstrated a split during mining, reconnection to one finalized history and a single reward at the first staking block. Before mainnet, publish the founding authority and genesis, verify recovery of the production signing keys, measure each proposed migration against the chain it will upgrade, and repeat the handoff and recovery on independent hosts using the published release and election anchor. [Live upgrade procedure](../substrate/localnet/LIVE_RUNTIME_UPGRADE.md) · [Stake migration rehearsal](../substrate/localnet/STAKE_LAYOUT_UPGRADE.md) · [Audit and readiness](review.md)

For a local rehearsal, the personal node and the four-validator network each have stop and resume commands that preserve their data. Back up a stopped validator's database, signing key and vote journal together. Restore only one live signer per key. [Personal node commands](../packages/silt-testnet/PERSONAL-LOCALNET.md) · [Four-validator practice network](../packages/silt-testnet/PRIVATE-NETWORK.md) · [Mining and staking with siltcli](siltcli.md)
