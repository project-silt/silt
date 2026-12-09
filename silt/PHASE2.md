# Silt fork of Subtensor: phase 2 (no pools, native order book)

Status: implemented (2A, 2B and 2C). The sections below the spec record what was built.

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
- Owner splits (41/41/18 default), task payouts and UIDs beyond 256.
- Post-quantum-only accounts.

(Paying fees by selling alpha into funded bids, and the SILT and alpha caps and halvings,
were done in 2C.)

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
5. (2C: superseded. The SILT flow storage is deleted; `SubnetEmissionEnabled` is kept but
   inert, see 21.)
6. A small nomination cleared below the nominator minimum moves to the nominator's free alpha
   instead of being sold. With no price (oracle 0), nothing is cleared.
7. The `CheckNonce` exemption for signers who hold only alpha is kept. (2C: it now also
   covers free alpha, and such a signer can pay by selling alpha into bids.)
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
13. (2C: superseded. The oracle is the TWAP; there is no mid price.)
14. (2C: superseded. Self-trades are prevented by expiring the resting offer.)
15. `stake_to` on a sell or `from_hotkey` on a buy is rejected with `ArgumentNotForSide`.
16. `cancel_offer` works when the subnet is not tradable, so escrow can always be withdrawn.
17. A sell with `from_hotkey` unstakes into free alpha first. Cancelling it returns free alpha;
    the alpha is not re-staked.
18. Note, not specific to the order book: the runtime's `DispatchExtension`
    (pallet-subtensor's coldkey-swap, rate-limit and other checks) adds its weight to every
    call's declared weight. The order book's post-dispatch weight reports only its own work
    (base plus crossings), as other pallets that return an actual weight do.

Phase 2C:

19. `LastTradePrice` is replaced by `PriceCumulative.last_price` (the same value, kept in the
    TWAP accumulator). `last_trade_price` still reads it, for display only.
20. The TWAP window starts at the oldest checkpoint in the ring that is no older than
    `interval × count` blocks. Until the ring is full the window is shorter. With no trade in
    the window the TWAP is the last trade price.
21. `SubnetEmissionEnabled` and its setter (94) are kept for wire compatibility, but the flag
    no longer changes anything: SILT never goes to subnets, and alpha follows the halving
    schedule whatever the flag says.
22. `NetworkBurnDecayInterval` stays a root-settable storage value. Its runtime default is
    Silt's `DECAY_BLOCKS` (9_600). Test mocks keep 2.
23. `SiltMinted` starts at 0 at genesis even when `SiltHeightOffset` is set. The history
    migration must set it to mainnet's minted total.
24. A fee sale skips the seller's own bids instead of cancelling them (normal matching
    cancels the resting offer). The skipped bids still count toward the 8 crossings.
25. Gamma still steps toward the alpha price; it now reads the TWAP.
26. A fee paid from stake unstakes with the `unstake_alpha` rules, so it takes at least the
    minimum stake amount (`DefaultMinStake`, 0.002 alpha), or the whole position if that is
    smaller. It unstakes `min(stake, max(need / floor + 8, min))`; what the sale does not use
    stays with the payer as free alpha.
27. The fee-sale work (up to 4 sources × 8 crossings) is not added to the declared weight of
    every transaction. It runs only when SILT is short, and a failure is an invalid
    transaction, not an included one.
28. `MaxFeeCrossings` and the 20% slippage are constants in `pallets/transaction-fee`
    (`MAX_FEE_CROSSINGS`, `MAX_FEE_SLIPPAGE`), not runtime parameters.
29. `MAX_TEMPO` cannot be 7 days at 3 s (201_600 blocks does not fit the u16 tempo), so it is
    `u16::MAX` (65_535 blocks, about 54.6 hours). `MaxBurnHalfLife` is capped at `u16::MAX`
    for the same reason (36_100 blocks at 12 s would be 144_400).
30. `MaxRegistrationsPerBlock` (1) is a count per block, so at 3 s blocks it allows four times
    as many registrations per hour. The difficulty `AdjustmentInterval` is rescaled
    (100 → 400 blocks) so the target registrations per interval keep their hourly rate.
