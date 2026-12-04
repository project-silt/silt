# Audit and launch readiness

December 3, 2026 · Localnet tests and launch readiness

The latest local tests cover quantum-resistant accounts and one vote per elected validator. Each historical rehearsal names the version it tested. Public deployment still requires an authenticated release and tests on independently operated infrastructure.

## Voting, timing and launch security

We tested whether a slow observer could delay validators that already had enough votes. With the corrected node, all nine online proposers delivered in their assigned turn during a 12-block validator outage. Each of the offline validator’s three turns added one empty slot. A transfer finalized and all six nodes agreed on each block and its rewards. One more turn went empty while the validator rejoined. A separate node replayed an existing chain from genesis through block 40 and reproduced the original state and issuance at every height. [Outage and timing comparison](../substrate/localnet/cadence_rehearsal/ALIGNED-SCHEDULE.md) · [Corrected node per-height record](../substrate/localnet/cadence_rehearsal/verified-slow-observer-recovery.json) · [Existing-network replay](../substrate/localnet/cadence_rehearsal/verified-recovery-legacy-replay.json)

The fresh-network scheduler was tested with four validators, a separate observer and roughly 200 ms round-trip peer delay. One validator's clock moved from 350 ms fast to 350 ms slow while its process kept running. All five nodes agreed on 99 consecutive heights and slots. Each produced height issued 0.25 SILT. All 32 transfers in a burst finalized at height 139. Across the run, validators received 24.75 newly issued SILT plus 0.034 SILT in transaction fees. The earlier schedule also filled every slot in the matched control. This comparison establishes behavior under the conditions tested. [Paired timing and recovery measurements](../substrate/localnet/cadence_rehearsal/ALIGNED-SCHEDULE.md) · [Five-node per-block credits](../substrate/localnet/cadence_rehearsal/verified-aligned-live-offset.json)

With the scheduled proposer offline, one turn passed empty. The remaining three validators finalized the pending height after 6.009 seconds. All five nodes agreed through height 49, and each of the 15 measured heights paid once. A separate node running the new software joined a network with an existing mining and staking history. It independently replayed genesis through block 40, matching every block hash, state root and issuance total. [Missed-turn payments](../substrate/localnet/cadence_rehearsal/verified-aligned-missed-turn.json) · [Existing-chain replay](../substrate/localnet/cadence_rehearsal/verified-aligned-legacy-replay.json)

On a fresh five-node Docker network, three nominators backed the same validator, bringing its share to 1.65 of the elected 2.10 SILT. That validator stopped at block 50. The other three continued through block 68 and earned the signing rewards. The offline validator and its nominators kept their stake. After it returned, all five nodes agreed at block 74. [Outage, rewards and recovery](../substrate/localnet/verified-sdk-v32-stake-rewards.json)

A separate shared-clock localnet trial skipped one three-second slot when the expected proposer went offline. The other three finalized the pending height, and the observer measured a 6.35-second gap. Every measured height paid once. [Missed-turn rehearsal](../substrate/localnet/cadence_rehearsal/MISSED-TURN.md) · [Standard timer per-block record](../substrate/localnet/cadence_rehearsal/verified-v32-stock-missed-turn.json) · [Shared schedule per-block record](../substrate/localnet/cadence_rehearsal/verified-v32-shared-slots-missed-turn.json)

A longer shared-schedule test added 100 ms of outbound delay at each validator and adjusted one validator’s clock in both directions. The four validators and one observer returned identical per-height hashes and reward histories for blocks 64–223. Cumulative issuance and the four balance increases reconciled to exactly 40 SILT. The two longest gaps followed the validator restarts, including the one empty slot at the start of the fast-clock phase. The run used one machine and no user transactions. [Conditions, timing and reproduction](../substrate/localnet/cadence_rehearsal/SHARED-SLOT-SOAK.md) · [Per-height record](../substrate/localnet/cadence_rehearsal/verified-shared-slot-soak.json)

The following comparison records historical test configurations.

| Question | Local test evidence |
| --- | --- |
| What happened under stake-weighted voting? | A validator with exactly one-third of the elected stake went offline and finality waited for its return. [v28 recovery](../substrate/localnet/verified-sdk-v28-exact-third-recovery.json) |
| When did the four-seat committee tolerate this outage? | One vote per elected seat permitted the three smaller validators to finalize. Their rewards followed the stake behind the signers. [v30 quorum](../substrate/localnet/verified-sdk-v30-equal-votes.json) · [v31 rewards](../substrate/localnet/verified-sdk-v31-stake-rewards.json) |
| How closely did blocks follow the three-second target? | Observers measured finalized block arrivals under light load at different committee sizes. A later timer experiment compared two scheduling policies on one host. [Four seats](../substrate/localnet/verified-sdk-v30-four-seat-timing.json) · [Seven seats](../substrate/localnet/verified-sdk-v30-seven-seat-timing.json) · [v31 control](../substrate/localnet/verified-sdk-v31-best-finality.json) · [v31 timing experiment](../substrate/localnet/cadence_rehearsal/verified-v31-pacer.json) |

