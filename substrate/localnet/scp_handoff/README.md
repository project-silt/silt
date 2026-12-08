# Private PoW-to-SCP handoff

## Production Linux v45 release candidate

The Linux ARM64 and x86-64 package completed an accelerated mainnet archive rehearsal. The production bridge ran at 300,000 with the founding account’s public commitment. In the voting run, two independently stored nodes on the same physical host selected the mined terminal parent automatically and finalized 400,001. A second bonded key joined without manual roster changes. Both nodes agreed on the two signatures and credited 0.125 SILT per account for the tested vote. The launcher recovered a killed signer, a restarted x86 node and a held slot after a longer loss of contact. The operator guide covers installation, the separate on-chain bond and persistent voting journals. [Release rehearsal](verified-v45-production-rehearsal.json) · [Operator guide](../../../packages/mainnet/SCP-OPERATORS.md)


The earlier v39 rehearsal ran the opt-in `silt-scp-lab` v39 Wasm in the Silt SDK node. It seeds a disposable ParityDB with a finalized checkpoint at 399,999 and the corresponding issued supply. The SDK then mines block 400,000, including a signed 10 SILT attendance bond. The import queue and runtime independently close mining at that height. SCP certificates authenticate the hash of the full SCALE header, including its parent, transaction root and state root.

The recorded run executed each of the 19 SCP blocks through 400,019 on three independent SDK databases before voting, then checked all three finalized tips. The first work-derived payout credited 0.18 SCPT alpha to the owner, 0.41 to the miner and 0.41 to the validator. After shutdown, the native wallet reproduced all three changes from the archived proofs. A separate private genesis exercised enrollment after an empty first SCP block on the same Wasm. [Combined results](verified-v39-handoff-and-payout.json) · [Public trust configuration](verified-v39-anchor.json) · [Subnet payout witnesses](verified-v39-subnet-witness.json.gz) · [Native attendance witnesses](verified-v39-attendance-witness.json.gz)

## Authority and payments

The private genesis commits to the validator keys and thresholds independently of the terminal block hash. The first configured validator alone can finalize 400,001. In the scheduled rehearsal a different three-of-four quorum takes over at 400,002. The activation height and both rosters are committed before mining. Successor validators verify the departing quorum's certificate and the header chain from the pinned terminal. Quorum messages use ML-DSA-65. Ballots between Linux namespaces use mutually authenticated TLS 1.3, ML-DSA-65 identities and X25519MLKEM768 key establishment. [SCP engine](../../../prototype/silt-scp/consensus/README.md) · [SDK import verifier](../../sdk-node/src/private_scp.rs)

The base-chain payment and the subnet payment have separate evidence.

- Each SCP block escrows its scheduled native subsidy. Its child verifies distinct ML-DSA attendance signatures covering the private genesis and exact parent height and hash. The runtime splits the parent's escrow among enrolled signers with valid receipts. The laboratory build includes native transaction fees in the same escrow and limits a block to 64 attendance receipts. The first SCP block has no SCP parent to pay. In v39, if the parent had any registered accounts, its child requires at least one valid receipt. If the parent had zero registered accounts, the private runtime records its escrow as unassigned and can continue. Later enrollees earn from their own attendance. The experimental runtime provides no withdrawal from the unassigned balance. [Native settlement](../../runtime/src/sdk/scp.rs)
- Subnet registration, miner and validator enrollment, funding, staking, owner activation and the grade use ordinary signed economic calls. The local job uses the native wallet's subnet work signatures. The owner, miner and validator independently verify the resulting alpha credits under the same certified state root. [Flow and wallet checks](subnet_flow.py)

## Run it privately

Use the private Wasm built with `--no-default-features --features private-scp-v40`, the Linux `silt-sdk-node` and `seed_private_scp_fixture` built with `private-scp-fixture`, and the native `silt-wallet` built with `private-scp-native`. Build the Go signer in `prototype/silt-scp/consensus` once for the control host and once for the Linux validator architecture. The runner uses cached Docker images and temporary credentials. Use a new output directory.

```sh
python3 substrate/localnet/scp_handoff/native_handoff.py \
  --bin /path/to/linux-node-and-fixture \
  --wasm /path/to/private-v40.wasm \
  --signer /path/to/host/silt-scp-slots \
  --mesh-binary /path/to/linux/silt-scp-slots \
  --independent-clients \
  --proof-wallet /path/to/silt-wallet \
  --subnet-wallet /path/to/silt-wallet \
  --output /tmp/silt-scp-private-run
```

Add `--wallet-extension DIR --browser-tools DIR` to exercise the installed Chromium extension and pinned CLI on the same network. The extension directory is a built MV3 package; the tools directory contains Linux executables `silt-pq-origin` and `silt-pq-rpc`.

After the nodes stop, supply the independently pinned anchor to replay the work signatures, genesis roster, finality and three payout witnesses entirely offline.

```sh
python3 substrate/localnet/scp_handoff/replay_subnet_wallet.py \
  /path/to/silt-wallet /path/to/trusted-anchor.json \
  /tmp/silt-scp-private-run/subnet-wallet-proof.json.gz
```

## Private v40 decision and evidence

