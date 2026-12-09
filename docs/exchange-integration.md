# Exchange integration guide (Silt v2)

This guide is for exchanges and custodians that list SILT once Silt v2 is live. It covers running a v2 node, addresses, detecting deposits, finality, withdrawals, fees, the existential deposit, the RPC interface and how balances moved over from the proof-of-work chain.

Silt v2 is a fork of Bittensor's Subtensor, so it is a Substrate chain. If you already list TAO, DOT or another Substrate token, most of your integration carries over. The two things that differ most are **post-quantum (ML-DSA-65) signatures** and **finality from a 150-seat committee**.

Silt v2 is still in development. Anything marked **To be confirmed** may change before launch. The final values will be in the signed v2 release notes, and this page will be updated to match. [The plan and timeline](roadmap.md)

## Key facts

| Item | Value |
| --- | --- |
| Token | SILT. 9 decimals: 1 SILT = 1,000,000,000 grains (siltcli v2 calls a grain a "rao"). Cap 21,000,000. |
| Supply at the start of v2 | Exactly the SILT mined on the proof-of-work chain: 100,000 SILT if v2 starts after block 400,000 |
| Address format | SS58, prefix **42**, 32-byte account IDs. Unchanged from the proof-of-work chain. |
| Account keys | ML-DSA-65 (FIPS 204). No EVM. |
| Block time | 3 seconds |
| Block numbers | v2 numbers its blocks from 0. v2 block 1 is Silt height 400,001 for rewards and halvings. |
| Finality | A committee of up to 150 seats; a block is final with votes from more than two-thirds (101 of 150). In the first year, a founder safeguard seat also votes with 450 votes (401 of 600 needed). |
| When to credit a deposit | When the block is finalized on your own node. Not after a block count. |
| Typical finality delay | About 30 to 60 seconds for committee members; up to about 5 minutes on a node that is not in the committee |
| Fees | Paid in SILT by the sender. Not burned: they go to the seats that secure the chain. |
| Existential deposit | 500 grains (0.0000005 SILT) |
| Memo or tag | None needed. Give each customer their own address. |
| RPC | Standard Substrate JSON-RPC over HTTP and WebSocket, plus Silt methods. Default port 9944 on your node. |
| Node software | `node-subtensor`, signed Linux x86-64 and ARM64 release (**To be confirmed**: name, packaging and platforms) |
| v2 genesis hash | Published and signed after block 400,000 (**To be confirmed**) |

## How Silt v2 relates to the proof-of-work chain

Silt launched in December 2026 as a CPU proof-of-work chain. Mining ends at block 400,000 (around December 19, 2026). Silt v2 continues from there as a **new chain with a new genesis**, built from the old chain's final state.

**Why a new genesis and not an upgrade?** The old chain and v2 are different codebases, so the old nodes can't be upgraded in place. Instead, the old chain stops at block 400,000, its final state is exported, and the v2 genesis is built from that export. Every step is deterministic, so anyone can repeat it and get the same v2 genesis hash.

What this means for you:

