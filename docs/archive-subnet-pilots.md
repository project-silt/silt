# Archived subnet rehearsals

> **Historical records of the founding software.** These rehearsals cover the founding (pre-v2) software. Features it mentions, such as NPoS elections, nominations, alpha-funded fees, fee sponsors, lot sizes, path payments, automatic buy plans and service invoices, are not part of Silt v2. In Silt v2, fees are SILT only. [How Silt v2 works](network.md)

These procedures reproduce recorded local networks with the exact software versions used for each test. To bring a running subnet to Silt, follow the [migration guide](bittensor-pilot.md#start-here-with-your-own-subnet).

## Reproduce the Stocktensor run

This historical rehearsal runs on v28.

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

## Move an existing Silt account to ML-DSA-65

On a historical v31 practice network, an imported Bittensor coldkey can hold SILT, nominate a chain validator and own alpha on Silt. Its transactions still use the classical sr25519 signature. A Bittensor hotkey signs subnet work or grades. Each linked UID also has a stable Silt staking address where backers delegate alpha. Run `siltcli subnet metagraph VECTOR --keys` to see those three roles. Read the key type beside the address. Both schemes use prefix 42.

The following procedure applies to existing assets **on Silt**. Keep the old key available until its transfers have finalized. A handover requires a signature from the current controller. Use an agreed genesis hash and a finalized node. The role handover commands require runtime v31. Substitute the actual ticker and addresses for the examples below.

These steps move permissions and holdings within the original v31 practice chain. A new network has its own genesis and starts with zero issuance.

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
