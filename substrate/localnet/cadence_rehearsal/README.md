# Timing the next staking block

This local experiment tests whether Silt can keep a three-second rhythm by counting time spent building and certifying one block toward the wait for the next. It starts after the same PoW-to-NPoS handoff as the ordinary v31 localnet.

In the stock node, each validator first sees the next staking height and starts a new three-second timer. The leader then constructs the block, requests prepare and commit signatures, and shares the certified block. The trial times the next height from the first instant that validator was actually eligible to work on the preceding height. Each validator waits at least three seconds between these instants. At startup, after skipping a height, or after missing the time window, it waits a new full period. A stale request for an older height cannot move its timer backward. Every proposal still extends the locally finalized parent and uses the existing quorum, reward rules and late-signature grace period.

These are local timers. A network-wide slot number or a synchronized wall clock would require a separate design. If too few elected validators can communicate, finality must wait.

## How a fixed slot schedule behaves on Finney

Bittensor's Finney network uses twelve-second Aura slots. On December 3, 2026, block 9,640,558 had timestamp 09:39:36 UTC and block 9,640,559 had timestamp 09:40:00 UTC. Their Aura slot numbers were 149,690,898 and 149,690,900. One slot passed without a block. These timestamps are part of the blocks and do not measure when an observer learned finality. [Parent block](https://taostats.io/block/9640558/extrinsics) · [Child block](https://taostats.io/block/9640559/extrinsics) · [Aura slot rules](https://docs.rs/pallet-aura/latest/src/pallet_aura/lib.rs.html)

The [sample](finney-missed-slot.json) records the two headers and their first extrinsics from Bittensor's public node. The offline check recomputes both header hashes, verifies the parent link and compares the header slots with the recorded timestamps. The online check also verifies each timestamp against its canonical finalized block. It needs a connection to Finney and reads public data only.

```sh
python3 substrate/localnet/cadence_rehearsal/check_finney_slot.py
python3 substrate/localnet/cadence_rehearsal/check_finney_slot.py --online
```

## Experimental three-second NPoS slots

The [shared-slot fixture](shared_slots/README.md) implements this approach on a disposable v32 chain. The [missed-proposer rehearsal](MISSED-TURN.md) compares it with the stock v32 node.

Give every validator the same numbered three-second windows for proposing a child of the latest certified parent. Record the slot in the proposal that validators sign. A fresh proposal must advance its parent's slot. At handoff, establish the first staking slot against the certified terminal PoW block. The network's existing checkpoint and quorum rules still apply.

If a proposal has already gathered a quorum of prepare votes, its slot can pass while the validators finish certifying that same block. A timeout uses the existing quorum-based change of leader for that height. Merely seeing a later time on one clock cannot discard a prepared block or authorize a second reward. Empty slots have no height, block subsidy or effect on the halving schedule.

A release implementing slots needs explicit header and import rules and a versioned activation. A node syncing history must accept valid old certificates. For live proposals it should defer ones ahead of its clock within a defined tolerance. Test independent clock drift and rollback, a delayed proposer, quorum loss and recovery across slot boundaries, loaded blocks, and restart from disk. Measure the fraction of missed slots and the 95th and 99th percentile time from transaction submission to finality at independent observers before selecting the shipping scheduler.

## Recorded results

One observer measured consecutive finalized block arrivals. Each condition covered 24 intervals with four validators, using sequential runs on the same Docker host and the same light workload.

| Validator outgoing delay | Stock mean | Trial mean | Stock 95th percentile | Trial 95th percentile | Trial maximum |
| --- | ---: | ---: | ---: | ---: | ---: |
| No added delay | 3.390 s | 3.057 s | 3.485 s | 3.142 s | 3.237 s |
| 40 ms | 3.843 s | 3.063 s | 4.064 s | 3.313 s | 3.429 s |

Across the two trial windows, the observer checked heights 35–58 and 60–83. The sampled blocks credited exactly 12 SILT in total across the elected participants. The control and trial used the same runtime Wasm with SHA-256 `3b1b5153b8027c8d145068ceb52a472890484c381d846f8ea6ece5bb22d699fe`. Both receipts identify the Docker images. The trial also records both node binary hashes. [Stock observations](../verified-sdk-v31-best-finality.json) · [Experimental observations and credits](verified-v31-pacer.json)

These measurements cover finalized arrivals at a single observer. On these networks the best block and finalized block often appeared during the same polling cycle. Measuring the full journey from a submitted trade to finality requires a separate transaction workload. Larger committees, sustained full blocks, mixed-version validators, restarts, network loss, partitions and independently hosted nodes remain important before adopting the experiment.

## Repeat the measurement

Use a checkout with the updated timing runner, local Docker, and the frozen v31 control and network-shaping images. The build script exports the node sources from the v31 Git revision recorded in the receipt and applies the experiment only to that temporary copy. It checks that the trial image adds a single filesystem layer to the control. The runner checks the node binary hashes differ and that the runtime Wasm in both images matches the reviewed v31 hash.

From the repository root, run the control, build, then run the trial. Reserve the host for one measured chain at a time. Set `SILT_SOURCE_REPO` to the checkout containing the frozen revision if necessary. For a machine with cached compiler, dependencies and images, set `SILT_BUILD_OFFLINE=1` to disable network access in Docker build steps.

```sh
out=$(mktemp -d)
python3 substrate/localnet/sdk_finality_timing.py --samples 24 --poll 0.05 --output "$out/stock.json" local --seats 4 --delay-ms 40 --image silt-sdk:key-migration-v31-reviewed
sh substrate/localnet/cadence_rehearsal/build.sh
python3 substrate/localnet/cadence_rehearsal/run.py --output "$out/trial.json"
```

The timer tests can also run without Docker. They exercise first startup, restart, height changes, stale requests, late wake-ups, and time spent finalizing the preceding height.

```sh
out=$(mktemp -d)
rustc --edition 2021 --test substrate/localnet/cadence_rehearsal/timer_tests.rs -o "$out/timer-tests"
"$out/timer-tests"
```

The local harness creates four self-backed validators and one observer. It samples 24 consecutive finalized block arrivals without extra delay and another 24 with 40 milliseconds of outgoing delay on each validator interface. After each measurement, it checks that each sampled block has a Silt certificate and that all five nodes agree on the last hash. The trial then compares each credited account with the recorded parent signers and their backing, and verifies cumulative PoW and NPoS issuance at every sampled height. Accounts in this fixture have no nominators. The recorded hashes, participant IDs, and individual grain credits allow the payout sums to be checked separately.
