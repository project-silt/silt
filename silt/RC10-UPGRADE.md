# Testnet rc9 → rc10 upgrade (release note)

rc10 is a runtime-only upgrade of the running Silt v2 testnet. The nodes stay on rc9c, and
there is no re-genesis. It is the first runtime built with the reproducible recipe
(silt/REPRODUCIBLE.md), so its `:code` is the testnet's reproducible-build rehearsal.

- Source: `silt/npos` at `3ec424fbf`.
- Runtime: `spec_version` goes from 502 to 503.
- Built with `silt/repro/build.sh --clean --vendor linux/amd64`, at 3 GB, JOBS=1, under amd64
  emulation on Apple silicon. The checkout was a clean detached worktree of `3ec424fbf`.

| What | Hash | Covers |
|---|---|---|
| `:code`: `node_subtensor_runtime.compact.compressed.wasm` (2,265,109 bytes) | sha256 `27d8d3453034271fb390dfb5824fc082c99dfbc9497b574a6e316c2bf58e8aeb` | the wasm file's bytes |
| `node_subtensor_runtime.compact.wasm` | sha256 `7569d19915fd46b331ceb4269b186c8a74b7581b8389482a25d7cde96d633609` | the uncompressed wasm |
| The `set_code` call: `0x0c000002 ++ compact(len) ++ wasm` | **blake2_256 `f812fd0f3c8d1c20fa575c43e5ad943ebb9336330f7628f37e0418bd5044e066`** | the call's bytes, which is what the signer compares |
| The same call | sha256 `469f02a04657da804a3ef83b1140fb06bf581eee5fc064366b49073ff706b419` | the call's bytes |
| `sudo-set-code-rc10.call.hex` | sha256 `70262d9fa371ab44ed5bdf6d71b24881cbd005a9827b634016b65f00b04f0aca` | the hex **text file** (`0x` plus lowercase hex), not the call |
| `Cargo.lock` at `3ec424fbf` | sha256 `5edfd2faed83f53d4fa44069bd1a40b4dcc373f5dda84fcd18c4e29301dcf2d5` | the file |
| `silt-cargo-sources.tar.gz` | sha256 `c4698472eb66e323fd49573c4c8209236967552789542ed70f75608528d6bb90` | the archive (RB-5) |
| `silt-repro-image.tar.gz` | sha256 `c36d504b18b67d5b3cb1391d080a3e263af1b9f38ffd34f08fe9e7c9616ee024` | `docker save` of the build image |

The build machine had nothing extra in the tree (W7 RB-7):
- In the build worktree, `git status --porcelain --ignored` was empty.
- The only `.cargo/` is the tracked `.cargo/audit.toml`. It configures cargo-audit, not cargo.
- From the next build on, `build.sh` builds `git archive HEAD` outside the checkout
  (`a2ca3eb92`), so this no longer depends on the machine.

Source archive (RB-5):
- `cargo vendor` refuses this workspace. `sp-crypto-hashing 0.1.0` comes from both crates.io
  and the RaoFoundation polkadot-sdk git source, and cargo vendor can't hold both.
- So the release keeps the build's own cargo home instead: `silt-cargo-sources.tar.gz`. It
  holds the registry cache and index and the git databases. It is a deterministic tar.
- Its sha256 is in `SHA256SUMS` next to the wasm and in the table above. It stays local until
  Lee decides. The offline rebuild from it is still to be proven before mainnet.

## What changes

- **Gamma credits, the TAO/USD price and the order-book TWAP are removed.** Nothing in Silt v2
  reads an alpha price.
  - Move and transfer events report a SILT equivalent of 0.
  - The gamma calls, storage, errors and runtime API are gone.
  - The errors are renamed `Retired*`, so the error indices don't shift.
- **Validators can set an identity.** `set_identity` also accepts a coldkey in
  `pallet_staking::Validators`. Nominators still need a registered hotkey.
- **A-M1 / A-L1.** Classical signers are refused, so an account with no Hashed record can only
  sign with a fixed ML-DSA or Falcon key. It now counts as a PQ authority.
  - A fixed-key `try_associate_hotkey(R)` no longer blocks R's registration.
  - Funds sent to R stay spendable.
