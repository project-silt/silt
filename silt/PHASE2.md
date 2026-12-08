# Silt fork of Subtensor: phase 2 (no pools, native order book)

Status: implemented (2A and 2B). The sections below the spec record what was built.

`silt/DESIGN.md` is binding and overrides both this spec and Subtensor's behaviour. If they
conflict, DESIGN.md wins. This spec was revised on 2026-12-08 to follow it.

## Goal

Alpha exists only as balances that users hold: **free** or **staked**, and staked by default.
There are no protocol liquidity pools (`SubnetTAO`, `SubnetAlphaIn`) and no swap engine.
Users trade alpha against SILT on a native, on-chain **order book**, one market per subnet.

"TAO" names in code (`TaoBalance` and so on) mean SILT. The rename comes in a later phase.

## Credit

The order book follows the design of the **Stellar Decentralized Exchange (SDEX)** built into
Stellar's ledger by the Stellar Development Foundation (stellar-core is Apache-2.0). We borrow:
- Offers as first-class ledger entries.
- Rational prices `n/d`.
- Matching at the resting (maker) offer's price.
- Price-time priority.
- Rounding that favours the resting offer.
- A per-call work limit. Stellar fails the operation at the limit; Silt fills partially instead
  (section 4).
- A refundable per-offer reserve.

No Stellar code is copied: this is a reimplementation of the design in Rust/FRAME. See
https://developers.stellar.org/docs/learn/encyclopedia/sdex.

## 1. Alpha balances (pallet-subtensor)

- New storage `FreeAlpha: DoubleMap (coldkey, netuid) -> AlphaBalance`. Staked alpha keeps its
  existing share-pool storage per (hotkey, coldkey, netuid).
- New calls:
  - `stake_alpha(hotkey, netuid, amount)` moves free alpha to stake.
  - `unstake_alpha(hotkey, netuid, amount)` moves stake to free alpha **instantly**. There is no
    cooldown and no staking rate limit. Locks the user set explicitly (`lock_stake`) and the
    minimum-stake rule still apply.
  - `transfer_alpha(dest_coldkey, netuid, amount)` transfers free alpha.
  - Each new call gets a fresh call index. Removed calls keep `// Silt: call_index N (...) removed`
    markers.
- Staked by default:
  - Emissions keep crediting stake, as today.
  - Alpha bought on the order book is staked to the buy offer's `stake_to` hotkey. If there is
    none, it goes to the coldkey's `AutoStakeDestination` for that netuid. If there is none of
    either, it is credited as free alpha.
- Removed, because they priced through the pool: `add_stake`, `remove_stake`, `add_stake_limit`,
  `remove_stake_limit`, `remove_stake_full_limit`, `swap_stake`, `swap_stake_limit`,
  `unstake_all` (the SILT-out variant), `add_stake_burn` and any other call that converts
  SILT to or from alpha.
- Kept, but restricted to the same subnet: `move_stake` and `transfer_stake` work within one
  netuid only. Moving across subnets would be a trade, and trades go through the book.
- `recycle_alpha`, `burn_alpha`, locks, children and take are unchanged.
- An `AlphaLedger` trait (in the interface crate) is implemented by pallet-subtensor for the
  order book to use:
  - `withdraw_free(coldkey, netuid, amount)`
  - `deposit_free(coldkey, netuid, amount)`
  - `unstake_to_free(coldkey, hotkey, netuid, amount)`, which applies the same validation as
    `unstake_alpha`
  - `credit_bought(coldkey, stake_to: Option<hotkey>, netuid, amount)`, which applies the
    staked-by-default rule
  - `subnet_tradable(netuid)`

## 2. Emissions without pools

- Each block, a subnet's alpha emission is paid only to participants (`alpha_out`: miners,
  validators, owner) through pending emission, as today. The `alpha_in` pool injection, the
  excess-TAO buyback, `SubnetProtocolAlpha` and the reservoirs are removed.
- The SILT block-emission credit is no longer injected into pools. It goes to a single new hook,
  `Config::SiltEmissionSink: OnUnbalanced<CreditOf<T>>`. The runtime sets it to `()`, which
  drops the credit, so that SILT is not minted. SILT emission never goes to subnets
  (DESIGN.md). Silt's emission and halving phase will point this hook at the block producers
  and the finality committee.
- Subnet emission shares and the price EMAs (`SubnetMovingPrice` and the fast one) are still
  computed. They now take their price from the order book's price oracle (section 4) and feed
  collateral and the RPC. A subnet with no trades has price 0. Gamma is not extended: DESIGN.md
  says there are no gamma credits, so gamma only gets the minimum change needed to keep it
  compiling, and it is removed in a later phase.
