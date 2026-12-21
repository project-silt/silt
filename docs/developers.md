# Build against the Silt SDK

An explorer can use standard Substrate RPC to follow blocks and read metadata. Applications use the Silt runtime API to read balances, subnets, staking positions and the order book for each alpha/SILT pair. Both interfaces run on the same node. Get the expected genesis hash from the signed genesis file at `https://siltnetwork.org/mainnet-genesis.json`. Check it and the runtime version when connecting.

## Public mainnet endpoints

Silt uses `https://rpc.siltnetwork.org/` and `wss://rpc.siltnetwork.org`. Send JSON-RPC requests to the https address. Connect to the wss address for subscriptions or to inspect extrinsics and events in Polkadot.js Apps. Silt activity and history come from Siltapp's own API, not from the RPC endpoint. [Open Polkadot.js Apps](https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.siltnetwork.org#/explorer)

## Transactions

Silt is a Substrate chain forked from Subtensor, so reads and submissions use standard Substrate JSON-RPC: `chain_getBlockHash(0)` for the genesis hash, `state_getRuntimeVersion` and `state_getMetadata` for the runtime, `state_call` for runtime APIs, `system_accountNextIndex` for the nonce, `payment_queryInfo` for a fee quote and `author_submitExtrinsic` for submission. [Exchange integration](exchange-integration.md#rpc-and-api) has the full list.

Accounts sign with post-quantum keys only. ML-DSA-65 is the default; the chain also accepts Falcon-512 and Falcon-1024. It refuses sr25519, ed25519 and ecdsa. The signed payload includes the genesis hash, the spec version and the era. Fees are paid in SILT. Every account has one `5…` address (SS58 prefix 42), and that is the only address form to show users and accept. Ask recipients for their Silt address: an address that starts with `5` alone identifies neither the network nor the key type, so check one the chain has never seen before sending. [Address formats](address-formats.md) · [Wallet guide](browser-wallet.md)

Before prompting for a signature, check the expected genesis, supported runtime and transaction version, nonce, amounts and fee at one block. Sign locally and send the resulting extrinsic bytes through `author_submitExtrinsic`. That RPC returns the **extrinsic hash**. For final success, check that the exact extrinsic is in a **finalized** block and emitted `System.ExtrinsicSuccess`. On timeout, look up the original transaction before asking for another signature. The Alpha Market runtime API and the subnet and order-book RPC methods are available on Silt. The Python SDK for Silt is being built.

## Port a Bittensor client

Use `SiltSubtensor(endpoint, genesis)` from `silt_subtensor` or `AsyncSiltSubtensor` from `silt_async_subtensor` for metagraphs, UID lookup, endpoint publication and supported weight operations. The tested Bittensor 10.3.0 workers kept their Axon, Dendrite and Synapse protocol. A v11 team runs its own HTTP transport and should verify its hotkey authentication and chain calls on Silt. Match only the adapter calls your application uses and check the return units. [Small subnet pilot](bittensor-pilot.md) · [Supported calls](../substrate/clients/SUBTENSOR-COMPAT.md) · [Bittensor SDK migration](https://www.bittensor.com/docs/migration) · [Subnet guide](subnet-guide.md)

Polkadot.js Apps can inspect Silt blocks, metadata and events. For example, a transfer appears under `balances`, a staking action under `staking` and an order under `orderBook`, each with its own events. [Siltapp](https://siltapp.io) is the public block explorer. [Block explorer setup guide](../substrate/clients/EXPLORER.md)

Browse Silt in Polkadot.js Apps: [mainnet](https://polkadot.js.org/apps/?rpc=wss://rpc.siltnetwork.org) (`wss://rpc.siltnetwork.org`) or [testnet](https://polkadot.js.org/apps/?rpc=wss://testnet-rpc.siltnetwork.org) (`wss://testnet-rpc.siltnetwork.org`). Use it to view blocks, events and chain state. To send transactions, use Silt Wallet, Siltapp or siltcli. Don't create or import accounts in Polkadot.js Apps or its extension: Silt can't use those keys, and SILT sent to their addresses can never be spent.
