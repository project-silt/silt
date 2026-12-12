# Archive: v1 chain technical notes

> **Archive.** Technical notes for the v1 proof-of-work chain and the move to Silt v2, kept for reference. [All archived v1 pages](archive-v1.md)

## v1 public endpoints and history API

Silt v2 uses `https://rpc.siltnetwork.org/` and `wss://rpc.siltnetwork.org` from launch (being built). Send JSON-RPC requests to the https address. Connect to the wss address for subscriptions or to inspect extrinsics and events in Polkadot.js Apps. The v1 proof-of-work chain moves to `https://v1-rpc.siltnetwork.org/` and `wss://v1-rpc.siltnetwork.org/ws` from launch day (POST `/` for JSON-RPC, GET `/history/v1/*`, and a WebSocket at `/ws`; browsers can connect to the WebSocket only from the explorer origins `polkadot.js.org` and `siltapp.io`) and stays there until it ends at block 400,000. Until launch day, the `rpc.siltnetwork.org` addresses still serve v1. The v1 history API (mining credits, unlock heights, signed transaction receipts and direct transfers) is served at `/history/v1` on `rpc.siltnetwork.org`, and also on `v1-rpc.siltnetwork.org` from launch day. Silt v2 activity and history come from Siltapp's own API, not from the RPC endpoint. Request `GET /history/v1/status` first to see the indexed tip, the finalized height and whether the results are stale. [Open Polkadot.js Apps](https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.siltnetwork.org%2Fws#/explorer) · [History API and pagination](https://github.com/project-silt/siltapp/blob/main/history/README.md)

