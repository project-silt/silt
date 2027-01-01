# Exchange integration guide

This guide is for exchanges and custodians that list SILT. It covers running a node, addresses, detecting deposits, finality, withdrawals, fees, the existential deposit and the RPC interface.

Silt is a fork of Bittensor's Subtensor, so it is a Substrate chain. If you already list TAO, DOT or another Substrate token, most of your integration carries over. The two things that differ most are **post-quantum (ML-DSA-65) signatures** and **nominated proof of stake with post-quantum finality votes**.

The final values are in the signed release notes, and this page is updated to match. [The plan](roadmap.md)

## Key facts

| Item | Value |
| --- | --- |
| Token | SILT. 9 decimals: 1 SILT = 1,000,000,000 grains (siltcli calls a grain a "rao"). Cap 21,000,000. |
| Supply | Cap 21,000,000. Every SILT ever issued came from the block subsidy. The first 100,000 or so were mined openly on the first Silt chain, from block 1 to block 400,000, before staking took over ([Why Silt](why-silt.md)). After block 400,000 of the first chain, all new SILT goes to chain validators and nominators. Block numbers on Silt start again from 0, so don't reuse the first chain's block numbers. |
| Address format | SS58, prefix **42**, 32-byte account IDs. |
| Account keys | ML-DSA-65 (FIPS 204). No EVM. |
| Block time | 3 seconds |
| Block numbers | Silt's block N is block 400,000 + N of the chain it took over from. The first Silt block is 400,001 on that count. Nodes show the chain's own number (1, 2, 3, …); Siltapp shows the continued one. See "Block numbers continue from 400,000" below. |
| Finality | Nominated proof of stake, modeled on Polkadot. A block is final with signed votes from more than two-thirds of the finality committee (up to 100 elected chain validators, redrawn every 4 hours). Silt starts with one chain validator, run by the founder; more are added after multi-validator testing, target early January 2027. |
| When to credit a deposit | When the block is finalized on your own node. Not after a block count. |
| Typical finality delay | Finality rounds last 30 seconds, so expect about 30 to 60 seconds. |
| Fees | Paid in SILT by the sender. All fees go to the chain validators and nominators; none are burned. |
| Existential deposit | 500 grains (0.0000005 SILT) |
| Memo or tag | None needed. Give each customer their own address. |
| RPC | Standard Substrate JSON-RPC over HTTP and WebSocket, plus Silt methods. Default port 9944 on your node. |
| Node software | `node-subtensor-linux-amd64`, a signed Linux x86-64 program on the GitHub release `silt-mainnet-v2.0.0` of `project-silt/silt`. Its SHA-256 is `adc75805cd825a9bebea56c1313c69f8922e130093f4f5c5ed7e613f70613161`. It must also match the signed `SHA256SUMS` on the same release. The signature is what you trust, not this page. There is no ARM node file or image at launch. An ARM build is planned. |
| Genesis hash | Signed by the release key. The signed genesis manifest is at `https://siltnetwork.org/mainnet-genesis.json`, with its signature at `https://siltnetwork.org/mainnet-genesis.sig`. A copy is in the `project-silt/project-silt.github.io` repository (`raw.githubusercontent.com/project-silt/project-silt.github.io/main/mainnet-genesis.json` and `.sig`). siltcli verifies this manifest. The raw chain spec is served beside the manifest and is also on the GitHub release tag `silt-mainnet-v2.0.0`, with the node binaries and `SHA256SUMS`. |

## Run a node

Run your own node for deposits and withdrawals. Don't depend on a public RPC endpoint to tell you a deposit is final.

