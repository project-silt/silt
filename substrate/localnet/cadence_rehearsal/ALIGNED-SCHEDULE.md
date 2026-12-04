# Comparing the staking schedule under clock skew

Two fresh local networks use the same four-validator election, three-signature quorum, observer and economic rules. The control uses the earlier shared-slot experiment. The candidate selects aligned slots at genesis and reserves a window inside each three-second turn for fresh proposals. Both start with mining. The measurement begins after the first staking block.

## Measured results

| Schedule | Clock on one validator | Median finalization interval | 95th percentile | Longest interval | Unused slots in 48 intervals |
| --- | --- | ---: | ---: | ---: | ---: |
| Earlier shared-slot experiment | 350 ms ahead | 3.010 s | 3.364 s | 3.387 s | 0 |
| Earlier shared-slot experiment | 350 ms behind | 3.003 s | 3.517 s | 3.580 s | 0 |
| Aligned proposal window | 350 ms ahead | 2.987 s | 3.416 s | 3.527 s | 0 |
| Aligned proposal window | 350 ms behind | 3.012 s | 3.429 s | 3.564 s | 0 |

On the final candidate all five nodes agreed on **99 consecutive heights and consecutive slots** from block 43 through 141. The validator with the adjusted clock signed all 99 final certificates. Block 139 included the entire 32-transfer burst. The 99 heights issued **24.75 SILT**. The wallets paid **0.034 SILT** in fees for 34 transfers. The four validators’ spendable balances rose by exactly **24.784 SILT** in total.

Both schedules used every slot in the 96 matched intervals with the validator online. The observer's median time from the start of a slot to finality was about 1.2 seconds on the control and 2.0 seconds on the final candidate. The candidate waits for its proposal window to give other validators time to enter the slot. These local trials establish accounting and agreement under the measured conditions. They do not establish faster observed finality or a lower field miss rate. [Control per-height record](verified-live-offset-control.json) · [Final candidate per-height record](verified-aligned-live-offset.json)

In a separate run we stopped the validator scheduled to propose block 42. One turn went unused. Three validators finalized the height in the first recovery round, **6.009 seconds** after its parent. Its child paid only those three for signing it. The returning validator signed block 45, and all five nodes agreed at block 49. Each of the 15 audited heights paid once. [Missing proposer and restored signer](verified-aligned-missed-turn.json)

In a longer outage, one of the four validators stayed offline throughout blocks 42–73. The other three finalized all 32 blocks in 119.881 seconds, averaging 3.746 seconds per block. The absent validator was due to propose eight times. Each time, one three-second turn passed empty before a replacement finalized the block. The other 24 heights used consecutive slots. A signed transfer of 0.01 SILT finalized in recovery block 58, 6.129 seconds after its parent. The 32 blocks issued 8 SILT and distributed the 0.001 SILT transfer fee. The returning validator signed block 74. Through block 78 all five nodes independently reported the same hash and reward credits for each measured height. [Sustained outage and transfer record](verified-aligned-sustained-outage.json)

An intermediate build with the same Wasm also completed the matched run. The final host checks a fresh ballot against its arrival time and limits the time a proposer spends starting optional transactions. The table reports the final executable. A build shared the Docker host during part of the control and intermediate measurements. [Intermediate host record](verified-aligned-precheck.json)

## Recovery with a slow observer

This trial adds a sixth node. It receives blocks and has no vote. Its outbound network traffic takes an extra 1.7 seconds. A separate observer on a fast connection measures finality. After six baseline intervals, one elected validator goes offline. A funded wallet sends a transfer during the outage. The runner checks the slow observer's connections when the transfer finalizes. All six nodes must ultimately agree on the entire measured block and reward history.

On the original node, the five fully observed intervals with every validator online had a median of 11.836 seconds. During the eight-height outage the longest interval was 54.151 seconds. The validators sometimes waited for the slow observer when exchanging retry messages and announcing an already finalized block. They also depended on a background network task to clear locally finalized proposal data before signing the next proposal. The corrected node can authenticate a retry quorum, announce the certificate to peers, and clear one bounded page of locally finalized data without waiting for that observer. [Original node](verified-slow-observer-prior.json) · [Intermediate node with expedited retry and announcement](verified-slow-observer-dispatch.json)

With the corrected node, the same five fully observed baseline intervals had a median of **3.033 seconds**. With one validator offline throughout heights 45–56, all nine online proposers delivered in their assigned turn. The three replacement blocks arrived **6.358, 5.892 and 5.988 seconds** after their respective parents. Each used one extra slot. The 12 heights issued **3 SILT**, and a 0.01 SILT transfer finalized at height 51 with a 0.001 SILT fee. During restart, one more turn went empty at height 57, which included the returning validator’s signature. Heights 58–61 then used consecutive slots. All six nodes returned matching hashes and reward histories through height 61. The observer’s first snapshot can occur partway through a block, so the baseline interval summaries omit its first partial measurement. [Corrected node, per-height payments and timing checks](verified-slow-observer-recovery.json)

All tests ran in local Docker. Part of the original measurement overlapped a build. The durations are examples from these runs. The corrected run also checks the slot and proposer for every height from the baseline through the outage. The runtime Wasm was identical across all three binaries.

## Conditions and checks

Each validator adds 100 ms of outbound delay on both peer interfaces. Five TCP round trips between validators confirm that the delay is active. One validator starts with its wall clock 350 ms ahead. After it reconnects, the runner waits eight additional finalized heights, then observes 48 intervals. It switches the same running process to 350 ms behind and observes another 48 intervals. A readback from inside the node confirms the two offsets and the same process ID at reversal. Its monotonic timeout clock stays untouched.

