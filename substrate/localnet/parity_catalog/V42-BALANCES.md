# Private v42 balance sweeps and last-balance transfers

Silt v42 can empty a wallet by sending its free balance less the native fee. The CLI takes a numeric amount. At zero, storage still contains the sender’s free-balance entry and its next transaction nonce. Bittensor local spec 499 offers both a sweep that keeps the account alive and a sweep that removes it. The choice changes what the recipient gets and which nonce the sender uses after re-funding. [Silt receipts](silt42-balances-siltcli.json) · [Bittensor receipts](silt42-balances-btcli.json)

## Recipient credit from one whole token

The test restored a plain sender to exactly one whole native token before each comparison. It had no locks or reserved funds. Amounts below are in each chain’s native token. One grain is 0.000000001 SILT and one rao is 0.000000001 TAO. The measured Bittensor fees apply to this local runtime and these transactions.

| CLI operation | Fee paid by sender | Recipient gained | Sender after finality |
| --- | ---: | ---: | --- |
| Silt explicit amount `0.9999` | 0.000100000 SILT | 0.999900000 SILT | Zero free. Balance entry persisted, nonce advanced from 2 to 3. |
| Bittensor `wallet transfer --all` | 0.000104162 TAO | 0.999895338 TAO | 500 rao remained. Account survived, nonce advanced from 3 to 4. |
| Bittensor `tx transfer-all --no-keep-alive` | 0.000104162 TAO | 0.999895838 TAO | Zero free. Account removed, nonce read back as zero. |
| Bittensor explicit amount with `--no-keep-alive` | 0.000104319 TAO | 0.999895681 TAO | Zero free. Account removed. |
| Bittensor explicit amount leaving exactly the deposit | 0.000101874 TAO | 0.999897626 TAO | 500 rao remained. Account survived. |

Leaving one grain on Silt preserved that grain. An explicit Bittensor transfer leaving one rao emitted `DustLost` for that rao and `KilledAccount` for the sender. With reaping enabled, reducing the requested amount by one rao therefore reduced the recipient’s credit by one rao and still emptied the sender. [Silt receipt for leaving one grain](silt42-balances-siltcli.json) · [Stock balance and account events](silt42-balances-btcli.json)

## Failures and re-funding

| Case | Silt v42 | Bittensor local 499 |
| --- | --- | --- |
| Ask the wallet to send the whole numeric balance | The CLI refused before signing. Fee, recipient credit and nonce change were all zero. | The stock wallet submitted the request. It finalized with `FundsUnavailable`. The recipient got zero, the sender paid 101,874 rao and consumed one nonce. |
| A signed amount fails at dispatch | A correctly signed transfer one grain above spendable failed with `insufficient free balance`. The receipt charged 100,000 grains and advanced the nonce. The recipient’s balance and storage stayed unchanged. | Leaving one rao below the keep-alive minimum failed with `NotExpendable`, charged 101,874 rao and advanced the nonce. The recipient’s balance and storage stayed unchanged. |
| Sender cannot pay the fee | With one grain left, the Silt CLI refused. A separate ML-DSA submission reached the private node, which returned error 1010 for inability to pay. Neither attempt changed either wallet or charged a fee. | With only the 500-rao deposit, and again with an empty source, stock returned `Payment`. No fee, receipt, recipient credit or nonce change was observed. |
| Send the smallest unit after re-funding | Re-funding retained nonce 3. Sending one grain to a fresh address credited it and advanced the sender to nonce 4. | Re-funding a reaped address re-created its account at nonce zero. It could send one rao to an existing recipient. One rao to a fresh recipient failed with `BelowMinimum` and cost 101,873 rao. Sending exactly 500 rao created that recipient. |

A missing storage key can decode to zero. The Silt test read both `Silt.Free` and `Silt.NextNonce` directly and compared them to the wallet query. The stock test checked the raw `System.Account` key, decoded nonce and provider count, transfer and fee events, and balances before and after finality. [Silt test](../scp_handoff/command_balances.py) · [Stock test](../siltcli_checks/bittensor_v42_balances.py)

## Scope and remaining comparisons

Silt submissions used private ML-DSA-65 wallets and a certificate-pinned post-quantum RPC. A three-of-four SCP quorum finalized the transactions. All four SDK databases on one physical host verified the inclusion hashes. The stock comparator used its native signing and loopback RPC on a disposable local chain with fallback endpoints disabled. The transfer tests used free balances and the regular sender-paid native fee on each chain.

At the end of the balance run, paired tests covered 12 of the original 37 partial matches and all four formerly missing CLI setters. The subsequent admission run exercised 11 more partial matches. The original 370-dispatch inventory separately tracks absent facilities and controls, historical evidence, and intentional consensus and cryptography differences. [Admission results and remaining comparisons](V42-ADMISSION.md) · [Current dispatch index](silt42-partial-review.json) · [Original inventory](V42.md)

## Reproduction

Run the private v42 rehearsal command with `--cli-partials balances` and a fresh output directory. The stock runner starts and removes its own pinned private node. The offline review checks the saved reports and rebuilds the partial-match index. [Private build inputs and invocation](V42.md#reproduce-the-comparison)

~~~sh
"$BT_PYTHON" substrate/localnet/siltcli_checks/bittensor_v42_balances.py \
  --btcli "$BTCLI" --output "$NEW_BT_RECEIPT"
python3 substrate/localnet/siltcli_checks/v42_partial_review.py
~~~
