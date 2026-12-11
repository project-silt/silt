# Auto-buy and alpha-price removal (Dec 10)

Lee's decision, Dec 10, 6:30 pm:
- Remove staker auto-buy entirely.
- Remove every protocol use of the alpha price.
- Remove the on-chain TWAP.

Third parties can automate buying with bots on the order book.

**Why.** W7's audit (AUDIT-V2.md) found three problems:
- **O-C1:** one tiny self-trade sets the TWAP.
- **O-H1:** the TWAP still drove protocol rules: gamma credits, child-key thresholds and small-nomination clearing.
- **O-H2:** auto-buy's slices were predictable and could be sandwiched.

DESIGN.md already said that no consensus, emission, reward, fee or staking rule may read the alpha price. This removal makes the code match.

W7 re-checks the commits listed below. The W7 audit fixes are in `silt/AUDIT-FIXES.md`.

## 1. Removed: staker auto-buy (commit `ba6f7712d`)

| What | Where |
|---|---|
| The pallet (`pallet-silt-autobuy`): plans, rounds, slices, pot, settlement | `pallets/autobuy` (deleted) |
| Runtime index 40 | `runtime/src/lib.rs`: left empty, never to be reused |
| The staking hook `RewardDivert` | `vendor/pallet-staking`: `make_payout` is upstream's again, so payouts go straight to the payee. The `payout_stakers` weight is upstream's (O-M2 closed) |
| The order-book adapter `AutoBuyOnOrderBook` and its parameters (round, window, 5% premium, slice weight) | `runtime/src/npos.rs` |
| `AutoBuy::set_plan` in the NPoS proxy call group | `runtime/src/proxy_filters/call_groups.rs` |
| Benchmarks entry and runtime test | `runtime/src/lib.rs`, `runtime/tests/autobuy.rs` (deleted) |
| The auto-buy pot (`silt/abu`), its genesis ED and `autoBuy.endowPot` | `silt/migration/genesis.py`, the `node/src/chain_spec/localnet.rs` presets. Only the reward pot's ED is sponsored now, so the supply stays exact |
| Docs | DESIGN.md (launch line, the auto-buy bullet, tokens), NPOS.md (sections 1, 8, deviation 22, decision 2), PQNET.md |

There was no steward switch for auto-buy apart from the pallet itself. No SDK, silt_pq or localnet script referenced it.

## 2. Removed: gamma credits and every protocol read of the alpha price

Commit: see section 5. **Waiting for Lee's sign-off**, because it deletes three PROTECTED_REGRESSION tests that only tested gamma. Until then it is held outside the branch, and the testnet re-genesis runs without it. Once approved, it reaches the testnet as a sudo `set_code` upgrade, which also rehearses an upgrade.

**Gamma credits, all of it:**
- **Calls:**
  - subtensor `mint_gamma_with_stake`, `spend_gamma`, `move_gamma` / `transfer_gamma`, `deposit_gamma`, `close_gamma_deposit`, `set_gamma_deposit_daily_spend_cap`, and the TAO/USD price feed. The retired call indices 157, 160, 161, 163, 167, 168, 175, 176 and 177 are never reused.
  - admin-utils: the `gamma_enabled` switch and the price-oracle setter (indices 116, 117, 118 and 121, retired).
- **Storage:**
  - SubtensorModule: `GammaEnabled`, `SubnetGammaEnabled`, `GammaDeposits`, `ColdkeyGammaHotkeys`, `GammaSpent`, `GammaBalances`, `SubnetGammaPrice`, `SubnetGammaEmission`, `PendingGammaEmission`, `UnconvertedGammaEmission`, `SubnetGammaEmissionWhitelisted`, `TaoUsdPriceOracle` and `TaoUsdPrice`.
- **In emission:**
  - (a) The gamma emission shares in the subnet emission weights are removed: the `gamma:N` slots (`EmissionSlot::Gamma`, the last variant), the whitelist read, and the accrual and mint in `run_coinbase`.
  - `update_gamma_prices` in `block_step` is removed.
- **(b)** The `gamma_enabled` hyperparameter is removed: the admin call, the RPC entry, and `Hyperparameter::SubnetGammaEnabled = 40`, which is left as a comment so no discriminant moves.
- **(c)** The services `gamma` payment type is removed, along with the `spend_gamma` transaction-extension check and pool tag.
- **Everything else:**
  - the gamma moves in hotkey and coldkey swaps;
  - the gamma in-use check in `staking/account.rs`;
  - `GammaRuntimeApi`;
  - the gamma and TAO/USD proxy call groups;
  - the gamma benchmarks, weights, migration and tests.
