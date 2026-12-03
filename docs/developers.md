# Build against the Silt SDK

An explorer can use standard Substrate RPC to follow blocks and read metadata. Applications use the Silt runtime API to read balances, subnets, staking positions and the order book for each alpha/SILT pair. Both interfaces run on the same node. Obtain the expected genesis hash from a trusted network announcement or operator. Check it and the runtime version when connecting.

## Read a finalized snapshot

With the matching `silt-wallet` codec on your PATH, the Python client handles the SCALE encoding and verifies the RPC genesis. Set `SILT_RPC` and `SILT_GENESIS` for your network. Run from the repository root. This example needs a running node and uses public data only.

```sh
PYTHONPATH=substrate/clients python3 - <<'PY'
import os
from sdk_wallet import Chain

chain = Chain("silt-wallet", os.environ["SILT_RPC"], os.environ["SILT_GENESIS"])
height, block = chain.head()
version = chain.call("state_getRuntimeVersion", block)
supply = chain.query("Supply", block)
print(height, block, version["specVersion"], supply["fee"])
PY
```

`chain.head()` reads `chain_getFinalizedHead` and then the header at that hash. Pin every query in a snapshot to that hash. During early PoW the finalized head may still be genesis while the best mined head advances. Old hashes require a node that retains the relevant state.

At the wire level, `chain_getBlockHash` with `[0]` reads the chain identity. `state_getMetadata` with `[blockHash]` returns the FRAME metadata at that block. `state_call` invokes a runtime API with SCALE-encoded arguments. The example below represents the supply query. Replace the block placeholder with the full 32-byte hash from your RPC.

```json
{"jsonrpc":"2.0","id":1,"method":"state_call","params":["SiltApi_holder_query","0x00","<finalized block hash>"]}
```

The RPC result is a hex string. Pass that JSON string to `silt-wallet query-decode` to decode the answer. To encode other requests, send their JSON to `silt-wallet query-encode`. For example, `{"Book":{"asset":[86,69,67,84,79,82]}}` asks for the VECTOR book and encodes to `0x0618564543544f52`. Supply fields and order quantities use integer grains. Raw order prices use SILT grains per lot. [Price and lot conventions](alpha-markets.md)

### Check the example offline

The archived v20 testnet receipt includes both the reported supply and an independent calculation from balances at block 33. The following check runs directly against that receipt.

```sh
python3 - <<'PY'
import json
from pathlib import Path

receipt = json.loads(Path("substrate/localnet/verified-sdk-v20-testnet-reconnect.json").read_text())
supply = receipt["handoff"]["supply33"]
custody = receipt["custody_at_33"]
assert receipt["handoff"]["first_pos"] == custody["block"]
assert (supply["pow"], supply["pos"]) == (custody["pow_issued"], custody["pos_issued"])
print(custody["height"], supply["pow"], supply["pos"], supply["fee"])
PY
```

Expected output is `33 8000000000 250000000 1000000`. At that practice height, PoW had issued 8 SILT, NPoS had issued 0.25 SILT and the fee was 0.001 SILT. These numbers describe the archived chain. [SDK v20 receipt](../substrate/localnet/verified-sdk-v20-testnet-reconnect.json)

## Pallets and transactions

On a steward-enabled network, release tools read the finalized authority and proposal from `SiltTransactions`. Anyone can relay two offline signatures approving a release or roster change. Incoming stewards use their own keys to confirm a roster change before activation. These operations have a separate signing format from a holder's payment or grading transaction. [Read the current stewards and inspect a proposal](../substrate/clients/RELEASE-STEWARDS.md#inspect-a-finalized-committee-and-draft-a-handoff)

The v32 SDK runtime registers three FRAME pallets. JavaScript tooling commonly lowercases the first letter of a pallet name and converts call names to camel case.

| Pallet and index | What a client will find |
| --- | --- |
| `System` (0) | FRAME system state and events, including extrinsic status. |
| `Silt` (1) | Chain storage including parameters, committee and launch state. This pallet defines storage only. |
| `SiltTransactions` (2) | The public transaction wrapper `submit` (call 1) and the block producer's mandatory `begin` (call 0) and `begin_pos` (call 2). Release and steward operations occupy calls 3–6 on supported profiles. |

A wallet sends `SiltTransactions.submit(SignedTx)`. The outer Substrate extrinsic uses the bare format. Silt verifies the **inner signature**, nonce and action against the chain. Application operations live inside that action. For example, `Paid → Market → Immediate` is a price-limited immediate trade and `Paid → Epoch` contains subnet scoring operations. Subtensor's `subtensorModule` extrinsics and the usual `balances.transfer` and `staking.nominate` call paths are absent from this runtime. [Runtime declaration](../substrate/runtime/src/lib.rs) · [Submit and block-stage calls](../substrate/runtime/src/sdk.rs) · [Economic call families](../substrate/runtime/src/economy.rs)

Use the Silt wallet or CLI for transaction signing. Fresh v32 networks identify as `silt-pq` and accept ML-DSA-65 account signatures. Historical networks through v31 identify as `silt-sdk`. Clients check both the runtime identity and the pinned genesis. Ask recipients for their Silt receiving address. The prefix-42 encoding alone identifies neither the network nor the key type. [Wallet guide](browser-wallet.md) · [CLI guide](siltcli.md)

Before prompting for a signature, check the expected genesis, supported runtime and transaction version, nonce, amounts and fee at one block. Sign locally and send the resulting extrinsic bytes through `author_submitExtrinsic`. That RPC returns the **extrinsic hash**. An account's economic receipt has a separate **transaction ID**. For final success, check inclusion of the exact bytes, then the signer's nonce and the receipt's `error` field at that block. An included action can fail after its fee has been collected. On timeout, look up the original transaction before asking for another signature. [Signing and receipt examples](../substrate/clients/SDK-WALLET.md)

## Port a Bittensor client

Use `SiltSubtensor(endpoint, genesis)` from `silt_subtensor` or `AsyncSiltSubtensor` from `silt_async_subtensor` for metagraphs, UID lookup, endpoint publication and supported weight operations. The tested Bittensor 10.3.0 workers kept their Axon, Dendrite and Synapse protocol. A v11 team runs its own HTTP transport and should verify its hotkey authentication and chain calls on Silt. Match only the adapter calls your application uses and check the return units. The runtime's `SiltApi` v3 exposes `holder_query`, `consensus_state`, `account_nonce` and `staking_reward`. The Rust query and answer types define the on-wire read interface. [Small subnet pilot](bittensor-pilot.md) · [Supported calls](../substrate/clients/SUBTENSOR-COMPAT.md) · [Bittensor SDK migration](https://www.bittensor.com/docs/migration) · [Query schema](../substrate/runtime/src/holder.rs) · [Subnet guide](subnet-guide.md)

The JavaScript reference ledger and the historical standalone Rust host have their own interfaces for replay. Their HTTP routes and transaction formats belong to those implementations. The invitation candidate uses the SDK node. The saved Polkadot.js explorer run on SDK v18 decoded `siltTransactions.begin` and `siltTransactions.submit` in a real bond block and saw a `TransactionSettled` event. The call namespace shown in an explorer can omit storage-only pallets. [Explorer instructions and observations](../substrate/clients/EXPLORER.md)