The existing-chain rehearsal starts with a stopped database copy and the published raw specification. It replays every copied block into a fresh archive. The candidate pins the original genesis, parent height and hash, predecessor Wasm digest and initial quorum commitment. A one-time code substitute executes the next PoW block and installs v40 in its state. A second clean sync checks the same fork. This requires explicit operator coordination. With `--save-original PATH`, the runner packages the closed pre-fork archive database and a private network-disabled genesis specification. It extracts the package to a separate directory, starts a node without peers and checks every archived height again. The receipt records its SHA-256. A backup only proves history through its own tip. [Original history and private upgrade](verified-v40-original-history.json) · [Build](build_pow_bridge.py) · [Offline rehearsal](rehearse_pow_bridge.py)

A separate accelerated network uses the same successor Wasm and SDK executable to mine 400,000 and finalize the owner, miner and validator payout. Every v40 SCP header carries a strictly increasing three-second slot. The live node checks its clock before proposing or importing. If a parent has zero valid attendance receipts, its subsidy and fees become permanently unassigned even when participants are bonded. The chain continues, supply remains accounted for, and subsequent participants have no claim to that block. In a private three-of-four rehearsal, missing attendance for a fee-bearing parent left 0.2501 SILT unassigned. Returning at the next block earned 0.25 SILT and left the earlier amount untouched. A separate run checked first enrollment after an empty registry. Original owners can exit old mining-era staking positions under the applicable withdrawal rules. [Attendance checks](verified-v40-attendance.json) [Runtime settlement and clock](../../runtime/src/sdk/scp.rs) · [Payout and finality receipt](verified-v40-handoff-and-payout.json)

