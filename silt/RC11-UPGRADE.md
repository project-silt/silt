# Testnet rc10 → rc11 upgrade (release note)

rc11 is a runtime upgrade of the running Silt v2 testnet. There is no re-genesis. The running
nodes can stay as they are (see "Node compatibility"). rc11 is also the runtime that the
mainnet v2 genesis embeds (H5-8).

- Source: `silt/npos` at `da8a6e25e`.
- Runtime: `spec_version` goes from 503 to 504.
- Built with `silt/repro/build.sh --clean --vendor linux/amd64 <out> node`, at 3 GB, JOBS=1,
  under amd64 emulation on Apple silicon.
  - The checkout was a clean detached worktree of `da8a6e25e`.
  - `build.sh` builds `git archive HEAD` outside the checkout (RB-7).
  - The same run built the amd64 node, which embeds this runtime.
  - The first attempt (build-1) was killed for memory (signal 9) in the wasm build, at
    `staging-xcm-executor`. The second (build-2) finished the wasm and was killed (signal 9) in
    the node step, at the runtime's fat-LTO link. Both resumed the same run
    (`REPRO_RUN=20261212T013006Z-da8a6e25efe`) on its own volumes. The wasm in the table comes
    from the resumed run.
  - **A second, independent build reproduced both hashes (Dec 12).** It ran from new, empty
    volumes (`--clean --vendor ... node`, 3 GB, `JOBS=1`), run `20261212T090033Z-da8a6e25efe`;
    its volumes were created at 09:00:34Z, at the run's start. It gave `:code` `1387fdc6…`,
    uncompressed `cf553322…` and node `a7b15078…`, byte-identical to the first build. Like the
    first build, it ran out of memory twice (signal 9) and resumed on the same volumes with
    `REPRO_RUN`:
    - attempt 1 at `staging-xcm-executor`, in the wasm build;
    - attempt 2 at `node-subtensor-runtime-blob`, in the node step;
    - attempt 3 finished.
  - **Its two archives have different hashes from the first build's** (sources `d675b29d…`
    against `944bbfd3…`, image `b2b158bc…` against `fa1b59f7…`). That is expected: git packs
    polkadot-sdk differently on each fetch, the crates.io index cache changes, and the
    rebuilt image has new times. Every source file is identical. Only the wasm and node
    hashes are reproducible. The release publishes one fixed pair of archives with their
    hashes (`silt/REPRODUCIBLE.md` 5).
  - **Outside builders:** at 3 GB with `JOBS=1`, expect the same two memory kills and resume
    with `REPRO_RUN` (`silt/REPRODUCIBLE.md` 1), or give the build 4 GB or more.
  - Still open before mainnet: RB-5 (an offline rebuild from the published sources archive)
    and one build on a different machine (approved by Lee Dec 12, on a throwaway droplet).
