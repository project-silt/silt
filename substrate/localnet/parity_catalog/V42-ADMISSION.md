# Private v42 subnet admission compared with Bittensor

Silt signs the subnet policy version as well as the payer's maximum admission fee. A price or proof-rule edit can therefore require a new signature even when the wallet would pay less. Bittensor local spec 499 checks the signed maximum on `register_limit` against the effective price at execution. On both chains a successful registration placed the designated hotkey in the subnet and increased the roster by one. [Silt receipts](silt42-admission-siltcli.json) · [Bittensor receipts](silt42-admission-btcli.json)

## Paid registration

| Test | Silt v42 | Bittensor local 499 |
| --- | --- | --- |
| Price rose after signing | A wallet authorized up to 0.05 SILT at 0.02. The owner raised the price to 0.03. The signed transaction failed the policy-version check. | A wallet authorized 0.200000001 TAO at 0.2. Raising the floor to 0.4 made the signed transaction fail with `RegistrationPriceLimitExceeded`. |
| Price fell after signing | Changing 0.025 to 0.02 SILT also invalidated a signature with a 0.05 ceiling. | The wallet signed at a quoted 0.488710217 TAO. After the ceiling fell to 0.25, the same transaction obtained UID 2. Admission cost 0.247128502 TAO plus a 0.001084617 TAO transaction fee. |
| Current price exceeded the signed maximum | At 0.03 SILT, a current-version maximum one grain short failed. A fresh `siltcli subnet register` with a 0.05 ceiling succeeded. The owner received 0.03 SILT and the payer spent 0.0301. | Both the over-limit transaction and a second one held while paid registration was disabled finalized as failures. Each cost 0.000270864 TAO and consumed one nonce. Neither created a UID or charged admission. |
| Ordinary wallet command | The coldkey registered its designated hotkey. Each included failure cost 0.0001 SILT and one nonce. Owner balance and membership stayed unchanged on those failures. | Default shielded `btcli subnet register` finalized `burned_register` and obtained UID 3. This call carries no price ceiling. The shielded flow advanced the sender nonce from 0 to 2 in the inclusion block. The CLI reported 0.001202935 TAO in fees, including 0.001089641 for the inner dispatch. |

The stock reference used zero collateral share. The fee quoted for admission, the transaction fee and any shield carrier fee are distinct amounts. One SILT equals a billion grains and one TAO equals a billion rao. [Stock transaction events and balance deltas](silt42-admission-btcli.json) · [Silt admission fee transfer](../../runtime/src/subnets.rs)

## Proof-of-work registration

Silt's subnet owner changed the proof target from 5 to 10 leading zero bits after a worker signed. The old policy version failed. Under the current version, an insufficient proof also failed. After the coldkey renewed its hotkey invitation, the hotkey submitted fresh work with `siltcli subnet claim-uid` and received a UID. The successful claim cost the signer 0.0001 SILT with zero admission payment. A separate entrant with valid work hit `epoch roster is full` and paid only the transaction fee. Silt hashes the genesis, subnet, signing account, policy version, account nonce and solution nonce with SHA-384. [Silt admission receipts](silt42-admission-siltcli.json) · [Admission hash and dispatch checks](../../runtime/src/subnets.rs)

Bittensor's `btcli subnet register --pow` mined on one CPU worker and obtained UID 4 with zero TAO debit. A previously valid proof expired. Three other signed proofs were accepted by the runtime's pre-change simulation and refused after the PoW gate closed, the per-block maximum went to zero, or the minimum difficulty rose to 1024. Each was still four blocks old at the respective rule change, inside the five-block validity window. Reapplying the exact signed bytes at each change block failed. The node returned the same generic pool error for all four refusals. None changed a balance, nonce, UID or roster size. [Proof ages, state checks and finalized registration](silt42-admission-btcli.json)

## The eleven controls

Every named Bittensor setter was decoded from its finalized block, including the inner result of the privileged call. The Silt owner used the typed `Subnet.Edit` call. The normal registration paths used the shipping CLI. [Dispatch-by-dispatch index](silt42-partial-review.json)

| Bittensor admission controls | Observed behavior on the non-root reference subnet | Silt v42 comparison |
| --- | --- | --- |
| `min_burn`, `max_burn` | The floor invalidated a signed price limit. Lowering the ceiling reduced the actual admission debit. | The owner sets a fixed price and capacity for the fee policy. The payer signs that version and a ceiling. |
| `min_difficulty`, `max_difficulty`, `difficulty` | All three setters finalized. Raising the floor to the configured maximum invalidated a still-fresh proof. | The owner sets one explicit bit target per PoW policy. |
| `network_registration_allowed`, `network_pow_registration_allowed` | The flag for either route could be turned off while the other remained open. Closing both was refused by the inner call. | The owner selected one fee or PoW policy at a time. |
| `max_registrations_per_block` | At zero, a paid `register_limit` still succeeded and received UID 1. A valid PoW registration failed at zero. | Gate capacity bounded occupied slots across blocks. A third entrant was refused when both slots were occupied. |
| `adjustment_interval`, `adjustment_alpha`, `target_registrations_per_interval` | Changed one field per trial. An interval of 1 instead of 31, maximum alpha instead of 123456789, and a target of 0 instead of 7 each reproduced the baseline difficulty sequence of 700 to 684 across eight empty blocks with half-life 360. Paid and PoW admissions both succeeded with target zero. | Silt's fee and proof policies specify price or difficulty and available capacity. Neither policy exposes these three adjustment fields. |

The timing tests held a valid signed transaction, finalized the intervening owner or admin change, then submitted the original bytes. Public mempool propagation and ordering remain unmeasured. The eight-block observations apply to the measured non-root subnet and workload. [Stock test](../siltcli_checks/bittensor_v42_admission.py) · [Silt test](../scp_handoff/command_admission.py)

## Isolation and scope

The Silt side used private ML-DSA-65 wallets, certificate-pinned post-quantum RPC and a three-of-four SCP quorum. Four SDK databases on one physical host checked the finalized inclusion hashes. PoW here grants subnet membership. SCP still finalizes the chain. The stock reference used btcli 11.3.8, its native signing and a digest-pinned local spec-499 node on loopback with fallback and archive endpoints disabled. [Private Silt build and quorum](V42.md#reproduce-the-comparison) · [Stock reference identity](silt42-admission-btcli.json)

One earlier Silt rehearsal exceeded the 100-second inclusion timeout on a held paid registration. Its cause remains undetermined. Preliminary stock runs also returned an indeterminate result from the MEV shield. The final stock capture confirms the default CLI registration by checking the UID and event at the inclusion block. [Stock CLI receipt](silt42-admission-btcli.json)

At the end of the admission run, 23 of the original 37 partial matches had private comparisons. The subsequent child-key and delegation commission run exercised nine more. All four formerly missing CLI setters have separate paired results. The original 370-dispatch catalog also tracks 219 absent facilities or controls. [Child keys and remaining comparisons](V42-CHILD-CONTROLS.md) · [Current follow-up index](silt42-partial-review.json) · [Original inventory](V42.md)

## Reproduction

Use the private v42 rehearsal command with `--cli-partials admission` and a new output directory. With the cached pinned image and the stock 11.3.8 environment, run the following commands. [Private build inputs and invocation](V42.md#reproduce-the-comparison)

~~~sh
"$BT_PYTHON" substrate/localnet/siltcli_checks/bittensor_v42_admission.py \
  --btcli "$BTCLI" --output "$NEW_BT_RECEIPT"
python3 substrate/localnet/siltcli_checks/v42_partial_review.py
~~~