- `TotalStake` (SILT in pools) and the per-block pool-emission counters
  (`SubnetTaoInEmission`, `SubnetAlphaInEmission`, `SubnetExcessTao`) are removed.

## 3. Subnet lifecycle: subnets are permanent

- **No dissolution and no pruning.** The following are removed and nothing is kept for later:
  - `root_dissolve_network` (120) and `dissolve_network` (61), plus any other owner or sudo
    removal path.
  - Subnet pruning on registration, subnet limits and slot recycling.
  - The dissolution queue, its idle-block cleanup and the subnet lifecycle states that exist
    only for dissolution.
  - `MarketHooks::on_subnet_dissolved` (it has no caller now).
- **Unlimited subnets and no registration cooldown.** `SubnetLimit`, the network rate limit and
  the immunity period used for pruning are removed.
- **Registration burns SILT.** Nothing is locked or refunded: `SubnetLocked`, lock storage and
  refunds are removed.
  - The cost starts at 1 SILT and doubles with each registration.
  - It decays back toward 1 SILT over time: a linear decay to the floor over
    `NetworkBurnDecayInterval` blocks since the last registration, reusing the existing
    lock-cost decay shape with the floor set to 1 SILT.
  - The burned SILT is removed from issuance; it is not recycled to anyone.
- **Registration opens at a set block.** `SubnetRegistrationStartBlock` (genesis-configurable,
  0 on dev chains) is the consensus-switch height. Registering before it fails with
  `SubnetRegistrationNotOpen`.
- Subnet alpha starts at zero.
- The neuron registration burn (`burned_register` and others) burns SILT directly. Nothing is
  swapped or recycled through a pool.
## 4. Order book (`pallets/orderbook`, `pallet-silt-orderbook`)

- **Markets:** one per netuid, alpha(netuid) against SILT.
- **Price:** `Price { n: u32, d: u32 }`, both non-zero, meaning SILT rao per alpha rao.
- **Offer:** `{ id: u64, owner, netuid, side: Buy | Sell, amount_remaining, price, stake_to: Option<AccountId>, deposit }`.
  - Sell offers escrow alpha. `amount` is the alpha left to sell.
  - Buy offers escrow SILT. `amount` is the SILT left to spend.
- **Calls:**
  - `place_offer(netuid, side, amount, price, stake_to: Option<hotkey>, from_hotkey: Option<hotkey>, on_limit: Rest | Cancel)`.
    For a sell, `from_hotkey` means "unstake this much from that hotkey into the offer". Without
    it, the alpha comes from free alpha.
  - `update_offer(offer_id, new_amount, new_price)`. This is Stellar's manage-offer: if the new
    price crosses the book it matches first, and an amount of 0 deletes the offer.
  - `cancel_offer(offer_id)`.
- **Matching:**
  - Incoming offers take from the best opposite offers while prices cross, executing at the
    maker's price, in price-time priority.
  - Whatever remains rests on the book.
  - **Partial fills.** A call crosses at most `MaxCrossingsPerCall` makers. When that limit is
    reached, the fills made so far stand. What happens to the rest depends on the order's
    `on_limit` choice:
    - `Rest`, the default: the remainder is placed on the book only if it no longer crosses.
      If it still crosses, it is refunded instead.
    - `Cancel`: the remainder is refunded.
    - The `OfferPartiallyFilled` event reports both the filled amount and the remainder.
  - This deliberately departs from Stellar, which fails such an operation with
    `opEXCEEDED_WORK_LIMIT`. DESIGN.md requires partial fills.
- **Rounding:**
  - Integer u128 math. The taker receives the floor of what it buys, and the maker gets the
    benefit of rounding.
  - SILT and alpha are each exactly conserved across a trade.
  - A resting offer that can no longer trade even one rao on the other side is removed and
    refunded (Stellar removes offers that are too small to trade).
- **Escrow and deposits:**
  - SILT escrow and the per-offer deposit are held on the owner's balance with
    `fungible::MutateHold` (`HoldReason::OfferEscrow`, `HoldReason::OfferDeposit`).
  - Alpha escrow is withdrawn from the ledger into the offer.
  - The deposit is Stellar's base reserve: refundable, and `OfferDeposit` per open offer.
  - `MaxOffersPerAccount` limits book spam; `MinOfferAmount` sets the smallest offer.