31. The block weight copies Silt's compute limit (2.5 s, 75% normal) but not its 16 MiB proof
    size, which stays unlimited as upstream. This is a solo chain with no proof-of-validity,
    and pallet-subtensor's measured `block_step` hook envelope alone declares about 37.7 MB of
    proof: with a 16 MiB limit the protected `block_step_budget` regression fails and no
    transaction fits in a block. The 32-crossing order-book worst case fits the normal class,
    so `MaxCrossingsPerCall` stays 32.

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

## Implemented (2C)

Commits on `silt/phase2-orderbook`: C1 `e8abd16d8`, C2+C5 `0bc25d6ec`, C3 `9a7b423d9`, C6
(3-second blocks) after it.

### C1. TWAP oracle and self-trade prevention

- Order book (`pallets/orderbook`):
  - Config: `TwapCheckpointInterval` (runtime 1_200 blocks = 1 h after C6; was 300 at 12 s)
    and `TwapCheckpointCount` (24).
  - Storage added: `PriceCumulative` (netuid → `PriceAccumulator { cum, last_block,
    last_price }`) and `TwapCheckpoints` (netuid → ring of `TwapCheckpoint { block, cum }`).
    Storage removed: `LastTradePrice`.
  - Events added: `SelfTradePrevented { taker_offer, cancelled_offer }`;
    `CloseReason::SelfTrade`.
  - Matching: a resting offer of the taker's own account is cancelled (expire maker) and
    matching goes on; it counts as a crossing.
  - `AlphaPriceOracle::alpha_price` is the TWAP (Q64.64 cumulative of the last trade price,
    Uniswap v2 style; a trade counts from the next block). No trade → 0. The mid-price
    fallback is gone.
- pallet-subtensor:
  - Storage removed: `SubnetMovingPrice`, `SubnetFastMovingPrice`, `SubnetMovingAlpha`,
    `EMAPriceHalvingBlocks`. Config removed: `InitialEmaPriceHalvingPeriod`.
  - Every price reader uses `T::PriceOracle::alpha_price` (the TWAP).
- admin-utils calls removed: 63 `sudo_set_subnet_moving_alpha`, 65
  `sudo_set_ema_price_halving_period`.

Remaining price readers (all read the TWAP):

| Reader | Consensus-relevant |
|---|---|
| `get_total_stake_for_hotkey` (childkey `StakeThreshold`: set, recheck, pending children) | yes: dividend routing |
| `alpha_value_in_tao`, `get_total_stake_for_coldkey` | yes, through the callers above |
| `clear_small_nomination_if_required` (nominator minimum) | yes |
| Gamma: `update_gamma_price`, `get_median_subnet_alpha_price` (at registration), gamma mint price minimum | yes |
| `transfer_stake` / `move_stake` `tao_equivalent` | no: event value only |
| Fee-sale floor (C3, `fee_price_floor`) | yes: fee payment |
| RPC `dynamic_info` / `metagraph` `moving_price` | no |
| Chain extension `GetAlphaPriceV1` | no: contract read |
| `last_trade_price` / `orderbook_lastPrice` | no: display |

### C2 + C5. No price in emissions; block-height halvings

- SILT never goes to subnets. The whole SILT block credit goes to `SiltEmissionSink`; the
  runtime's interim sink (`SiltEmissionToBlockAuthor`) pays the Aura block author.
- Storage removed: `SubnetTaoFlow`, `SubnetEmaTaoFlow`, `NetTaoFlowEnabled`,
  `SubnetProtocolFlow`, `SubnetEmaProtocolFlow`, `TaoFlowCutoff`, `FlowNormExponent`,
  `EmissionBarQuantile`, `EmissionBarRank`, `EmissionGateExponent`, `EmissionGateBar`,
  `FlowEmaSmoothingFactor`, `FlowHalfLife`, `MinerBurned`, `TotalSupply`, `BlockEmission`.
  Migrations removed: `migrate_init_tao_flow`, `migrate_reset_emission_gate_bar`.
- Storage added: `SiltHeightOffset` (genesis `silt_height_offset`, default 0), `SiltMinted`,
  `AlphaMinted` (netuid → u64).
- admin-utils calls removed: 81 `sudo_set_tao_flow_cutoff`, 82
  `sudo_set_tao_flow_normalization_exponent`, 83 `sudo_set_tao_flow_smoothing_factor`, 91
  `sudo_set_net_tao_flow_enabled`, 100 `sudo_set_emission_bar_quantile`, 101
  `sudo_set_emission_gate_exponent`, 102 `sudo_set_emission_bar_rank`.