Three further rehearsals exercised the software people use around the chain. The release verifier accepted the node, wallet, runtime and genesis and refused a changed wallet. A fresh node synced through a bootnode using post-quantum authentication. An installed Chromium wallet connected over hybrid TLS and checked the pinned genesis. Its test HTTPS certificate used ECDSA. A public release still needs an independently distributed release-key fingerprint and a browser check against its actual host and certificates. [Release verification](../packages/silt-testnet/RELEASE-MANIFEST.md) · [Bootnode results](../substrate/localnet/verified-sdk-v32-public-bootstrap.json) · [Installed wallet results](../substrate/localnet/verified-sdk-v32-browser-rpc-transport.json)

On a mutually authenticated, hybrid-encrypted link between two test workers, the grader signed the task “add 2 and 3” and the miner signed the answer “5” with their enrolled Silt work keys. Replaying the answer after reopening the grading journal was refused. The public grade commitment contained the hash, epoch and block height. The grader revealed the scores later. Subnets can adopt this worker protocol independently. [Signed job and finalized grades](../substrate/localnet/verified-sdk-v32-private-worker-link.json) · [Private miner and grader connection](../packages/silt-testnet/PRIVATE-WORK-TRANSPORT.md)

## Quantum-only account authorization

A new `silt-pq` network accepts ML-DSA-65 account signatures from its first block. The runtime also verifies the signature inside a service acceptance when someone else pays to submit it. Chain validator votes and steward approvals already use ML-DSA-65. An upgrade from an old `silt-sdk` practice network cannot silently install this new runtime identity.

Two separate five-node Docker networks exercised the policy. Each finalized an ordinary ML-DSA payment after its PoW handoff. A genuine sr25519 payment from a funded test account finalized once on historical v31. On v32 it was rejected. The account retained its entire 0.10 SILT and its nonce stayed at zero. All five nodes agreed at height 37 in each test. The test deliberately funded a known classical ledger ID by bypassing wallet recipient checks. Raw transfers can still credit any 32-byte destination. A recipient should generate their address with a Silt wallet. [Runtime test and archived control](../substrate/localnet/verified-sdk-v32-quantum-accounts.json) · [Rehearsal runner](../substrate/localnet/sdk_quantum_accounts.py)

## Upgrading an existing v30 chain

Four validators and an active nominator carried their stake into the ordinary v31 runtime. The upgrade finalized at block 49. A payment signed by the stock v30 wallet before the upgrade finalized once at block 50. A v31 wallet produced identical signed bytes for the same account, nonce and transfer. The recipient received 0.025 SILT and the sender paid the 0.001 SILT fee. All six nodes, including a fresh archive observer, agreed at block 52. Both versions used ML-DSA-65 and equal validator votes. [Upgrade receipt](../substrate/localnet/verified-sdk-v30-v31-key-migration-upgrade.json) · [Rehearsal runner](../substrate/localnet/sdk_key_migration_upgrade.py)

## Rehearsing a future signature change

Silt uses ML-DSA-65 from genesis. Becoming a validator or switching from mining to staking does not require a new signature algorithm. We rehearsed what would happen if a future security discovery called for a replacement. A new node still needs to check blocks signed under the original rules. On an isolated Docker network, four elected validators rotated to independent ML-DSA-87 keys, another parameter set in the same family. Block 64 carried ML-DSA-65 signatures and block 65 carried ML-DSA-87 signatures. A new archive node replayed the change from genesis using the same first-election anchor. OpenSSL independently verified 41 signatures. A separate offline transcript exercised a hash-based successor, SLH-DSA, for account authorization. Both successor schemes are experimental. [Reproduction guide](../substrate/localnet/signature_rehearsal/README.md) · [Finalized localnet results](../substrate/localnet/signature_rehearsal/verified-localnet.json) · [Offline cross-family transcript](../substrate/localnet/signature_rehearsal/verified-cross-family.json)

## Changing release signers

An archive validator and a pruning observer started on v26 with three test stewards. The first replacement proposal received both incoming keys' consent and was cancelled before activation. A second proposal stayed pending after the notice elapsed until the last incoming key consented at block 51. The observer then relayed the exact activation that the validator had refused earlier. It finalized at block 52. The two newly appointed stewards approved v27 at 53 without the founding operator's retained key.

