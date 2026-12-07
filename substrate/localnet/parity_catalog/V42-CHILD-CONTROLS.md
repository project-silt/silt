# Child allocations and delegation commission on private v42

On Silt, both the child allocation and the child's take can change while an epoch update is pending. Only the final values became active at settlement. On Bittensor local spec 499, the parent’s list had its own resubmission interval and activation height. The child’s take changed immediately while the allocation was still pending. Validator commission is a separate term on both chains. [Silt receipts](silt42-child-controls-siltcli.json) · [Bittensor receipts](silt42-child-controls-btcli.json)

## Replacing a pending allocation

| Observation | Silt v42 | Bittensor local 499 |
| --- | --- | --- |
| Parent proposed 60%, then 25% for the same child | The custody wallet proposed 60% at block 400033 and replaced it with 25% at 400061. The active list stayed empty through 400091. At 400092 it went directly to 25% and the child’s take went from zero to 10%. | Block 784 scheduled 60% for block 2784. An immediate replacement failed. Shortening the network delay from 2000 to 30 blocks left the original due height intact. A replacement at 957 set a new due height of 987. The list and its reverse parent link became effective at 991. |
| Child changed its own take while the list was pending | The coldkey staged 100%, then zero, then 10%. The last value became active with the replacement list. | The coldkey set the configured maximum, 8000, then the subnet minimum, 500. Both took effect immediately. An early increase failed and a later increase succeeded. |
| Wrong signer or invalid list | A foreign coldkey, self-delegation and a duplicate child failed at dispatch. The wallet rejected six entries and a total above 100% before submission. | A foreign coldkey, self-delegation, a duplicate, six distinct children and a total above 100% were refused. The previous list survived. |

Stock charged 231,045 rao for the rejected early replacement and retained the original pending entry. Silt's included failures charged 100,000 grains (0.0001 SILT) and advanced the nonce once. The Silt wallet’s two local input refusals cost zero and consumed no nonce. [Stock block receipts](silt42-child-controls-btcli.json) · [Silt custody wallet receipts](silt42-child-controls-siltcli.json)

Stock btcli also stopped three delegate-commission changes before inclusion. A second private node running the same runtime received each independently signed transaction while an allocation was pending. Its transaction pool refused the foreign signer, the below-minimum decrease and the above-maximum increase, respectively returning custom errors 25, 26 and 27. Each had zero fee and left the nonce, balance, commission and pending list unchanged. [Signed node refusals](silt42-child-controls-signed.json)

## The nine controls

Stock take values below use the raw scale where 65,535 represents 100%.

| Bittensor control | Private comparison |
| --- | --- |
| `set_pending_childkey_cooldown` | Only root changed the delay. Existing entries kept their due height. A new list after the independent list throttle got a new due height. Silt uses its next epoch settlement. |
| `sudo_set_tx_childkey_take_rate_limit` | With the rate set to 100, a stock increase was eligible at +100 blocks. A decrease could be submitted sooner. Silt accepted a decrease and a new increase within the same pending epoch. |
| `sudo_set_min_childkey_take` | Root set the stock global floor to 100. A subnet floor below it failed. Silt accepted zero. |
| `sudo_set_max_childkey_take` | Stock accepted 8000 and rejected 8001 under the configured ceiling. Silt accepted the full 65,535. |
| `sudo_set_min_childkey_take_per_subnet` | The stock subnet owner raised its local floor to 500. A foreign coldkey could not change it. Take 499 failed and 500 passed. Silt’s individual child take required the child’s custody signature. |
| `set_auto_parent_delegation_enabled` | Changing the stock opt-in left a manual pending list intact. Two actual root registrations demonstrated the effect. The opted-in root validator automatically allocated 100% to the subnet owner. The opted-out validator received a root UID with an empty child list. The Silt participant started with an empty list and its custody wallet explicitly chose the allocation. |
| `sudo_set_default_take` | Despite its name, this stock call wrote `MaxDelegateTake`. With the ceiling set to 9000, 9001 failed and 9000 succeeded. Silt’s fixed validator ceiling was 11,796 (approximately 18%). |
| `sudo_set_min_delegate_take` | Stock rejected 299 and accepted the configured floor of 300. The Silt custody wallet lowered commission to zero. A foreign signer failed on both chains. |
| `sudo_set_tx_delegate_take_rate_limit` | With the stock interval at 90, an increase still failed at +90 and passed at +91. Silt blocked an early increase after a decrease. Its fixed interval is 864,000 blocks. |

The stock test submitted actual signed changes and checked the first finalized active list. Separate block-builder simulations on adjacent finalized states located the first eligible heights. List replacement passed at +15 on this fast local image, child take at +100, and delegate take at +91. On Silt the four-node run exercised the immediate decrease and early rejection. The exact long boundary was tested separately using the v42 runtime at +863,999 and +864,000 from the decrease. [Stock runner](../siltcli_checks/bittensor_v42_child_controls.py) · [Silt runner](../scp_handoff/command_child_controls.py) · [Runtime boundary test](../../runtime/src/delegation/tests.rs) · [Runtime test result](silt42-child-controls-cooldown.txt)

## Scope and remaining work

Both networks were disposable, private fixtures. Silt used ML-DSA-65 wallets, certificate-pinned post-quantum RPC, three-of-four SCP finality and four SDK databases on one physical host. The reference used btcli 11.3.8, its native account signatures and a loopback-only spec-499 RPC with remote fallbacks disabled. One Silt fixture timed out at startup. A second run exposed an incorrect activation-height assumption in the test. Adding a tempo to the start call predicted 400097. The first window is aligned to subnet registration and netuid. The completed replay located the transition from finalized state and verified the adjacent blocks. [First-window scheduling](../../runtime/src/epochs.rs) · [Finalized Silt comparison](silt42-child-controls-siltcli.json)

At the end of this run, the follow-up index covered 32 of the 37 original partial matches and all four CLI setters. The subsequent private run completed the remaining three UID controls, mechanism maximum and activation delay. [Final five comparisons](V42-FINAL-CONTROLS.md) · [Current follow-up index](silt42-partial-review.json)

## Reproduction

Run the private v42 four-validator rehearsal with `--cli-partials child-controls` and a fresh output directory. The stock runner creates a disposable cached localnet and checks its runtime code hash. [Private rehearsal inputs and command](V42.md#reproduce-the-comparison)

~~~sh
"$BT_PYTHON" substrate/localnet/siltcli_checks/bittensor_v42_child_controls.py \
  --btcli "$BTCLI" --output "$NEW_BT_RECEIPT"
"$BT_PYTHON" substrate/localnet/siltcli_checks/bittensor_v42_child_controls.py \
  --section signed-negative --btcli "$BTCLI" --output "$NEW_REFUSAL_RECEIPT"
python3 substrate/localnet/siltcli_checks/v42_partial_review.py
~~~