- Constants (`pallets/subtensor/src/coinbase/halving.rs`, copied from the Silt runtime):

  | Constant | Value |
  |---|---|
  | `GRAIN_UNIT` | 1_000_000_000 |
  | `INITIAL_SUBSIDY` | 250_000_000 (0.25 per block) |
  | `ERA` | 42_000_000 blocks |
  | `MAX_ISSUED_GRAINS` | 21_000_000 × 10^9 |
  | `DECAY_BLOCKS` | 9_600 |

  - `subsidy(h) = INITIAL_SUBSIDY >> ((h − 1) / ERA)`, 0 at h = 0 and once the shift runs out.
  - `issued_through(h)` = the sum over eras; `issued_through(u32::MAX)` =
    20_999_999_454_000_000.
  - `mintable(h, minted) = min(subsidy(h), min(issued_through(h), cap) − minted)`.
  - SILT height = block + `SiltHeightOffset`; alpha height = subnet age = block −
    `NetworkRegisteredAt` + 1.
- Subnet registration price: Silt's `registration_price`,
  `max(2·paid − paid·elapsed / DECAY_BLOCKS, floor)`, with `NetworkBurnDecayInterval`
  defaulting to `DECAY_BLOCKS` in the runtime.

### C3. Fees paid by selling alpha

- `silt-market-interface`: `FeeMarket::sell_alpha_for_silt(seller, netuid, source,
  silt_needed, max_crossings, price_floor) -> (alpha_sold, silt_received)` and `AlphaSource
  { Free, Stake(hotkey) }`. `()` is a market that always fails.
- Order book: implements `FeeMarket`. Event added: `FeePaidWithAlpha { who, netuid,
  alpha_sold, silt_received }`; error added: `FeeNotCovered`; constant `FEE_SALE_OFFER_ID`
  (`u64::MAX`, the `taker_offer_id` of a fee sale's `Trade` events).
- `pallets/transaction-fee`: `SubtensorTxFeeHandler<F, OU, M = ()>`; the runtime uses
  `M = OrderBook`. Depends on the interface crate only. Constants: `MAX_FEE_CROSSINGS` 8,
  `MAX_FEE_SLIPPAGE` 20% (`fee_price_floor(twap) = twap × 0.8`), `MAX_FEE_SOURCES` 4.
  - SILT first. If spendable SILT is short, the shortfall (plus the existential deposit for
    an account with no SILT) is raised by selling alpha, then the fee is withdrawn.
  - Sources: the call's subnet (`unstake_alpha`, `stake_alpha`, `recycle_alpha`,
    `burn_alpha`, `add_collateral`, `move_stake`, `transfer_stake`,
    `transfer_stake_and_hotkey`, `transfer_alpha`): free alpha, then stake on the call's
    hotkey. Otherwise free alpha, the largest balance first.
  - No TWAP → no fee market on that subnet. Nothing covers the fee → `Payment`, no state
    change. Validation runs the same sale in a rolled-back layer.
- `CheckNonce`: the reference-less exemption now covers free alpha too. A signer that cannot
  pay is rejected in validation, so it never reaches dispatch.
- **To do (Lee, Dec 8): no price-based nomination clearing.** `clear_small_nomination_if_required`
  (`staking/helpers.rs`) sets its threshold as `get_nominator_min_required_stake() /
  PriceOracle::alpha_price(netuid)`, so pushing the order-book price can move someone's
  stake to free alpha. Replace it with a fixed alpha amount (`NominatorMinRequiredAlpha`,
  in alpha rao, the same for every subnet) and drop the oracle read. Goal: the alpha price
  sets no amount anywhere in the runtime. It stays only as the fee sale's price floor (a
  guard, not a driver) and in RPC and display values. Tests: a price change never clears a
  nomination; stake below the fixed amount is still cleared to free alpha.

### C6. 3-second blocks

- `MILLISECS_PER_BLOCK` = `prod_or_fast!(3000, 250)`, so `SLOT_DURATION` = 3_000,
  `MINUTES` = 20, `HOURS` = 1_200, `DAYS` = 28_800. The node reads the slot duration from
  the runtime (Aura `slot_duration()` and `SLOT_DURATION`), so no node change was needed.