The restart rehearsal starts four signers on two valid siblings, two per sibling. It interrupts all four after nomination, interrupts a signer again during confirmation, and verifies that all accept a single three-signature certificate after recovery. The native wallet can stream and verify longer header chains and checks the departing quorum at the scheduled change. [Signer regression](../../../prototype/silt-scp/consensus/handoff_recovery_test.go) · [Native wallet](../../clients/SDK-WALLET.md#private-scp-proof-verification)

## Private v41 wallet and economic changes

The private v41 build preserves the original chain from genesis through the stopped archive’s tip at 27,591. Two disposable blocks extend that tip and exercise the exact runtime transition on a private fork. The accelerated payout rehearsal uses the same successor Wasm and SDK executable on a separately seeded chain. [Archive replay and build digests](verified-v41-original-history.json)

An account can post a permanent 10 SILT attendance bond. A signed, included receipt earns a share of its parent block’s reward. Native auto-restaking and new nominations close at the pivot. An account can explicitly allocate a percentage of future attendance earnings to buying a subnet token and set a maximum price and spend. Legacy plan escrow keeps its existing terms until execution, cancellation or replacement. The native wallet verified the liquid and reserved balances against the certified state roots. [Plan and refund](verified-v41-attendance-plan.json) · [Wallet commands](../../clients/SILTCLI.md#private-scp-v41)

The installed Chromium wallet imported the operator profile, independently verified the SCP headers and certificates, rotated its RPC certificate, and signed a transfer, attendance enrollment and purchase plan. It retains its last verified block across reloads. The native wallet separately verified the owner, miner and validator payouts from trie proofs. The browser reads account balances and transaction receipts through its authenticated RPC server. [Installed browser](verified-v41-browser-wallet.json) · [Browser quorum and restart checks](verified-v41-browser-rotations.json)

The same network ran the pinned Stocktensor miner and validator on three recorded forecast tasks. The verifier reproduced the scores offline, checked the validator’s signature linking the bundle to its finalized grade, and replayed the first work-derived payout. The owner received 0.18 SCPT, the miner 0.41 SCPT and the validator 0.41 SCPT. The worker rejected an unsigned job and a previously accepted request after restart. [Forecast archive](verified-v41-stocktensor-work.json.gz) · [Signed grade](verified-v41-stocktensor-grade.json) · [Payout and certification](verified-v41-handoff-and-payout.json)

Three SDK processes took turns building blocks. A fourth process paused at 400,000, recovered four missed bodies and certificates from the others and reached their finalized hash. The run replaced the full key set three times, with successive thresholds of three of four, two of three, and three of four. The native wallet replayed from the original profile and rejected each history missing a departing quorum’s certificate. [Key rotation, producers and catch-up](verified-v41-quorum-rotations.json)

## Private v42 rehearsals

**Attendance payouts.** A parent’s subsidy and fees stay in custody until witnesses agree on the complete set of qualifying accounts. A wallet sends its ML-DSA receipt for that exact parent to witnesses before their intake cutoff. It returns the collected acknowledgements to witnesses before the qualification cutoff. With four validators, three distinct acknowledgements certify arrival. A wallet that registers this certificate with three validators has an inclusion guarantee if at most one validator is faulty. Any three manifest endorsers overlap those three witnesses in at least two identities. An honest witness in that overlap checks its durable qualification log and refuses an omission. The quorum may endorse several complete proposals. SCP chooses one block and the runtime pays its committed set once. [Witness](attendance_witness.mjs) · [Runtime](../../runtime/src/sdk/scp/pages.rs)

The chain authenticates each manifest against the roster active at the earning height. It pays the oldest outstanding parent first, checks at most 64 individual receipts per child, and carries the remaining commitment and escrow forward. It uses the full cohort as the denominator on every page. Each endorsing witness saves the signed receipts before releasing its endorsement. A zero-receipt manifest sends that parent’s escrow to unassigned custody. The 65-wallet test enrolled the accounts with real transactions, exercised a 64-account omission and a cold SDK restart, and recovered receipt 65 from an endorsing witness’s disk. All three SDK observers finalized the same state. [Accounting receipt](verified-v42-paged-attendance.json) · [Private test entry point](native_handoff.py)

**Validator operation.** Each private operator has a signer, SDK database, durable candidate archive, and an ML-DSA witness. It selects a candidate from its own finalized head, verifies the full block locally, exchanges SCP messages through mutually authenticated gateways, and imports the quorum certificate. A returning peer fetches certified bodies by height. The standby test killed a signer with an open slot, started its replacement from a separate primary disk, and verified exclusive access to the original witness. The read-only operator configuration pins the witness identity. A missing witness stops recovery. The fencing test assumes one surviving authoritative volume with working exclusive locks. [Four-host production and 65-wallet payout](verified-v42-autonomous-operators.json) · [Operator service](operator_service.py) · [Signer disk failover](verified-private-signer-failover.json)

**Activation and history.** The private v42 archive runner requires a public founding roster, an independently supplied operator authority, signatures over the release artifacts and exact checkpoint, and the source history digest. It checks those inputs before applying the bridge on the copied database. Three of four disposable operators approved the original genesis, the PoW checkpoint at 27,591, the roster commitment and the future terminal height of 400,000. The archive was restored and read back from block 0. Two private PoW blocks then exercised the upgrade. The signed plan commits to the terminal height. The final PoW hash becomes known when that block is mined. [Archive receipt](verified-v42-authorized-history.json) · [Public test approvals](verified-v42-private-approvals.json.gz) · [Signing input and verification](activation.py)

The combined rehearsal uses `--autonomous --paged-attendance --independent-clients`. The 65 wallets submit real bonds, send signed receipts to three distinct remote witnesses through the configured gateways, and recover both pages from the finalized chain. The controller submits wallet work and interrupts one operator. Each operator chooses its own blocks, gathers attendance approvals, verifies its own state and obtains any missed certificates from peers.

To repeat on this checkout with the retained private build, use a fresh output directory. The Docker images and operator tools must already be available locally.

```sh
e=substrate/localnet/scp_handoff
b=.runs/private-scp-v42
python3 "$e/native_handoff.py" --autonomous --paged-attendance --independent-clients \
  --bin "$b/build" --wasm "$b/build/successor.wasm" \
  --signer "$b/operator-tools/signer-host" --mesh-binary "$b/operator-tools/signer-linux" \
  --output /private/tmp/silt-operator-repeat
python3 "$e/activation.py" --build "$b/build" --history "$b/history.json" \
  --authority "$b/authority.json" --approvals "$b/approvals.json" --successor-version 42
```

## Mainnet SCP delivery plan

The target is continuous mainnet history from genesis, mining through 400,000, then automatic SCP finality from 400,001. An ordinary operator can bond 10 SILT, qualify through attendance and receive a share for a qualifying final vote. The founding key bootstraps the first block. Subsequent membership follows the chain rules. This is the proposed release plan as of December 6, 2026. The production activation height for the preparatory upgrade and the release hashes are assigned after rehearsal.

### 1. Make the reward deadline observable on-chain

**Owner** — Protocol and runtime engineering

For the rehearsal, a vote for finalized block H earns one share if its valid signed proof is recorded by the end of H+2. Seed the list with the verified votes carried in a canonical parent-proof commitment in H+1, allow any node to submit omitted votes through H+2, and pay from escrow in H+3. Use the first finalized commitment even when peers possess different valid certificates for H. Deduplicate by chain, block hash, height and eligible account. Local clocks can drive retries. Use chain-recorded attendance for next-roster eligibility and publish its timing, missed-vote and re-entry examples.

Pass when the 50/50 cutoff replay advances, 67 available accounts out of 100 can advance without waiting for 33 absentees, and every verifier reproduces the recipient list, escrow and supply. Test a voter omitted by one proposer, inclusion at both boundary heights, a duplicate and a proof for a different block. A proof that misses canonical inclusion misses the reward. Measure that tradeoff under congestion before freezing the window length.

**Private v44 result.** In a new private chain, two signer processes split the roster 50/50. One observed 100 final votes for block 400,004 and the other observed 99. Four separate SDK databases finalized the same child containing 99 votes. The next block recorded the omitted vote, and 400,007 paid all 100 accounts 0.0025 SILT each. Only 67 signers participated at 400,005 through 400,007 while the roster still numbered 100. Issuance, current and delayed escrow, and all 100 balance changes at the two tested payouts reconciled. The archive rejected a real vote beyond H+2. The fixture used one physical Mac and a test driver to deliver ballots and build the candidate. Independent operator load, automatic proof relay and inclusion under congestion remain to be rehearsed. [Cutoff and accounting results](verified-v44-cutoff.json) · [Four-node fixture](bonded_cutoff_sdk.py) · [Cold archive check](bonded_cutoff_balances.py)

### 2. Ship an unattended validator

**Owner** — Node and signer engineering

From a fresh install, run one service using the native PQ peer transport. It discovers peers, syncs, validates proposals, records its signing decision durably, votes, resends after reconnect, submits eligible proofs and recovers unpaid work after a restart. Demonstrate a crash immediately before and after persisting a signing decision, standby takeover with exclusive key use, a returning node catching up and a scheduled key replacement. Publish what stays bonded and which key can sign at each rotation height.

Pass when restarted instances cannot sign conflicting values and can resume without a coordinator or manual ballot delivery.

For private design review, retain one permanent bond and one voting seat per account when replacing its online signing key. A separately held account key would authorize the replacement, the new key would prove possession, and the finalized parent roster would determine the first height at which it can sign. Validate delayed proofs with the keys eligible at the original vote height and pay the bonded account. The owner-key recovery policy and production authorization are separate decisions. The v44 cutoff fixture still uses the account key itself for voting.

The private founder crashed mid-vote at 400,001. A standby with the surviving signing journal resumed the same proposal and refused a concurrent signer. Four databases agreed on the resulting block and payout. A separate SDK restart accepted exactly the previously selected block after its slot expired and rejected a sibling. Losing both the only available signing key and its recoverable state is outside these tests. [Founder recovery](verified-v44-founder-recovery.json) · [Restarted SDK](verified-v44-vote-restart.json)

In private v45 a bonded owner scheduled a new ML-DSA voting key. Four databases agreed on the change at 400,009. The importer rejected the incoming key one height early and the departing key at activation. The original account received the new key’s first reward at 400,012. The native wallet verified 12 certificates and the original account’s bond. A sole validator needs its current signing capability until the chain finalizes the change. [Voting key rotation](verified-v45-voting-key-rotation.json)

### 3. Prove the supported operating range

**Owner** — Engineering and rehearsal operators

Start with one founder, then exercise the actual one-to-two and two-to-three admissions. With the current strict threshold, two accounts require two votes and three require three. The private v44 rehearsal admitted one, then two, then three accounts. With one of two or one of three signers isolated, the online group could not advance. Restoring communication finalized the pending block. The importer separately refused one-of-two and two-of-three certificates. [Founding outage results](verified-v44-founding-outages.json)

Also run 100 accounts spread 25 per machine on four machines with separate power and network dependencies, including independently administered hosts. Remove one host, then partition two against two and reconnect. Use a proposed soak of 1,000 consecutive finalized blocks at 100 and again at 128 with all accounts online, rotating proposers and including ordinary transfers and subnet activity. Record block intervals, proof-inclusion delay, missed rewards, CPU, RAM and bytes per block.

Pass when a surviving quorum advances, both minority halves retain one common history, all payouts reconcile, and a 129th applicant gets a deterministic outcome without invalidating blocks or stranding an unexpected bond. Publish the measured limit and node requirements. A 128-account launch would be a bounded first release. If every bonded account must be immediately eligible above that count, implement and benchmark a larger or paged roster before launch.

A private v44 Mac and a resource-capped Droplet ran 50 voting accounts each over native PQ peers. An initial run stalled at 400,025. The repeat persisted the selected candidate on each SDK before voting, waited for both validations and used a 15-second ballot timer. Both nodes finalized the same nine blocks. A batch of 79 transfers and 20 buy orders cleared in four blocks. All 20 buyers received alpha, the seller canceled the remaining 600,000 grains, and every expected voting recipient was credited. Median observed submission-to-finality latency was 39.784 seconds and the 95th percentile was 60.945 seconds. Both machines belonged to one operator. [Two-machine results and remote archive readback](verified-v44-two-machine-market.json)

Five distinct private accounts exercised subnet ownership, mining, validating, staking and chain voting. The subnet used synthetic graded work. The owner and permitted validator both backed the miner in the recorded paying round. The validator’s gross dividend and the delegator’s earned alpha overlap economically. The 10 SILT participation bond and chain vote rewards are denominated in SILT. [Five-role receipt](verified-v44-five-roles.json) · [CLI dual balances](verified-v44-cli-dual-assets.json)

### 4. Build an upgrade that operators can install ahead of time

**Owner** — Release and client engineering

Implement the v33-to-production-SCP bridge for the original signed Live spec. Anchor the release to an already verified PoW checkpoint and schedule a future bridge height B below 371,200. Verify ancestry and the predecessor runtime at B. The current private builder requires the hash of B−1 at build time. Replace that dependency so operators can install one release ahead of B. Bind the genesis, checkpoint, B, release hashes, founding account and one-time upgrade authority in the signed manifest. Use the production authority and signature domain.

Specify fork choice and durable locking at the terminal PoW parent, including what happens when nodes see different 400,000 candidates. Ship native and browser wallet verification for compact SCP certificates and parent-state roster changes, plus working balances, transfers, subnet registration and exchange transactions. Verify how the existing steward authority performs a later authorized upgrade under SCP.

#### CLI, wallet and extrinsics sign-off

The v42 command inventory is the regression baseline. It records 219 standalone Silt command paths, including 107 with a finalized write. The 370-row ledger classifies upstream dispatches. For the successor, export the candidate's own runtime metadata and diff it with v42 by pallet and call index, encoded arguments, authorization, fees and events. Map each change to its SDK, CLI or wallet caller, including the node-created consensus calls. Run the affected paths through installed packages. Retain previews, encoded calls, resulting finalized state and expected refusals for retired operations. Run an unchanged transfer, subnet registration, funded order and cancellation as regression controls. [v42 command and dispatch inventory](../parity_catalog/V42-BROADER-PARITY.md)

Wallet 3.7.9 is the signed public PoW-era release. A disposable browser upgraded from the signed 3.7.8 ZIP, reopened the existing vault, retained the address and balance, and read mainnet genesis and indexed history through the pinned post-quantum channel. A different valid ML-DSA certificate for the same hostname failed verification. The downloaded ZIP matched the tested package and its checksum verified under the founding public key. [Signed wallet release](https://github.com/project-silt/wallet/releases/tag/v3.7.9) · [Browser results](verified-mainnet-wallet-379.json)

The published Apple Silicon CLI rc4 predates private v43. In the checkout, `siltcli verify-scp-finality` verified every certificate from 400,001 through 400,009 on the private v43 archive. Each compact certificate used a roster proven against its already verified parent. At every height the CLI also verified the returning account’s bond, balance, next-block eligibility and recorded gross vote payment against the certified state root. The public CLI release still predates these commands. An under-threshold certificate, a certificate from another height, a wrong parent, a substituted roster witness and an empty trie proof all failed. At the outer dispatch level, v43 replaces the v42 node-created paged inherent with a bonded inherent. [CLI and proof replay](verified-v43-cli-finality.json) · [Reproduce the replay](replay_bonded_wallet.py) · [Metadata comparison](verified-v43-wallet-metadata.json) · [Published CLI](https://github.com/project-silt/silt/releases/tag/siltcli-1.0.0rc4-macos-arm64)

The isolated Apple Silicon CLI wheel read the two-machine archive at 400,031. Its balance and subnet balance commands showed 0.071970337 SILT and 0.000040000 LOAD for the same address and block. On the v45 chain its status and verified proof showed the same owner, next voting key and delayed payout. The test selected the separately built private native verifier with `--wallet-bin`. The signed public browser extension 3.7.9 limits its private runtime support to v42. [Installed CLI readback](verified-v45-installed-cli.json)

For SCP sign-off, install the candidate CLI and extension from their release artifacts. Exercise the 10 SILT bond, attendance and eligibility, finalized votes and payout displays, transfer and catch-up through a roster change. An observer or ordinary wallet can inspect a validator's participation without taking custody of its signing key. Verify compact certificates against the authenticated roster from the parent state. Reject the wrong parent, signer set and insufficient signatures. Confirm signing availability and all status/help text at the last PoW block and first finalized SCP block. Publish the signed packages and the matching receipts.

### 5. Rehearse the exact release

**Owner** — Engineering and operators

Replay a fresh, stopped mainnet archive from block zero, verifying execution, history and state. Separately run a disposable boundary rehearsal with the same release logic through B, 400,000, 400,001 and subsequent payout and roster changes. Label any accelerated or seeded heights. Boot a clean node and wallet and compare hashes against a retained archive. Reject an altered manifest, wrong genesis or checkpoint, conflicting terminal parent, a private-chain proof, under-threshold certificate, and tampered payout.

The v44 and v45 private archive replays used the same mainnet PoW history from genesis through 61,233. A separate full-sync node checked the canonical sequence and block bodies. On isolated forks, disposable operator signatures authorized the preparatory upgrade at 61,234 and both forks mined 61,235. The v45 wallet-verifiable 400,000 handoff and rotation used a separately seeded private chain. Production scheduling, authority and installation still require sign-off. [v44 archive replay](verified-v44-archive-bridge.json) · [v45 archive replay](verified-v45-archive-bridge.json) · [Authorization checks](verified-v45-archive-authorization.json)

Exercise restart just before and after each transition. Publish artifact hashes and the signed observations for the candidate that passed.

### 6. Stage and observe mainnet

**Owner** — Lee as release coordinator, authorizing key holders, miner, bootnode and validator operators

Select the actual B with installation margin, verify the proposed production authority against the signed chain configuration, approve the exact rehearsed release and install it before B. Use a dedicated validator account on the always-on Droplet as the proposed singleton founder. Keep an exclusively activated standby. Verify the ordinary 10 SILT bond in canonical state after the bridge and before the mining cutoff.

Check at B that the approved runtime is active and mining continues. At 400,000 compare the terminal hash and founder bond across the miner and observers. At 400,001 verify the certificate on that exact parent in a fresh node and wallet. Track the first payout, independent join and returning signer. Archive the public evidence.

**Release decision.** Start items 1 and 2 now. Bridge authorization, wallet work and archive preparation can proceed in parallel. Freeze the release hashes after the reward and membership rules pass. If the release fails rehearsal, keep its activation unsigned and choose a later valid B while one remains. If the pre-election deadline is missed, reassess the migration against actual chain state. If quorum is absent after the handoff, restore it on the last finalized history. The thresholds, proposed reward window, soak lengths and singleton launch topology have different standing. The threshold is in the current private runtime, while the window, soak and launch topology are recommendations to validate before signing.

The routine steward transaction path in v33 checks for terminal PoW and a PoS stage. An ordinary pre-election steward transaction cannot enact the bridge as written. A production release must explicitly define how operators authenticate and adopt that one-time coordinated upgrade. The private SDK also expects a terminal hash in its anchor. Automatic activation requires nodes to establish that hash safely at the boundary without editing an anchor file or starting a signer by hand.

[Bond and admission evidence](verified-v43-bonded-sdk.json) · [Native partition and reward replay](verified-v43-native-ballots.json) · [Unsigned activation planner](mainnet_activation.py) · [Private bridge builder](build_pow_bridge.py) · [Current bonded roster](../../runtime/src/sdk/scp/bonded.rs) · [Current steward authorization](../../runtime/src/sdk/stewards.rs)

## Release gates

- **Same-chain grade recovery.** A private v42 reproduction retained two same-epoch commitments at 400066. Reopening all four stopped SDK databases recovered one validator from 400062, preserved the 400066 hash and finalized both saved reveals at 400085 and 400089. A separate four-validator rehearsal stopped two operator process groups for 332.53 seconds at 400066, restarted them with their existing witnesses, then finalized the same two pending commitments on that chain. [Full-duration outage and reveal receipts](verified-v42-grade-stall-recovery.json) The original incident retained its logs and commitment hashes but discarded its databases. Its trigger remains undetermined. [Retained-chain recovery](verified-v42-retained-grade-recovery.json) · [Original incident](../parity_catalog/silt42-grade-stall.json) · [Concurrent four-validator replay](#replay-concurrent-grading)
- **Production activation software.** The frozen v42 node refused the signed `silt-mainnet` Live spec in a network-disabled container. Its private handoff accepts only the lab spec. The bridge pins the successor name and cutoff, and the approval verifier signs a private domain. A production candidate needs an operator-approved trust root, release artifacts and height bound to the canonical chain. Rehearse that candidate against an offline copy of the signed Live spec, including rejection of an unauthorized transition. [Offline boot result](verified-v42-release-readiness.json) · [Node guard](../../sdk-node/src/service.rs) · [Bridge](../../runtime/src/sdk/pow_bridge.rs) · [Private approval verifier](activation.py)
- **Canonical history and authority.** The original ML-DSA-65 release signature and pinned public key authenticated genesis. A second stopped PoW backup reproduced the prior hash sequence through 27,591 and extended it to 27,883. Every header hash, parent link and transaction root matched across all 27,884 blocks. A separate December 5 operational receipt recorded a common height of 27,960. Obtain a fresh stopped archive for the authorized transition. The original release key authenticates the PoW release. Actual operators still need to authorize the founding SCP quorum and future activation. [Archive and checkpoint](verified-v42-release-readiness.json) · [Stopped archive verifier](stopped_history.py)
- **Attendance capacity.** The private 40-block run settled all 1,548 receipts. Eight consecutive 64-receipt parents produced zero backlog. Eight 65-receipt parents left eight pages. Eight 32-receipt parents kept that backlog at eight because each used the block's one settlement page. Eight empty parents cleared it. Each nonempty parent adds one page per 64 receipts, rounded up. The measured no-growth envelope from an empty queue is at most 64 per parent with all pages available. Monitor queued pages, age of the oldest unpaid parent and witness availability during the independent-host rehearsal. The 40-block run used controlled witness clocks. [Per-block balances, queue and timings](verified-v42-attendance-capacity.json)
- **Independent operators.** On one physical host, all four autonomous operators agreed after a restart, and three witnesses acknowledged each of 65 paid receipts. A standby with an exclusive witness resumed its saved vote. In a separate v42 run, three successive rosters took over, a returning full node caught up across all three changes, and the native wallet verified its tip. Attendance for the two-of-three roster required all three witnesses under the runtime's attendance quorum rule. The autonomous launcher still accepts flat rosters. Integrate scheduled keys there and repeat unattended production, outage, fencing, key rotation and catch-up on independently administered machines, using their clocks and disks. [Outage and fencing](verified-v42-release-readiness.json) · [v42 rotation proof](verified-v42-quorum-rotations.json)
- **Bittensor compatibility.** All 219 standalone Silt paths and all 298 comparable stock paths have private execution receipts. Cross-chain outcomes are tracked per literal command and each chain's dispatches are tracked separately. [Current counts and scope](../parity_catalog/V42-BROADER-PARITY.md) · [Paired exchange transfer](verified-v42-exchange-transfers.json)

For offline verification of a stopped ParityDB copy, compile the [ordered trie root verifier](archive-body-roots/Cargo.toml) for the Linux container using the SDK build toolchain. Run `stopped_history.py --help` for its inputs. The tool verifies the original signed spec, copies the database into a fresh directory, and runs the reader with Docker networking disabled. It saves the full block export, a root-verifier input stream and a summary. The header and body audit does not replay transaction execution.

If a founding operator roster has yet to be formed, begin with the private rehearsal. Each participating administrator supplies a test endpoint, independently controlled storage for the signer and witness, and public PQ identities for the rehearsal. Have the operators compare checkpoint hashes after each failure and rotation. Retain their independent logs, the oldest unpaid attendance height, the release artifact digests and the final certificate. The production authority can then review that evidence before authorizing a future cutoff and founding public keys on the canonical chain.

To recheck the recorded v40 evidence with the private native wallet, run these from the repository root. The saved anchor identifies this rehearsal only.

```sh
e=substrate/localnet/scp_handoff
python3 "$e/replay_subnet_wallet.py" /path/to/silt-wallet "$e/verified-v40-anchor.json" "$e/verified-v40-subnet-witness.json.gz" --stream-history
gzip -dc "$e/verified-v40-certified-history.ndjson.gz" | /path/to/silt-wallet verify-scp-history "$e/verified-v40-anchor.json" 400021
```

## Rehearse the private grading stall

Use the private four-validator v42 CLI rehearsal with `--cli-partials all --cli-aliases --grade-recovery`. Add `--keep-work PATH` with a new directory to retain the four databases, signer journals, witness files, wallet keys and original reveal files. Keep that directory private. The control process stops two complete operator process groups when their journals reach 400066. It checks all four SDKs throughout the outage, starts the operators on the original disks and verifies that the next certified block extends the stalled hash. Each subsequent reveal consumes one of the two original commitments. [Private fixture invocation](../parity_catalog/V42.md#reproduce-the-comparison) · [Outage checks](grade_recovery.py)

A stopped rehearsal with two outstanding commitments and a maximum finalized height of 400066 can resume with `resume_grades.py`. Pass the retained private directory with `--work`, its private command receipt with `--commands`, the same `--bin`, `--wasm`, `--mesh-binary`, `--cli-wallet` and `--cli-parity-tools` arguments, and a fresh `--output` directory. It reopens all four databases in place and checks the original genesis, certificate and grade commitments before using the existing wallets. The four SDKs independently verify the recovered inclusion hashes. Add `--proof-image silt-localnet:private-scp-v42` to replay the retained certificates with the SCP-capable native wallet offline. The retained-chain run verified every header through the second reveal. [Cold recovery runner](resume_grades.py)

### Replay concurrent grading

The private v42 replay included both original commitments at 400057 and 400061. The wallet read both commitments at 400066 and its immediate child through its pinned PQ RPC. Each of the four signers emitted an externalize vote at all 33 heights from the first commitment through the second reveal. The four signers advanced past 400066 in about 2.9 seconds. The two reveals finalized at 400085 and 400089, and the successor exercised custody at 400161. This replay used a fresh private genesis on one physical host. The cause of the earlier five-minute stall remains open. [Concurrent grading receipt](verified-v42-concurrent-grading.json)

From the repository root, run the grading and custody commands alongside the four Silt workloads that overlapped the incident. The runner uses the original relative launch times. Each workload starts a separate private v42 chain with four online validators and a three-signature quorum. Supply the frozen build directory, the private native wallet executable and the directory containing the pinned PQ RPC tools.

```sh
e=substrate/localnet/scp_handoff
python3 "$e/concurrent_grades.py" "$run_dir" --build .runs/private-scp-v42 \
  --cli-wallet "$wallet" --cli-parity-tools "$pq_tools"
python3 "$e/concurrent_grades_receipt.py" "$run_dir" --output "$public_receipt"
```

Use a new directory for `run_dir`. Its `schedule.json` records actual process start and end times. Each `*-work` directory retains four SDK archives, four operator SQLite databases, the signer checkpoints and the original witnesses. Each operator state directory also contains timestamped signer events and five-second health samples. The `logs` directories under the work and mesh directories hold the SDK, signer-host, witness and gateway output. Keep the entire run directory private because it also contains wallet keys, validator keys and unrevealed grades. The receipt checks the saved grading timeline against each operator archive and replays its certified checkpoints in a network-disabled native wallet.

## Private v43 bonded voting

The opt-in `private-scp-v43` runtime and SDK import queue use the finalized parent state to select voters. The founding signer bonds before the terminal PoW block. An ordinary operator sends the existing signed 10 SILT bond transaction, then signs a check-in for a finalized parent. Once included, that check-in qualifies the account for the following slot. Each eligible key has one vote. A verified final vote also establishes attendance. Because votes settle in the child block, a newly admitted account gets its first opportunity to vote before inactivity can remove it.

The SDK verifies compact finality certificates by reconstructing the canonical ML-DSA externalize statements for the executed header. The child runtime independently verifies the paid voters and a quorum seal over their ordered identities. This lets a node import with a minimum certificate while the child pays every member of the sealed cohort. The 100-account experiment used a 12-second collection window measured from each signer's observation of quorum. Receipts are bound to the genesis, parent and height. The later native-connection test below exercised partition recovery and found a reward-window disagreement that can stall settlement. The current private roster limit is 128.

The [two-machine receipt and balance replay](verified-v43-bonded-sdk.json) record 99 accounts on the Mac and one on the observer Droplet. Both machines executed the same SDK binary with separate databases. The returning SDK caught up through signed block imports after its private container restarted. A test coordinator transported proposals and ballots over SSH and deliberately stopped one participant. This exercised controlled outages, rather than automatic discovery or autonomous operation on a public network.

For the local run, build the runtime Wasm and SDK binary with `private-scp-v43`, plus the SDK example with `private-scp-fixture`. Build the disposable SCP test signer in `prototype/silt-scp/consensus` with `go test -c` and the anchor utility with `go build`. Pass those paths to `native_handoff.py --bonded-sdk-host HOST_TEST_BINARY --signer ANCHOR_UTILITY --bin SDK_BINARY_DIRECTORY --wasm PRIVATE_WASM --output NEW_DIRECTORY`. For the distributed fixture, `--bonded-peer` takes the SSH alias and disposable remote signer path. `--bonded-replica` enables the second SDK. The remote launcher expects a private directory containing the SDK executable, guest libraries and qemu-aarch64-static. It uses Docker with networking disabled. Keep all fixture seeds private.

With a retained distributed work directory, Python 3.12+ can run `bonded_audit.py --work WORK --receipt OUTPUT/bonded-votes.json --bin SDK_BINARY_DIRECTORY --output AUDIT_JSON`. It restores the stopped PoW checkpoint, truncates detached certificates to the minimum quorum, imports the original bodies, checks malformed proofs, and compares all 100 balances across five payouts.

### Native connections, partition recovery and late votes

On December 6 the Mac and observer Droplet ran separate v43 SDK databases from a stopped private checkpoint at 400,008. Each machine ran 50 bonded signers through its local SDK. Both observed the same parent while the peer TCP connection was cut. Removing the test firewall rule let the same native peers reconnect. Their queued ballots traveled over litep2p. Both finalized 400,009 and 400,010 with matching hashes. Each machine compared all 100 balances. The 99 on-time accounts shared 0.25 SILT for 400,009. The other account’s authenticated vote arrived after both 18-second windows closed and earned zero. It voted on time at 400,010. The driver waited for all 100 eventual votes before submitting a 67-signature certificate. [Two-host receipt](verified-v43-native-ballots.json) · [Private signer driver](bonded_native_peer.py)

A separate verification-only replay used the 100 actual final votes from 400,010. The Mac saw one vote before its local cutoff and the observer saw it afterward. The Mac rejected the 99-name payout list for omitting a timely voter. The observer rejected the 100-name list for including a late voter. Each list could collect at most 50 approvals under these observations, below the required 67. The replay produced no new signatures. Agreement on the next payable voter list under uneven delivery is an open production requirement. [Replay driver](bonded_cutoff_replay.py)

The release still needs a production v43 bridge for the signed Live spec, a browser release that verifies bonded v43 proofs, an unattended signer with durable restart and key recovery, and a sustained load rehearsal with independent operators. The current mainnet plan schedules the bridge before the earliest legacy election at 371,200. The last PoW block is 400,000. The founding quorum must be able to finalize 400,001 on that exact parent. [Activation planner](mainnet_activation.py) · [Release gates](#release-gates)

## Bonded v45 release status

The private founding signer kept a durable signing journal, finalized the first SCP block on its pinned last PoW block, recovered after its process was killed and resumed after its SDK node restarted. The rehearsal reached 400,009 on one machine. It used a disposable signing seed and a single voter. A separate private run exercised owner-authorized key rotation and paid the original bonded account. The installed CLI verified the rotation and payout. The Chromium finality worker also verified every certificate across the rotation, rejected an omitted certificate and a mismatched parent roster proof, and rejected an older checkpoint after a reload. [Founder recovery](verified-v45-unattended-founder.json) · [Rotation](verified-v45-voting-key-rotation.json) · [Installed CLI](verified-v45-bundled-cli.json) · [Browser verification](verified-v45-browser-bonded.json)

The private client rehearsal uses a fresh account in an unpacked browser wallet and an installed CLI wheel with its own verifier. Each sends SILT and places a funded bid on the private SDK. The test compares the browser’s transaction hashes with the extrinsics in the canonical blocks and reads each maker’s remaining order. The wallet displays the permanent bond separately from spendable SILT and identifies a proved vote payout by its earning and payment blocks. [Client rehearsal](holder_clients.py) · [Client results](verified-v45-client-payments.json) · [Portfolio acceptance plan](../../../docs/audit-clients.md#silt-and-alpha-portfolio-acceptance-plan)

The offline release check verified the founding signature on the archived Live spec, its genesis and the v33 runtime hash. With those inputs it rejected the private v45 successor. A read of the running mainnet node returned block 62,310 on v33. [Live preflight](verified-v45-live-preflight.json)

### Remaining mainnet gates

| Gate | Evidence required for completion |
| --- | --- |
| Production signer and open admission | Launch from the operator’s protected voting key, admit another bonded operator through normal node connections, switch voting keys at the authorized height, and recover with the original account’s bond and payout destination. The production signer passed automatic admission and restart in the mixed-architecture rehearsal. Independent operators can repeat the same outage checks on their own machines. |
| Preparatory runtime and automatic terminal selection | Build and authorize a production successor for the signed Live spec. Bind the mainnet genesis, archive checkpoint, deployment height, actual release hashes and founding key. Check the future upgrade before 371,200. Rehearse the same public artifacts on a fresh isolated archive. From the preinstalled configuration, select the canonical 400,000 parent and prove the first SCP block finalizes on it without supplying a new hash by hand. Test refusal for a different parent, build, key and approval. The existing private bridge names the lab runtime. |
| Client packages | Carry the verified bonded mode into the current public wallet and CLI packages. Pin the production chain and trust data, verify an in-place wallet upgrade and reproduce finality, payout, transfer and funded order through the actual release candidates. |
| Operator installation | Check the founding public identity, authorize the release, verify what was installed on the public node and validate the 10 SILT bond before the mining cutoff. At activation, record both canonical block hashes and the first payout. |

### Founding account setup

Create a dedicated encrypted ML-DSA-65 account in the operator’s own Terminal. The public export is sufficient for plan preparation. The permanent participation bond must be funded separately once the approved mainnet path supports it. From the repository root, the locally tested private tooling can create the account and export the public identity in one command.

```sh
python3 substrate/localnet/scp_handoff/export_founder.py --create \
  --cli .runs/scp-v44-cutoff/bundled-install/bin/siltcli \
  --wallet-bin .runs/scp-v44-cutoff/bundled-native/silt-wallet
```

The command prompts locally for an encryption password when creating a new account. It reuses an existing account at the chosen path. The public file is `~/silt-mainnet/keys/accounts/founding-validator/founder-public.json`. Keep the encrypted key files, offline backups and passphrase private.
