# UID limits, mechanism limits and subnet activation on private v42

The five comparisons below complete the original 37 partial matches. All four CLI setters in the same follow-up index also have paired execution evidence. The full dispatch ledger separately lists 175 absent facility rows and 44 absent administrative controls. [Partial-match index](silt42-partial-review.json) · [Full dispatch inventory](silt42-vs-local499.jsonl)

| Operation | Bittensor local spec 499 · btcli 11.3.8 | Private Silt v42 · siltcli |
| --- | --- | --- |
| Reduce Yuma UID capacity | An explicit trim from three occupied UIDs to two kept the owner and miner. The validator lost its registration and kept all 1,583,023,903 units of its stake across the inclusion block. | The owner could lower the ceiling to two with both UIDs occupied. Lowering it to one failed, and a third wallet could not register under the full roster's wait policy. |
| Prune a Null roster | A single trim from 67 to 2 failed. Two calls with the same target removed 64 UIDs at block 1341 and one at 1353. The pending target cleared. Repeating the call removed zero. The batch call also failed on Yuma. | Switching the two-member subnet to Null preserved both UIDs. The owner still could not trim an occupied UID. After the miner's custody wallet voluntarily retired UID 1, the owner could lower capacity to one. The backer's deposited alpha and shares survived both operations. |
| Set a minimum UID count | With three registered, root set the floor to two. Setting it to the population of three failed. A trim to one failed at the new floor. | The owner configures a ceiling under the mode's built-in limits. The CLI refused zero capacity. A signed shrink below the highest occupied UID failed on chain. |
| Set maximum mechanism count | Root could set a global maximum of 16. Zero and 17 failed. Lowering the maximum to one left two existing mechanisms and their 32768/32767 split intact. A request for three failed. Explicitly reducing the subnet to one cleared its split. | The owner scheduled eight mechanisms against a fixed maximum of eight. The ninth was refused by the CLI. Reducing the subnet to one at settlement removed the eighth lane's recorded settlement and closed it to new grades. |
| Set subnet activation delay | Root changed the global delay from zero to 36 before subnet registration at 571. Historical signed runtime calls refused the owner at 606 and accepted the owner at 607 and 608. A different wallet failed at 607. The owner's included start at 647 set first emission to 648. | Silt registered at 400013 and reported eligibility at 400013. Wallet preflight refused a different signer and a duplicate start. The owner started at 400017, setting first emission to 400018. The exact registration-height start was exercised in the v42 runtime tests. |

All five Bittensor controls rejected a non-owner wallet without root authority. The receipts distinguish a failed inner sudo dispatch from the outer extrinsic's successful inclusion. A historical runtime call executes against finalized state without changing it. [Bittensor extrinsics, events and boundary probes](silt42-final-controls-btcli.json)

Silt submissions used ML-DSA wallets and certificate-pinned post-quantum RPC. Four SDK nodes on one physical host checked the inclusion hashes under a three-of-four SCP quorum. The Bittensor reference used its native signatures on a disposable loopback endpoint with public fallback and archive endpoints disabled. The captured Silt runtime suite includes 218 passing tests. [Silt commands and finalized state](silt42-final-controls-siltcli.json) · [Runtime test results](silt42-final-controls-runtime.txt)

## Reproduction

Use the private rehearsal command with the same build and wallet inputs, add `--cli-partials final-controls`, and supply a fresh output directory. The stock runner uses the cached development image and requires the pinned runtime code hash and local chain type. [Private build and launcher](V42.md#reproduce-the-comparison)

~~~sh
"$BT_PYTHON" substrate/localnet/siltcli_checks/bittensor_v42_final_controls.py \
  --btcli "$BTCLI" --output "$NEW_BT_RECEIPT"
python3 substrate/localnet/siltcli_checks/v42_partial_review.py
~~~

The subsequent facility review covers the remaining 219 product decisions and the command-level evidence. [Broader parity review](V42-BROADER-PARITY.md)
