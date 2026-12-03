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

An intermediate build with the same Wasm also completed the matched run. The final host checks a fresh ballot against its arrival time and limits the time a proposer spends starting optional transactions. The table reports the final executable. A build shared the Docker host during part of the control and intermediate measurements. [Intermediate host record](verified-aligned-precheck.json)

## Conditions and checks

Each validator adds 100 ms of outbound delay on both peer interfaces. Five TCP round trips between validators confirm that the delay is active. One validator starts with its wall clock 350 ms ahead. After it reconnects, the runner waits eight additional finalized heights, then observes 48 intervals. It switches the same running process to 350 ms behind and observes another 48 intervals. A readback from inside the node confirms the two offsets and the same process ID at reversal. Its monotonic timeout clock stays untouched.

During each phase, a separate funded wallet sends 0.01 SILT to another account. On the final candidate, a 32-transfer burst follows those two windows while the slow clock and network delay remain active. The runner requires final inclusion and checks the sender’s successive nonces, both account balances and each fee. Each finalized height must extend the previous hash and advance the slot. The runner independently checks its two voting phases, scheduled issuance and actual per-signer reward split. A payment’s fee is credited alongside that height’s subsidy. All five nodes independently read back every measured block hash and all four reward credits.

The observer polls every 50 ms. The encoded slot number locates the scheduled three-second interval. The time between two finalized arrivals also includes block construction, voting and network delivery. All nodes share one Docker host. The burst tests a short period of transfer activity.

## Reproduce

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
```

To check compatibility, start a network with the earlier runtime and join it with the current node after its first staking blocks. The test compares each finalized block, its state root and cumulative issuance across the handoff. [Replay record](verified-aligned-legacy-replay.json)

```sh
python3 substrate/localnet/cadence_rehearsal/replay_unslotted.py \
  --wallet "$SILT_WALLET_BIN" --output existing-network.json
```
