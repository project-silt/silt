# When a wallet can see a finalized block

The proposer has a final certificate once it has checked the required validator signatures. A wallet connected to a separate observer can read that block once the observer has received the evidence, independently verified it and advanced its finalized head. In this rehearsal the wallet client reads that head by RPC every 120 ms after finishing its preceding scan. The foreground browser wallet refreshes its portfolio on a separate 4.5-second timer when the view is available. Screen redraw time is outside this measurement.

## What the observer was waiting for

In the earlier split rehearsal, block 47 took another 2.58 seconds to reach the wallet endpoint after the proposer had verified the certificate. The earlier receipt times the two ends of that interval. A fresh instrumented control records what happened between them.

The proposer queued a 90,231-byte announcement 0.1 ms after it certified the block. The observer was also asking peers for its next finalized block. A 90,231-byte reply to that request arrived first, about 2.70 seconds after certification. The observer verified the proof in 3.8 ms. Its database advanced another 13 ms later, and the RPC client saw the result after another 111 ms. The unsolicited announcement arrived about a second after the database had already advanced.

Both copies contained the proposed block, the first-round signatures on that block and the final signatures. The observer had also received the block and first-round signatures during consensus. Shortening only the unsolicited announcement left a second full copy competing for the same connection in the first pilot run.

The two push-only pilots show why both delivery paths matter. In one, a full 95,498-byte catch-up reply won the race and the wallet endpoint took 2.817 seconds to see block 47. In the other, the observer already had the block when the final vote arrived. The 15,933-byte announcement won, and the endpoint took 0.673 seconds. Both trials used the same node binary and loss settings.

## How delivery works

When an observer receives the proposed block and its first round of signatures, it verifies and keeps one copy. The proposer can then send the final signatures with identifiers for that exact block and signature set. The observer can also ask a peer for the same small reply. It reconstructs the complete proof locally, checks the quorum, and passes the block through the regular importer before exposing it as finalized.

If the observer missed the original block, it can fetch the full proof. Peers serving older blocks supply the full block and certificate together. Existing nodes can use the original message format. These changes are in the node's network service. Blocks, transaction fees and rewards use the same runtime.

## Results with both delivery paths enabled

In the first repeat, the observer received the 15,933-byte announcement 567 ms after certification. Verification took 1.6 ms, the database advanced 9.3 ms later, and the next wallet RPC read took another 35 ms. Block 47 was visible 0.613 seconds after the proposer obtained its certificate, or 6.63 seconds after connectivity returned. The observer's pull also received the small reply. On five subsequent blocks, a catch-up request won the race. All five requests had started before the observer finished verifying its cached block.

| Fresh Docker trial | Reconnect to proposer certificate | Certificate to wallet RPC | Reconnect to wallet RPC | Winning proof size for block 47 |
| --- | ---: | ---: | ---: | ---: |
| Control A | 8.58 s | 2.831 s | 11.41 s | 90,231 bytes |
| Control B | 7.96 s | 1.489 s | 9.45 s | 63,624 bytes |
| Updated A | 6.02 s | 0.613 s | 6.63 s | 15,933 bytes |
| Updated B | 7.72 s | 0.775 s | 8.49 s | 21,198 bytes |

Both updated observers first imported block 47 from the proposer’s announcement. Timing relative to the proposer has 26–34 ms of clock-alignment uncertainty across these four trials. On the 22 later blocks in the updated trials, the median wait after certification was 0.797 s, the 95th percentile was 1.796 s, and the longest wait was 3.517 s. The 26 later control blocks had a 2.076 s median and a 4.224 s maximum. A small push delivered 14 of those 22 updated blocks and a small catch-up reply delivered seven. At the slowest block, the observer advanced before the recorded proof deliveries and the trace could not identify which network message drove the import. Random packet losses vary across trials. [Per-block timings and ledger comparison](verified-observer-delivery-comparison.json)

Across the two updated trials, 148 signed buys settled once, including 40 submitted during isolation. Four deliberate resubmissions were rejected. All five nodes agreed on the same ledger within each trial, including the order fills, fees, balances and one 0.25 SILT subsidy at each audited height. Each trial covered blocks 43 through 58 and issued 4 SILT across those 16 blocks. The 30-second split is included in the wait for orders placed during isolation. Their median wait from submission to visibility was 30.76 s in trial A and 31.75 s in trial B.

## Rolling out the node

New localnet and testnet launchers select the measured node (`silt-sdk:aligned-slots-v33-r4`). Existing networks can adopt it without a runtime upgrade. A compatibility rehearsal ran one updated validator with three previous validators. With the previous observer, five nodes agreed through height 38 after three transfers. With the updated observer, all five agreed through height 41 after six transfers. In both runs, validators running each version produced and signed blocks. [Mixed-operator rehearsal](mixed_operator_compat.py)

The updated observer also restarted with its original database after missing blocks 35–38 and clearing its in-memory cache. It caught up, confirmed three new transfers, and agreed with the four validators on block hashes, state roots and issuance through height 42. Run the mixed-operator rehearsal with `--observer new --observer-offline-blocks 4` to repeat this check.

A separate eight-block validator outage on the updated node produced only the expected missed turns. All five nodes agreed through block 54 after the validator returned.

## Reproduce

Use two independently built operator images and the same native wallet executable. The local source revisions are `b24c41c` for the instrumented control, `88acc9d` for the push-only diagnostic and `2f67213` for the revised proposer and observer. Run the same harness from the current checkout for both images, using a new filename each time. [Build the operator](../../../packages/silt-testnet/docker/README.md)

```sh
python3 substrate/localnet/cadence_rehearsal/partition_market.py \
  --image "$SILT_OPERATOR_IMAGE" --wallet "$SILT_WALLET_BIN" \
  --split-height 46 --continuous-loss-split --recovery-sockets \
  --tcp-retry-cap-ms 1000 --output observer-run.json
```

Four validators and an observer run on one Docker host. Two buyers keep signing new orders during a 30-second split and after reconnection. The eight validator interfaces keep their original 70 ms delay, 25 ms jitter and 2% random packet-loss queues through settlement and accounting. The test compares finalized ancestry, trades, balances, fees, signer credits and issuance on all five nodes. [Partition setup and accounting](PARTITION-TRADES.md)

The receipt’s `observerDelivery.heights` lists the actual encoded size received and the path that brought the proof to the observer for each audited block. Events from the same node use its monotonic clock. Cross-node measurements include a clock-alignment uncertainty. A blank field means the trace did not identify that event unambiguously.

Keep each complete raw JSON receipt. To replay the comparison against its recorded checksums and per-height accounting from the repository root, run the following command. The excluded setup is the preliminary run in which one side had already finalized block 47 when the split began.

```sh
python3 substrate/localnet/cadence_rehearsal/observer_comparison.py \
  --control "$RECEIPTS/control-a.json" "$RECEIPTS/control-b.json" \
  --candidate "$RECEIPTS/release-a.json" "$RECEIPTS/release-b.json" \
  --excluded-setup "$RECEIPTS/stock-repeat.json" \
  --verify substrate/localnet/cadence_rehearsal/verified-observer-delivery-comparison.json
```
