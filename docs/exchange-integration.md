# Exchange integration guide

This guide is for exchanges and custodians that list SILT. It covers running a node, addresses, detecting deposits, finality, withdrawals, fees, the existential deposit and the RPC interface.

Silt is a fork of Bittensor's Subtensor, so it is a Substrate chain. If you already list TAO, DOT or another Substrate token, most of your integration carries over. The two things that differ most are **post-quantum (ML-DSA-65) signatures** and **nominated proof of stake with post-quantum finality votes**.

Anything marked **To be confirmed** may change. The final values are in the signed release notes, and this page is updated to match. [The plan](roadmap.md)

## Key facts

| Item | Value |
| --- | --- |
| Token | SILT. 9 decimals: 1 SILT = 1,000,000,000 grains (siltcli calls a grain a "rao"). Cap 21,000,000. |
| Supply | Cap 21,000,000. Every SILT ever issued came from the block subsidy. The first 100,000 or so are being mined openly on the first Silt chain, from block 1 to block 400,000, until staking takes over ([How Silt started](https://siltnetwork.org/how-silt-started)). After block 400,000 of the first chain, all new SILT goes to chain validators and nominators. Block numbers on Silt will start again from 0, so don't reuse the first chain's block numbers. |
| Address format | SS58, prefix **42**, 32-byte account IDs. |
| Account keys | ML-DSA-65 (FIPS 204). No EVM. |
| Block time | 3 seconds |
| Block numbers | Silt numbers its blocks from 0. |
| Finality | Nominated proof of stake, modeled on Polkadot. A block is final with signed votes from more than two-thirds of the finality committee (up to 150 elected chain validators, redrawn every 4 hours). Silt starts with one chain validator, run by the founder; more are added after multi-validator testing, target early January. |
| When to credit a deposit | When the block is finalized on your own node. Not after a block count. |
| Typical finality delay | Finality rounds last 30 seconds, so expect about 30 to 60 seconds. |
| Fees | Paid in SILT by the sender. All fees go to the chain validators and nominators; none are burned. |
| Existential deposit | 500 grains (0.0000005 SILT) |
| Memo or tag | None needed. Give each customer their own address. |
| RPC | Standard Substrate JSON-RPC over HTTP and WebSocket, plus Silt methods. Default port 9944 on your node. |
| Node software | `node-subtensor`, signed Linux x86-64 and ARM64 release (**To be confirmed**: name, packaging and platforms) |
| Genesis hash | Signed by the release key. The signed genesis is at `https://siltnetwork.org/mainnet-genesis.json` with its signature at `https://siltnetwork.org/mainnet-genesis.sig`, with copies on the GitHub release tag `silt-mainnet-v2-genesis`. |

## Run a node

Run your own node for deposits and withdrawals. Don't depend on a public RPC endpoint to tell you a deposit is final.

1. **Download the signed release.** Silt is shipped as a signed release: a manifest (`release.json`), its signature (`release.sig`) and the release public key. Verify the signature and the SHA-256 of every file before you install. [How upgrades are approved](launch.md#how-upgrades-are-approved)
2. **Use the published chain spec.** Its genesis hash is signed by the release key (see the key facts above). Check that your node reports the same genesis hash on startup (`chain_getBlockHash(0)`).
3. **Run a full archive node.** Use `--state-pruning archive --blocks-pruning archive`, so you can read any past balance for reconciliation. Warp sync is disabled; nodes sync from block 0.
4. **Keep RPC private.** Bind RPC to loopback or a private network and use `--rpc-methods safe` on anything reachable by others.
5. **Don't run a chain validator unless you mean to.** An exchange node only needs to follow the chain. Running a chain validator means bonding SILT and keeping a signing key online; it is not needed to list SILT.

**To be confirmed:** the exact release tag, binary name, chain spec file name, bootnodes, minimum hardware and the final CLI flags. The node is based on Subtensor's `node-subtensor`, so its flags follow Substrate's.

## Addresses and account types

Every Silt address is an SS58 string with prefix **42** that encodes a 32-byte account ID. All account types below use this same format. Fixed ML-DSA-65 accounts, the default in the Silt Wallet and siltcli, have a `silt_` address, which Silt Wallet shows, and its `5…` form. Treat either as a normal deposit and withdrawal address. Every account created with Silt's post-quantum keys also has a second, 104-character form of the same address that starts with `silt_`. Accounts from the first Silt chain keep their `5…` address and have no `silt_` form. It is a client-side encoding: the chain sees the same account. Keep accepting `5…` deposits either way. Show users the words "Silt address", not SS58 or legacy.

| Account type | Who has it | Address | Use at an exchange |
| --- | --- | --- | --- |
| **Fixed ML-DSA-65** (profile 5) | New wallets; the recommended default | A `silt_` address (shown by Silt Wallet) and its `5…` form, usable before the account's first transaction | Recommended for deposit addresses and hot wallets. No registration and no deposit. |
| **Rotating ML-DSA-65** (profile 4) | Optional, for cold storage | Needs a one-time registration and a 0.1 SILT deposit; the key changes with each transaction | Don't use for deposit addresses or hot wallets. See the note below. |

The chain also accepts Falcon-512 and Falcon-1024 accounts (profiles 6 to 9) and ML-DSA-65 accounts from the first Silt chain (profile 11). Credit and pay their `5…` addresses as usual.

**Fixed ML-DSA-65 accounts.** The address is derived from the ML-DSA-65 public key, and the runtime checks that it is not also a valid classic (sr25519 or ed25519) public key. A fixed account needs no registration: it can receive SILT at its address straight away and spend with a normal fee.

**Rotating accounts.** Optional, for cold storage only. A rotating account needs a one-time registration and a 0.1 SILT deposit, and its key changes with each transaction, so it can't sign several transactions in parallel. Its address shows in the `silt_` form; credit and pay the `5…` account it names, as with any `silt_` address. A `tao_` string is a Bittensor address: reject it.

**Why post-quantum keys?** A large enough quantum computer could forge classic elliptic-curve signatures and take funds from any account whose public key is known. ML-DSA-65 is a final NIST standard (FIPS 204) designed to resist that. Silt's addresses use it. [Security model](security.md)

**Post-quantum accounts only.** Silt accepts only post-quantum signatures: no sr25519, ed25519 or ecdsa. Don't generate classic keys for SILT.

**Generating keys.** The reference tools are siltcli and its Python SDK, which create fixed ML-DSA-65 wallets. Each key is about 1,952 bytes public and is derived from a 32-byte seed. **To be confirmed:** the public release of siltcli, its SDK and any standalone signing library for your own custody stack, and support in hardware security modules.

## Exchange note: Silt addresses and signing

A short summary for exchanges and custodians. In user-facing text, say "Silt address".

1. **`silt_` addresses.** Converting a `silt_` address to its `5…` form takes one SDK call, which returns the `5…` string or raises an error for an invalid address. Credit and pay the `5…` account. Both forms name the same account.
   - Python (silt-core, from the signed Silt release): `silt_core.silt_address_to_ss58(address)`. Don't use Bittensor's `bittensor-core` package from PyPI: it makes different accounts from the same seed, and SILT sent to them is stuck.
   - siltcli SDK: `from silt.receiving import silt_address_to_ss58`
   - Rust (Silt's own build of the crate): `bittensor_core::keys::silt_address_to_ss58(address)`
   - JavaScript (wasm): `siltAddressToSs58(address)`
2. **Withdrawals are signed with ML-DSA-65.** Silt accepts only post-quantum signatures: no sr25519, ed25519 or ecdsa.
3. **Use fixed accounts for deposit addresses and hot wallets.** They need no registration and no deposit, and they're safe for parallel signing, because the key never rotates and nonces work as normal.
4. **Rotating accounts are optional, for cold storage only.** They need a one-time registration and a 0.1 SILT deposit, and the key changes with each transaction, so they can't sign in parallel.

Keep accepting `5…` deposits either way.

## Detect deposits

Silt uses accounts, like Polkadot, not unspent outputs like Bitcoin. Give each customer their own deposit address. No memo or tag is needed.

**Block numbers start again from 0.** When Silt takes over from the first chain, its block numbers will start again from 0. Don't reuse the first chain's block numbers. Identify a block by its hash, and keep the first chain's history apart from Silt's.

**Recommended method: follow finalized blocks and read events.**

1. Subscribe to `chain_subscribeFinalizedHeads`, or poll `chain_getFinalizedHead`.
2. For each newly finalized block, in order, read its events (`System.Events` at that block hash).
3. Credit a deposit for each `Balances.Transfer { from, to, amount }` event whose `to` is one of your deposit addresses, where the extrinsic it belongs to also emitted `System.ExtrinsicSuccess`. Staking rewards a staker sends to your address arrive as `Balances.Deposit` and `Staking.Rewarded` with no `Transfer`: credit those by hand, or state that you don't accept staking rewards at deposit addresses.
4. Record the block hash, extrinsic index and event index, and make that triple your idempotency key, so a restart never credits twice.

**Why events and not extrinsics?** SILT can arrive in ways other than a plain transfer call: inside a `utility.batch`, through a multisig or proxy, or from a pallet. Transfers emit `Balances.Transfer` whatever the call path. One exception: a staker can send staking rewards to any address, and those arrive as `Balances.Deposit` and `Staking.Rewarded`, with no `Transfer`. Credit them by hand, or state that you don't accept staking rewards at deposit addresses. Parsing only `balances.transfer_*` calls would miss some deposits.

**Reconcile against balances.** Read the account's balance at the finalized block (`System.Account`, field `data.free`). Alert if the credited total and the on-chain free balance drift apart (a staking reward sent to a deposit address will show up this way). Deposit addresses should never trade, stake or bond, so their free balance should change only through deposits and your own sweeps.

**Free and held balances.** Only the `free` balance can be spent. Other parts of an account can be held, for example an open order on the Alpha Market or bonded (staked) SILT. Never credit held funds.

**Alpha is not SILT.** Each subnet has its own token, alpha, held in separate storage with its own events. A `Balances.Transfer` event is always SILT. Ignore alpha events unless you list a specific alpha.

## When a deposit is final

**Credit a deposit only once its block is finalized on your own node.** On Silt, a finalized block can't be reverted unless more than one third of the chain validators' votes are malicious. Silt runs with one chain validator, the founder's, until others are added, so for now this rests on the founder's chain validator. [Launch: one chain validator first](silt-consensus.md#launch-one-chain-validator-first) Before finality, a block can still be replaced by a competing chain.

**Why finality and not a block count?** Chain validators take turns producing blocks every 3 seconds. Two chain validators can briefly build competing blocks, so an unfinalized block can disappear however many blocks follow it. A finalized block is different: it has signed votes from more than two-thirds of the finality committee, so it is not a matter of probability. This is how Polkadot and Bittensor deposits work too.

How finality works: chain validators sign finality votes with post-quantum ML-DSA-65 keys, and a block is final once more than two-thirds of the finality committee have signed. The committee is up to 150 elected chain validators that recently produced blocks, redrawn every 4 hours. Elections pick the chain validators; the committee leaves out validators that are offline or whose key double-signed. Rounds last 30 seconds.

**Recommended policy**

| Situation | Action |
| --- | --- |
| Block is finalized on your node | Credit the deposit. No extra confirmation count is needed. |
| Finalized head is more than 10 minutes behind the best block | Pause deposit crediting and alert. Keep accepting deposits; credit them once finality resumes. |


**What if finality stalls?** Blocks and transactions continue while finality stalls; only the finalized head stops moving. Finality resumes once more than two-thirds of the finality committee is voting again. It never reverts a block you have already credited.

**Monitoring.** Compare `chain_getHeader()` (best block) with the header at `chain_getFinalizedHead()` to measure the lag.

## Send withdrawals

Send SILT with `Balances.transfer_keep_alive(dest, value)`. It refuses any transfer that would leave the sender below the existential deposit, so your hot wallet can't be emptied by mistake.

1. **Check `5…` destinations.** If the destination is a `5…` address, read its account at the latest finalized block (`System.Account` through `state_getStorage(key, at)`). If it has no nonce and no balance, the chain has never seen it. Bittensor, Polkadot and other exchanges' addresses also start with `5`, and SILT sent to one of those can never be spent. Warn the customer, or require them to confirm the address came from a Silt wallet, before you send. `silt_` addresses need no such check: the checksum proves it is a Silt address.
2. **Build the call** from the chain's runtime metadata, as for any Substrate chain. Fetch the metadata again after every runtime upgrade (watch `spec_version` from `state_getRuntimeVersion`).
3. **Get the nonce** with `system_accountNextIndex(address)`. Track pending nonces yourself if you send several withdrawals per block.
4. **Make it mortal.** Use a mortal era (for example 64 blocks, about 3 minutes). If a withdrawal isn't included before it expires, it can never be included later, so you can safely rebuild it.
5. **Sign with ML-DSA-65.** Silt keeps Substrate's standard signed transaction format. The ML-DSA-65 proof travels in the address field (`MultiAddress::Raw`), and the signature field holds a fixed placeholder, which is never an authorization. The signed payload includes the genesis hash, the spec version and the era. Use siltcli or its SDK as the reference.
6. **Submit** with `author_submitAndWatchExtrinsic` or `author_submitExtrinsic`.
7. **Confirm** that the extrinsic is in a **finalized** block and emitted `System.ExtrinsicSuccess`, and that a matching `Balances.Transfer` event exists. Only then mark the withdrawal complete.

**Nonces don't reset.** Fixed ML-DSA-65 accounts keep their nonce even if their balance drops to zero. An old signed transaction can never be replayed after an account is emptied and refunded.

**Sweeping.** Each deposit address needs its own signed transaction to move funds to your hot wallet. With post-quantum signatures, each transaction is about 5.5 KB. Most of its fee is the weight fee for the call and the signature check, not the length fee. Batch sweeps when it suits you.

**Withdrawal address checks.** Accept Silt addresses in either form: a `5…` address (SS58 prefix 42 with a valid checksum), or a `silt_` address converted to its `5…` account (see the [exchange note](#exchange-note-silt-addresses-and-signing)). Reject `tao_` addresses, other networks' prefixes (such as Polkadot `1…`), raw hex IDs and `0x…` addresses, and never convert them into a `5…` address. For a `5…` address the chain has never seen, follow step 1 above. Reject a withdrawal smaller than the existential deposit if the destination account may be empty (see below).

## Fees (SILT only)

**Fees are paid in SILT by the account that signs the transaction.** Two exceptions: an account can agree to pay for calls its proxy makes, and some subnet calls signed by a hotkey are charged to its coldkey. Nothing else can pay your fee. Use `payment_queryInfo(extrinsic)` (or the runtime API `TransactionPaymentApi_query_info`) to quote the fee for the exact signed bytes before you submit.

- The fee is a weight fee (the computation the call costs) plus a length fee (its size in bytes). The fee multiplier is fixed, so fees don't rise with congestion. A tip is accepted but does not raise priority. Leave it at 0.
- Fees are not burned. They go to the chain validators and nominators.
- Fees are SILT only. An account that holds only alpha needs a little SILT before it can transact.

**Who earns new SILT.** All new SILT goes to the chain validators and nominators who secure the chain, shared by stake. [SILT supply and rewards](tokenomics.md)

**To be confirmed:** final fee constants. On the testnet in December 2026, an ordinary transfer (`transfer_keep_alive`, ML-DSA-65, 5,482 bytes) cost 332,352 grains, about 0.00033 SILT. About 2,700 grains of that is the length fee; the rest is the weight fee for the call and the signature check. A sender's first transfer cost the same. This can change with a runtime upgrade, so always quote with `payment_queryInfo` instead of hard-coding.

## The existential deposit

**The existential deposit (ED) is 500 grains (0.0000005 SILT).** An account whose total balance falls below it loses the remainder. (A fixed account that has signed before keeps its nonce record.)

- A transfer that would create a new account with less than 500 grains fails.
- `transfer_keep_alive` refuses to take the sender below 500 grains. To empty an account on purpose, use `Balances.transfer_all(dest, keep_alive: false)`.
- Removing an account never resets its nonce for fixed ML-DSA-65 accounts (see above).

**Why so small?** The ED stops the state filling up with empty accounts. Silt's is tiny so it never gets in the way of real payments, and the post-quantum per-transaction cost already discourages dust spam.

## RPC and API

Silt nodes serve standard Substrate JSON-RPC over HTTP and WebSocket on one port (default **9944**). The methods an exchange needs:

| Purpose | Method |
| --- | --- |
| Genesis hash | `chain_getBlockHash(0)` |
| Finalized head | `chain_getFinalizedHead`, `chain_subscribeFinalizedHeads` |
| Best head | `chain_getHeader`, `chain_subscribeNewHeads` |
| Block and extrinsics | `chain_getBlock(hash)` |
| Events, balances, any storage | `state_getStorage(key, at)`, `state_queryStorageAt` |
| Runtime version and metadata | `state_getRuntimeVersion`, `state_getMetadata` |
| Next nonce | `system_accountNextIndex(address)` |
| Fee quote | `payment_queryInfo(extrinsic, at)` |
| Submit | `author_submitExtrinsic`, `author_submitAndWatchExtrinsic` |
| Node health | `system_health`, `system_syncState`, `system_chain`, `system_properties` |
| Finality status and proofs | `chain_getFinalizedHead()` works as on any Substrate chain. Silt adds `siltConsensus_roundState`, `siltConsensus_committee`, `siltConsensus_proveFinality`, `siltConsensus_slotLeader` and `siltConsensus_localSeats`, and the subscription `siltConsensus_subscribeJustifications`. |

`system_properties` returns `{ "ss58Format": 42, "tokenDecimals": 9, "tokenSymbol": "SILT" }`.

Silt also has methods for subnets and the Alpha Market (`orderbook_*` and subtensor methods). An exchange that lists only SILT doesn't need them. Finality methods are listed above.

**Public endpoints.** Silt uses `https://rpc.siltnetwork.org/` and `wss://rpc.siltnetwork.org`. Use public endpoints only for cross-checks, never as your source of truth. Silt activity and history come from Siltapp's own API.

**Explorer.** [siltapp.io](https://siltapp.io/#explorer) follows Silt.

## Issuance

Silt pays 0.25 SILT per block to chain validators and nominators. The reward halves every 42 million blocks. The count includes the first 400,000 blocks of the chain Silt grew from, so on Silt's own block numbers block 41,600,000 is the last to pay 0.25 SILT and block 41,600,001 is the first to pay 0.125 SILT. That is about four years after the network starts, and the 21,000,000 cap is unchanged. `Balances.TotalIssuance` equals the SILT that exists. Fees don't create SILT. It rises only with the block subsidy.

## Upgrades and governance

For about the first 90 days (until block 2,592,000), a 2-of-3 steward multisig can upgrade the runtime. After that block, the runtime removes that key by itself and nobody can push an on-chain change; fixes then ship as new node releases that operators choose to install. [Governance](../GOVERNANCE.md)

For an exchange this means: watch `spec_version`, refresh metadata after each upgrade, and follow the release announcements. **To be confirmed:** the date of the first runtime upgrade, if any, and an announcement channel for integrators.

## Integration checklist

- Node from the signed release, archive mode, genesis hash checked against the signed value (`mainnet-genesis.json` and its `.sig`)
- Address validation: `5…` (SS58 prefix 42, 32 bytes, checksum) or `silt_` converted to `5…`; reject `tao_`, other prefixes, hex and `0x`
- Deposit addresses and hot wallet: fixed ML-DSA-65 accounts
- Deposits read from `Balances.Transfer` events in finalized blocks only, idempotent by (block hash, extrinsic, event)
- Alert and pause crediting when the finalized head lags by more than 10 minutes
- Withdrawals: `transfer_keep_alive`, mortal era, fee quoted with `payment_queryInfo`, completed only when finalized
- Withdrawals to a `5…` address the chain has never seen (no nonce, no balance at the finalized block): warn or require confirmation
- Minimum withdrawal of at least the existential deposit (500 grains); in practice set a much higher minimum
- Runtime upgrade monitoring through `spec_version`

## Credits

Silt is built on Subtensor by the Opentensor Foundation and Bittensor contributors (Apache-2.0), and on Substrate by Parity Technologies, including the Aura and GRANDPA designs. The ML-DSA account format comes from upstream Subtensor's hashed accounts. The Alpha Market follows the design of Stellar's SDEX; no Stellar code is used.