- **Use only the v2 chain.** The proof-of-work chain is frozen at block 400,000 and makes no further blocks. Do not run an old-chain node for deposits.
- **Block numbers restart.** v2 block 1 follows old block 400,000. If you store heights, keep them per chain (for example `silt-pow:400000` and `silt-v2:1`).
- **Addresses and balances are unchanged.** Every old address string is valid on v2 and holds the same SILT (details in [How balances carried over](#how-balances-carried-over-at-block-400000)).
- **The v2 genesis commits to the old chain.** The genesis state contains a record of the old genesis hash, block 400,000's hash and state root, and the hash of the export. Anyone can read it with `state_getStorage` (raw key `silt:v2:predecessor`).

If Silt v2 is not ready at block 400,001, the old chain keeps running under v47 with no new SILT, finalized by the founding validator alone, and v2 starts later from a different height by the same route. Supply stays the same either way, because v47 creates no SILT after block 400,000. **To be confirmed:** the go/no-go decision is planned for December 15, 2026.

## Run a v2 node

Run your own node for deposits and withdrawals. Don't depend on a public RPC endpoint to tell you a deposit is final.

1. **Download the signed release.** v2 is shipped like the current releases: a manifest (`release.json`), its signature (`release.sig`) and the release public key. Verify the signature and the SHA-256 of every file before you install. [How signed releases work](launch.md)
2. **Use the published v2 chain spec.** Its genesis hash is signed by the release key after block 400,000. Check that your node reports the same genesis hash on startup (`chain_getBlockHash(0)`).
3. **Run a full archive node.** Use `--state-pruning archive --blocks-pruning archive`, so you can read any past balance for reconciliation. Warp sync is disabled in v2; nodes sync from block 0, which is short because v2 starts fresh.
4. **Keep RPC private.** Bind RPC to loopback or a private network and use `--rpc-methods safe` on anything reachable by others.
5. **Don't run a seat unless you mean to.** An exchange node only needs to follow the chain. Taking a seat bonds 10 SILT permanently and requires a seat key; it is not needed to list SILT.

**To be confirmed:** the exact release tag, binary name, chain spec file name, bootnodes, minimum hardware and the final CLI flags. The node is based on Subtensor's `node-subtensor`, so its flags follow Substrate's.

**Verify the genesis yourself (optional).** The migration tools need only Python 3.10 or later. With an archive node of the old chain, run the exporter at block 400,000 and the genesis builder on its output. You get the same `export_sha256` and v2 genesis hash as everyone else, or the build fails. **To be confirmed:** the public location of the tools.

## Addresses and account types

Every Silt address is an SS58 string with prefix **42** that encodes a 32-byte account ID. All account types below use this same format, so your address validator only needs to check SS58 prefix 42, a 32-byte payload and the checksum.

| Account type | Who has it | Address | Use at an exchange |
| --- | --- | --- | --- |
| **Legacy Silt ML-DSA-65** | Every account that existed on the proof-of-work chain at block 400,000 | Unchanged from the old chain | Valid destination for withdrawals. Its owner spends it with their existing Silt key. |
| **Fixed ML-DSA-65** (profile 5) | New v2 wallets; the recommended default | One SS58 address, usable before the account's first transaction | Recommended for deposit addresses and hot wallets. No registration and no deposit. |
| **Rotating ML-DSA-65** (profile 4) | Wallets that choose key rotation | Must be registered on chain before it receives funds | Don't use for deposit addresses. See the note below. |

**Legacy accounts.** On the old chain, an account ID is `SHA-384("silt-ml-dsa-65-account-v9\0" ‖ public key)`, first 32 bytes. v2 keeps exactly those 32 bytes, so every old address string is the same on v2. Old accounts sign v2 transactions through a legacy ML-DSA-65 profile that only those accounts may use. Old signatures can never be replayed on v2: v2 transactions sign over the v2 genesis hash and a different signing context.

**Fixed ML-DSA-65 accounts.** The address is derived from the ML-DSA-65 public key, and the runtime checks that it is not also a valid classic (sr25519 or ed25519) public key. A fixed account needs no registration: it can receive SILT at its address straight away and spend with a normal fee.

**Rotating accounts.** Upstream Subtensor shows a rotating account's receiving descriptor as a long string starting with `tao_`. That is not an SS58 address, and the account must be registered before it receives funds. Accept only SS58 addresses in your withdrawal form, and ask customers with rotating wallets for their registered SS58 address. **To be confirmed:** whether Silt keeps, renames or disables the descriptor format.

**Why post-quantum keys?** A large enough quantum computer could forge classic elliptic-curve signatures and take funds from any account whose public key is known. ML-DSA-65 is a final NIST standard (FIPS 204) designed to resist that. Silt's addresses have used it since launch. [Security model](security.md)

**To be confirmed:** whether v2 mainnet accepts any classic (sr25519 or ed25519) account signatures. The Silt design calls for post-quantum accounts only. Don't generate classic keys for SILT.

**Generating keys.** The reference tools are siltcli v2 and its Python SDK, which create fixed ML-DSA-65 wallets. Each key is about 1,952 bytes public and is derived from a 32-byte seed. **To be confirmed:** the public release of siltcli v2, its SDK and any standalone signing library for your own custody stack, and support in hardware security modules.

## Detect deposits

Silt uses accounts, like Polkadot, not unspent outputs like Bitcoin. Give each customer their own deposit address. No memo or tag is needed.

**Recommended method: follow finalized blocks and read events.**

1. Subscribe to `chain_subscribeFinalizedHeads`, or poll `chain_getFinalizedHead`.
2. For each newly finalized block, in order, read its events (`System.Events` at that block hash).
3. Credit a deposit for each `Balances.Transfer { from, to, amount }` event whose `to` is one of your deposit addresses, where the extrinsic it belongs to also emitted `System.ExtrinsicSuccess`.
4. Record the block hash, extrinsic index and event index, and make that triple your idempotency key, so a restart never credits twice.

**Why events and not extrinsics?** SILT can arrive in ways other than a plain transfer call: inside a `utility.batch`, through a multisig or proxy, or from a pallet. The events record every balance movement whatever the call path. Parsing only `balances.transfer_*` calls would miss some deposits.

**Reconcile against balances.** Read the account's balance at the finalized block (`System.Account`, field `data.free`). Alert if the credited total and the on-chain free balance drift apart. Deposit addresses should never trade, stake or bond, so their free balance should change only through deposits and your own sweeps.

**Free and held balances.** Only the `free` balance can be spent. Other parts of an account can be held, for example an open order on the Alpha Market or a seat bond. Never credit held funds.

**Alpha is not SILT.** Each subnet has its own token, alpha, held in separate storage with its own events. A `Balances.Transfer` event is always SILT. Ignore alpha events unless you list a specific alpha.

## When a deposit is final

**Credit a deposit only once its block is finalized on your own node.** On Silt v2, a finalized block can't be reverted unless more than one third of the committee's votes are malicious. In the first year, the founder safeguard seat holds most of the votes, so this rests on the founder's seat. [The founder safeguard seat](silt-consensus.md#the-founder-safeguard-seat-first-year) Before finality, a block can still be replaced by a competing chain.

**Why finality and not a block count?** Blocks are produced by one leader per 3-second slot, and the longest chain built on the latest finalized block wins. Two leaders can briefly build competing blocks, so an unfinalized block can disappear however many blocks follow it. A finalized block is different: it has signed votes from more than two-thirds of the committee, so it is not a matter of probability. This is how Polkadot and Bittensor deposits work too.

How finality works:

- **The committee.** Every epoch (1,200 blocks, about 1 hour), up to 150 seats are drawn at random from the eligible seats. A block is final once more than two-thirds of them vote for it (101 of 150). While fewer than 150 seats are eligible, all of them form the committee, with the same more-than-two-thirds rule.
- **The safeguard seat (first year).** Until v2 block 10,512,000, one founder seat sits on every committee with 450 votes, so a block is final with 401 of 600 votes. If that seat's node is down, finality pauses; blocks and transactions continue.
- **Voting rounds** run about every 30 seconds, so committee members finalize a block about 30 to 60 seconds after it is produced.
- **Your node is probably not in the committee.** A node that doesn't vote learns about finality from commit messages, which are broadcast every 10 rounds. Expect your finalized head to trail the newest block by up to about 5 minutes.
- **Finality proofs are on chain too.** At least every 400 blocks (20 minutes), and at every committee change, a block includes a finality certificate that every node checks. `siltConsensus_proveFinality(block_number)` returns the certificate that covers a block.

**Recommended policy**

| Situation | Action |
| --- | --- |
| Block is finalized on your node | Credit the deposit. No extra confirmation count is needed. |
| Finalized head is more than 10 minutes behind the best block | Pause deposit crediting and alert. Keep accepting deposits; credit them once finality resumes. |
| First 7 days of v2 (founding phase) | Same rule. If you want an extra margin while the committee is still growing, wait for one more on-chain finality certificate (a `Seats.FinalityNoted` event whose `number` is at or above the deposit's block). |

**To be confirmed:** the final round period (30 seconds is the current setting) and the exact lag for non-committee nodes.

**What if finality stalls?** Blocks and transactions continue while finality stalls; only the finalized head stops moving. If nothing is finalized for about 24 hours, one offline emergency key may trigger a new committee draw from seats that recently produced blocks. That draw starts from the last finalized block, so it never reverts a block you have already credited. [Emergency fallback](silt-consensus.md)

**Monitoring.** `siltConsensus_roundState` shows the current committee set, round and vote counts. Compare `chain_getHeader()` (best block) with the header at `chain_getFinalizedHead()` to measure the lag.

## Send withdrawals

Send SILT with `Balances.transfer_keep_alive(dest, value)`. It refuses any transfer that would leave the sender below the existential deposit, so your hot wallet can't be emptied by mistake.

1. **Build the call** from the chain's runtime metadata, as for any Substrate chain. Fetch the metadata again after every runtime upgrade (watch `spec_version` from `state_getRuntimeVersion`).
2. **Get the nonce** with `system_accountNextIndex(address)`. Track pending nonces yourself if you send several withdrawals per block.
3. **Make it mortal.** Use a mortal era (for example 64 blocks, about 3 minutes). If a withdrawal isn't included before it expires, it can never be included later, so you can safely rebuild it.
4. **Sign with ML-DSA-65.** Silt keeps Substrate's standard signed transaction format. The ML-DSA-65 proof travels in the address field (`MultiAddress::Raw`, 5,367 bytes for a legacy-account proof), and the signature field holds a fixed placeholder, which is never an authorization. The signed payload includes the v2 genesis hash, the spec version and the era. Use siltcli v2 or its SDK as the reference.
5. **Submit** with `author_submitAndWatchExtrinsic` or `author_submitExtrinsic`.
6. **Confirm** that the extrinsic is in a **finalized** block and emitted `System.ExtrinsicSuccess`, and that a matching `Balances.Transfer` event exists. Only then mark the withdrawal complete.

**Nonces don't reset.** Fixed and legacy ML-DSA-65 accounts keep their nonce even if their balance drops to zero. An old signed transaction can never be replayed after an account is emptied and refunded.

**Sweeping.** Each deposit address needs its own signed transaction to move funds to your hot wallet. With post-quantum signatures, each transaction is a few kilobytes, so its fee is mostly the length fee. Batch sweeps when it suits you.

**Withdrawal address checks.** Accept only SS58 prefix 42 addresses with a valid checksum. Reject a withdrawal smaller than the existential deposit if the destination account may be empty (see below).

## Fees (SILT only)

**Fees are paid in SILT by the account that signs the transaction.** Use `payment_queryInfo(extrinsic)` (or the runtime API `TransactionPaymentApi_query_info`) to quote the fee for the exact signed bytes before you submit.

- The fee is a weight fee (the computation the call costs) plus a length fee (its size in bytes). The fee multiplier is fixed, so fees don't rise with congestion. An optional tip raises priority.
- Fees are not burned. Every fee and tip goes to the seat reward pot and is paid out each epoch to the seats that secure the chain.
- An exchange always pays withdrawal fees in SILT. Silt also lets an account that holds no SILT pay a fee by selling some of its alpha into a funded bid on the Alpha Market. Don't use that for withdrawals: it trades customer funds and the fee depends on the order book.

**Why fees go to seats.** After mining ends, seats are what keep the chain safe. Fees plus the fixed block subsidy are their income, split equally among active seats. [SILT supply and rewards](tokenomics.md)

**To be confirmed:** final fee constants. The current settings are 0.5 grains per byte plus a small per-weight fee, so an ML-DSA-65 transfer of about 5.4 KB should cost in the order of tens of thousands of grains (well under 0.001 SILT). Always quote with `payment_queryInfo` instead of hard-coding.

## The existential deposit

**The existential deposit (ED) is 500 grains (0.0000005 SILT).** An account whose total balance falls below it is removed from state, and any remainder is lost.

- A transfer that would create a new account with less than 500 grains fails.
- `transfer_keep_alive` refuses to take the sender below 500 grains. To empty an account on purpose, use `Balances.transfer_all(dest, keep_alive: false)`.
- Removing an account never resets its nonce for fixed and legacy ML-DSA-65 accounts (see above).

**Why so small?** The ED stops the state filling up with empty accounts. Silt's is tiny so it never gets in the way of real payments, and the post-quantum per-transaction cost already discourages dust spam.

## RPC and API

v2 nodes serve standard Substrate JSON-RPC over HTTP and WebSocket on one port (default **9944**). The methods an exchange needs:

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
| Finality status | `siltConsensus_roundState`, `siltConsensus_committee(at)` |
| Finality proof | `siltConsensus_proveFinality(block_number)`, `siltConsensus_subscribeJustifications` |

`system_properties` returns `{ "ss58Format": 42, "tokenDecimals": 9, "tokenSymbol": "SILT" }`.

Silt v2 also has methods for subnets and the Alpha Market (`orderbook_*` and subtensor methods). An exchange that lists only SILT doesn't need them. The GRANDPA RPC methods (`grandpa_*`) don't exist on Silt; use the `siltConsensus_*` methods instead.

**Public endpoint.** `https://rpc.siltnetwork.org/` and `wss://rpc.siltnetwork.org/ws` serve the proof-of-work chain today. **To be confirmed:** whether they switch to v2 or move. Use public endpoints only for cross-checks, never as your source of truth.

**Explorer.** [siltapp.io](https://siltapp.io/#explorer) will follow v2 after the switch.

## How balances carried over at block 400,000

The v2 genesis is built from the complete state of the old chain at block 400,000. These rules decide every account's v2 balance.

| Old chain | v2 genesis |
| --- | --- |
| Free balance | Same amount, same address |
| Mining rewards still maturing (100-block maturity) | Credited as free SILT. Those 100 blocks never come on the old chain, so they mature at genesis. |
| Founding-seat bond (10 SILT, from block 300,000) | Stays bonded as the account's v2 seat. Held, not free. |
| Account below 500 grains with no seat (dust) | Can't exist on v2. Its grains go to the seat reward pot, so supply stays exact. Each one is listed in the genesis report. |
| Nonce | Not carried. Old signatures can't verify on v2 anyway. |
| Total supply | Unchanged to the grain: 100,000 SILT (0.25 SILT for each of the 400,000 blocks), minus any SILT burned on the old chain |

**How you can check it.** The exporter proves the export is complete: it rebuilds the old state trie from every key and value and checks the root against block 400,000's header. It also checks that every grain is accounted for: the free balances, maturing rewards, bonds and burned SILT add up to exactly the SILT issued. Several independent parties run the export and genesis build and compare hashes before the v2 genesis hash is signed and published. A verifier tool then checks a running v2 node against the export: every balance, the seats, total issuance and the predecessor record.

**Rewards continue the old schedule.** v2 pays 0.25 SILT per block to the seats, counting heights from 400,001. The first halving is at height 42,000,001, as on the old chain, and the 21,000,000 cap is unchanged. In v2 terms, height = v2 block number + 400,000.

**Total issuance on v2.** `Balances.TotalIssuance` equals the SILT that exists. Fees move SILT to the seat pot and don't change it. It rises only with the block subsidy.

**Why move the balances this way?** A dropped balance would silently destroy someone's SILT, so the exporter refuses to run if any part of the old state holds SILT and has no rule for v2. A copy of real mainnet state (block 113,430) has already been exported, rebuilt as a v2 genesis and checked balance by balance on a running v2 network. **To be confirmed:** the result of the same run on the state after block 300,000, which first holds seat bonds.

## Upgrades and governance

For about the first 90 days (until v2 block 2,592,000), a 2-of-3 steward multisig can upgrade the v2 runtime. After that block, the runtime removes that key by itself and nobody can push an on-chain change; fixes then ship as new node releases that operators choose to install. [Governance](../GOVERNANCE.md)

For an exchange this means: watch `spec_version`, refresh metadata after each upgrade, and follow the release announcements. **To be confirmed:** the date of the first v2 runtime upgrade, if any, and an announcement channel for integrators.

## Integration checklist

- [ ] Node from the signed v2 release, archive mode, genesis hash checked against the signed value
- [ ] Address validation: SS58 prefix 42, 32 bytes, checksum; reject `tao_` descriptors
- [ ] Deposit addresses and hot wallet: fixed ML-DSA-65 accounts
- [ ] Deposits read from `Balances.Transfer` events in finalized blocks only, idempotent by (block hash, extrinsic, event)
- [ ] Alert and pause crediting when the finalized head lags by more than 10 minutes
- [ ] Withdrawals: `transfer_keep_alive`, mortal era, fee quoted with `payment_queryInfo`, completed only when finalized
- [ ] Minimum withdrawal of at least the existential deposit (500 grains); in practice set a much higher minimum
- [ ] Separate history for the proof-of-work chain (frozen at 400,000) and v2 (from block 0)
- [ ] Runtime upgrade monitoring through `spec_version`

## Credits

Silt v2 is built on Subtensor by the Opentensor Foundation and Bittensor contributors (Apache-2.0), and on Substrate by Parity Technologies, including the Aura and GRANDPA designs. The ML-DSA account format comes from upstream Subtensor's hashed accounts. The Alpha Market follows the design of Stellar's SDEX; no Stellar code is used.