- **No trading fee.** As on Stellar, only the transaction fee is charged.
- **Storage:**
  - `Offers: Map id -> Offer`.
  - `Book: DoubleMap (netuid, side) -> [u8; 24] key -> ()`. The key is the 16-byte big-endian
    sort price followed by the 8-byte big-endian offer id, stored with the `Identity` hasher so
    `iter_prefix` walks in price-time order. Bids store an inverted price, so the best bid
    comes first. The sort price is `floor(n * 2^64 / d)`; exact crossing checks use
    cross-multiplication.
  - `AccountOffers`, `NextOfferId`, and `LastTradePrice: netuid -> Price`.
- **Price oracle:** the `AlphaPriceOracle` trait (`alpha_price(netuid) -> U64F64`) returns the
  last trade price. If there has been no trade, it returns the mid of the best bid and ask. If
  there are no offers either, it returns 0.
- **No subnet hooks.** Subnets are permanent, so markets are never closed.
- **Runtime API and RPC:** `OrderBookRuntimeApi` provides `book(netuid, depth)` (price levels
  with summed amounts, for both sides), `offer(id)`, `offers_of(account)` and `last_price(netuid)`.
- **Weights:** hand-estimated, with a `// Silt: benchmark` marker. The worst case is charged per
  crossing, and the unused part is refunded post-dispatch.

## 5. Interface crate

`primitives/swap-interface` becomes `primitives/market-interface` (`silt-market-interface`) and
holds `AlphaLedger`, `AlphaPriceOracle` and the shared `Price` and `Side` types.
The order and swap traits (`SwapHandler`, `SwapEngine`, `Order`, `SwapResult`) are deleted.

## 6. Removed elsewhere

- The `pallets/swap` crate (balancer engine, its runtime API and RPC), and `Swap` (28) in
  `construct_runtime`.
- Fee payment in alpha (transaction-fee swapped alpha for SILT): fees are paid in SILT only.
- Staking-fee rules for removed calls, pool-price admin setters, chain-extension staking functions
  that priced through the pool, and pool fields in RPC structs. Wire-compatible zeros are
  allowed and marked with `// Silt: phase-2` where dropping a field would churn many clients.
- Upstream historical migrations that touch removed pool storage.

## 7. Not in phase 2

These DESIGN.md items are tracked for later phases:
- Removing gamma.
- Paying fees by selling alpha into funded bids.
- Owner splits (41/41/18 default), task payouts and UIDs beyond 256.
- The SILT and alpha caps and halvings.
- Post-quantum-only accounts.

These are also out of scope for phase 2:

