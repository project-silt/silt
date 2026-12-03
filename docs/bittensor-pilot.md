# Pilot a Bittensor subnet on Silt

Start with one task that the existing subnet already knows how to serve and score. An owner, one miner and one grading validator can run the pilot. Once the miner has earned alpha, its custody account can also act as a backer. A separate holder can participate if funded. The team's Finney subnet can continue operating during the trial. The Silt subnet receives a new numeric ID, a new roster and a new alpha balance for each participant. TAO, alpha, UIDs and stake on Finney stay on Finney.

The example uses an unused ticker, PILOT, a ten-block Yuma scoring period and a 41% miner, 41% validator, 18% owner split. It needs a finalized Silt NPoS network with subnet registration open. A local practice network or an operator-provided invitation network is sufficient. Subnet operators can share an existing Silt node.

For subnet owners and stakers, we recommend a new quantum-resistant Silt account for funds and permissions. An existing worker can keep its Bittensor work key when its software requires it. [Move an existing account or operator to ML-DSA-65](#move-an-existing-silt-account-to-ml-dsa-65).

## Start here with your own subnet

| Who you are | Your first action | How you know it worked |
| --- | --- | --- |
| Owner | [Connect and fund](#1-connect-and-fund-the-pilot), then [register a subnet](#2-owner-registers-the-subnet). Publish its Silt genesis hash, netuid, ticker, worker release and scoring rules. | The finalized directory shows your subnet. The registration receipt and account balance show the SILT burn. |
| Miner | [Enroll your work key](#3-miner-and-validator-enroll-their-keys), advertise its endpoint and [serve one job](#4-serve-one-real-task-and-score-it). | The validator verifies your signed answer and finds the same hotkey and UID in the Silt metagraph. |
| Subnet validator | Enroll, check your grading permit, run your existing scorer and submit its weight through the Silt adapter. | The weight transaction finalizes. At the following settled grading period you can reconcile the miner's alpha and the validator's dividend. |
| Staker | Read the validator's commission, then [stake and unstake alpha](#5-verify-a-payout-and-back-the-grader) using your custody key. | After a dividend, your redeemable position grows. Unstaking returns the same alpha to your spendable balance. The pilot pays the transaction fee in SILT and the book can be empty. |

Before scheduling a cutover, list the calls your miner, validator and monitoring service use on Finney. Check each against the adapter matrix below and the linked coverage table. Custom pallet reads, on-chain audit commitments, coldkey succession or a v11 query outside the five implemented reads can require code changes. Give the two deployments separate configs and data directories, including the validator's score database. This keeps each receipt tied to the right genesis, netuid and worker identity. Run the pilot alongside Finney until a real job, grade, payout and withdrawal reconcile, then publish the Silt configuration for participants who choose to join. [Call coverage and remaining gaps](../substrate/clients/SUBTENSOR-COMPAT.md#what-a-migrating-operator-should-check)

## Choose the integration that fits the worker

| Existing software | What to connect |
| --- | --- |
| Bittensor v9/v10 Axon, Dendrite and Synapse | Retain the worker endpoint, work messages and scorer. Replace the chain client with `SiltSubtensor` or `AsyncSiltSubtensor` for registration, metagraph discovery, endpoint publication, grading and alpha stake. The recorded wire test used real Bittensor 10.3.0 miner and grader processes. |
| Bittensor v11 or a custom HTTP protocol | Keep the project's own server, client, request schema and hotkey authentication. V11 removed the old Axon/Dendrite/Synapse classes. Port each chain read and signed action individually. Silt's five v11-style named reads cover a subset of the SDK. The Stocktensor rehearsal below exercises a real v11 signed HTTP service and grading pipeline. |
| Plugins, indexers and custom scripts | Inventory every chain call. Match it to a supported Silt operation, fee route and signer. Pay special attention to fee conversions, commit/reveal delivery, coldkey recovery and tools that expect Finney pallet metadata. |

The localnet controller used Bittensor 9.12.2 and bittensor-wallet 4.0.1 for practice account management. Stocktensor ran Bittensor 11.1.0 in its own worker environment. Keep legacy dependencies in a separate environment if the team's usual stack is v11. [Bittensor SDK migration guide](https://www.bittensor.com/docs/migration) · [Silt adapter coverage and known gaps](../substrate/clients/SUBTENSOR-COMPAT.md) · [RPC and extrinsics](developers.md)

## A working v11 example with Stocktensor

Stocktensor is an independently authored, MIT-licensed Bittensor subnet implementation. Its miners forecast a price range, a point price and the probability of an increase. Its validators compare each signed forecast to later price observations. At the revision used here, its authors described the project as awaiting a Bittensor netuid. [Upstream project and status](https://github.com/stocktensor/stocktensor-subnet/tree/0bd6b6913620322c631a12f8c22701c486b299c2) · [Worker entry points and v11 dependency](https://github.com/stocktensor/stocktensor-subnet/blob/0bd6b6913620322c631a12f8c22701c486b299c2/pyproject.toml)

| Part of the subnet | How it ran on Silt |
| --- | --- |
| Miner | The upstream reference model and HTTP handler processed three authenticated requests at one-hour, one-day and one-week horizons. The miner signed its forecasts with its own sr25519 hotkey. |
| Validator | The upstream validator discovered the miner through a snapshot of the finalized Silt roster. It received the signed forecasts over HTTP, stored the tasks in SQLite, scored them with the original rules and signed its epoch audit bundle. A deterministic local price feed and an advanced clock made all three horizons reproducible. |
| Chain operations | A Silt-specific adapter advertised the miner endpoint, mapped the hotkey back to the miner's UID, and submitted the validator's weight to Silt. The validator received success after Silt finalized that specific transaction. The rehearsal invoked the workers' own Python classes for one complete round. Operators running continuous service also need persistent storage, live data and a chain client for each recurring operation. |
| Public audit | Stocktensor normally publishes a short text commitment to its audit bundle. On Silt v22 the validator signed a receipt linking that commitment to the finalized Silt grade. Other people can verify the bundle offline. A team that needs to discover the commitment through a public chain query must add a publication mechanism before migrating. |

The validator gave the single eligible miner the full weight. That is a test of authenticated work, grading and payment. A competitive forecasting comparison requires several miners and independent price observations. To compare the two worker styles, see the [legacy Axon rehearsal](#recorded-pilot-result) and the [upstream v11 scoring rules](https://github.com/stocktensor/stocktensor-subnet/blob/0bd6b6913620322c631a12f8c22701c486b299c2/docs/SCORING.md).

### What the participants earned

On a fresh v28 localnet, four elected **chain validators** and an observer finalized the first NPoS block at height 33. A separate owner then registered STOCK. The **subnet validator** graded three signed forecasts from the miner. A separate holder staked 0.02 STOCK with that grader. The grade finalized at block 64, and the ten-block Yuma period paid 2.5 STOCK at block 70. These are the increases from the previous finalized block.

| Recipient | Increase at settlement |
| --- | ---: |
| Miner who served the forecasts | 1.025 STOCK |
| Validator's own staking position | 1.014207002 STOCK |
| Independent staker's position with the validator | 0.010792998 STOCK |
| Subnet owner | 0.45 STOCK |

The miner’s reward went to its staking position, the validator and staker shared the 1.025 STOCK validator dividend, and the owner received spendable STOCK. All four amounts add up to 2.5 STOCK.

At block 71 the staker **unstaked** the whole position. Its staked balance went from 0.030792997 STOCK to zero, and its free balance went from zero to **0.030792997 STOCK**. The book had zero bids and zero asks before and after. At the next finalized block the wallet still held the full amount as free STOCK. The original 0.02 STOCK deposit had bought shares worth 0.019999999 STOCK after rounding, which accounts for the one-grain difference. The staker paid the transaction fee in SILT. [v28 signed work, payout and unstake receipt](../substrate/localnet/verified-sdk-v28-stocktensor.json)

The pilot exercises one graded period with one miner, a deterministic price feed and a clock advanced to the scoring deadlines. An operator can use the same balance checks with live data and multiple miners. Earlier runs are available for comparison. [v25 receipt](../substrate/localnet/verified-sdk-v25-stocktensor.json) · [v22 receipt](../substrate/localnet/verified-sdk-v22-stocktensor.json) · [v21 receipt](../substrate/localnet/verified-sdk-v21-stocktensor.json)

### Reproduce the Stocktensor run

Start in a clone of the [Project Silt chain repository](https://github.com/project-silt/silt). Run the following commands from its root. You need Git, Docker, a native Rust toolchain (tested with 1.100.0) and Python with `venv` (tested with 3.9). The node build uses a separate checkout of the published v28 source. The rehearsal script runs from your original checkout. Allow disk space for a Rust release build and the Docker images. The original rehearsal scripts and guide are also available at the [recorded v28 pilot revision](https://github.com/project-silt/silt/tree/00ddc4518dd30aa320fd6fa54bd832ef7cc303bb).

```sh
demo_dir=$(mktemp -d)
git worktree add --detach "$demo_dir/v28" 4ddc3523fd750dd7ebe67ab46ca6d804618b5a5c
python3 -m venv "$demo_dir/venv"
. "$demo_dir/venv/bin/activate"
python -m pip install 'bittensor==9.12.2' 'bittensor-wallet==4.0.1' 'numpy==2.0.2'
substrate/localnet/build_stocktensor_worker.sh --test-upstream
docker build --target default-operator --build-arg SILT_BUILD_LAUNCH_QUORUM=true \
  -f "$demo_dir/v28/packages/silt-testnet/docker/SDK.Dockerfile" \
  -t silt-sdk:launch-quorum-v28 "$demo_dir/v28"
cargo build --locked --release --bins \
  --manifest-path "$demo_dir/v28/substrate/clients/wallet/Cargo.toml" --target-dir "$demo_dir/tools"
python substrate/localnet/sdk_stocktensor.py --four-validator-v28 \
  --image silt-sdk:launch-quorum-v28 --wallet "$demo_dir/tools/release/silt-wallet" \
  --output "$demo_dir/result.json"
python substrate/localnet/sdk_stocktensor.py --verify-receipt "$demo_dir/result.json"
```

The host Python package supplies the adapter and test wallets. The pinned Stocktensor miner and grader each run Bittensor 11.1.0 in Docker. The helper creates fresh identities, mines practice SILT, elects four funded chain validators and waits for an independent observer to finalize the first NPoS block. It then funds a separate subnet owner and runs one graded period. Its shortened handoff heights apply to this disposable network.

Each run records the genesis hash, runtime version, Wasm digest, signed work, grade, balances and unstake receipt to `$demo_dir/result.json`. Heights and rounding can vary. The live run checks finalized state. The last command lets you recheck the recorded signatures and payout arithmetic after the nodes stop. [Worker adapter](../substrate/localnet/stocktensor_v11.py) · [On-chain verification](../substrate/localnet/sdk_stocktensor.py)

## 1. Connect and fund the pilot

From the Silt checkout, use the matching `silt-wallet` binary and Python client. Operators using linked Bittensor keys also need `bittensor-wallet` in the CLI's Python environment. Create or link practice accounts in a separate wallet directory on each participant's own machine. No one needs another operator's private key. [CLI installation and account setup](siltcli.md)

When using the host CLI, select the native codec built from the same Silt checkout as the node. An older binary can reject a valid Bittensor address. Before funding a linked account, set `BT_HOT_ADDRESS` to its **public** work address and check that the codec reports both its Bittensor identity and its Silt receiving address. The commands below build into the crate's target directory and work from the project root.

```sh
cargo build --locked --release --bins --manifest-path substrate/clients/wallet/Cargo.toml --target-dir substrate/clients/wallet/target
export SILT_WALLET_BIN="$PWD/substrate/clients/wallet/target/release/silt-wallet"
"$SILT_WALLET_BIN" decode-address "bittensor:$BT_HOT_ADDRESS"
```

For the single-host five-node profile the observer normally serves `http://127.0.0.1:19945`. The network operator can check its status and genesis with `./silt-testnet status`. An operator choosing to start this private practice network uses `./silt-testnet up`. A separate host needs a reachable RPC endpoint and the expected genesis hash obtained from its operator. Loopback refers to the machine running the client. Set `SILT_RPC` and `SILT_GENESIS` to those values before signing. [Private network setup](../packages/silt-testnet/PRIVATE-NETWORK.md) · [Network launch](launch.md)

```sh
export SILT_RPC='http://127.0.0.1:19945'
export SILT_GENESIS='replace with the genesis hash from your network operator'
export SILTCLI_HOME="$HOME/.silt-pilot-wallets"
export PYTHONPATH="$PWD/substrate/clients${PYTHONPATH:+:$PYTHONPATH}"
./siltcli --account pilot-owner wallet create
./siltcli --account pilot-owner wallet show
./siltcli subnets list
```

The owner needs spendable SILT for the current registration burn and a network fee. Each participant's coldkey and hotkey that will sign a transaction needs a fee route. For a fresh subnet with no bids, give those accounts practice SILT. Fund the **Silt receiving addresses** displayed by `wallet show`. On the five-node local network its operator can transfer practice SILT from a funded wallet, for example `./silt-testnet cli --node v1 -- transfer 3 --to "$OWNER_ADDRESS"` after setting `OWNER_ADDRESS` and checking v1's spendable balance. Miners and validators can use the same transfer form for their smaller fee budgets. An address or public work identity can be shared safely.

## 2. Owner registers the subnet

Choose an unused ticker in the listing. This example caps the burn at 2 SILT and leaves the rules editable. Read `Supply.next_registration` and `Supply.fee` at the same finalized block for the current quote and fee. If the quote exceeds the cap, wait for decay or explicitly choose a different budget. [Finalized supply query](developers.md#read-a-finalized-snapshot)

```sh
./siltcli --account pilot-owner subnet create PILOT --mode Yuma --tempo 10 --permits 2 --miner-percent 41 --owner-percent 18 --lot-grains 1000 --max-burn 2
./siltcli subnets list
./siltcli subnet epoch PILOT
```

Set `export NETUID=1` on every worker, replacing `1` with PILOT’s actual numeric ID from `subnets list`. Publish the endpoint and genesis, ticker, netuid, worker release, how a miner gets a job, expected request and response, scoring rule, tempo and validator commission. The example is open enrollment. Choose an admission policy appropriate for a wider launch before inviting strangers. The Alpha Market now has a PILOT/SILT pair. Its book starts empty. Miner rewards and alpha delegation do not require a funded order.

## 3. Miner and validator enroll their keys

Each participant runs this on their own machine using their own Bittensor test wallet. Set `BT_WALLET` to its wallet name, `BT_HOTKEY_NAME` to its hotkey name, and `BT_COLD_ADDRESS` and `BT_HOT_ADDRESS` to the two original public Bittensor addresses. The local aliases below can be the same on separate machines. On a single machine use distinct aliases or separate wallet directories for each participant.

```sh
./siltcli --account custody wallet link-bittensor --wallet.name "$BT_WALLET" --expect-address "$BT_COLD_ADDRESS"
./siltcli --account work wallet link-bittensor --wallet.name "$BT_WALLET" --wallet.hotkey "$BT_HOTKEY_NAME" --expect-address "$BT_HOT_ADDRESS"
./siltcli --account custody wallet show
./siltcli --account work wallet show
```

After both receiving addresses have fee funds, the custody key authorizes the work key and the work key claims an open slot. The following pair targets the open-admission SDK v20 pilot. For a paid or proof-of-work gate, pass the appropriate admission limit or proof to `claim-uid`.

```sh
./siltcli --account custody subnet prepare-hotkey --netuid "$NETUID" "bittensor:$BT_HOT_ADDRESS"
./siltcli --account work subnet claim-uid --netuid "$NETUID" --coldkey "bittensor:$BT_COLD_ADDRESS"
./siltcli --json subnets metagraph --netuid "$NETUID"
```

Check the returned rows for the expected coldkey, hotkey, assigned UID and stable `staking_address`. A conventional Axon signs peer messages with an sr25519 work key. A new ML-DSA Silt coldkey can also authorize an sr25519 work key. In that case use the coldkey's ordinary Silt address in the claim. Routine serving and grading use the hotkey. The coldkey controls custody.

The grading validator can publish its commission with its **custody** alias, for example `./siltcli --account custody subnet hotkey-commission PILOT "$GRADER_STAKE" 10` after assigning the stable staking address from its row. This sets a 10% take. Check the active epoch rate with `./siltcli subnet validators PILOT` before delegating.

A newly created Yuma subnet starts with no alpha stake. Its first populated zero-stake period can distribute the participant budget equally across admitted UIDs. Inspect the finalized metagraph until the grader has positive effective stake and a validator permit. That initial payout establishes backing before regular stake-weighted grading. It is a poor measure of whether the work protocol is paying correctly. [Bootstrap, permits and scoring](subnet-guide.md#grade-work-and-read-the-payout)

## 4. Serve one real task and score it

On the miner, start the team's existing worker with an address and port the grader can reach. For a legacy Axon, keep its real request handler and publish the running endpoint through the Silt adapter. In both Python processes, initialize the chain client from the pilot configuration. The codec binary must be on PATH or set `SILT_WALLET_BIN` to its executable path.

```python
import os
from silt_subtensor import SiltSubtensor

chain = SiltSubtensor(os.environ["SILT_RPC"], os.environ["SILT_GENESIS"],
                      os.environ.get("SILT_WALLET_BIN", "silt-wallet"))
netuid = int(os.environ["NETUID"])
```

In the legacy miner process, call `chain.serve_axon(netuid, axon)` with the running worker's Axon object. On the grader, read `graph = chain.metagraph(netuid)` and use `graph.axons[miner_uid]` with the existing Dendrite. Send a real job, check the responding miner's hotkey, verify its output, and record the input, result and score. Keep the owner’s task-specific code here. The node can verify weights and settle rewards, while the grader determines whether an answer satisfies the published rule. [Working signed arithmetic example](../substrate/localnet/compat_axon.py)

Re-read the metagraph before signing and confirm the graded hotkey still occupies that UID. For this single-miner, public-weight pilot, set `MINER_UID` to the verified UID. If the submitted answer passed the scoring rule and deserves the whole row, the **validator** submits the score:

```sh
./siltcli --account work subnet weights PILOT "${MINER_UID}=100"
./siltcli subnet epoch PILOT
```

For several scored miners, use their actual grades with `graph.prepare_weights(..., on_empty="clear")` and `chain.set_weights(...)`. Confirm receipt and epoch settlement at a finalized block. Finishing a signed weight update and settling its scoring period are different events. Stop to diagnose a missing permit, failed job, stale UID, rejected row or pending payout before judging the economics. A subnet using Null, manual commit/reveal or timed grades has different scoring or delivery rules. [Consensus modes](subnet-guide.md#grade-work-and-read-the-payout) · [Timed grade delivery](../substrate/clients/TIMED-GRADES.md)

## 5. Verify a payout and back the grader

Inspect the first **settled, graded** period after the update. In a complete ten-block first-era period, the allowance is 2.5 PILOT. The example split assigns 1.025 PILOT to the miner budget, 1.025 to gross validator dividends and 0.45 to the owner. Individual credits depend on stake, grades and commission. Miner rewards normally compound at the miner's staking destination. Check the custody account's position and the epoch breakdown alongside its spendable balance.

The miner can test backing using a small portion of its own earned alpha. Set `MINER_STAKE` and `GRADER_STAKE` to the stable staking addresses from the respective metagraph rows. Run these commands from the **miner's custody account** once its own redeemable position exceeds 0.01 PILOT.

```sh
./siltcli subnet validators PILOT
./siltcli --account custody subnet position PILOT "$MINER_STAKE"
./siltcli --account custody subnet unstake PILOT "$MINER_STAKE" 0.01
./siltcli --account custody subnet stake PILOT "$GRADER_STAKE" 0.01
./siltcli --account custody subnet position PILOT "$GRADER_STAKE"
```

Record the redeemable balance after deposit and after a graded epoch that credits the validator. With no other deposits, their difference measures the holder's net dividend in alpha, subject to integer rounding. A separate backer can use spendable PILOT received by transfer or purchased from funded asks. That holder uses its own account in the stake and position commands. A full exit uses `./siltcli --account custody subnet unstake PILOT "$GRADER_STAKE" all`. Older CLI versions spell this action `subnet withdraw`. Both commands unstake alpha. The tokens move from the validator position to the holder’s free balance. They can stay there indefinitely, be transferred, spent on subnet services or staked again. Selling for SILT is a separate trade and needs a funded bid. The pilot pays the transaction fee in SILT, so it can unstake with an empty book.

**Pilot acceptance.** The owner should be able to show a finalized registration burn, a signed request and response checked by the grader, a finalized weight receipt tied to the correct miner, the following graded epoch's miner/validator/owner credits, and a backer unstaking the earned alpha into its free balance. Keep the finalized heights and hashes with the task evidence.

### Recorded pilot result

On the disposable SDK v20 network, the owner registered VECTOR at block 39. Bittensor 10.3.0 workers exchanged a signed arithmetic task, the grader submitted its score and the chain finalized the graded payout at block 69. The miner earned **1.025 VECTOR**, the validator earned **1.025 VECTOR** in gross dividends, and the owner received **0.45 VECTOR**. The miner then used its custody account as a backer, delegated **0.01 VECTOR** to the validator and withdrew **0.011488277 VECTOR** after dividends. A finalized read at block 89 showed zero bids and zero asks in VECTOR/SILT. The accounts paid transaction fees in practice SILT.

The archived receipt includes both work signatures, the graded payout, the commitment and reveal, and the backing and withdrawal. A team can replay the signature checks offline from the repository root with the compatible Python worker dependencies installed.

```sh
python3 substrate/localnet/compat_axon.py --verify-receipt substrate/localnet/verified-sdk-v20-worker.json
```

A third-party subnet should repeat this acceptance with its own worker, authentication, grading rules and software versions. [SDK v20 worker receipt](../substrate/localnet/verified-sdk-v20-worker.json) · [Disposable worker rehearsal](../substrate/localnet/GRADED_WORK.md#run-an-existing-bittensor-worker-on-silt)

## Move an existing Silt account to ML-DSA-65

An imported Bittensor coldkey can hold SILT, nominate a chain validator and own alpha on Silt. Its transactions still use the classical sr25519 signature. A Bittensor hotkey signs subnet work or grades. Each linked UID also has a stable Silt staking address where backers delegate alpha. Run `siltcli subnet metagraph VECTOR --keys` to see those three roles. Read the key type beside the address. Both schemes use prefix 42.

The following procedure applies to existing assets **on Silt**. Keep the old key available until its transfers have finalized. A handover requires a signature from the current controller. Use an agreed genesis hash and a finalized node. The role handover commands require runtime v31. Substitute the actual ticker and addresses for the examples below.

1. Create separate encrypted ML-DSA-65 wallets for custody and work. Record the two receiving addresses, back up the encrypted files and verify that you can unlock them. Fund both wallets for their first transactions. An existing Silt sr25519 profile is called `old` below.

   ```sh
   siltcli --account new wallet create
   siltcli --account work wallet create
   siltcli --account old transfer 0.01 --to-account new
   siltcli --account old transfer 0.01 --to-account work
   ```

2. If the account owns a subnet, finish open work and pending policy updates. The old owner offers ownership to the new custody address. The new wallet verifies the pending offer and accepts it. The subnet keeps its netuid, alpha, rules and immutable-policy setting. When the owner has a direct Yuma UID, its extra scoring permit moves with ownership. A permit independently earned through stake lasts through the ordinary election period. An upgraded v30 direct owner may need to wait for one v31 subnet election. The new owner's share starts with future settlements. The old wallet retains its previous earnings. You can revoke an unaccepted offer with `subnet cancel-custody VECTOR`.

   ```sh
   siltcli --account old subnet offer-custody VECTOR --to "$NEW_CUSTODY"
   siltcli --account new subnet custody-offer VECTOR
   siltcli --account new subnet accept-custody VECTOR --from "$OLD_SILT_RECEIVING"
   ```

3. If the old coldkey controls a **linked UID**, repeat the offer for that UID's stable staking address. Acceptance disables its previous work key, endpoint and outstanding grade commitments. Finish any assigned job and reveal outstanding grades first. Authorize the new work key and enroll it using the subnet's normal admission policy. Supply any required proof or explicit admission fee ceiling. Check your UID and stable staking address, then restart the worker and publish its new endpoint. Backers retain their shares throughout.

   ```sh
   siltcli --account old subnet offer-custody VECTOR --operator "$STAKING_ADDRESS" --to "$NEW_CUSTODY"
   siltcli --account new subnet custody-offer VECTOR --operator "$STAKING_ADDRESS"
   siltcli --account new subnet accept-custody VECTOR --operator "$STAKING_ADDRESS" --from "$OLD_SILT_RECEIVING"
   siltcli --account new subnet prepare-hotkey VECTOR "$NEW_WORK" --operator "$STAKING_ADDRESS"
   siltcli --account work subnet claim-uid VECTOR --coldkey "$NEW_CUSTODY"
   siltcli subnet metagraph VECTOR --keys
   ```

   A UID originally enrolled with a single signing account has no separate operator custody record. Enroll a fresh linked UID and have each backer choose whether to switch. Plan its admission and any change in UID before retiring the original worker. The new Silt work key can sign on-chain calls. An upstream Axon or Dendrite that authenticates messages with sr25519 still needs its classical transport key or an application protocol migration. Reviewer lists, service identities and external permissions containing an explicit address also need their own update. A frozen rule containing a literal reviewer address continues to use that address.

4. Move the old account's **own stake and balances**. In each subnet, read each position and redeem it with `all`. Allow any queued payout to finish and confirm the alpha is spendable. Transfer the spendable amount to the new receiving address and re-stake the chosen quantity. These steps can run on an empty order book. For a SILT nomination, `unstake` returns spendable SILT on an instant-exit network. Nominate again from the new wallet. Chain validators already use ML-DSA-65; a signing-session-key rotation is a separate operation.

   ```sh
   siltcli --account old subnet position VECTOR "$STAKING_ADDRESS"
   siltcli --account old subnet withdraw VECTOR "$STAKING_ADDRESS" all
   siltcli --account old subnet transfer-alpha VECTOR "$FREE_ALPHA" --to "$NEW_CUSTODY"
   siltcli --account new subnet stake VECTOR "$STAKING_ADDRESS" "$ALPHA_TO_STAKE"
   siltcli --account old unstake "$NOMINATED_SILT"
   siltcli --account old transfer "$SILT_TO_MOVE" --to-account new
   siltcli --account new nominate "$NOMINATED_SILT" "$CHAIN_VALIDATOR"
   ```

5. Check `siltcli --account old market orders VECTOR` for each pair. A funded order still belongs to the account that placed it. Cancel it in the Alpha Market, collect any partial fill and transfer the released balance before relisting from the new wallet. A replacement receives fresh time priority. Cancel any automatic reward-buy plan, revoke unused fee grants, collect matured balances and finish outstanding service obligations. Reconfigure any payout destination or buy plan you want the new account to use. Check the old address again after the chain staking session and subnet settlement boundaries for trailing rewards. Leave fees for the last transfers, then sweep the remainder. Account nonces, history, permissions on other networks and past rewards keep their original account references.

The five-node v31 rehearsal ran this migration with an existing owner, linked subnet validator, independent alpha staker and funded order. The new hotkey submitted a grade, the legacy stake redeemed with an empty book and the third-party staker retained every share. [Finalized migration receipt](../substrate/localnet/verified-sdk-v31-operator-key-migration.json) · [Reproduction script](../substrate/localnet/sdk_operator_key_migration.py)
