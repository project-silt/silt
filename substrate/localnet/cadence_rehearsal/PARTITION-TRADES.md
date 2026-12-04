# Trading through a validator network split

This local Docker test runs four elected validators, one observer, a seller and two independent buyers. The seller earns TIDE from a subnet task and places a funded sell order. Each buyer signs orders for 0.001 TIDE at 0.1 SILT per TIDE. The trade costs 0.0001 SILT and the test network charges a 0.001 SILT fee. Each buy requires a full fill at the stated price.

Two buys are submitted every three seconds, one to a validator on each side. The submitter keeps sending through the network changes. It sends each signed order once and tracks the hash returned by the local RPC.

1. Start with a healthy mesh and verify that trades settle.
2. Add 70 ms of outbound delay with 25 ms of jitter and 2% random packet loss on all four validators. Measure TCP round trips and count packets the queues actually drop.
3. Disconnect the two left validators from the shared bridge. The right side keeps two validators and the nonvoting observer. Check all directed peer routes and the local pending orders on both sides.
4. Reconnect the bridge and reapply the same packet-loss settings to the two interfaces Docker recreates. In the sustained-loss run, both buyers keep submitting while the orders from the split fill and new orders from each buyer settle.
5. Wait for every acknowledged trade, resend one already-finalized trade from each side to the opposite side, and audit three further heights. Keep impairment active until all five nodes finish their accounting checks.

A trade's wait runs from the start of its submission to the first time the observer reports its inclusion in a finalized block. The observer polls every 120 ms. A wallet can receive an acknowledgement while its trade is still pending.

At every audited height each node checks its finalized ancestry, proof and reward record. The audit also reconciles the buyers' and seller's balances, order escrow, fees, exact signed transactions, receipts and account nonces. Each node reads back its own market history. The checks use the archives on all five containers.

## Why the validators stalled at block 46

On the previous node, all five machines reached block 46. After they reconnected, validators logged 16 rejections for block 47 because proposals reached them after their three-second slots. The replacement producer had stamped its proposed block before asking other validators which block they could safely sign. Gathering those replies and transmitting the queued trades used up the proposal window. [Control run and validator diagnostics](stalled-proposal-control.json)

The replacement producer now collects those signed replies first. If they establish that an earlier block was locked, it recovers that exact block. Otherwise it builds a fresh block in an open slot. Peers can reconstruct it using trades already in their transaction pool and signatures already in the parent certificate. They request the full data whenever their local copy differs or is missing. Each validator verifies and stores the complete block before voting. A two-against-two split still leaves both sides one signature short of finality. [Coordinator logic](../../consensus/src/driver.rs) · [Block reconstruction](../../sdk-node/src/finality/pool_prepare.rs)

## Recovery with 2% packet loss throughout

Both fresh local Docker networks ran four elected validators and an archive observer. Buyers on opposite sides each submitted one fully funded buy every three seconds, including during the split and while the backlog cleared. All eight validator network interfaces had their loss settings verified again after Docker restored the bridge. The first recovered block in each run was observed after that verification.

| Run | Last block during split | Physical split | First finality after reconnection | Wait for split trades, median (longest) | Trades filled | Audited heights |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [Block 46](verified-sustained-market-recovery.json) | 46 | 34.2 s | 17.7 s | 50.1 s (70.0 s) | 94 | 43–61 |
| [Repeat](verified-sustained-market-recovery-repeat.json) | 49 | 32.1 s | 23.7 s | 67.3 s (89.7 s) | 116 | 43–65 |

Across the two runs, all five nodes independently agreed on 210 successful fills and 42 finalized heights. Each height issued 0.25 SILT. Validator balances received 10.5 SILT in new rewards plus 0.210 SILT in existing transaction fees. Each buyer paid once per fill. Both runs resent two already-filled orders through the opposite side and audited three more blocks. Each replay was refused.

These measurements cover one host, a funded resting ask and two buyers. Three seconds is a proposal slot. A wallet waits for a quorum to finalize the block that includes its trade.

A separate compatibility run put one updated validator alongside three validators and an observer running the previous node binary. All five agreed through block 38. The updated producer finalized a signed transfer with legacy validators, and a legacy producer finalized a signed transfer with the updated validator. The runtime Wasm hash was identical on both binaries. [Mixed-operator ledger and signatures](verified-market-recovery-mixed-operators.json) · [Compatibility test](mixed_operator_compat.py)

## Earlier operator measurements

**30 ms delay, 10 ms jitter and 0.5% packet loss.** Both pairs and the observer stayed on block 51. The physical split lasted 31.997 seconds. With loss still active, block 52 became final 5.584 seconds after the bridge returned. All 20 orders submitted during isolation filled before the impairment was removed. They waited 10.8–37.8 seconds, with a median of 24.3 seconds. The healthy median was 2.2 seconds and the median for orders submitted during the connected, impaired phase was 3.9 seconds. All 72 trades filled once. At each of 28 audited heights the validators’ spendable balances matched their signing rewards, totaling 7.000 SILT of issuance plus 0.072 SILT in fees. [All trade timings and five-node readbacks](verified-market-partition-lossy-recovery.json)

**70 ms delay, 25 ms jitter and 2% packet loss.** All five nodes held the same finalized block 47 during the split. The cross-group link was disconnected for 35.794 seconds including topology checks. Each half accepted ten new buys into its local transaction pool. Those twenty buys waited 38.2–68.3 seconds from submission to finality, with a median of 56.2 seconds. The healthy baseline median was 2.2 seconds. Block 48 became final 34.612 seconds after the bridge returned, about 0.3 seconds after the test finished removing the impairment. Some orders submitted before the split also waited through it. The longest observed trade wait was 74.4 seconds. [All trade timings and five-node readbacks](verified-market-partition-restoration.json)

The 82 trades bought 0.082 TIDE. The maker received 0.0082 SILT, and the buyers paid 0.082 SILT in fees. Each transaction had one successful receipt, one matching settlement event and one account nonce. For the 18 audited heights, validators received exactly 4.500 SILT of issuance and the 0.082 SILT in fees. The three-block extension after two attempted resubmissions confirmed neither signed trade executed again.

In a separate run the severe impairment remained active while new orders accumulated. After reconnection all 25 directed reachability probes passed, and all five nodes had the same finalized block 46 and 110 pending transactions in two samples. The runner's post-reconnection settlement check timed out before it could audit the fills. In the completed severe trial, three validators logged that proposals for block 48 had arrived outside their authorized slot. These trials show that restoring connectivity alone can leave users waiting while traffic is still lossy. They do not isolate one cause for every second of the delay. [Sustained-loss observations](observed-market-partition-sustained-loss.json)

## Reproduce

Build the [operator image](../../../packages/silt-testnet/docker/README.md) and the [local network impairment helper](SHARED-SLOT-SOAK.md). Set `SILT_WALLET_BIN` to the native wallet executable. Keep the custody executable in the same directory. Use a fresh output file.

```sh
python3 substrate/localnet/cadence_rehearsal/partition_market.py \
  --wallet "$SILT_WALLET_BIN" --split-seconds 30 --sustain-impairment --output sustained-trades.json
python3 substrate/localnet/cadence_rehearsal/partition_market.py \
  --wallet "$SILT_WALLET_BIN" --split-height 46 --sustain-impairment --output block-46-trades.json
python3 substrate/localnet/cadence_rehearsal/partition_market.py \
  --wallet "$SILT_WALLET_BIN" --delay-ms 30 --jitter-ms 10 --loss-percent 0.5 \
  --require-impaired-recovery --output trade-partition-lighter-loss.json
```