The chain rejected the two retired keys’ attempt to approve a fresh release. V27 installed at the approved block 64 and executed at 65. Both nodes agreed on every finalized state root from 34 through 65. The validator kept its 0.15 SILT bond, mining issuance stayed at 8 SILT, and staking issuance increased by exactly 0.25 SILT per block. The live run used a six-block minimum notice. A separate production-policy Wasm genesis check rejected 57,599 and accepted 57,600. [Docker handoff and accounting](../substrate/localnet/verified-sdk-v26-v27-steward-rotation.json) · [Production minimum notice](../substrate/localnet/verified-sdk-v26-steward-notice.json)

The first live run exposed a temporary transaction ban that the runtime tests missed. Submitting a rotation early could cause the node's transaction pool to reject the same bytes when the rotation became eligible. The steward-enabled node checks readiness before handing governance calls to that pool. The runtime still checks the signatures, proposal and timing during execution. Running a validator and observer on one host exercises this retry and relay path. Multi-host tests should also cover peers that are temporarily at different heights. [Operator procedure](../substrate/clients/RELEASE-STEWARDS.md) · [Node admission check](../substrate/sdk-node/src/release_pool.rs)

## Live v24 to v25 stake migration

A local Docker network activated a new storage format at block 88 with 16 subnet staking positions and 128 funded market orders. At block 90, a holder withdrew from a position still in the old format. The validator restarted mid-conversion and resumed finalizing. Two nodes independently verified the same account and order history through completion at block 104. Holders subsequently cancelled an old bid, filled an old ask and withdrew a second stake. [Migration and observed limits](../substrate/localnet/STAKE_LAYOUT_UPGRADE.md) · [Finalized comparisons](../substrate/localnet/verified-sdk-v24-v25-stake-migration.json)

The v24–v25 run exercised a single preauthorized release. The opt-in steward runtime introduces ongoing approvals for chains configured with release keys at genesis. A separate release-mode test found that a large subnet's reward period can wait during stake conversion while holders retain access to principal. Estimate that delay against the actual chain snapshot before approving a public migration. [Upgrade authority and retention](launch.md#publishing-and-approving-upgrades)

## Live v23 to v24 upgrade

On a fresh local Docker network, 64 makers built a SOAK/SILT book with 1,024 bids and 1,024 asks. The validator finalized 2,824 signed transactions during a 23½-minute workload, including placements, fills, cancellations and replacements. Adding the initial orders grew the archive database by 35 MiB and the pruning database by 28 MiB. Both grew another 1 MiB during 32 quiet blocks with the book full. At height 310 the archive still served block 40 and its historical state. The observer configured to keep 256 blocks had discarded both. [Disk measurements](../substrate/localnet/MARKET_DISK.md)

The running chain activated v24 at block 460. The validator and a fresh archive observer independently compared every funded order and index, all 65 spendable SILT balances, individual alpha holdings, native bonds and nominations, and subnet stake across blocks 459–461. Each independently reproduced the same report. Blocks 460 and 461 each issued the scheduled 0.25 SILT. A maker then cancelled a bid signed under v23, another account filled a pre-upgrade ask, and a delegator withdrew their original SOAK stake. [Upgrade procedure](../substrate/localnet/LIVE_RUNTIME_UPGRADE.md) · [Custody evidence](../substrate/localnet/verified-sdk-v23-v24-live-custody.json) · [Live chain and holder receipts](../substrate/localnet/verified-sdk-v23-v24-live-upgrade.json)

On a separate network, three of four elected validators finalized v24 at height 55 while the fourth was offline. The online signers shared the full subsidy, the offline signer retained its bond, and all five nodes agreed after it rejoined. It earned again at height 62. A transfer submitted once to the v23 transaction pool finalized in its original nonce order at v24 block 63. [Four-validator upgrade and balances](../substrate/localnet/verified-sdk-v23-v24-quorum-upgrade.json)

The release also exposed a wallet receipt issue. A holder waiting for a normal transaction could encounter the larger upgrade extrinsic while scanning finalized blocks. The packaged reader now accepts the bounded upgrade call in a block and keeps the original signing size limit. It found the pre-signed cancellation at block 462. In a separate release-Wasm benchmark, eight upgrade-block imports each verified 64 signing votes in a state with 1,024 reward recipients and 6,144 open orders. The slowest import took 422 ms within a 1,741 ms reservation. [Execution measurements](../substrate/localnet/verified-sdk-v23-v24-upgrade-capacity.json)