For example, `GET /history/v1/blocks/1` returns the first miner credit and its unlock height. `GET /history/v1/accounts/{address}` returns the account’s mining totals and an activity page. A mined block can still be provisional after its reward has matured. These v1 history links work today, and the same paths are also served at `v1-rpc.siltnetwork.org` from launch day. [Live first-block response](https://rpc.siltnetwork.org/history/v1/blocks/1) · [Live index status](https://rpc.siltnetwork.org/history/v1/status)


## Read a finalized snapshot (founding SDK runtime)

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

The RPC result is a hex string. Pass that JSON string to `silt-wallet query-decode` to decode the answer. To encode other requests, send their JSON to `silt-wallet query-encode`. For example, `{"Book":{"asset":[86,69,67,84,79,82]}}` asks for the VECTOR book and encodes to `0x0618564543544f52`. On your local chain, query a block at which VECTOR was already registered. If the ticker is absent at that block, the query returns `unknown subnet`. The supply query above works on mainnet during mining.

Supply fields and order quantities use integer grains. Raw order prices use SILT grains per lot. [Price and lot conventions](alpha-markets.md)


## Pallets and transactions (founding SDK runtime)

Release tools read the finalized authority and proposal from `SiltTransactions`. Anyone can relay two offline signatures approving a release or roster change. Incoming stewards use their own keys to confirm a roster change before activation. These operations have a separate signing format from a holder's payment or grading transaction. [Read the current stewards and inspect a proposal](../substrate/clients/RELEASE-STEWARDS.md#inspect-a-finalized-committee-and-draft-a-handoff)

The SDK runtime registers three FRAME pallets. JavaScript tooling commonly lowercases the first letter of a pallet name and converts call names to camel case.

| Pallet and index | What a client will find |
| --- | --- |
| `System` (0) | FRAME system state and events, including extrinsic status. |
| `Silt` (1) | Chain storage including parameters, the founding validator roster and launch state. This pallet defines storage only. |
| `SiltTransactions` (2) | The public transaction wrapper `submit` (call 1) and the block producer's mandatory `begin` (call 0) and `begin_pos` (call 2). Release and steward operations occupy calls 3–6 for releases and signer rotation. |

A wallet sends `SiltTransactions.submit(SignedTx)`. The outer Substrate extrinsic uses the bare format. Silt verifies the **inner signature**, nonce and action against the chain. Application operations live inside that action. For example, `Paid → Market → Immediate` is a price-limited immediate trade and `Paid → Epoch` contains subnet scoring operations. Subtensor's `subtensorModule` extrinsics and the usual `balances.transfer` and `staking.nominate` call paths are absent from this runtime. [Runtime declaration](../substrate/runtime/src/lib.rs) · [Submit and block-stage calls](../substrate/runtime/src/sdk.rs) · [Economic call families](../substrate/runtime/src/economy.rs)

Use the Silt wallet or CLI for transaction signing. Silt identifies as `silt-pq` and accepts ML-DSA-65 account signatures. Clients check both the runtime identity and the pinned genesis. Ask recipients for their Silt address. An address that starts with `5` alone identifies neither the network nor the key type; a `silt_` form for v2 accounts is being built; today only rotating accounts produce one. [Two kinds of Silt address](browser-wallet.md#two-kinds-of-silt-address) [Wallet guide](browser-wallet.md) · [CLI guide](siltcli.md)

Before prompting for a signature, check the expected genesis, supported runtime and transaction version, nonce, amounts and fee at one block. Sign locally and send the resulting extrinsic bytes through `author_submitExtrinsic`. That RPC returns the **extrinsic hash**. An account's economic receipt has a separate **transaction ID**. For final success, check inclusion of the exact bytes, then the signer's nonce and the receipt's `error` field at that block. An included action can fail after its fee has been collected. On timeout, look up the original transaction before asking for another signature. [Signing and receipt examples](../substrate/clients/SDK-WALLET.md)


## The v1 chain and the move to v2 (exchange notes)

Silt launched in December 2026 as a CPU proof-of-work chain. Mining ends at block 400,000 (around December 19, 2026). Silt v2 continues from there as a **new chain with a new genesis**, built from the old chain's final state.

**Why a new genesis and not an upgrade?** The old chain and v2 are different codebases, so the old nodes can't be upgraded in place. Instead, the old chain stops at block 400,000, its final state is exported, and the v2 genesis is built from that export. Every step is deterministic, so anyone can repeat it and get the same v2 genesis hash.

**When the genesis is final.** The v2 genesis is built after block 400,000, which is expected on December 19, 2026 at about 12:00 UTC (6 am in Chicago), give or take a few hours. The block sets the time, not the clock. The genesis is not final before then. Lee signs the genesis hash, and the signed genesis is published at the GitHub release tag `silt-mainnet-v2-genesis` and at `https://siltnetwork.org/mainnet-genesis.json` with its signature at `https://siltnetwork.org/mainnet-genesis.sig`, with copies on the release tag. The files are published on December 19, before `rpc.siltnetwork.org` switches to v2, and don't exist before then (being built). December 15 is the go/no-go and the signed code release, and operators install December 15–18.

What this means for you:

- **Use only the v2 chain.** The proof-of-work chain is frozen at block 400,000 and makes no further blocks. Do not run an old-chain node for deposits.
- **Block numbers restart.** v2 block 1 follows old block 400,000. If you store heights, keep them per chain (for example `silt-pow:400000` and `silt-v2:1`).
- **Addresses and balances are unchanged.** Every old address string is valid on v2 and holds the same SILT (details in [How balances carried over](#how-balances-carried-over-at-block-400000)).
- **The v2 genesis commits to the old chain.** The genesis state contains a record of the old genesis hash, block 400,000's hash and state root, and the hash of the export. Anyone can read it with `state_getStorage` (raw key `silt:v2:predecessor`).

If Silt v2 is not ready at block 400,001, the old chain keeps running under v47 with no new SILT, finalized by the founding validator alone, and v2 starts later from a different height by the same route. Supply stays the same either way, because v47 creates no SILT after block 400,000. **To be confirmed:** the go/no-go decision is planned for December 15, 2026.


**v1 accounts (legacy).** On the old chain, an account ID is `SHA-384("silt-ml-dsa-65-account-v9\0" ‖ public key)`, first 32 bytes. v2 keeps exactly those 32 bytes, so every old address string is the same on v2. Old accounts sign v2 transactions through a legacy ML-DSA-65 profile that only those accounts may use. Old signatures can never be replayed on v2: v2 transactions sign over the v2 genesis hash and a different signing context.


**Verify the genesis yourself (optional).** The migration tools need only Python 3.10 or later. With an archive node of the old chain, run the exporter at block 400,000 and the genesis builder on its output. You get the same `export_sha256` and v2 genesis hash as everyone else, or the build fails. **To be confirmed:** the public location of the tools.

### How balances carried over at block 400,000

The v2 genesis is built from the complete state of the old chain at block 400,000. These rules decide every account's v2 balance.

| Old chain | v2 genesis |
| --- | --- |
| Free balance | Same amount, same address |
| Mining rewards still maturing (100-block maturity) | Credited as free SILT. Those 100 blocks never come on the old chain, so they mature at genesis. |
| Account below 500 grains (dust) | Can't exist on v2. How its grains are kept in the supply is being built. Each one is listed in the genesis report. |
| Nonce | Not carried. Old signatures can't verify on v2 anyway. |
| Total supply | Unchanged to the grain: 100,000 SILT (0.25 SILT for each of the 400,000 blocks), minus any SILT burned on the old chain |

**How you can check it.** The exporter proves the export is complete: it rebuilds the old state trie from every key and value and checks the root against block 400,000's header. It also checks that every grain is accounted for: the free balances, maturing rewards, bonds and burned SILT add up to exactly the SILT issued. Several independent parties run the export and genesis build and compare hashes before the v2 genesis hash is signed and published. A verifier tool then checks a running v2 node against the export: every balance, total issuance and the predecessor record.

**Rewards continue the old schedule.** v2 pays 0.25 SILT per block to chain validators and nominators, counting heights from 400,001. The first halving is at height 42,000,001, as on the old chain, and the 21,000,000 cap is unchanged. In v2 terms, height = v2 block number + 400,000.

**Total issuance on v2.** `Balances.TotalIssuance` equals the SILT that exists. Fees don't create SILT. It rises only with the block subsidy.

**Why move the balances this way?** A dropped balance would silently destroy someone's SILT, so the exporter refuses to run if any part of the old state holds SILT and has no rule for v2. A copy of real mainnet state (block 113,430) has already been exported, rebuilt as a v2 genesis and checked balance by balance on a running v2 network. **To be confirmed:** the result of the same run on the final mainnet state at block 400,000.


## Security rules of the mined chain

**Reorganizations deeper than 100 blocks are refused.** A v47 node won't switch to a branch that would replace more than its last 100 blocks.

**Why?** In proof of work, the chain with the most work wins. Someone with a lot of rented CPU could mine a longer chain in private and publish it, erasing blocks, rewards and payments that everyone else thought were settled. The limit caps how much recent history a private chain can replace.

**Fixed checkpoints.** v47 rejects any chain that disagrees with blocks 61,233, 80,000, 82,000, 100,000 and 105,000.

**Why?** A checkpoint makes the history up to that height final for every v47 node, whatever anyone mines later. It also protects a node that is syncing from scratch, which hasn't yet seen enough recent blocks for the reorg limit to help.

**Rewards mature after 100 blocks.** A mining reward becomes spendable 100 blocks after its block.

**Why?** Two miners sometimes find a block at almost the same moment, and the network drops one of them. The wait means nobody can spend a reward from a block that is later dropped. [Run a node](archive-v47-node.md#mined-history-checkpoints-and-the-reorg-limit)


**The founder has mined most of the SILT so far.** Mining was open to anyone with a CPU, with no presale and no founder allocation. But the founder ran a miner from the first block, when few others were mining. **As of block 117,861, the founder's miner had mined 111,582 of the 117,861 blocks (about 95%), or about 27,900 SILT.** Mining continues to block 400,000, when about 100,000 SILT will exist, so this share will change. In Silt v2, staked SILT elects validators, so a holder this large could decide much of the validator set. **What you trust:** that the founder doesn't use that stake to control the validator set as it grows. The founder's mining address is `5EPaWFdCGgWT3hmSVRZvguH5PtpwhhqvjrEFpxCnEs3kA3Yo`. Anyone can check its total with the history API (`GET /history/v1/accounts/{address}`). Every bond and nomination is public on the chain. [Live network status](https://siltapp.io/#explorer)

**The bridge.** If Silt v2 isn't live at block 400,001, the founding validator alone finalizes blocks until it is, with no block reward paid. **What you trust:** the founding validator, for that period only. [The plan](roadmap.md)

## Mainnet verification (v1 chain)

Silt mainnet opened on December 4, 2026 with zero SILT and proof-of-work mining. Its signed founding release contains the chain specification and mining node. The first accepted block earned 0.25 SILT and its reward matured at block 101. The public checks below took place during mining. The validator handoff, subnet payouts and trading checks used local networks running the founding software. Silt v2 will need its own tests before release. The rehearsals below describe the founding software. Its NPoS elections, nominations, alpha-funded fees and automatic purchase plans are not part of Silt v2. [The plan](roadmap.md) [Signed founding release](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v1-linux-arm64) · [First mainnet block](https://siltapp.io/#explorer/1)

### Public observer and history

A fresh node on an external Linux runner started with an empty database and synced using the cloud archive observer as its only peer. It checked the known hash at block 3,613 and followed blocks 3,649 through 3,651. The hashes at both ends of that interval matched the founding miner. The runner could reach the public peer port while the raw RPC and history service ports were closed to it. Siltapp reads account and mining history through the public HTTPS gateway. Either published bootnode can serve the signed chain’s history to a new participant. [External node check](https://github.com/project-silt/silt/actions/runs/47443282746) · [Join through either peer](join.md#step-3-sync-the-chain) · [History service status](https://rpc.siltnetwork.org/history/v1/status)

On December 8, 2026, the steps in the mining guide were checked against the published v46 release. On a clean Debian 13 container (OpenSSL 3.5), the four release files and the pinned verification script were downloaded from GitHub, and both signature checks printed `SIGNATURE VERIFIED`. A fresh v46 observer (ARM64, under Docker) started with an empty database, connected to both bootnodes, reported the mainnet genesis hash and synced at a few hundred blocks per second toward the tip at about block 105,500. [Mine SILT](join.md)

### Mining, finality and rewards

In the founding-release rehearsal, the full-height launch profile stayed at block zero before its scheduled opening. A miner received rewards, bonded SILT, accepted a nomination and resumed from its original database after shutdown. At block 27 total issuance was exactly 6.75 SILT. The test used the production election heights and stopped long before the first election. [Solo startup receipt](../packages/mainnet/verified-solo-start.json)

A second network used a shorter mining window. Three bonded candidates continued mining beyond the earliest cutoff. When the fourth qualified, the funded election set the final mining height. The last mining block and its first staking child each paid one subsidy. With one validator offline the other three kept finalizing. In a separate partition rehearsal, two pairs paused, reconnected under 2% packet loss and agreed with an observer while orders continued arriving. [Four-validator handoff](../packages/mainnet/verified-short-handoff.json) · [Trade and finality measurements](../substrate/localnet/cadence_rehearsal/PARTITION-TRADES.md)

Two operator decisions matter here. The founding validators compare and pin the same election height and hash before signing. They also need independent infrastructure. Four keys on one host exercise the code, but a single host failure takes down all four. A three-second slot is a turn to propose a block. The interval between finalized blocks can be longer.

### Bringing a subnet to Silt

In a migration test on a local Silt network, an upstream miner served forecasts and an upstream validator scored them. The Silt adapter authenticated the worker identities and submitted the grades. The miner earned 1.025 STOCK, the validator earned 1.014207002, the staker earned 0.010792998 in dividends, and the owner earned 0.45. The staker then unstaked into a spendable STOCK balance with an empty order book and paid the transaction fee in SILT. The example uses local market inputs. Each new subnet still needs to test its own admission, transport and scoring code. [Migration walkthrough](bittensor-pilot.md) · [Finalized balances and receipts](../substrate/localnet/verified-stocktensor-migration.json)

### Wallet and CLI

On a local network, the browser extension created, backed up and restored a quantum-resistant account. Browser transactions exercised chain nomination, subnet staking, funded limit orders and automatic purchase plans, all on the founding software. That build could also pay a fee by selling alpha; Silt v2 removed this, and fees are SILT only. The CLI installed into a fresh Apple Silicon environment, recovered an encrypted wallet and followed a four-validator founding-software practice chain. [Browser transaction results](../substrate/localnet/verified-wallet-portfolio.json) · [Using siltcli](siltcli.md)

In a separate transport rehearsal, the browser rejected a mismatched genesis or certificate. The signed mainnet wallet pins the founding genesis and connects to the public HTTPS endpoint. Users can verify its checksum signature before loading it into Chrome. [Transport rehearsal](../substrate/localnet/verified-wallet-mainnet-profile-transport.json) · [Signed wallet releases](https://github.com/project-silt/wallet/releases/latest)

### Changing release signers

A runtime upgrade requires two of the three stewards to approve the exact code hash and activation terms. Steward rotation has a separate authorization and requires proof that incoming stewards control their keys. With the reviewed node and a shortened notice period, the incoming stewards took over at block 52 and approved a successor at block 53. It activated once at block 64. An archive node and a pruned node agreed on balances, issuance and runtime history through block 65. The public launch configuration requires 57,600 blocks of notice. [Rotation and upgrade receipt](../packages/mainnet/verified-release-operator.json) · [Offline approval procedure](../substrate/clients/RELEASE-STEWARDS.md)

### Dependency findings

The reviewed operator uses Debian’s patched OpenSSL. The inventory found no installed package with a newer security fix available in the tracker snapshot. The operator image still matched 130 open tracker entries and two with undetermined status. The smaller peer library inventory matched 23 open entries. These are package-level findings. Their counts do not measure how many are reachable through Silt. Four RustSec vulnerability entries match libraries in the node’s normal dependency graph. The wallet’s dependency inventory records the packages and code paths covered by that review. For an installed wallet, use its signed ZIP and release notes to identify the build when assessing an advisory. [Operator inventory](../packages/mainnet/audit.json) · [Wallet source review](../tools/silt-wallet/SILT-DEPENDENCIES.json) · [Wallet release notes](https://github.com/project-silt/wallet/releases)

### Checks that were still open before the switch

v47 (which replaced v46 before activation) is installed on-chain at block 300,000 and ends mining at block 400,000. Silt v2 still needs its nominated-proof-of-stake consensus built and tested (elections, per-era rewards, unstaking, slashing, partitions and a long multi-node run), a migration that keeps all mainnet history, and updated clients. v47, the safety release, is in preparation: deep-reorg protection and fresh checkpoints during mining, and a bridge in which the founding validator finalizes blocks with no block reward if v2 isn't live at block 400,001. Sustained public trading load and an independent security review remain open. [Live network status](https://siltapp.io/#explorer) · [The plan](roadmap.md) · [Security reporting](../SECURITY.md)