- Block weight: `MAXIMUM_BLOCK_WEIGHT` = 2_500 ms ref time (was 4 s), proof unlimited
  (deviation 31); normal ratio 75%. The order-book worst case (32 crossings) fits a normal
  transaction, so `MaxCrossingsPerCall` stays 32.

Rescaled to keep their wall-clock duration (old → new, blocks):

| Constant | Old | New | Duration |
|---|---|---|---|
| `INITIAL_SUBNET_TEMPO` (runtime) | 360 | 1_440 (`72 * MINUTES`) | 72 min |
| `MIN_TEMPO` | 360 | 1_440 | 72 min |
| `MAX_TEMPO` | 50_400 | 65_535 (`u16::MAX`) | 7 days → ~54.6 h (deviation 29) |
| `DefaultSubnetEmissionWeightsRateLimit` | 360 | 1_440 (`MIN_TEMPO`) | 72 min |
| `DefaultMinActivityCutoff` | 360 | 1_440 (`MIN_TEMPO`) | 72 min |
| `SubtensorInitialActivityCutoff` | 5_000 | 20_000 | ~16.7 h |
| `SubtensorInitialImmunityPeriod` | 4_096 | 16_384 | ~13.65 h |
| `DefaultBurnHalfLife` | 360 | 1_440 | 72 min |
| `MaxBurnHalfLife` | 36_100 | 65_535 (`u16::MAX`) | ~5 days → ~54.6 h (deviation 29) |
| `SubtensorInitialAdjustmentInterval` | 100 | 400 (`20 * MINUTES`) | 20 min |
| `DefaultWeightsSetRateLimit` | 100 | 400 | 20 min |
| `SubtensorInitialServingRateLimit` | 50 | 200 (`10 * MINUTES`) | 10 min |
| `SubtensorInitialTxRateLimit` | 1_000 | 4_000 | ~3.3 h |
| `SubtensorInitialTxDelegateTakeRateLimit` | 216_000 | 864_000 (`30 * DAYS`) | 30 days |
| `INITIAL_CHILDKEY_TAKE_RATELIMIT` | 216_000 | 864_000 | 30 days |
| `SetChildren` rate limit | 150 | 600 (`30 * MINUTES`) | 30 min |
| `InitialColdkeySwapAnnouncementDelay` | 36_000 | 144_000 (`5 * DAYS`) | 5 days |
| `InitialColdkeySwapReannouncementDelay` | 7_200 | 28_800 (`DAYS`) | 1 day |
| `HotkeySwapOnSubnetInterval` | 7_200 | 28_800 | 1 day |
| `DefaultPendingCooldown` (and `DefaultPendingChildKeyCooldown`) | 7_200 | 28_800 | 1 day |
| `MechanismCountSetRateLimit`, `MechanismEmissionRateLimit` | 7_200 | 28_800 | 1 day |
| `MaxUidsTrimmingRateLimit` | 216_000 | 864_000 | 30 days |
| `DefaultSetSNOwnerHotkeyRateLimit` | 50_400 | 201_600 (`7 * DAYS`) | 7 days |
| `DefaultAdminFreezeWindow` | 10 | 40 (`2 * MINUTES`) | 2 min |
| `DefaultUnlockRate`, `DefaultMaturityRate` (decay timescales) | 934_866 | 3_739_464 | 50% in ~90 days |
| `GAMMA_REFILL_BLOCKS` | 7_200 | 28_800 | 1 day |
| `TAO_USD_PRICE_MAX_AGE` | 300 | 1_200 | 1 h |
| `BASKET_FAST_EMA_HALF_LIFE_BLOCKS` (gamma price) | 600 | 2_400 | 2 h |
| `VOTING_POWER_DISABLE_GRACE_PERIOD_BLOCKS` | 100_800 | 403_200 | 14 days |
| `ONE_YEAR` (locks) | 2_629_800 | 10_519_200 | 365.25 days |
| `epochs_per_day` (delegate info RPC) | 7_200 / tempo | `DAYS` / tempo | 1 day |
| `BlockHashCount` | 2_400 | 9_600 (`8 * HOURS`) | 8 h |
| `RootEnterDuration` / `RootExtendDuration` (safe mode) | 7_200 / 3_600 | 28_800 / 14_400 | 24 h / 12 h |
| `EPOCH_DURATION_IN_SLOTS` (BABE, staged) | 4 × `HOURS` | same formula: 4_800 | 4 h |
| Shield `DEFAULT_EXTRINSIC_LIFETIME` | 10 | 40 (`2 * MINUTES`) | 2 min |
| Shield `ShieldAnnounceAtMs` / `GraceMs` / `DecryptWindowMs` (ms in a slot) | 7_000 / 2_000 / 3_000 | 1_750 / 500 / 750 | same fractions of the slot |
| `OrderBookTwapCheckpointInterval` | 300 | 1_200 (`HOURS`) | 1 h |