- **Python SDK (R10-M1), deferred until after launch.** sdk/python is not a Silt v2 client
  yet; use siltcli. Regenerating its bindings from spec 504 drops the Swap, BetaBasket,
  Crowdloan, EVM and other removed APIs that the SDK still uses (409 SDK tests fail, and two
  PROTECTED_REGRESSION files stop importing). The binding gate (`runtime/tests/sdk_bindings.rs`,
  which compares the bindings' `SPEC_VERSION` with the runtime) is **pending**: it's written
  but not committed, and it lands with the SDK rework, after Lee approves the protected test
  changes.

| What | Hash | Covers |
|---|---|---|
| `:code`: `node_subtensor_runtime.compact.compressed.wasm` (2,268,242 bytes) | sha256 `1387fdc6705bfe643284c37701678033366ae6c13673f0081282a8fab51c4ea7` | the wasm file's bytes |
| The same `:code` | blake2_256 `69f69959cc7ef0e57c5ec8b8469c210c7ab0d10a5792ded0dd32c90bac13aa6d` | the wasm file's bytes |
| `node_subtensor_runtime.compact.wasm` | sha256 `cf55332282aae807c4ef28695631afaf6277be3636321a27dd9f090ecab1d9b8` | the uncompressed wasm |
| The `set_code` call: `0x0c000002 ++ compact(len) ++ wasm` | **blake2_256 `a5db9f2c743768e737f3744b04f44b41b439250c42f3b748b082da0d6504bba6`** | the call's bytes, which is what the signer compares |
| The same call | sha256 `0764a918bb31c275b658bd1006f0c8bcf64b70732c40394594e835a70beff12a` | the call's bytes |
| `sudo-set-code-rc11.call.hex` | sha256 `1df585fd4ae100edef2e8ac45b6823e007ef07b1f2740f266f6dcb0e9399918e` | the hex **text file** (`0x` plus lowercase hex), not the call |
| `node-subtensor` (linux/amd64) | sha256 `a7b150782147b7e70b4978540adad04ec69be20692766640a65397d364afb47a` | the node binary |
| `Cargo.lock` at `da8a6e25e` | sha256 `6d2b0f4f13a50acbec0550a7f0257d9ccbb91b0e5661f8f2dc7286ac5cda094a` | the file |

## What changes

- **Subnet registration limits are fixed constants (Lee, Dec 11).**
  - Only one subnet registration is allowed per 28,800 blocks, network-wide.
  - The registration burn decays over 201,600 blocks:
    price = max(2 × last paid − last paid × elapsed / 201,600, floor).
  - Neither number has storage or a setter, so no key holder can loosen them.
  - `NetworkBurnDecayInterval` and `NetworkRateLimit` are removed.
  - `sudo_set_network_burn_decay_interval` and the lock-reduction setter refuse with
    `Deprecated`.
- **The registration floor is set per chain at genesis: `NetworkBurnFloor`.**
  - On mainnet it is 1 SILT. `genesis.py` writes it and `verify_v2` checks it.
  - On the public testnet it is 0.01 SILT. A migration sets it once, recognising the testnet by
    its block-0 hash.
  - There is no setter, and sudo raw-storage writes stay closed for this key.
- **The upgrade gate (R10-L2).** `FromSpecBelow<SPEC, M>` runs a migration only when the
  chain's recorded spec is older. Re-applying a runtime can never re-run an old migration.
- **`subnetInfo_getNextRegistrationBlock`** (runtime API v3) tells clients when the next
  registration is allowed.
- **R11-L5: `System::set_code_without_checks` is closed in every build.**
  - It is in `always_closed`, so sudo, batch, proxy and multisig all refuse it.
  - An upgrade must now pass `set_code`'s checks: the same `spec_name` and a higher
    `spec_version`.
  - This changes the rollback (see "Rollback").
- **Smaller fixes:**
  - R10-L1: a hotkey can release an owner it never wanted.
  - R10-L3: the contract alpha-price query answers "no price", not 0.
  - R10-L4: the removed gamma events keep their indices as `RetiredEvent<index>` placeholders.
  - R11-L1: the test-only `test-fast-limits` build has its own `spec_name`, so `set_code`
    refuses it on a release chain.
  - R11-L4: the cooldown holds when two signers register in one block, and inside
    `batch_all`, `force_batch`, proxy and multisig. Sudo can't rewrite `LastRateLimitedBlock`.

## What the upgrade changes in storage

Two migrations run, each gated by `FromSpecBelow<504, _>`:
- `RemoveRegistrationSettings` clears `NetworkBurnDecayInterval` and `NetworkRateLimit`.
- `SetNetworkBurnFloor` writes `NetworkBurnFloor` on every chain: 0.01 SILT on the public
  testnet (recognised by its block-0 hash), and 1 SILT on any other chain.

Rehearsal (`runtime/tests/upgrade_from_spec.rs`, with try-runtime):
- The test runs the **native** runtime compiled from the same commit as the wasm, not the
  wasm bytes, as for rc9 and rc10. The wasm bytes are checked three ways:
  - the reproducible build hash;
  - W7's check of the call;
  - the live testnet apply.
- Build: `da8a6e25e` with only `--features try-runtime` added:
  `SILT_UPGRADE_SPEC=<snapshot> cargo test -p node-subtensor-runtime --features try-runtime
  --test upgrade_from_spec this_runtime_upgrades -- --nocapture --test-threads=1`.
- It ran over a copy of the live testnet state at #29429
  (`0x08d27b0028d1850d88dfc719be396265db9b9f39f9b180d5595d6ac8d16b255b`, spec 503, 42,614
  keys). The copy was read through the public RPC, and its trie root equals the block's state
  root. An earlier run on #25387 (38,389 keys) gave the same diff.
- **One key deleted, one key added, nothing else changed:**
  - deleted `SubtensorModule::NetworkBurnDecayInterval` (it held 9,600), key
    `0x658faa385070e074c85bf6b568cf0555019b58091b0c8e2750ca2d4dadae1ac2`;
  - added `SubtensorModule::NetworkBurnFloor = 10,000,000` (0.01 SILT);
  - `NetworkRateLimit` had no key on the testnet.
  - `System::LastRuntimeUpgrade` records 504, as on every upgrade.
- try-runtime `All` (every pallet's pre/post-upgrade checks and `try_state`) passed. 5 blocks
  were produced after the upgrade. `NetworkBurnFloor` reads 10,000,000 afterwards.
- The harness runs the migrations twice: once for the key diff, and again inside
  `try_runtime_upgrade`, because `LastRuntimeUpgrade` is written only when a block is
  initialized. Both runs wrote the same values. On the chain they run once, in the first
  block under 504.
- The log's "genesis 0x1111…" line is a harness artifact: block 1's parent is a placeholder.
  The floor migration had already read the real block-0 hash, so it took the testnet branch
  (0.01 SILT).
- Full log: `try-runtime-da8a6e25e.log`. Full cargo test output at `da8a6e25e`: `cargo-test-da8a6e25e.log` (50 test binaries, 1,265 tests passed, 0 failed).

## Node compatibility

- **The running nodes run this runtime unchanged.** No node change is needed for the upgrade.
- Two things need the rc11 node (`node-subtensor` in the table):
  - **The RPC method `subnetInfo_getNextRegistrationBlock`.** On an older node, clients can read
    the same answer with `state_call` on the runtime API.
  - **The runtime cache.** The rc11 node keeps at least 8 compiled runtimes
    (`MIN_RUNTIME_CACHE_SIZE`). This speeds up syncing across many upgrades, but it isn't
    needed for correctness.

## Rollout order

1. **No node change is needed first.** Nodes can move to the rc11 node later, one at a time.
   - **Timing:** no upgrade (504, or the 505 rollback) between 23:07 and 03:07 UTC on the
     testnet. That window runs from the era election (the start of the era's last session) to
     the start of the next era.
2. **The runtime:** `Sudo.sudo(System.set_code(wasm))`, prepared in
   `sudo-set-code-rc11.call.hex` (`0x0c000002 ++ compact(len) ++ wasm`).
   - Submit it with
     `silt_pq submit <ws> <sudo uri> @/path/sudo-set-code-rc11.call.hex --finalized`.
   - Before signing, check that the call's **blake2_256** is `a5db9f2c…bba6` (RC-L1).
   - The sha256 `1df585fd…918e` is of the hex text file, and a signer doesn't show it.
3. **Then check:**
   - `state_getRuntimeVersion` reports `spec_version` 504.
   - The sha256 of `state_getStorage(":code")` is `1387fdc6…4ea7`.
   - Blocks and finality keep advancing.
   - `NetworkBurnDecayInterval` has no key, and `NetworkBurnFloor` reads `10,000,000`.
   - A second subnet registration inside 28,800 blocks of the last one fails with
     `SubnetRegistrationCooldown`. **The window counts from the last registration made under
     503**, not from the upgrade. So if a subnet was registered in the 28,800 blocks before the
     upgrade, the first registration under 504 is refused too (seen in R11-T1 part 1).
   - `sudo(System.set_code_without_checks(..))` is refused. The node's transaction pool turns
     it away before it reaches a block: `author_submitExtrinsic` error 1010, "Transaction call
     is not expected".
   - **Memory:** a node applying the upgrade compiles the new runtime. In R11-T1 an emulated
     amd64 dev node capped at 1 GB was OOM-killed while applying the second upgrade. It
     passed at 2 GB. Check the testnet nodes' memory limits before applying.

## Rollback

> **TESTNET ONLY. Never apply this rollback to mainnet (RB505-1).** A mainnet at 504 would
> accept the same call. It would drop the 28,800-block cooldown and decay over 9,600 blocks
> instead of 201,600, against Lee's rule. A mainnet rollback would need its own runtime that
> keeps the rc11 registration limits. **That runtime is not built.**

**505 is reserved for this rollback (RB505-2).** The next normal release is 506 or higher,
even if the rollback is never used.

R11-L5 closes `set_code_without_checks`, so the rc10 recipe no longer works: it applied a lower
`spec_version` through the unchecked call. Going back now means re-releasing the old code
under a higher version.

**The rollback runtime: branch `silt/rc11-rollback-505`, at `396a0c524`.**
- It is the rc10 source (`3ec424fbf`) with three changes:
  - `spec_version` 505;
  - R11-L5's `always_closed` entry and its test, so the rollback does not reopen the unchecked
    upgrade path;
  - the rc11 repro recipe (`silt/repro`), so it is built like a release.
- It is built and rehearsed **before** the testnet upgrade, so it is ready if needed.

| What | Hash |
|---|---|
| `:code` (2,265,167 bytes) | sha256 `7875194d139d98539f736468747ff229888826f59f98aeebc70a6bae60cd826b` |
| `sudo-set-code-rc11-rollback-505.call.hex`: the call | **blake2_256 `7b55c90d49033fba1c970782584b64eb3251379c056b52ce41b1611fab1d62ec`** |

The rehearsal:
- The 504 rehearsal above saved its upgraded state (`SILT_UPGRADE_DUMP`).
- The rollback tree's `upgrade_from_spec` (at `396a0c524`, its own target directory) ran over
  that state with try-runtime `All`. It reported "stored spec_version 504, this runtime 505".
  - try-runtime `All` passed, and 5 blocks were produced.
  - **No key changed:** 42,616 keys before and after, with no allowed or disallowed change
    listed. So no registration key moved, and `NetworkBurnFloor` stays 10,000,000.
  - The 503 code's gamma clean-up ran and found nothing.
  - The dump starts its block numbers at 1, so it says nothing about rewards or block-age
    rules (R11-T3 covers those on a live dev chain). It has an empty `:code` and a
    placeholder genesis: it is only for this rehearsal, and no chain is ever started from it.
  - Full log: `try-runtime-rollback-505.log`.
  - A first attempt reused stale build artifacts and didn't compile, so it tested nothing. Its
    log is kept as `try-runtime-rollback-505-attempt1-stale-cache.log`.

How to apply it: `Sudo.sudo(System.set_code(wasm))` with the call file above. Check the call's
blake2_256 before signing.

What a rollback to the 503 code means:
- **It removes the registration cooldown.** The 503 code has no `NetworkRateLimit`, so any number
  of subnets can register in a block.
- **The decay goes back to 9,600 blocks.** `NetworkBurnDecayInterval` stays deleted, and the 503
  code reads its default, which is 9,600 (the value the testnet held).
- **The floor goes back to 1 SILT.** The 503 code has a built-in 1 SILT floor. The
  `NetworkBurnFloor` key stays in storage, but nothing reads it.
- **rc11's smaller fixes go back too:**
  - R10-L1: hotkey release;
  - R10-L3: the "no price" answer;
  - R10-L4: the event placeholder names. The indices are the same.
  - The upgrade gate also goes back. The 503 code's gamma clean-up runs again on the rollback,
    but it finds nothing to delete.
- **R11-L5 stays:** `set_code_without_checks` remains closed.
- **After a rollback, the next upgrade must be 506 or above,** because `LastRuntimeUpgrade` then
  records 505. Its migrations gated below 504 won't run again. That's fine: the floor is
  already in storage.

## Live rehearsal on a dev chain (R11-T1, Dec 12)

The exact call files above were applied to a throwaway `--dev --one` chain that started on the
503 code (node from the rc9c image, `//Alice` as sudo, 2 GB cap, no other build running). The
logs are `r11t1-part1-504.txt`, `r11t1-part1b-504.txt`, `r11t1-part2-505.txt` and
`r11t1-node.log`.

**Part 1: 503 → 504** (`a5db9f2c…` call):
- Before the upgrade, under 503: the decay key was written (9,600), and subnet 1 was registered
  and started (R11-T3). `SubnetAlphaOutEmission(1)` read 250,000,000.
- After it: spec 504, `:code` sha256 `1387fdc6…4ea7`, `NetworkBurnFloor` 1,000,000,000 (1 SILT;
  a dev chain isn't the testnet), and no `NetworkBurnDecayInterval` key.
- R11-T3: `SubnetAlphaOutEmission(1)` was still 250,000,000. Rewards on the started subnet
  continue.
- Both registrations under 504 were refused with `SubnetRegistrationCooldown`, because the 503
  registration at block 16 was inside the window. This is correct under the rule (see the
  rollout checks).
- `set_code_without_checks` was refused (1010). Blocks and finality kept advancing (best 58,
  finalized 55).

**Part 1b: 503 → 504 on a fresh chain with no registration before the upgrade:**
- The same spec, `:code`, floor and missing decay key.
- The first registration was **accepted** (block 18). The second, in the same window, was
  **refused** with `SubnetRegistrationCooldown` (block 21).

**Part 2: 504 → 505** (the rollback call `7b55c90d…`), continuing part 1's chain:
- Spec 505, `:code` sha256 `7875194d…826b`. The floor key was kept, no decay key returned, and
  `SubnetAlphaOutEmission(1)` stayed 250,000,000.
- The node logged "migration for specs below 503 skipped": nothing reran.
- Under 505: a registration was accepted (the 503 code has no cooldown), and
  `set_code_without_checks` was still refused (R11-L5 kept). A transfer, `Staking.bond` and
  `Staking.nominate` all succeeded. Blocks and finality kept advancing (best 88, finalized 86).

**Notes:**
- One check before the upgrade, with a 3-second wait, printed "NOT ADVANCING" (finalized 30 to
  30). The node log shows finality moving on (30, 31, 33, 34…): the window was too short, and
  there was no stall.
- At a 1 GB cap the node was OOM-killed (exit 137) while applying the 505 call, twice. Those
  runs are kept apart and aren't counted.