- **I-4: no subnet at genesis.** This only affects new chains.
  - The testnet keeps its netuid 1. There is no migration.
  - A new chain's first registered subnet gets netuid 1.
- Falcon and rotating accounts: confirmed on at genesis.
  - `Enabled = ConstBool<true>`.
  - All four Falcon profiles and both ML-DSA profiles are accepted.
  - Genesis writes `HashedAccountsEnabled = true`.

## What the upgrade changes in storage

`Migrations = (RemoveGammaAndTwapStorage,)`. It is idempotent: it deletes every key under the
removed items' prefixes and the `AutoBuy` pallet prefix.

Rehearsal (`runtime/tests/upgrade_from_spec.rs`, with try-runtime):
- It ran over a copy of the live testnet state at #19498
  (`0x3fa535e18ae4a3174d36ac3db5b8ce406bda15df6b33e2d075c7558f56c9ce2d`, spec 502, 31,390
  keys). The copy was read through the public RPC, and its trie root equals the block's state
  root.
- **37 keys deleted, nothing else changed:**
  - `SubtensorModule::SubnetGammaPrice` for netuids 1 to 13 (13 keys);
  - `OrderBook::PriceCumulative` (12 keys);
  - `OrderBook::TwapCheckpoints` (12 keys).
  - The other removed items had no keys on the testnet.
- The upgrade adds no `HasMigrationRun` stamp. rc7's R-M4 stamp stays the only one.
- try-runtime `All` passed, and 5 blocks were produced after the upgrade.

Removed from the metadata, with no keys left:
- SubtensorModule: `GammaEnabled`, `SubnetGammaEnabled`, `GammaDeposits`,
  `ColdkeyGammaHotkeys`, `GammaSpent`, `GammaBalances`, `SubnetGammaPrice`,
  `SubnetGammaEmission`, `PendingGammaEmission`, `UnconvertedGammaEmission`,
  `SubnetGammaEmissionWhitelisted`, `TaoUsdPriceOracle`, `TaoUsdPrice`.
- OrderBook: `PriceCumulative`, `TwapCheckpoints`.

No remaining item changes its layout.

## Node compatibility

The rc9c node runs this runtime unchanged.

Its RPC for the removed gamma runtime API now returns an error. No client uses it: the Python
SDK drops gamma in the same release train (R10-M1).

## Rollout order

1. **No node change.** Every node stays on rc9c.
2. **The runtime:** `Sudo.sudo(System.set_code(wasm))`, prepared in
   `sudo-set-code-rc10.call.hex` (`0x0c000002 ++ compact(len) ++ wasm`). Submit it with
   `silt_pq submit <ws> <sudo uri> @/path/sudo-set-code-rc10.call.hex --finalized`.
   Before signing, check that the call's **blake2_256** is `f812fd0f…e066` (RC-L1). The
   sha256 `70262d9f…` is of the hex text file and is not shown by a signer.
3. **Then check:**
   - `state_getRuntimeVersion` reports 503.
   - The sha256 of `state_getStorage(":code")` is `27d8d345…8aeb`.
   - Blocks and finality keep advancing.
   - No `SubnetGammaPrice`, `PriceCumulative` or `TwapCheckpoints` key is left.

## Rollback

Back to rc9's runtime: `runtime-rc9.compact.compressed.wasm`.
- 2,468,402 bytes, sha256 `c056f4f11e7a144ef6882bb2679ed9b736f0d977c40edacf31f7d28704104712`.
- It is kept in the Docker volumes `silt-a13-bin-rc9-amd64` and `silt-a13-bin-rc9c-amd64` (the
  same bytes).

How:
- `System.set_code` refuses a lower `spec_version` (503 → 502), so the rollback must use
  `Sudo.sudo(System.set_code_without_checks(wasm))`: `0x0c000003 ++ compact(len) ++ wasm`.
- The call is prepared in `sudo-set-code-without-checks-rc9-rollback.call.hex`. Its blake2_256
  is `e5accc239edd76cc1e34500f9adc75c5fe638516a503a0ddc80cb59f8842789b`.
- After a rollback, the deleted gamma and TWAP keys stay deleted. rc9 reads them as their
  defaults, which is empty or off.