During each phase, a separate funded wallet sends 0.01 SILT to another account. On the final candidate, a 32-transfer burst follows those two windows while the slow clock and network delay remain active. The runner requires final inclusion and checks the sender’s successive nonces, both account balances and each fee. Each finalized height must extend the previous hash and advance the slot. The runner independently checks its two voting phases, scheduled issuance and actual per-signer reward split. A payment’s fee is credited alongside that height’s subsidy. All five nodes independently read back every measured block hash and all four reward credits.

The observer polls every 50 ms. The encoded slot number locates the scheduled three-second interval. The time between two finalized arrivals also includes block construction, voting and network delivery. All nodes share one Docker host. The burst tests a short period of transfer activity.

## Reproduce

### Compare two public networks

On December 3, 2026, each of these pairs of consecutive blocks spanned one unused slot. The canonical headers contain the slot numbers. The timestamp calls in the blocks give the elapsed time.

| Network | Slot duration | Parent and child | Time between block timestamps |
| --- | ---: | --- | ---: |
| Bittensor Finney | 12 s | [9,640,558](https://taostats.io/block/9640558/extrinsics) → [9,640,559](https://taostats.io/block/9640559/extrinsics) | 24 s |
| Polkadot relay chain | 6 s | [34,148,241](https://polkadot.subscan.io/block/34148241) → [34,148,242](https://polkadot.subscan.io/block/34148242) | 12 s |

Finney uses Aura to schedule block producers. Polkadot’s BABE gives each slot a secondary author as well as any primary authors selected by lottery. A scheduled author still has to deliver its block. GRANDPA finalizes blocks separately. These two examples establish that a turn can go unused on either mainnet. The cause of each gap and the moment an observer saw finality are unknown. The Silt outage measurement above times when its observer saw successive blocks become final. [Bittensor runtime](https://github.com/RaoFoundation/subtensor/blob/main/runtime/src/lib.rs) · [Polkadot’s description of BABE](https://developers.polkadot.com/blog/polkadot-consensus-part-3-babe/) · [Polkadot consensus and finality](https://wiki.polkadot.com/learn/learn-consensus/)

Run the verifier from the repository root. Each command checks both header hashes, the parent and child heights, the slots and the timestamps against the public RPC. Omit `--online` to verify the saved records offline. [Finney record](finney-missed-slot.json) · [Polkadot record](polkadot-missed-slot.json)

```sh
python3 substrate/localnet/cadence_rehearsal/check_finney_slot.py --network finney --online
python3 substrate/localnet/cadence_rehearsal/check_finney_slot.py --network polkadot --online
```

### Reproduce the Silt runs

From the repository root, use the earlier shared-slot fixture for the control and the aligned-slot operator image for the candidate. Build the final candidate using the [operator build instructions](../../../packages/silt-testnet/docker/README.md). Select fresh output paths. The wallet and custody binaries must be in the same host directory. The `silt-test:local-netem` helper uses iproute2 as described in the [earlier soak rehearsal](SHARED-SLOT-SOAK.md).

```sh
python3 substrate/localnet/cadence_rehearsal/shared_soak.py \
  --runtime-version 32 --image silt-sdk:shared-slots-v32 --live-switch \
  --steady-blocks 48 --delay-ms 100 --offset-ms 350 --wallet "$SILT_WALLET_BIN" \
  --output control.json
python3 substrate/localnet/cadence_rehearsal/shared_soak.py \
  --runtime-version 33 --image silt-sdk:aligned-slots-v33-final --live-switch --burst-transfers 32 \
  --steady-blocks 48 --delay-ms 100 --offset-ms 350 --wallet "$SILT_WALLET_BIN" \
  --output candidate.json
python3 substrate/localnet/cadence_rehearsal/missed_turn.py \
  --runtime-version 33 --image silt-sdk:aligned-slots-v33-final --wallet "$SILT_WALLET_BIN" \
  --output missed-turn.json
python3 substrate/localnet/cadence_rehearsal/missed_turn.py \
  --runtime-version 33 --image silt-sdk:aligned-slots-v33 --wallet "$SILT_WALLET_BIN" \
  --offline-blocks 32 --transfer --output sustained-outage.json
```

To exercise the slow observer, use the same earlier image for that peer in both runs. The final command checks that each online proposer's block used its turn and that replacing an offline proposer cost at most one empty turn. It also records the heights of any exceptions.

```sh
python3 substrate/localnet/cadence_rehearsal/missed_turn.py \
  --runtime-version 33 --image silt-sdk:aligned-slots-v33 --wallet "$SILT_WALLET_BIN" \
  --slow-observer-image silt-sdk:aligned-slots-v33 --slow-observer-ms 1700 \
  --offline-blocks 8 --transfer --output observer-control.json
python3 substrate/localnet/cadence_rehearsal/missed_turn.py \
  --runtime-version 33 --image silt-sdk:aligned-slots-v33-r1 --wallet "$SILT_WALLET_BIN" \
  --slow-observer-image silt-sdk:aligned-slots-v33 --slow-observer-ms 1700 \
  --offline-blocks 12 --transfer --expect-only-offline-misses --output observer-recovery.json
```

To check compatibility, start a network with the earlier runtime and join it with the current node after its first staking blocks. The test compares each finalized block, its state root and cumulative issuance across the handoff. [Replay record](verified-aligned-legacy-replay.json)

```sh
python3 substrate/localnet/cadence_rehearsal/replay_unslotted.py \
  --wallet "$SILT_WALLET_BIN" --output existing-network.json
```