1. **Download the signed release.** Silt is shipped as a signed release: a manifest (`release.json`), its signature (`release.sig`) and the release public key. Verify the signature and the SHA-256 of every file before you install. [How upgrades are approved](launch.md#how-upgrades-are-approved)
2. **Use the published chain spec.** The chain spec is `silt-mainnet-v2.raw.json`. It is at `https://siltnetwork.org/silt-mainnet-v2.raw.json`, next to the signed manifest, and it is also an asset on the GitHub release `silt-mainnet-v2.0.0`. Both are the same file with the same hash. The hash is listed in `SHA256SUMS` on the release. Its genesis hash is signed by the release key (see the key facts above). Check that your node reports the same genesis hash on startup (`chain_getBlockHash(0)`).
3. **Run a full archive node.** Use `--state-pruning archive --blocks-pruning archive`, so you can read any past balance for reconciliation. Warp sync is disabled; nodes sync from block 0.
4. **Keep RPC private.** Bind RPC to loopback or a private network and use `--rpc-methods safe` on anything reachable by others.
5. **Don't run a chain validator unless you mean to.** An exchange node only needs to follow the chain. Running a chain validator means bonding SILT and keeping a signing key online; it is not needed to list SILT.

**Start command.** This is the same command as step 5 of [Run a node](launch.md#5-start-the-node). Use that page as the source if the two ever differ.

```bash
./node-subtensor-linux-amd64 --chain silt-mainnet-v2.raw.json --base-path ~/silt-node \
  --name "<your node name>" \
  --rpc-port 9944 --rpc-methods safe
```

Keep the RPC port private (the default listens on localhost only). Never expose it publicly or use --rpc-methods unsafe.

The default keeps every finalized block but only recent state. If you need balances at old blocks, add --state-pruning archive (more disk).

Without `--validator` this is a full node. Don't add `--bootnodes` by hand. The published spec carries the boot nodes and their pins. If you add your own `--bootnodes` or `--reserved-nodes`, also give `--pq-peer-pin <peer id>=<pin>` for each, or the node refuses to start. The node is based on Subtensor's `node-subtensor`, so its other flags follow Substrate's.

**Hardware.** This is what our own nodes use, not a guaranteed minimum. All run x86-64 Linux.

- Our own nodes run on 2 to 4 vCPU and 4 to 8 GB of RAM. Our chain validator runs on 4 vCPU and 8 GB.
- A normal node keeps every block but only recent state. On our testnet it grew about 0.2 GB a day on a quiet chain and up to about 0.45 GB a day under busy traffic. That is roughly 75 to 160 GB a year.
- An archive node (all historical state) grew about 1.3 GB a day on the busy testnet.
- Plan for about 200 GB of disk for the first year (at least 100 GB to start), and watch it: the chain keeps every block.

These figures were measured on our testnet and rehearsals, with 3-second blocks. Mainnet is not measured yet. We will update them after a week on mainnet.

**Boot nodes.** The two boot nodes are carried in the published chain spec (the `bootNodes` field of `silt-mainnet-v2.raw.json`), so your node finds them without any flag. For reference, they are:

```
/dns4/boot1.siltnetwork.org/tcp/30333/p2p/12D3KooWEifqScBC1LbHKd1B2Hiyxnno6Gu6EnUwL3nG22w16Yvv
/dns4/boot2.siltnetwork.org/tcp/30333/p2p/12D3KooWLHy4GyuiJ25xZxwHYDkEq1FjSqQJJxBCe3ds7eQdP8uf
```

## Addresses and account types

Every Silt account has one address: an SS58 string with prefix **42** that starts with `5` and encodes a 32-byte account ID. All account types below use this format, including accounts that came from the first Silt chain. Credit and pay this `5…` address. Account IDs from the node's RPC are raw 32-byte values; encode them as SS58 with prefix 42 (a `5…` address). Developers who want to know how Silt writes addresses can read [Address formats](address-formats.md). Show users the words "Silt address", not SS58 or legacy.

| Account type | Who has it | Address | Use at an exchange |
| --- | --- | --- | --- |
| **Fixed ML-DSA-65** (profile 5) | New wallets; the recommended default | A `5…` address, usable before the account's first transaction | Recommended for deposit addresses and hot wallets. No registration and no deposit. |
| **Rotating ML-DSA-65** (profile 4) | Optional, for cold storage | Needs a one-time registration and a 0.1 SILT deposit; the key changes with each transaction | Don't use for deposit addresses or hot wallets. See the note below. |

The chain also accepts Falcon-512 and Falcon-1024 accounts (profiles 6 to 9) and ML-DSA-65 accounts from the first Silt chain (profile 11). Credit and pay their `5…` addresses as usual.

**Fixed ML-DSA-65 accounts.** The address is derived from the ML-DSA-65 public key, and the runtime checks that it is not also a valid classic (sr25519 or ed25519) public key. A fixed account needs no registration: it can receive SILT at its address straight away and spend with a normal fee.

**Rotating accounts.** Optional, for cold storage only. A rotating account needs a one-time registration and a 0.1 SILT deposit, which its owner pays. Someone who has only its `5…` address can pay it but can't sponsor its registration. Its key changes with each transaction, so it can't sign several transactions in parallel. Credit and pay its `5…` address, as with any account. A `tao_` string is a Bittensor address: reject it.

**Staking reward pot (system account).** `5EYCAe5jKsDA3X2atoBzbT87dDYmh3X4sSmYH47LZon349UL` holds block rewards and fees until they're paid to stakers. It has no private key and never signs transactions. Don't treat it as a customer or counterparty address.

**Why post-quantum keys?** A large enough quantum computer could forge classic elliptic-curve signatures and take funds from any account whose public key is known. ML-DSA-65 is a final NIST standard (FIPS 204) designed to resist that. Silt's addresses use it. [Security model](security.md)

**Post-quantum accounts only.** Silt accepts only post-quantum signatures: no sr25519, ed25519 or ecdsa. Don't generate classic keys for SILT.

**Generating keys.** Create keys with siltcli, its Python SDK, or the `silt_core` library in the same wheels. To sign transactions, use the SDK (`silt` package in the siltcli wheel): it supports offline signing (`silt.mldsa_signing`) and checks the genesis hash and the account's key generation. The wheels need Python 3.10+ on macOS (Apple Silicon) or Linux x86-64/ARM64. Accounts use ML-DSA-65; each public key is about 1,952 bytes, derived from a 32-byte seed. siltcli 2.0.4 and the `silt_core` 1.0.1 wheels are on release `siltcli-2.0.4` (`siltcli-2.0.4-py3-none-any.whl` and the `silt_core-1.0.1` wheel for your platform), with `SHA256SUMS` and its signature `SHA256SUMS.sig`. No HSM support yet.

## Exchange note: Silt addresses and signing

A short summary for exchanges and custodians. In user-facing text, say "Silt address".

1. **Withdrawals are signed with ML-DSA-65.** Silt accepts only post-quantum signatures: no sr25519, ed25519 or ecdsa.
2. **Use fixed accounts for deposit addresses and hot wallets.** They need no registration and no deposit, and they're safe for parallel signing, because the key never rotates and nonces work as normal.
3. **Rotating accounts are optional, for cold storage only.** They need a one-time registration and a 0.1 SILT deposit, and the key changes with each transaction, so they can't sign in parallel.


## Detect deposits

Silt uses accounts, like Polkadot, not unspent outputs like Bitcoin. Give each customer their own deposit address. No memo or tag is needed.

**Block numbers continue from 400,000.** Silt's block N is block 400,000 + N of the chain it took over from, so the first Silt block is 400,001 on that count. The chain stores this offset as `SiltHeightOffset` (400,000) and uses it for the halving schedule. Siltapp's portal shows the continued number: block 1 is #400,001, and the first block reads "Genesis". Nodes (RPC), the indexer's JSON, Silt Wallet and siltcli show the chain's own number: 1, 2, 3, … To get the continued height from those, add 400,000. Identify a block by its hash. Keep the first chain's history apart from Silt's.

**Recommended method: follow finalized blocks and read events.**

1. Subscribe to `chain_subscribeFinalizedHeads`, or poll `chain_getFinalizedHead`.
2. For each newly finalized block, in order, read its events (`System.Events` at that block hash).
3. Credit a deposit for each `Balances.Transfer { from, to, amount }` event whose `to` is one of your deposit addresses, where the extrinsic it belongs to also emitted `System.ExtrinsicSuccess`. Staking rewards a staker sends to your address arrive as `Balances.Deposit` and `Staking.Rewarded` with no `Transfer`: credit those by hand, or state that you don't accept staking rewards at deposit addresses.
4. Record the block hash, extrinsic index and event index, and make that triple your idempotency key, so a restart never credits twice.

**Why events and not extrinsics?** SILT can arrive in ways other than a plain transfer call: inside a `utility.batch`, through a multisig or proxy, or from a pallet. Transfers emit `Balances.Transfer` whatever the call path. One exception: a staker can send staking rewards to any address, and those arrive as `Balances.Deposit` and `Staking.Rewarded`, with no `Transfer`. The SILT comes out of the staking reward pot. Credit them by hand, or state that you don't accept staking rewards at deposit addresses. Parsing only `balances.transfer_*` calls would miss some deposits.

**Reconcile against balances.** Read the account's balance at the finalized block (`System.Account`, field `data.free`). Alert if the credited total and the on-chain free balance drift apart (a staking reward sent to a deposit address will show up this way). Deposit addresses should never trade, stake or bond, so their free balance should change only through deposits and your own sweeps.

**Free and held balances.** Only the `free` balance can be spent. Other parts of an account can be held, for example an open order on the Alpha Market or bonded (staked) SILT. Never credit held funds.

**Alpha is not SILT.** Each subnet has its own token, alpha, held in separate storage with its own events. A `Balances.Transfer` event is always SILT. Ignore alpha events unless you list a specific alpha. If you do list one, each subnet's alpha starts at 0.0125 per block, halves every 42,000,000 blocks of the subnet's age, and is capped at 1,050,000 alpha for its lifetime. SILT's schedule is unchanged. The public testnet still uses the earlier alpha numbers: 0.25 per block and a 21,000,000 cap.

## When a deposit is final

**Credit a deposit only once its block is finalized on your own node.** On Silt, a finalized block can't be reverted unless more than one third of the chain validators' votes are malicious. Silt runs with one chain validator, the founder's, until others are added, so for now this rests on the founder's chain validator. [Launch: one chain validator first](silt-consensus.md#launch-one-chain-validator-first) Before finality, a block can still be replaced by a competing chain.

**Why finality and not a block count?** Chain validators take turns producing blocks every 3 seconds. Two chain validators can briefly build competing blocks, so an unfinalized block can disappear however many blocks follow it. A finalized block is different: it has signed votes from more than two-thirds of the finality committee, so it is not a matter of probability. This is how Polkadot and Bittensor deposits work too.

How finality works: chain validators sign finality votes with post-quantum ML-DSA-65 keys, and a block is final once more than two-thirds of the finality committee have signed. The committee is up to 100 elected chain validators that recently produced blocks, redrawn every 4 hours. Elections pick the chain validators; the committee leaves out validators that are offline or whose key double-signed. Rounds last 30 seconds.

**Recommended policy**

| Situation | Action |
| --- | --- |
| Block is finalized on your node | Credit the deposit. No extra confirmation count is needed. |
| Finalized head is more than 10 minutes behind the best block | Pause deposit crediting and alert. Keep accepting deposits; credit them once finality resumes. |


**What if finality stalls?** Blocks and transactions continue while finality stalls; only the finalized head stops moving. Finality resumes once more than two-thirds of the finality committee is voting again. It never reverts a block you have already credited.

**Monitoring.** Compare `chain_getHeader()` (best block) with the header at `chain_getFinalizedHead()` to measure the lag.

## Send withdrawals

Send SILT with `Balances.transfer_keep_alive(dest, value)`. It refuses any transfer that would leave the sender below the existential deposit, so your hot wallet can't be emptied by mistake.

1. **Check `5…` destinations.** If the destination is a `5…` address, read its account at the latest finalized block (`System.Account` through `state_getStorage(key, at)`). Also read the same account in `HashedAccounts.MlDsaAccounts`. Count the address as a known Silt account only if its nonce is above zero (it has signed on Silt), or its `MlDsaAccounts` entry starts with the bytes `02 0b` (an account carried over from the first Silt chain). **A balance proves nothing:** anyone can send SILT to any address, including one nobody can spend from. Treat every other address as never seen. If any lookup fails or times out, treat it as never seen. Bittensor, Polkadot and other exchanges' addresses also start with `5`, and SILT sent to one of those can never be spent. Warn the customer, or require them to confirm the address came from a Silt wallet, before you send. Refuse the well-known public test keys (//Alice, //Bob, //Charlie, //Dave, //Eve and //Ferdie, and each one's //stash, as sr25519 and as ed25519): Silt can't sign for them, so SILT sent to one can never be moved again.
2. **Build the call** from the chain's runtime metadata, as for any Substrate chain. Fetch the metadata again after every runtime upgrade (watch `spec_version` from `state_getRuntimeVersion`).
3. **Get the nonce** with `system_accountNextIndex(address)`. Track pending nonces yourself if you send several withdrawals per block.
4. **Make it mortal.** Use a mortal era period of at least 64 blocks (about 3 minutes); Silt finality can trail the best block by 20+ blocks. If a withdrawal isn't included before it expires, it can never be included later, so you can safely rebuild it.
5. **Sign with ML-DSA-65.** Silt keeps Substrate's standard signed transaction format. The ML-DSA-65 proof travels in the address field (`MultiAddress::Raw`), and the signature field holds a fixed placeholder, which is never an authorization. The signed payload includes the genesis hash, the spec version and the era. Use siltcli or its SDK as the reference.
6. **Submit** with `author_submitAndWatchExtrinsic` or `author_submitExtrinsic`.
7. **Confirm** that the extrinsic is in a **finalized** block and emitted `System.ExtrinsicSuccess`, and that a matching `Balances.Transfer` event exists. Only then mark the withdrawal complete.

**Nonces don't reset.** Fixed ML-DSA-65 accounts keep their nonce even if their balance drops to zero. An old signed transaction can never be replayed after an account is emptied and refunded.

**Sweeping.** Each deposit address needs its own signed transaction to move funds to your hot wallet. With post-quantum signatures, each transaction is about 5.5 KB. Most of its fee is the weight fee for the call and the signature check, not the length fee. Batch sweeps when it suits you.

**Withdrawal address checks.** Accept only `5…` addresses (SS58 prefix 42 with a valid checksum). Reject `tao_` addresses, other networks' prefixes (such as Polkadot `1…`), raw hex IDs and `0x…` addresses, and never convert them into a `5…` address. For a `5…` address the chain has never seen, follow step 1 above. Reject a withdrawal smaller than the existential deposit if the destination account may be empty (see below).

## Fees (SILT only)

**Fees are paid in SILT by the account that signs the transaction.** Two exceptions: an account can agree to pay for calls its proxy makes, and some subnet calls signed by a hotkey are charged to its coldkey. Nothing else can pay your fee. Use `payment_queryInfo(extrinsic)` (or the runtime API `TransactionPaymentApi_query_info`) to quote the fee for the exact signed bytes before you submit.

- The fee is a weight fee (the computation the call costs) plus a length fee (its size in bytes). The fee multiplier is fixed, so fees don't rise with congestion. A tip is accepted but does not raise priority. Leave it at 0.
- Fees are not burned. They go to the chain validators and nominators.
- Fees are SILT only. An account that holds only alpha needs a little SILT before it can transact.

**Who earns new SILT.** All new SILT goes to the chain validators and nominators who secure the chain, shared by stake. [SILT supply and rewards](tokenomics.md)

**Observed fees.** These are values seen in rehearsal, not formulas. Real fees vary with the size and weight of the call, so always quote with `payment_queryInfo` instead of hard-coding them. A runtime upgrade can change them.

- A plain transfer costs about 0.00034 SILT.
- A 2-of-3 multisig proposal reserves 0.196 SILT from the first signer. It is returned when the proposal is executed or cancelled.
- Approving a large runtime upgrade (about 2.3 MB) cost about 0.103 SILT. Normal calls cost far less.
- Fees go to the validators' reward pool.
- The existential deposit is 500 grains (0.0000005 SILT).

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

For about the first 90 days (until block 2,592,000, the chain's own count; Siltapp shows it as #2,992,000), a 2-of-3 steward multisig can upgrade the runtime. After that block, the runtime removes that key by itself and nobody can push an on-chain change; fixes then ship as new node releases that operators choose to install. [Governance](../GOVERNANCE.md)

For an exchange this means: watch `spec_version`, refresh metadata after each upgrade, and follow the release announcements. The date of the first runtime upgrade, if any, and an announcement channel for integrators are **to be announced**.

## Integration checklist

- Node from the signed release, archive mode, genesis hash checked against the signed value (`mainnet-genesis.json` and its `.sig`)
- Address validation: `5…` only (SS58 prefix 42, 32 bytes, checksum); reject `tao_`, other prefixes, hex and `0x`
- Deposit addresses and hot wallet: fixed ML-DSA-65 accounts
- Deposits read from `Balances.Transfer` events in finalized blocks only, idempotent by (block hash, extrinsic, event)
- Alert and pause crediting when the finalized head lags by more than 10 minutes
- Withdrawals: `transfer_keep_alive`, mortal era, fee quoted with `payment_queryInfo`, completed only when finalized
- Withdrawals to a `5…` address the chain has never seen (nonce zero and no first-chain `HashedAccounts.MlDsaAccounts` entry at the finalized block, whatever its balance): warn or require confirmation
- Minimum withdrawal of at least the existential deposit (500 grains); in practice set a much higher minimum
- Runtime upgrade monitoring through `spec_version`

## Credits

Silt is built on Subtensor by the Opentensor Foundation and Bittensor contributors (Apache-2.0), and on Substrate by Parity Technologies, including the Aura and GRANDPA designs. The ML-DSA account format comes from upstream Subtensor's hashed accounts. The Alpha Market follows the design of Stellar's SDEX; no Stellar code is used.