## Earlier v22 checks

Stocktensor's upstream Bittensor v11 miner served three signed forecasts. Its upstream validator scored them and submitted its weight through a Silt adapter. The v22 localnet paid the miner, validator, independent staker and subnet owner. The staker withdrew principal and dividends into spendable STOCK with an empty book. A separate populated upgrade replay compared 37 economic views per height on the old and new runtime, including a v21 order that remained funded and could settle under v22. Both runs used disposable state. [Subnet pilot](bittensor-pilot.md) · [Upgrade evidence](../substrate/localnet/verified-sdk-v21-v22-upgrade.json) · [Paged market tests](../substrate/localnet/PAGED_MARKET.md)

Four validators and an observer finalized 1,026 simultaneous bids, filled the oldest at the best price and preserved the funds in all other orders. In a separate benchmark, all 288 timed full-block imports met their declared execution and proof allowances. One preliminary calibration crossed a reservation while a release build was running. Long-running disk growth and independently hosted operation on production hardware remain open. [Five-node receipt](../substrate/localnet/verified-sdk-v22-paged-market.json) · [Execution measurements and calibration](../substrate/localnet/verified-sdk-v22-market-capacity.json)

## Earlier v21 checks

A third-party Bittensor v11 miner and validator completed a graded period on a disposable v21 chain. The public Stocktensor receipt records the separate miner, validator, staker and owner balances and a withdrawal with an empty order book. The same operator Wasm was used to test three fully populated alpha/SILT pairs, a fee conversion alongside a two-pair payment, and six trades filling 1,536 standing orders in one block. An offline v20-to-v21 upgrade comparison also preserved the economic views of a populated source state. [V21 Stocktensor payout](../substrate/localnet/verified-sdk-v21-stocktensor.json) · [Market measurements](../substrate/localnet/MARKET_CAPACITY.md) · [Upgrade comparison](../substrate/localnet/verified-sdk-v20-v21-upgrade.json)

## Consensus and accounting results

- Four validators split into two isolated pairs after block 23. Both sides mined a different block 32. After reconnecting, the validators and a fresh observer agreed on one history. Block 32 had issued 8 SILT through mining. At block 33 mining issuance was still 8 and staking issuance was 0.25 SILT. The competing history added nothing to the surviving supply.
- Five peers then agreed on the same finalized block 104 and state root after 55 recorded subnet and holder events. A follow-on market test funded three bid levels and three ask levels in each of VEC and SCI. A buyer received 0.002 VEC in a trade finalized at block 119, and the observer confirmed the fill.
- In a separate four-validator run, three validators kept finalizing while the fourth was offline. Across payouts 52–56, the offline validator and its backer earned zero and kept their principal. Active signing participants received the full allowance, with zero burned for the missed signatures. All five peers agreed after the validator returned.
- The native protocol suites passed 179 tests. The repository's Python suite passed 160, the JavaScript suite passed 218 and the Silt wallet adapter passed 55. The unpacked browser extension was also tested in disposable Brave profiles.

Both rehearsals used the short Docker profile on one machine. The full raw receipts have local identifiers. The shareable summary records the image and binary hashes, consensus and accounting results, and hashes of both full receipts. [Rehearsal results](../substrate/localnet/verified-sdk-v20-dec02-audit.json)

## Findings

| Area | What the earlier checks missed | Change |
| --- | --- | --- |
| Validator restart | Successful signing and restart tests did not cover a leftover staging file at each of the journal writer's two staging names. | Each new vote record is written to a freshly created private file and synced before publication. |
| Chain ancestry | A miner can change the best branch between two separate reads of the canonical height map. A valid block at a height can belong to a different branch after the second read. | Both lookups now share one import read lock. The host tests exercise the branch change in a real local database. |
| Wallet signing and RPC | Genesis stays constant across a runtime upgrade. Basic ML-DSA transfers could reach signing without checking the runtime at the block used for their preview. A malformed RPC response could also be accepted with the wrong type of request ID. | The Python wallet checks the supported runtime and transaction format at the preview block, validates the response envelope and requires the matching numerical request ID. |
| Public source packaging | A checksum can confirm that an unwanted file was packed faithfully. The Git-derived archive accepted some operator settings and credential filenames if they had been committed by mistake. | The builder and verifier now share the same filename policy. The verifier also requires regular archive members. Public templates remain eligible. |
| Operator shutdown | An operator recovering from a missing or damaged chain specification could lose access to the normal stop command. | The personal and private testnet launchers can stop their own containers using their ownership information. They reject unrelated containers. |
| Historical handoff checker | A repeated evidence file could look like a second node. A disagreement reported by two nodes could disappear when a third omitted the height. | The comparator rejects duplicate sources, requires the claimed heights to be finalized and checks every shared height. Operators must still authenticate who produced each report. |