- **Kept on purpose:**
  - Gamma error variants are renamed `Retired*` and kept in place, so error indices don't shift.
  - `ProxyType::GammaSpend` (index 22) stays as a deprecated type that allows nothing, so proxy records still decode.
  - `get_subnet_emission_weights_v2` still returns `gamma_shares`, always empty, so clients still decode it.

**What stays in emission weights:** the five-slot split (burn, recycle, owner, validator, miner). The slots must sum to exactly one. It reads no price and has nothing to do with gamma: it is how a subnet owner splits the subnet's own alpha emission.

## 3. Changed to fixed amounts (no price)

The two staking rules and the coldkey totals are done in `039ad1f14`, separately from gamma; the threshold became per subnet in W7's R-M4 fix. The display values below change in the gamma commit.

| Rule | Before | Now | Why |
|---|---|---|---|
| Child-key `StakeThreshold` (`staking/set_children.rs`) | The hotkey's stake valued in SILT at the TWAP | The hotkey's raw alpha stake on the same subnet, compared with `StakeThreshold` in alpha rao (R-M4: alpha of different subnets is not comparable without a price, and a self-registered subnet's alpha must not qualify a parent elsewhere) | A threshold anyone can move by trading one tick is not a threshold |
| Small-nomination clearing (`staking/helpers.rs`) | Minimum = `NominatorMinRequiredStake` SILT ÷ TWAP, in alpha | `get_nominator_min_required_stake()` (the `NominatorMinRequiredStake` per-million factor of `DefaultMinStake`) read directly as alpha rao | Kept rather than removed: it still stops dust nominations piling up per hotkey. A fixed alpha amount is safe and simpler than a price |

In the gamma commit, display values that used the price return 0, with the struct layout unchanged so SDKs still decode:
- `moving_price` in `dynamic_info` and `metagraph`;
- `tao_equivalent` in the stake-transfer events;
- the `GetAlphaPriceV1` chain extension (function id kept).

`get_total_stake_for_hotkey` and `get_total_stake_for_coldkey(_on_subnet)` now sum raw alpha.

## 4. Removed: the on-chain TWAP

- **OrderBook storage removed:** `PriceCumulative`, `TwapCheckpoints`, and the config `TwapCheckpointInterval` / `TwapCheckpointCount` with their runtime parameters.
- **Code removed:** `OrderBook::twap`, the `AlphaPriceOracle` trait and its implementation, and `pallet_subtensor::Config::PriceOracle`.
- **Still reads the order book (display only):**
  - `OrderBook::LastTradePrice` (`StorageMap<NetUid, Price>`), which is overwritten on each fill;
  - the `OrderBookRuntimeApi::last_price` runtime API and the `orderbook_lastPrice` RPC, which serve it.

  These are kept for siltcli's and siltapp's display. No protocol rule reads them. siltapp's indexer computes price statistics off-chain.
- **Guard test:** `pallets/subtensor/src/tests/no_price_reads.rs` fails if `alpha_price`, `PriceOracle`, `twap` or `Gamma` appears in non-test code in `pallets/subtensor/src`, `pallets/admin-utils/src` or `runtime/src`. `GammaSpend` is allow-listed, because it is the deprecated proxy type.

## 5. Commits for W7's re-check

| Commit | What |
|---|---|
| `ba6f7712d` | Remove staker auto-buy (pallet, staking hook, pot, call group) |
| `039ad1f14` | Child-key threshold and small-nomination minimum in fixed alpha; coldkey totals in raw alpha; `alpha_value_in_tao` removed. Test `tests/stake_price_free.rs` |
| (gamma commit, after sign-off) | Remove gamma credits, the TWAP, the remaining price reads (gamma's price step, the registration median, display values) and the no-price guard test |

## 6. Not yet changed

- **Until the gamma commit lands**, these still read the alpha price (the TWAP), all of them tied to gamma or display-only:
  - gamma's price step (`update_gamma_price`) and the gamma mint conversion;
  - `get_median_subnet_alpha_price` at subnet registration, which seeds gamma's price;
  - display: `moving_price` (`dynamic_info`, `metagraph`), the `GetAlphaPriceV1` chain extension, and the stake-transfer event's `tao_equivalent`.

- **The Python SDK (`sdk/python`)** still has the gamma CLI, intents and reads, the services `gamma` payment type, `gamma_enabled`, and gamma emission shares. Its `_generated/*` must be regenerated from the new runtime metadata, then those paths removed. This is a follow-up once the runtime is final.
- **silt-testnet** was built with auto-buy and gamma. It is re-genesised from the new runtime (section 7).

## 7. Testnet: re-genesis, not a storage-cleanup upgrade

Re-genesis is better than a runtime upgrade with a storage cleanup:
- the testnet's genesis then matches what mainnet will be;
- there is no one-off migration to write and audit;
- the testnet has no history worth keeping.

The same PQ faucet, sudo, stash and nominator seeds are kept. A new validator seat key is generated.