- Cross-subnet path payments (alpha A → SILT → alpha B in one call, Stellar's path payments).
- Passive offers.
- A trading fee.
- Real benchmarks.
- The history-preserving migration from Silt mainnet.

## Implemented (2A)

Phase 2A is everything above except section 4 (the order-book pallet). The order book is built
next. It must fill partially when it hits its per-call crossing limit (section 4); it must not
reject the whole call.

### Interface crate

`primitives/market-interface` (`silt-market-interface`) replaces `primitives/swap-interface`.
It holds `Price`, `Side`, `AlphaLedger` and `AlphaPriceOracle`. `()` implements the oracle as
"no market" (price 0, no trade). There is no `MarketHooks` trait: subnets are never dissolved,
so nothing calls it.

### pallet-subtensor calls

| Index | Call | Change |
|---|---|---|
| 179 | `stake_alpha(hotkey, netuid, amount)` | added: free alpha to stake |
| 180 | `unstake_alpha(hotkey, netuid, amount)` | added: stake to free alpha, instant, no rate limit |
| 181 | `transfer_alpha(dest_coldkey, netuid, amount)` | added: free alpha to another coldkey |
| 2 | `add_stake` | removed (priced through the pool) |
| 3 | `remove_stake` | removed |
| 83 | `unstake_all` | removed |
| 87 | `swap_stake` | removed |
| 88 | `add_stake_limit` | removed |
| 89 | `remove_stake_limit` | removed |
| 90 | `swap_stake_limit` | removed |
| 103 | `remove_stake_full_limit` | removed |
| 132 | `add_stake_burn` | removed |
| 149 | `move_stake_limit` | removed |
| 166 | `mint_gamma` | removed (bought alpha with SILT through the pool) |
| 61 | `dissolve_network` | removed: subnets are permanent |
| 120 | `root_dissolve_network` | removed: subnets are permanent |

Each removed call leaves a `// Silt: call_index N (...) removed` marker.
`move_stake`, `transfer_stake` and `transfer_stake_and_hotkey` now work inside one subnet
only. A cross-subnet request fails with `CrossSubnetStakeMoveDisabled`.

### admin-utils calls removed

- 29 `sudo_set_network_rate_limit`
- 35 `sudo_set_network_immunity_period`
- 36 `sudo_set_network_min_lock_cost`
- 37 `sudo_set_subnet_limit`
- 55 `sudo_set_dissolve_network_schedule_duration`

38 `sudo_set_lock_reduction_interval` keeps its name and index for wire compatibility. It now
sets `NetworkBurnDecayInterval`.

### Storage

- **Added:**
  - `FreeAlpha (coldkey, netuid)`
  - `NetworkLastBurnCost`
  - `NetworkBurnDecayInterval`
  - `SubnetRegistrationStartBlock`, a genesis field: `subnetRegistrationStartBlock`, 0 by
    default and in the dev and local presets.
- **Removed, pool items:**
  - `SubnetTAO`
  - `SubnetAlphaIn`
  - `SubnetProtocolAlpha`
  - `TotalStake`
  - `SubnetTaoInEmission`, `SubnetAlphaInEmission` and `SubnetExcessTao`
  - `TaoInRefundDeploymentBlock`
- **Removed, lifecycle items:**
  - `SubnetLimit`
  - `NetworkRateLimit`
  - `NetworkImmunityPeriod`
  - `NetworkMinLockCost` and `NetworkLastLockCost`
  - `NetworkLockReductionInterval`
  - `SubnetLocked`
  - `SubnetOwnerCutAccrued`
  - `DissolveNetworkScheduleDuration`
  - `DissolveCleanupQueue` and `CurrentDissolveCleanupStatus`
  - `NetworkRegistrationQueue`, `NetworkRegistrationLockId` and `NetworkRegistrationEscrow`
  - `NetworkRegistrationStartBlock` (replaced by `SubnetRegistrationStartBlock`)
- **Config:**
  - `SwapInterface` is replaced by `PriceOracle: AlphaPriceOracle` and
    `SiltEmissionSink: OnUnbalanced<CreditOf<Self>>`.
  - `InitialNetworkBurnDecayInterval` replaces the lock-cost, rate-limit, immunity and
    dissolve-duration constants.
- **Events:**
  - Added: `AlphaStaked`, `AlphaUnstaked` and `AlphaTransferred`.
  - Removed: `NetworkRemoved`, the rate-limit, immunity, min-lock and subnet-limit setter
    events, the dissolve events, `AddStakeBurn` and `NetworkRegistrationQueued`.
- **Errors:**
  - Added: `NotEnoughFreeAlpha`, `CrossSubnetStakeMoveDisabled`,
    `NotEnoughStakeForCollateral`, `NoAlphaPool` and `SubnetRegistrationNotOpen`.
  - Removed: `SubnetLimitReached`, `NetworkDissolveAlreadyQueued`,
    `WaitingForDissolvedSubnetCleanup` and `LockIdOverFlow`.

### Behaviour

- **Emissions:**
  - A subnet's alpha emission goes only to participants (miners, validators and owner).
  - The block's SILT credit goes to `SiltEmissionSink`. The runtime sets the sink to `()`, so
    the credit is dropped and `TotalIssuance` is reduced to match. No SILT is minted for
    subnets.
  - The price EMAs read `PriceOracle`.
- **Registration:**
  - `register_network` burns `get_network_burn_cost()`. The first registration costs 1 SILT.
  - Each registration sets the next peak to twice the last burn. The cost then falls linearly
    back to 1 SILT over `NetworkBurnDecayInterval` blocks (14 days in the runtime).
  - The burn reduces issuance. There is no lock, no refund, no queue and no subnet limit.
  - Registering before `SubnetRegistrationStartBlock` fails with `SubnetRegistrationNotOpen`.
  - New subnets start with no alpha.
- **Dissolution:** none. Subnets are permanent, so the dissolution file, its queue, idle
  cleanup, pruning and `cleanup.rs` are all removed.
- **Fees:** SILT only. Transaction-fee no longer sells alpha to pay a fee.
- **RPC:** pool fields in `dynamic_info` and `metagraph` return zeros marked `// Silt: phase-2`.
  `get_stake_fee` returns 0.
- **Chain extension:** functions 1-3, 7-11, 18, 19 and 37 are removed and their ids stay
  reserved. `GetAlphaPriceV1` reads the oracle.
- **Runtime:**
  - `Swap` (28) is removed, along with its runtime API, node RPC, proxy-filter entries and
    staking-fee rules for removed calls.
  - The Staking proxy allows `stake_alpha`, `unstake_alpha`, `move_stake`, `add_collateral`
    and `set_min_collateral`.
  - The Transfer and SmallTransfer proxies allow `transfer_alpha`.

## Implemented (2B)

Phase 2B is section 4: the order-book pallet, wired into the runtime and node. The pallet's
`README.md` (`pallets/orderbook/README.md`) is the reference for users and agents.

### Crates

- `pallets/orderbook` (`pallet-silt-orderbook`): the pallet.
- `pallets/orderbook/runtime-api` (`silt-orderbook-runtime-api`): `OrderBookRuntimeApi`.
- `pallets/orderbook/rpc` (`silt-orderbook-rpc`): the `orderbook_*` JSON-RPC methods.
- `silt/NOTICE.md`: the Stellar SDEX design credit (the repo had no NOTICE file).

### Calls

| Index | Call |
|---|---|
| 0 | `place_offer(netuid, side, amount, price, stake_to, from_hotkey, on_limit)` |
| 1 | `update_offer(offer_id, new_amount, new_price)` |
| 2 | `cancel_offer(offer_id)` |

### Runtime

- `OrderBook: pallet_silt_orderbook = 34`. Its `HoldReason` (`OfferEscrow`, `OfferDeposit`)
  joins `RuntimeHoldReason`.
- Constants: `MaxCrossingsPerCall` 32, `MaxOffersPerAccount` 64, `MinOfferAmount` 1,000,000 rao
  (0.001), `OfferDeposit` 10,000,000 rao (0.01 SILT).
- pallet-subtensor's `PriceOracle` is now `OrderBook` (it was `()`).
- `AlphaLedger = SubtensorModule`.
- Proxy filters: a new `ProxyType::Trading` (index 23) allows place, update and cancel.
  `NonCritical` allows the order book. `Staking` and `NonTransfer` may only cancel offers:
  placing or updating an offer at a price the delegate picks can move value. `NonFungible`
  has none of it.
- Runtime API `OrderBookRuntimeApi` (`book`, `offer`, `offers_of`, `last_price`); node RPC
  `orderbook_book`, `orderbook_offer`, `orderbook_offersOf`, `orderbook_lastPrice`.
- Fee baselines are pinned for the three order-book calls and for `stake_alpha`,
  `unstake_alpha` and `transfer_alpha` (179-181) at the current weights. Lee approved this for
  the fork.
- Benchmarks: `[pallet_silt_orderbook, OrderBook]` is in `define_benchmarks!`.

### Behaviour

- Matching, partial fills, rounding, dust, escrow and the oracle are as in section 4 and the
  pallet README.
- The fee for `place_offer` and `update_offer` is quoted at 32 crossings; the unused part is
  refunded after dispatch.

### Phase-2A test cleanup

- Deleted three AlphaV2-migration tests of dust settlement through the pool (refund, deletion
  and burn): `inclusive_threshold_refunds_and_converts_in_batches`,
  `fractional_empty_share_is_removed_from_live_denominator` and
  `insufficient_burn_account_ed_is_persisted_and_not_reported_complete`.
- Fixed `retired_epochs_are_not_revived_or_cashed_out`: the converted row now stays in storage,
  so the test checks that it is worth nothing and pays nothing out.
- Fixed `test_cross_subnet_transfer_stake_keeps_signer_account_and_nonce`, now
  `test_transfer_stake_keeps_signer_account_and_nonce`: the account-and-nonce regression is
  kept behaviour, so it runs on a same-subnet transfer.

## Deviations

1. Minimum stake and transfer amounts are checked in alpha rao. There is no pool price to
   convert them to SILT.
2. Registration collateral is locked from stake the coldkey already holds on the hotkey,
   valued at the moving price. It is waived when the subnet has no price. `add_collateral`
   locks only from stake (a shortfall fails with `NotEnoughStakeForCollateral`) and ignores
   `limit_price`.
3. Gamma emission burns the subnet's own alpha, valued at its gamma mark, instead of selling it
   for the target subnet's alpha through two pools. The fast-moving-price bounds on that sale
   are gone. `sim_mint_gamma` returns `NoAlphaPool`.
4. `move_stake_limit` (149) is removed, not kept as a same-subnet call.
5. Not yet accepted: `SubnetEmissionEnabled` and the SILT flow storage (`SubnetTaoFlow`) are
   kept. Registration burns no longer record a flow.
6. A small nomination cleared below the nominator minimum moves to the nominator's free alpha
   instead of being sold. With no price (oracle 0), nothing is cleared.
7. The `CheckNonce` exemption for signers who hold only alpha stake is kept. Such a signer
   still cannot pay a fee, because fees are SILT only.
8. The fee-baseline snapshots for the removed calls are deleted. (2B: the new calls 179-181
   now have snapshots.)

Phase 2B:

9. **Book key suffix and value.** The 8-byte suffix of a `Book` key is a time-priority
   sequence (`Offer::seq`), drawn from the same counter as offer ids, and the value is the
   offer id (not `()`). A new offer's `seq` equals its id. This lets `update_offer` send an
   offer to the back of its price level (on a higher amount or a new price) while keeping its
   id, so updating cannot jump the queue.
10. `update_offer` has no `on_limit` argument: it always uses `Rest`.
11. The deposit is held when the offer is placed, before matching, and released if the offer
    does not rest. An account needs the deposit even for an offer that fills at once.
12. `MaxOffersPerAccount` is checked when an offer is placed, even if it then fills at once.
13. The oracle's mid needs both a bid and an ask. A one-sided book prices at 0.
14. Self-trades are allowed (Stellar rejects them with `CROSS_SELF`). They conserve funds.
15. `stake_to` on a sell or `from_hotkey` on a buy is rejected with `ArgumentNotForSide`.
16. `cancel_offer` works when the subnet is not tradable, so escrow can always be withdrawn.
17. A sell with `from_hotkey` unstakes into free alpha first. Cancelling it returns free alpha;
    the alpha is not re-staked.
18. Note, not specific to the order book: the runtime's `DispatchExtension`
    (pallet-subtensor's coldkey-swap, rate-limit and other checks) adds its weight to every
    call's declared weight. The order book's post-dispatch weight reports only its own work
    (base plus crossings), as other pallets that return an actual weight do.

## Verification (2026-12-08)

- `silt/dc.sh "cargo build --release -p node-subtensor"` (JOBS=2) is clean. Runtime wasm
  `node_subtensor_runtime.compact.compressed.wasm` sha256
  `a62b6b410e382142424af3077f3ce1aa2a8948ec5bc053fbac5edc5f12f89825`.
- Dev chain (`--dev --one`) imports blocks every 12 s. `orderbook_book(1)` returns an empty
  book, and `orderbook_lastPrice(1)` returns null.
- Test results:

  | Crate | Result |
  |---|---|
  | pallet-subtensor | 1480 passed |
  | pallet-silt-orderbook | 33 passed (36 with benchmarks) |
  | runtime lib | 188 passed |
  | fee_baseline | 265 passed |
  | orderbook integration | 5 passed |

- Not yet done:
  - Real benchmark weights: the weights are hand estimates marked `// Silt: benchmark`.
  - A signed end-to-end trade on a live dev chain: the runtime integration tests cover trades.
  - Linking the node test binary in debug mode, which runs out of memory on the 7.7 GB Docker VM.

## Phase 2C: follow-ups (spec, 2026-12-08)

Lee asked for these after 2B. DESIGN.md still wins wherever there is a conflict.

### C1. Price oracle: no self-trades, TWAP only
- **Self-trade prevention:**
  - When a taker would match a resting offer from the same account, the resting offer is
    cancelled and refunded ("expire maker"), and matching continues. This counts as one crossing.
  - A self-trade can therefore never happen, so it never reaches the price.
  - Event: `SelfTradePrevented { taker_offer, cancelled_offer }`.
  - Stellar instead fails such an operation with `opCROSS_SELF`. Silt cancels the resting offer
    because orders fill partially.
- **TWAP accumulator** (Uniswap-v2 style), per netuid:
  - `PriceCumulative { cum: u128, last_block, last_price }`. The cumulative grows by
    `last_price × blocks elapsed`, using the last trade price held constant between trades.
  - A ring of `TwapCheckpoints` keeps one checkpoint every `TwapCheckpointInterval` blocks
    (300, about 1 h at 12 s), with `TwapCheckpointCount` slots (24, so a 24 h window).
  - `twap(netuid)` = (cum_now − cum_at_oldest_checkpoint) / blocks between them. It uses the
    longest window available up to 24 h. With no trade ever it returns 0.
- **The mid-price fallback is removed.** Book quotes cost nothing to place, so they are
  trivial to manipulate.
- `AlphaPriceOracle::alpha_price` returns the TWAP. `last_trade_price` stays for RPC
  display only.
- `SubnetMovingPrice` and `SubnetFastMovingPrice` (the EMAs) are deleted. Every remaining
  user of price reads the TWAP: collateral, gamma (until it is removed), fee slippage (C3)
  and the RPC.
- No consensus path may read the spot price or the last trade.

### C2. No price in emissions
- SILT never goes to subnets (DESIGN.md). The whole SILT block emission goes to
  `SiltEmissionSink`. The price-based subnet emission shares are deleted:
  - `get_subnet_block_emissions`, `get_shares` and the flow/EMA share code in
    `coinbase/subnet_emissions.rs`;
  - `SubnetTaoFlow` and its EMA and parameters;
  - the emission-share hyperparameters, admin setters, events and RPC fields, with removed-index
    markers on the admin calls.
- **Each subnet's alpha follows its own schedule** (DESIGN.md: halving counted in blocks from
  the subnet's registration, 21M cap):
  - `alpha_per_block(netuid) = 1 alpha >> ((now − NetworkRegisteredAt) / 10_500_000)`.
  - The 10.5M-block halving period is about 4 years at 12 s blocks. 1 alpha × 10.5M × 2 =
    21M, so the cap follows from the schedule. Integer halving keeps the total just under 21M.
  - A per-subnet `AlphaMinted` counter (minted, not issuance) hard-caps emission at 21M, so
    burns and recycles never free up room for new emission.
  - This replaces the issuance-based halving (`get_block_emission_for_issuance`) for alpha.
- Whether a subnet emits (subtoken enabled or `start_call`, `SubnetEmissionEnabled`) is
  unchanged. Blocks before the subnet starts emitting still count toward its halving,
  because DESIGN.md counts from registration.

### C3. Fees paid by selling alpha into funded bids
- **When it applies:** in `pallets/transaction-fee` `withdraw_fee`, if the signer's spendable
  SILT can't cover the fee, the shortfall is raised by selling the signer's alpha into resting
  bids. This works for an account holding zero SILT.
- **Which alpha is sold:**
  1. The call's own netuid and hotkey when the call names them (reuse upstream's call-to-netuid
     extraction where it still exists): first free alpha on that netuid, then stake at that
     (hotkey, coldkey).
  2. Otherwise, the signer's free alpha, taking the netuid with the largest free balance first.
  - Stake is only sold through the same rules as `unstake_alpha`.
- **How the sale works:** it is an exact-output taker sale through a new market-interface
  trait, `FeeMarket::sell_alpha_for_silt(seller, netuid, source, silt_needed, max_crossings,
  price_floor) -> Result<(alpha_sold, silt_received), _>`, implemented by the order book.
  - It fills against the best funded bids and never creates a resting offer or takes a deposit.
  - Self-trade prevention applies.
  - It takes at most `MaxFeeCrossings` bids (8).
  - It only fills at or above `price_floor = TWAP × (1 − MaxFeeSlippage)`, with
    MaxFeeSlippage at 20%. If the TWAP is 0, there is no fee market and the transaction is
    invalid (`Payment`).
- **If the bids can't cover the fee:** the transaction is invalid (`InvalidTransaction::Payment`),
  so the pool drops it, and nothing changes.
- **What the payer keeps:** any SILT above the fee stays with the payer, and so does the
  post-dispatch refund (paid in SILT).
- **Events:** `FeePaidWithAlpha { who, netuid, alpha_sold, silt_received }`.
- **Validation:** runs in the same transactional context as normal fee withdrawal, so
  validation and dispatch see the same result.
- **Nonce rule:** the `CheckNonce` "alpha-only signer" exemption becomes a real path. It must
  not let an alpha-only signer whose fee sale fails reach dispatch.

### C4. Registration collateral (question)
- See the 2C report. It is not in DESIGN.md. Until Lee decides, it stays as it is but reads
  the TWAP.

### C5. Block-height halvings for SILT and alpha (replaces C2's alpha schedule)
The constants below are copied from the current Silt runtime
(`universal incentive layer/substrate/runtime/src/lib.rs`, `subnets.rs`, `election/src/lib.rs`).
They are not chosen here.

| Constant | Value | Source |
|---|---|---|
| `GRAIN_UNIT` (9 decimals) | 1_000_000_000 | subnets.rs:28 |
| `INITIAL_SUBSIDY` | 250_000_000 grains = 0.25 per block | lib.rs:511 |
| `ERA` (halving interval) | 42_000_000 blocks | lib.rs:510 |
| `MAX_ISSUED_GRAINS` (cap) | 21_000_000 × 10^9 | election/src/lib.rs:12 |
| `DECAY_BLOCKS` (registration price) | 9_600 blocks | subnets.rs:29 |

- **Subsidy:** `subsidy(h) = 0` for `h = 0`, else `INITIAL_SUBSIDY >> ((h − 1) / ERA)`, or 0
  once the shift runs out.
- **Total issued:** `issued_through(h)` is the closed-form sum over eras.
  - Silt's own test `subsidy_is_height_based_and_clipped_at_integer_grain` gives
    `issued_through(ERA+1) = 0.25·ERA + 0.125` SILT and
    `issued_through(u32::MAX) = 20_999_999_454_000_000` grains.
  - The fork's port must pass the same assertions.
- **SILT** continues mainnet's schedule by **mainnet block height**:
  - `silt_height = fork_block + SiltHeightOffset`, where the offset is a genesis value: 0 if
    the fork keeps mainnet numbering, otherwise the mainnet height at the fork's genesis.
  - Each block mints `subsidy(silt_height)` into `SiltEmissionSink`.
  - **Interim:** the runtime sink pays the block author (Aura). DESIGN.md says SILT pays
    only for chain security, and the consensus phase will split it with the finality
    committee. Until then SILT issuance continues on the fork.
- **Alpha** follows the same function per subnet, by subnet age:
  - `age = block − NetworkRegisteredAt(netuid) + 1`, and each block mints `subsidy(age)` for
    that subnet. This is Silt's `claim_budget`.
  - The schedule counts from registration, not from `start_call`. Blocks before emission
    starts still count toward the halving.
- **Burns never delay a halving and never allow re-emission:**
  - Halvings depend only on height (or age), never on issuance.
  - Each asset has a monotonic minted counter (`SiltMinted`, `AlphaMinted[netuid]`).
    Burns and recycles never decrease it.
  - Minting is clipped so the counter never exceeds `issued_through(height)` or
    `MAX_ISSUED_GRAINS`.
- **Issuance curve removed:** `get_block_emission_for_issuance` and the issuance-based
  `TotalSupply` checks for emission are deleted.
- **Registration price** is aligned to Silt's `registration_price`:
  - `price = max(2·paid − paid·elapsed/DECAY_BLOCKS, 1 SILT)`, using the last registration's
    (height, paid). The first registration costs 1 SILT.
  - This replaces 2A's 14-day `NetworkBurnDecayInterval` guess.
- **Open question for Lee: block time.**
  - The fork runs 12 s blocks (Subtensor's slot). Silt targets 3 s (`sdk.rs TARGET_MS`,
    `slots.rs SLOT_MS`).
  - All constants above are in blocks, so at 12 s:
    - one ERA is about 16 years, not 4;
    - DECAY_BLOCKS is 32 h, not 8 h;
    - SILT and alpha issue 4× slower in wall-clock time.
  - Left unchanged until Lee decides: switch the fork to 3 s, or rescale the constants
    (keeping SILT's mainnet-height mapping exact).

### C6. 3-second blocks (Lee's decision, 2026-12-08)
The fork switches from 12 s to Silt's 3 s target (`sdk.rs TARGET_MS`, `slots.rs SLOT_MS`). The
C5 constants (ERA, INITIAL_SUBSIDY, DECAY_BLOCKS) are already in 3 s blocks and stay unchanged.

- **Block time:** `MILLISECS_PER_BLOCK` (and so `SLOT_DURATION`) becomes `prod_or_fast!(3000, 250)`
  in `common/src/lib.rs`. `MINUTES`, `HOURS` and `DAYS` follow automatically.
- **Block weight:** copied from Silt's `sdk/weights.rs BLOCK_LIMIT`, which is 2.5 s ref time
  and a 16 MiB proof size, with a 75% normal ratio. This replaces the 4 s
  `MAXIMUM_BLOCK_WEIGHT` that went with 12 s blocks.
  - The fork's hand-estimated weights must still fit.
  - The order-book worst case, `MaxCrossingsPerCall` (32), must fit in one block's normal
    class. If it doesn't, lower the constant and record the change as a deviation.
- **Wall-clock durations are kept.** Every upstream constant that stands for a real-world
  duration is rescaled to the same duration at 3 s. Where possible it is derived from
  `MINUTES`, `HOURS` or `DAYS`, not written as a literal. This covers:
  - the default tempo (360 blocks = 72 min → 1_440);
  - the immunity periods;
  - rate limits (including literals such as `216000` and `24*60*60/12`);
  - the coldkey-swap and hotkey-swap delays;
  - commit-reveal and drand periods given in blocks;
  - activity cutoffs;
  - the BABE epoch;
  - the take and delegation intervals;
  - the defaults in `pallets/subtensor/src/lib.rs` and in the runtime `parameter_types`.
- **Counts are not rescaled.** Quantities that count events rather than time stay as they
  are, for example registrations per interval and max epochs per block.
- **Silt-copied constants are not rescaled.** Each rescaled and each deliberately unchanged
  constant is listed in "Implemented (2C)".
- **Order-book TWAP (C1):** the checkpoint interval and count keep 1 h × 24 h, so
  `TwapCheckpointInterval` becomes 1_200 blocks.
- **Node:** slot and authoring proportions follow the runtime slot duration. The dev chain
  must produce blocks about every 3 s.
