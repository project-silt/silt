# Measuring a missed proposer turn

This rehearsal compares the stock v32 timing rule with a separate experimental genesis. Each run launches four funded validators and one archive observer on a single Docker host. After six ordinary block intervals, the runner stops the validator scheduled two heights ahead. It leaves the validator offline until the other three validators and the observer have finalized the recovery block and two successors. It then restarts the same validator and checks that it signs again and that all five nodes agree.

## What happened

| Run | Six ordinary finalized intervals (median, range) | Interval with proposer offline | Finalized recovery height |
| --- | --- | --- | --- |
| [Stock v32](verified-v32-stock-missed-turn.json) | 3.396 s (3.150–3.438 s) | 6.622 s | 42 |
| [Shared-slot candidate](verified-v32-shared-slots-missed-turn.json) | 3.025 s (2.819–3.135 s) | 6.346 s | 42 |

The shared-slot observer saw block 41 in slot 598778129 and block 42 in slot 598778131. The intervening slot was empty. The other three validators certified block 42 in the first recovery round. They continued through block 44 while the scheduled proposer was offline. The returning validator signed block 45. All four validators and the observer agreed on block 49.

Each run checked heights 35 through 49. Each of the 15 heights issued exactly 0.25 SILT. In the trial, the three validators who signed block 42 received its signer credits in block 43. No subsidy accrued during the empty slot.

## Reproduce

Use the v32 Docker control image, the matching host tools `silt-wallet` and `silt-custody` in the same directory, and the experimental image built by [the slot fixture](shared_slots/build.sh). Run one network at a time. Each command makes and removes its own Docker network and containers. Set `SILT_WALLET_BIN` to the installed path to the host wallet binary.

```sh
python3 substrate/localnet/cadence_rehearsal/missed_turn.py \
  --control --image silt-sdk:quantum-accounts-v32 \
  --wallet "$SILT_WALLET_BIN" --output stock-missed-turn.json

sh substrate/localnet/cadence_rehearsal/shared_slots/build.sh
python3 substrate/localnet/cadence_rehearsal/missed_turn.py \
  --image silt-sdk:shared-slots-v32 \
  --wallet "$SILT_WALLET_BIN" --output shared-slots-missed-turn.json
```

## Reading the results

`elapsedMs` measures when the observer first saw successive finalized block hashes using its monotonic clock. The observer polls every 50 milliseconds and fails the run if it misses a height. In the experimental chain, each signed block header records its numbered three-second slot. Adjacent block heights can have nonadjacent slots. `emptySlotsSinceParent` gives the number of opportunities between those two headers that passed without a block.

For each height, the runner checks the parent hash, the prepare and commit votes in the accepted certificate, all four accounts’ staking credits, and cumulative native issuance. A block pays for its parent’s signatures. The first child after the missed turn therefore shows who earned for signing the recovery block. The stopped validator must receive zero for the parents it missed. After the validator restarts, a new certificate must include its signature.

These runs use four elected accounts on one host. A build shared that host during part of the trial. The measurements describe observer finality during this scenario. Clock differences between independent operators, network delay, busier blocks and longer outages can change the timing.