[Protocol review and commands](audit-protocol.md) · [Wallet and CLI review](audit-clients.md) · [Practice networks and reference implementation](audit-reference.md)

## Checking a future public upload

Run this from the checkout before publishing. It examines files eligible for Git, blobs, filenames and commit metadata reachable from local refs, compressed members and the two named distributions. It flags the local operator's identity markers, several common credential formats and private-state filenames. Add other private identifiers as newline-separated values in the local environment variable `SILT_PRIVACY_TERMS`. Output reports a finding's category and location. Review any flagged files privately.

```sh
python3 packages/silt-testnet/check_public_sources.py \
  --distribution dist/silt-wallet \
  --distribution dist/silt-v20-invite-rc-linux-arm64.tar.gz
```

The review found no matches for the checked identifiers or credential patterns across the working files, 40 reachable commits, the 108-file unpacked wallet and the earlier invitation archive. A clean scan cannot recognize a seed phrase, personal detail or confidential note in every possible form. Inspect the staged diff and the final artifacts again when a release is cut. A dry run also packaged and independently verified 304 regular source entries from the existing Git revision. The December 2 changes are in the working tree.

## What to verify before inviting operators

1. Freeze and identify a clean source revision, build the corrected operator software, and associate the source, image, wallet and genesis hashes with that release. Give operators a way to authenticate the genesis and first funded election.
2. Exercise the actual package on independently hosted machines. Start one miner, join from another machine with a fresh database, stop the first, and check that the second miner continues from the same chain. After the switch test loss and recovery with the required elected signing stake online. Compare the same finalized hashes and supply from both hosts.
3. Choose the public release stewards, check custody and recovery of their founding keys, and rehearse a release with independently operated signing devices and the release candidate's notice period. Measure each proposed storage migration on a populated snapshot, including its slowest subnet reward window and ordinary holder exits. Test outstanding service escrows and funds reserved for purchase plans if those layouts change. Exercise signing compatibility when the transaction format changes. [Upgrade authorization](launch.md#publishing-and-approving-upgrades) · [Stake migration rehearsal](../substrate/localnet/STAKE_LAYOUT_UPGRADE.md)
4. Review the known dependency exceptions in the exact release. The new Debian check lists two more Expat advisories in the operator image. The peer image excludes that parser. Publish verified checksums and a private channel for reporting vulnerabilities. Confirm that someone can restore a stopped signer and reconstruct a node from the documented backups. [Security reporting](../SECURITY.md)
5. Before publishing a Git update, inspect the staged content, reachable history and actual distributable archives, including filenames, archived logs and image provenance. Use a public author identity, preserve upstream notices and keep wallet backups, operator keys and local state out of the upload.

## What the evidence supports

A single-machine Docker run can exercise distinct mining histories, quorum rules, signatures and accounting. All those processes still depend on the same machine, power and network. A second independently reachable operator is the next meaningful test. For mainnet, test the production parameters and upgrade process and arrange independent review of the consensus and monetary code. No mainnet release has been qualified by this audit.

[Review of invitation build dependencies](../packages/silt-testnet/V20-REVIEWED.md) · [Previous packaged acceptance](../packages/silt-testnet/V20-OPERATOR-CANDIDATE.md) · [Multi-host runbook](../packages/silt-testnet/SEPARATE-HOSTS.md)


## Validator signing, wallets and network connections

The v31 personal localnet finalized the mining handoff with the spending key offline. The encrypted wallet retained the block rewards while a separate session key signed for its elected seat. The operator later rotated that session key. The replacement signed both phases of block 49. The compatibility rehearsal moved an imported Bittensor account’s funds and subnet permissions to ML-DSA-65. [Validator custody](../substrate/localnet/verified-sdk-v31-encrypted-validator.json) · [Subnet migration](../substrate/localnet/verified-sdk-v31-operator-key-migration.json)

The private-peer and RPC tests check different connections. The v30 nodes synchronized through a mutually authenticated gateway. The TLS client reached a real node and refused an untrusted issuer or unexpected genesis. The timing runner also exercised the combined v31 runtime with four elected validators. [Peer test](../substrate/localnet/verified-sdk-v30-private-peer-tls.json) · [RPC test](../substrate/localnet/verified-sdk-v30-rpc-transport.json) · [v31 finality timing](../substrate/localnet/verified-sdk-v31-four-seat-timing.json) · [Operator instructions](../packages/silt-testnet/TRANSPORT-SECURITY.md)
