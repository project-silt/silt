# Batch grading, custody and four owner settings on private v42

The grading and custody run exercised 10 of the 37 partial-match dispatches and all four missing Silt CLI setters. The ten rows retain distinct semantics. The reference was stock `btcli` 11.3.8 on a disposable Bittensor spec-499 local chain. On the Silt side, named ML-DSA-65 wallets used the pinned post-quantum RPC. Four independent SDK databases on one physical host checked inclusion hashes under three-of-four SCP finality. Both Silt rehearsals used the same v42 runtime Wasm. [Index of all 41 original rows](silt42-partial-review.json) · [Silt grading and ownership receipts](silt42-partials-siltcli.json) · [Operator receipts](silt42-partials-operator.json) · [Bittensor receipts](silt42-partials-btcli.json)

## What to retry when a grade fails

| Operation | Bittensor local spec 499 | Silt private v42 |
| --- | --- | --- |
| Submit public grades | A three-item batch included both valid rows and emitted one item failure for the unknown subnet. Unequal outer array lengths failed node admission and consumed no nonce or fee. | Each valid grade finalized in its own signed transaction. The CLI refused the invalid UID before submission. The operator could continue with the next grade. |
| Commit grades | One batch queued both valid commitments and emitted one item failure. | Two successful transactions queued two commitments. The unknown subnet between them cost no fee. |
| Reveal two commitments with an incorrect second opening | The stock command failed. A separately signed SDK submission independently got node admission error 16. Both commitments survived. Correcting the second opening let one batch reveal both. | The first reveal finalized and consumed its commitment. The second file failed the wallet's commitment check, leaving one entry. Retrying that entry with its original file emptied the queue. |

Each successful Silt grade, commit or reveal in this run cost 100,000 grains (0.0001 SILT). The two successful public grades targeted the same UID and therefore normalized to the same score. Their distinct inclusions and the stock item events establish the failure boundary. A stock client or node admission refusal has an observation block and a nonce check. A dispatched failure has a block position and fee. [Paired grading runner](../siltcli_checks/bittensor_v42_partials.py) · [Silt runner](../scp_handoff/command_partials.py)

## What moves in a coldkey handoff

On Bittensor, the source coldkey announced a destination and paid the reservation cost. The source disputed one announcement. Root cleared it while retaining a recovery lock, then removed the lock. On a second announcement the destination signed to release its reservation, and the source cleared the outstanding announcement after the waiting period. On the final attempt, both early execution and execution against the wrong destination failed in a block and charged 0.006735859 TAO each. The valid announcement and original ownership survived. After the delay, the source executed the swap. The old free balance reached zero, the destination received the old balance less the execution fee, and both subnet ownership and hotkey ownership moved. Only the stock reference had a chain-wide announcement timer and a root recovery lock. [Finalized stock states and events](silt42-partials-btcli.json)

On Silt the outgoing controller offers one role and the recipient signs to accept it. A wrong signer, a cancelled offer, a stale policy version and a repeat acceptance each failed in a finalized block. The fee was 0.0001 SILT in each case. The old controller could refresh the stale offer and the intended recipient could complete it. At acceptance the old wallet retained its native balance. The new subnet owner then changed an owner-only parameter, and the old owner’s CLI refused the same operation. [Silt owner readbacks](silt42-partials-siltcli.json)

Operator custody has its own offer. The original operator coldkey still controlled the operator after subnet ownership moved. Accepting the operator handoff retired the old work key. The successor proposed a fresh work key, which signed its own acceptance. The metagraph then showed the same UID and stable staking account under the new coldkey and hotkey. [Operator handoff and reactivation](silt42-partials-operator.json)

## Four Silt CLI setters

Use `siltcli sudo set --netuid N --name NAME --value VALUE` with the subnet owner's wallet. The commands schedule the changed field at an epoch boundary and preserve the other epoch configuration fields. Invalid values and an unauthorized signer were refused locally. Regression tests also cover a pending configuration and an older runtime. [CLI guide](../../clients/SILTCLI.md) · [Regression cases](../../../test/test_silt_subnet.py)

| CLI name | Silt observation | Bittensor observation |
| --- | --- | --- |
| `kappa` | The subnet owner set 32,001. | Root set 32,001. The subnet owner signing without root received `BadOrigin`. |
| `activity_cutoff` | The effective epoch config became 350 blocks. A cutoff shorter than the tempo was refused. | The absolute setter rejected 350 and accepted 361. Its legacy storage changed from 5,000 to 361. The epoch's effective cutoff remained 472 blocks, derived from tempo 34 and factor 13,889 per mille. |
| `bonds_moving_avg` | The active configuration became 810,000 parts per million. | The stock named setter stored 810,000. |
| `bonds_penalty` | The active configuration became 63,000 on the u16 scale. | The stock named setter stored 63,000. |

The paired runs establish authority, fee, timing and readback for these settings. Measuring how different weight distributions change payouts is a separate experiment. The reference chain used its stock signing and local RPC. The Silt results cover the wallet and validator paths exercised here. [Stock setter receipts](silt42-partials-btcli.json) · [Silt setter receipts](silt42-partials-siltcli.json)

## Remaining partial comparisons

The private balance run exercised both native transfer rows, bringing coverage to 12 of the original 37 partial matches at that stage. This table records the 25 outstanding rows at that point. The subsequent admission run exercised all 11 subnet registration controls. [Balance results](V42-BALANCES.md) · [Admission results and remaining comparisons](V42-ADMISSION.md)

| Area | Original rows still awaiting a paired test | First comparison |
| --- | ---: | --- |
| Child keys and delegation commissions | 9 | Change a child allocation or take with a pending update, then check authority, bounds and cooldown. |
| Subnet registration | 11 | Change admission between preview and inclusion. Compare a bounded registration fee and a PoW admission gate with stock pricing and rate controls. |
| UID pruning and mechanism limits | 4 | Lower capacity across an occupied UID and compare rejection, trimming and surviving stake. |
| Subnet activation | 1 | Exercise the start boundary on both sides and distinguish Silt's scheduled start from the upstream global delay setter. |

## Reproduce privately

Use the private rehearsal command in the initial report with `--cli-partials` for the grading, setter and custody suite, or `--cli-partials handoff` for the owner and operator lifecycle alone. Use a new output directory. The stock runner creates a disposable node from the cached, digest-pinned localnet image, binds its published RPC to loopback and disables fallback endpoints. [Private Silt build and invocation](V42.md#reproduce-the-comparison) · [Private Bittensor runner](../siltcli_checks/bittensor_v42_partials.py)

~~~sh
"$BT_PYTHON" substrate/localnet/siltcli_checks/bittensor_v42_partials.py all \
  --btcli "$BTCLI" --output "$NEW_BT_DIRECTORY"
python3 substrate/localnet/siltcli_checks/v42_partial_review.py
python3 -m unittest test.test_silt_subnet test.test_siltcli test.test_subnet_compat
~~~
