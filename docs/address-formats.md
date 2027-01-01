# Address formats

For developers. Silt shows and accepts one address format: the `5…` address. This page explains the other string the code can produce, why Silt doesn't show it, and the one risk that stays.

## What a `silt_` string is

A `silt_…` string is another way of writing a new-style account (Silt Wallet 4 and siltcli 2.0 accounts: ML-DSA-65 or Falcon, fixed or rotating). It is the account's descriptor plus check digits. Each account has exactly one, and rotating the account's key never changes it.

It names the same account as the `5…` address, so SILT always goes to the `5…` account. To convert, use the SDK call `silt_address_to_ss58`, which returns the `5…` string or raises an error for an invalid string:

- Python (silt-core, from the signed Silt release): `silt_core.silt_address_to_ss58(address)`. Don't use Bittensor's `bittensor-core` package from PyPI: it makes different accounts from the same seed, and SILT sent to them is stuck.
- siltcli SDK: `from silt.receiving import silt_address_to_ss58`
- Rust (Silt's own build of the crate): `bittensor_core::keys::silt_address_to_ss58(address)`
- JavaScript (wasm): `siltAddressToSs58(address)`

A pasted `silt_` address is converted to its `5…` form and gets the same never-seen check. Silt's own tools show only the `5…` result. They don't print `silt_` strings.

## Why Silt shows only `5…` addresses

Every Silt account has a `5…` address: accounts made with Silt Wallet 4 or siltcli 2.0, and accounts that came from the first Silt chain. Only new-style accounts have a `silt_` form, and the first chain's accounts have none and need none. Showing one format for every account keeps things simple for users and exchanges. Silt Wallet, Siltapp and siltcli output all use `5…`. The node's RPC returns raw 32-byte account IDs, which you encode as SS58 with prefix 42.

## Machine output from siltcli

siltcli's JSON output shows addresses as `5…` only. It also keeps a stable machine value for scripts: `"account": "v1"` means an account from the mined chain.

## The risk that stays

Bittensor, Polkadot and many exchanges also use addresses that start with `5`. A `5…` address from one of them looks the same as a Silt address. SILT sent to it can arrive, but nobody can ever spend it. The chain can't tell the difference, so the tools do the checking: Silt Wallet, siltcli and Siltapp warn before you send to a `5…` address the chain has never seen, and ask you to confirm it came from a Silt wallet. Silt Wallet and siltcli count an address as seen only if it has signed a transaction on Silt or was carried over from the first Silt chain. A balance doesn't count, because anyone can send SILT to any address. Siltapp still counts a balance; the stricter rule is being built there. If the lookup fails, all three treat the address as never seen. Silt Wallet and siltcli also name the well-known public test keys (such as //Alice), which can never sign on Silt. If you build your own tool, do the same. [Exchange integration](exchange-integration.md#send-withdrawals) shows the check for withdrawals.

## Showing `silt_` addresses in the future

The network could choose to show `silt_` addresses later. The check digits would catch typos and would tell a Silt address apart from other networks' `5…` addresses, which is the main reason to do it. It would take a network decision, a change to every client to show and accept the new format, and a rewrite of the exchange docs. Accounts from the first Silt chain would still need an answer, because they have no `silt_` form. No change is planned.