Deliberately unchanged:

| Constant | Value | Reason |
|---|---|---|
| `ERA`, `INITIAL_SUBSIDY`, `DECAY_BLOCKS`, `MAX_ISSUED_GRAINS` | 42M, 0.25, 9_600, 21M | copied from Silt, already in 3 s blocks |
| `OrderBookTwapCheckpointCount` | 24 | a count (24 × 1 h) |
| `SubtensorMaxEpochsPerBlock` | 2 | a count per block |
| `SubtensorInitialMaxRegistrationsPerBlock` | 1 | a count per block (deviation 30) |
| `SubtensorInitialTargetRegistrationsPerInterval` | 2 | a count per interval (the interval is rescaled) |
| `INITIAL_ACTIVITY_CUTOFF_FACTOR_MILLI`, min/max factors | 13_889, 1_000, 50_000 | in tempos, and tempos are rescaled |
| Commit-reveal `DefaultRevealPeriodEpochs`, `MIN/MAX_COMMIT_REVEAL_PEROIDS` | 1, 1, 100 | in epochs (tempos) |
| `DefaultOwnerHyperparamRateLimit`, `WeightsVersionKeyRateLimit` | tempos | in tempos |
| `AddStakeBurn` rate limit, `TempoUpdate` rate limit | one tempo, `MIN_TEMPO` | follow the tempo |
| `SubtensorInitialBondsMovingAverage` | 900_000 | per epoch, not per block |
| drand `MAX_KEPT_PULSES` | 216_000 | counts drand pulses (3 s quicknet), not blocks |
| Proxy `MaxPending` | 75 | a count of announcements |
| `SubtensorInitialNetworkBurnDecayInterval` | `DECAY_BLOCKS` | Silt-copied (C5) |
| `migrate_transfer_ownership_to_foundation` (13 × 7_200) | — | a past migration |
| Node `--sync-timeout-sec` 7_200 | seconds | not blocks |
| Shield `DEFAULT_ON_INITIALIZE_WEIGHT` | 0.5 s | weight, still fits a 2.5 s block |
| Test mocks (`InitialTempo` 360 etc.) | — | test fixtures, not runtime values |

### Verification (2C, 2026-12-08)

- `cargo fmt --all` and `cargo check --workspace --tests` (SKIP_WASM_BUILD=1) are clean.
- Tests:

  | Crate | Result |
  |---|---|
  | pallet-subtensor (lib) | 1470 passed, 5 ignored (1575 with runtime-benchmarks) |
  | pallet-silt-orderbook | 43 passed (46 with benchmarks) |
  | subtensor-transaction-fee | 6 passed |
  | silt-market-interface | 5 passed |
  | pallet-admin-utils | 104 passed (190 with benchmarks) |
  | pallet-shield | 51 passed (59 with benchmarks) |
  | subtensor-chain-extensions | 26 passed |
  | runtime lib | 188 passed |
  | runtime fee_baseline | 256 passed |
  | runtime `fees_in_alpha` (new) | 8 passed |
  | runtime `block_time` (new) | 5 passed |
  | other runtime integration tests | all pass, including `block_step_budget` |

- `silt/dc.sh "cargo build --release -p node-subtensor"` (JOBS=2) is clean. Runtime wasm
  `node_subtensor_runtime.compact.compressed.wasm` sha256
  `f2295d902d11181da175177e8cb22f4d1ca23df910f8181861eb1d40972d1bc8`.
- Dev chain (`--dev --one --tmp`) imports a block every 3 s (blocks #9–#14 at 08:17:15, :18,
  :21, :24, :27, :30). `orderbook_book(1)` returns an empty book.
