# Silt fork of Subtensor: phase 2 (no pools, native order book)

Status: design spec. The implementation sections are filled in as the work lands.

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
- A per-call work limit that fails the operation instead of partially executing.
- A refundable per-offer reserve.

No Stellar code is copied: this is a reimplementation of the design in Rust/FRAME. See
https://developers.stellar.org/docs/learn/encyclopedia/sdex.

## 1. Alpha balances (pallet-subtensor)

- New storage `FreeAlpha: DoubleMap (coldkey, netuid) -> AlphaBalance`. Staked alpha keeps its
  existing share-pool storage per (hotkey, coldkey, netuid).
- New calls:
  - `stake_alpha(hotkey, netuid, amount)` moves free alpha to stake.
  - `unstake_alpha(hotkey, netuid, amount)` moves stake to free alpha. It is subject to the
    existing locks, rate limits and minimum-stake rules that `remove_stake` enforced.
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
  drops the credit, so that SILT is not minted. Silt's emission and halving phase will point
  this hook at the block producers and the finality committee.
- Subnet emission shares and the price EMAs (`SubnetMovingPrice` and the fast one) are still
  computed. They now take their price from the order book's price oracle (section 4) and feed
  gamma, collateral, RPC and the future emission sink. A subnet with no trades has price 0.
- `TotalStake` (SILT in pools) and the per-block pool-emission counters
  (`SubnetTaoInEmission`, `SubnetAlphaInEmission`, `SubnetExcessTao`) are removed.

## 3. Subnet lifecycle

- `register_network`:
  - The lock cost is taken in SILT and held in the subnet account (`SubnetLocked`). It no
    longer seeds a pool, and it is refunded to the owner on dissolution.
  - Subnet alpha starts at zero.
- Neuron registration burn (`burned_register` and others) burns SILT directly. Nothing is
  swapped or recycled through the pool.
- Dissolution:
  - Open offers on the subnet's market are cancelled. SILT escrow and deposits are refunded;
    alpha escrow dies with the subnet's alpha.
  - There is no pool to distribute, so alpha holders get no SILT payout. This is a deliberate
    consequence of having no pools.

## 4. Order book (`pallets/orderbook`, `pallet-silt-orderbook`)

- **Markets:** one per netuid, alpha(netuid) against SILT.
- **Price:** `Price { n: u32, d: u32 }`, both non-zero, meaning SILT rao per alpha rao.
- **Offer:** `{ id: u64, owner, netuid, side: Buy | Sell, amount_remaining, price, stake_to: Option<AccountId>, deposit }`.
  - Sell offers escrow alpha. `amount` is the alpha left to sell.
  - Buy offers escrow SILT. `amount` is the SILT left to spend.
- **Calls:**
  - `place_offer(netuid, side, amount, price, stake_to: Option<hotkey>, from_hotkey: Option<hotkey>)`.
    For a sell, `from_hotkey` means "unstake this much from that hotkey into the offer". Without
    it, the alpha comes from free alpha.
  - `update_offer(offer_id, new_amount, new_price)`. This is Stellar's manage-offer: if the new
    price crosses the book it matches first, and an amount of 0 deletes the offer.
  - `cancel_offer(offer_id)`.
- **Matching:**
  - Incoming offers take from the best opposite offers while prices cross, executing at the
    maker's price, in price-time priority.
  - Whatever remains rests on the book.
  - A call crosses at most `MaxCrossingsPerCall` makers. If more crossing is needed, the call
    fails with `ExceededWorkLimit` and is rolled back (Stellar's opEXCEEDED_WORK_LIMIT).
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
- **Subnet hooks:** the `MarketHooks` trait (`on_subnet_dissolved`) is implemented by the
  order book and called by pallet-subtensor.
- **Runtime API and RPC:** `OrderBookRuntimeApi` provides `book(netuid, depth)` (price levels
  with summed amounts, for both sides), `offer(id)`, `offers_of(account)` and `last_price(netuid)`.
- **Weights:** hand-estimated, with a `// Silt: benchmark` marker. The worst case is charged per
  crossing, and the unused part is refunded post-dispatch.

## 5. Interface crate

`primitives/swap-interface` becomes `primitives/market-interface` (`silt-market-interface`) and
holds `AlphaLedger`, `AlphaPriceOracle`, `MarketHooks` and the shared `Price` and `Side` types.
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

- Cross-subnet path payments (alpha A → SILT → alpha B in one call, Stellar's path payments).
- Passive offers.
- A trading fee.
- Real benchmarks.
- The history-preserving migration from Silt mainnet.
