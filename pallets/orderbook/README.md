# Silt order book (`pallet-silt-orderbook`)

Silt has no liquidity pools. Alpha (one token per subnet) is traded against SILT on this
on-chain order book: **one market per subnet**, alpha(netuid) against SILT.

The design follows the **Stellar Decentralized Exchange (SDEX)** of the Stellar Development
Foundation (stellar-core is Apache-2.0): <https://developers.stellar.org/docs/learn/encyclopedia/sdex>.
Only the design is borrowed; no Stellar code is used. See `silt/NOTICE.md`.

## Quick facts

| Item | Value |
|---|---|
| Runtime pallet | `OrderBook`, index **34** |
| Calls | `place_offer` (0), `update_offer` (1), `cancel_offer` (2) |
| Price | `Price { n: u32, d: u32 }` = `n / d` **SILT rao per alpha rao**, both parts non-zero |
| Buy offer `amount` | SILT rao to spend (escrowed as a SILT hold) |
| Sell offer `amount` | alpha rao to sell (escrowed out of the alpha ledger) |
| Trading fee | none (only the normal transaction fee) |
| `MaxCrossingsPerCall` | 32 resting offers per call |
| `MaxOffersPerAccount` | 64 open offers |
| `MinOfferAmount` | 1,000,000 rao (0.001 SILT for a buy, 0.001 alpha for a sell) |
| `OfferDeposit` | 10,000,000 rao (0.01 SILT) per open offer, refunded when it closes |
| `TwapCheckpointInterval` | 300 blocks between TWAP checkpoints |
| `TwapCheckpointCount` | 24 checkpoints (a TWAP window of up to 24 intervals) |
| Proxy type | `Trading` (23): place, update and cancel offers |

## Calls

### `place_offer(netuid, side, amount, price, stake_to, from_hotkey, on_limit)`

- `side`: `Buy` spends SILT for alpha; `Sell` sells alpha for SILT.
- `amount`: SILT rao (buy) or alpha rao (sell). It is escrowed at once.
- `price`: the limit price, SILT rao per alpha rao.
- `stake_to` (buy only): the hotkey the bought alpha is staked to.
- `from_hotkey` (sell only): unstake `amount` from this hotkey into the offer (instant, with
  the same checks as `unstake_alpha`). Without it, the alpha comes from free alpha.
- `on_limit`: `Rest` (default) or `Cancel`. It only matters when the call reaches
  `MaxCrossingsPerCall` (see **Partial fills**).

The offer first takes liquidity from the best crossing offers on the other side. What is left
then rests on the book, unless it is too small to trade or `on_limit` says otherwise.

Errors: `SubnetNotTradable` (subnet missing, root, or its subtoken not enabled),
`InvalidPrice`, `AmountTooLow` (below `MinOfferAmount`, or cannot trade one rao at its price),
`ArgumentNotForSide` (`stake_to` on a sell or `from_hotkey` on a buy), `TooManyOffers`, plus
the balance and alpha-ledger errors when the escrow or deposit cannot be taken.

### `update_offer(offer_id, new_amount, new_price)`

Stellar's manage-offer. Only the owner may call it.

- `new_amount = 0` cancels the offer (same as `cancel_offer`).
- Otherwise the escrow is topped up (from free SILT for a buy, free alpha for a sell) or
  partly refunded to `new_amount`, the price becomes `new_price`, and the offer is matched again
  as if it were new, with `on_limit = Rest`. If the new price crosses the book, it trades first.
- Time priority: raising the amount or changing the price moves the offer to the back of its
  price level (a fresh sequence number). Lowering the amount at the same price keeps its place.
  The offer id never changes.

### `cancel_offer(offer_id)`

Only the owner may call it. The escrow left and the deposit are returned. It works even when
the subnet is not tradable, so funds can always be withdrawn.

## Matching rules

- **Price-time priority.** The best price first; at equal prices, the oldest first.
- **Maker's price.** Every trade executes at the resting (maker) offer's price. An incoming buy
  with limit 3 that meets an ask at 2 pays 2.
- **Crossing.** A buy at `a` crosses an ask at `b` when `b <= a`, checked exactly by
  cross-multiplication (`b.n * a.d <= a.n * b.d`, in u64).
- **No self-trades ("expire maker").** When an incoming offer reaches a resting offer of the
  same owner, the resting offer is cancelled and refunded (`OfferClosed` with reason
  `SelfTrade`, plus `SelfTradePrevented { taker_offer, cancelled_offer }`) and matching goes
  on. It counts as one crossing. Stellar fails such an operation with `opCROSS_SELF`; Silt
  cancels the resting offer because orders fill partially.

## Partial fills

One call crosses at most `MaxCrossingsPerCall` (32) resting offers. It is **never rejected**
for reaching that limit. Instead:

1. The fills made up to the limit stand.
2. The remainder is handled by `on_limit`:
   - `Rest` (default): the remainder rests on the book **only if it no longer crosses** the best
     opposite offer. If it still crosses, it is refunded.
   - `Cancel`: the remainder is refunded.
3. Below the limit, `on_limit` does not apply: the remainder always rests (it no longer crosses
   by construction).
4. `OfferPartiallyFilled { filled, remaining, remainder: Rested | Refunded,
   crossing_limit_reached }` is emitted whenever an incoming or updated offer filled something
   and has something left. A refunded remainder also emits `OfferClosed` with reason
   `CrossingLimit` (or `Dust`).

`update_offer` follows the same rules with `on_limit = Rest`. If its remainder is refunded, the
offer is closed.

This departs from Stellar, which fails such an operation (`opEXCEEDED_WORK_LIMIT`). Silt's
design rules require partial fills.

## Rounding

All amounts are integers (rao), and the math is in u128. For a maker price `n/d`:

- **Taker buys alpha** (has `S` SILT left; the maker has `A` alpha):
  `alpha = min(A, floor(S*d/n))`, then `silt = ceil(alpha*n/d)`, then
  `alpha = min(A, floor(silt*d/n))` (the most alpha that SILT buys).
- **Taker sells alpha** (has `A` alpha left; the maker has `S` SILT):
  `silt = min(S, floor(A*n/d))`, then `alpha = ceil(silt*d/n)`, then
  `silt = min(S, floor(alpha*n/d))`.

So the taker receives the floor of what it buys and the resting offer gets the benefit of
rounding. The taker's loss is under one rao of what it pays. Every trade moves exactly `silt`
from buyer to seller and exactly `alpha` from seller to buyer: SILT and alpha are conserved.

**Dust.** An offer that can no longer trade even one rao on the other side at its own price
(a buy with `amount*d < n`, a sell with `amount*n < d`) is removed and refunded. This applies to
resting offers after a trade and to an incoming offer's remainder. A new offer that would be
dust from the start is rejected with `AmountTooLow`.

## Escrow and deposits

- **Buy offers:** SILT is held on the owner's balance with `HoldReason::OfferEscrow`
  (`RuntimeHoldReason::OrderBook(OfferEscrow)`). Fills move it on hold to the seller's free
  balance.
- **Sell offers:** alpha is withdrawn from the owner's free alpha (after an optional unstake
  from `from_hotkey`) and kept in the offer. It stays counted in the subnet's outstanding alpha.
- **Deposit:** every offer holds `OfferDeposit` SILT with `HoldReason::OfferDeposit` (Stellar's
  base reserve). It is released when the offer closes for any reason. It is taken before
  matching, so the owner needs it even for an offer that fills at once.
- **Staked by default:** bought alpha goes to `stake_to` if that hotkey can take it; else to the
  buyer's auto-stake hotkey for the subnet; else it is credited as free alpha. The `Trade`
  event's `staked_to` says which.

## Price oracle

The pallet implements `AlphaPriceOracle` for pallet-subtensor (`PriceOracle = OrderBook` in the
runtime):

`alpha_price(netuid)` is a **time-weighted average price (TWAP)** of the last trade price, in
the style of Uniswap v2:

- `PriceCumulative` holds `{ cum, last_block, last_price }`. `cum` grows by `last_price ×
  blocks elapsed` (the price as a Q64.64 number, wrapping `u128`), with the last trade price
  held constant between trades. A trade only counts from the next block on, so a trade in the
  last block of a window moves the TWAP by one block's worth at most.
- `TwapCheckpoints` keeps a ring of the running sum: one at the market's first trade, then
  one at every `TwapCheckpointInterval` boundary the market passes, at most
  `TwapCheckpointCount`.
- `twap = (cum_now − cum_at_oldest_checkpoint_in_window) / blocks between them`, over the
  longest window available up to `TwapCheckpointInterval × TwapCheckpointCount` blocks. If no
  trade happened in the whole window, it is the last trade price.
- With no trade ever (or in the block of the first trade) it is 0. Book quotes are never
  used: they cost nothing to place.

`last_trade_price` (and the `orderbook_lastPrice` RPC) is for display only; no consensus
code reads it.

## Events

`OfferPlaced`, `OfferUpdated`, `Trade` (maker, taker, price, alpha, silt, `staked_to`),
`OfferPartiallyFilled`, `OfferClosed { reason: Filled | Cancelled | Dust | CrossingLimit |
SelfTrade, refunded }`, `SelfTradePrevented { taker_offer, cancelled_offer }` and
`FeePaidWithAlpha { who, netuid, alpha_sold, silt_received }`.

## Paying transaction fees with alpha (`FeeMarket`)

The pallet implements `silt_market_interface::FeeMarket`. The transaction-fee handler
(`pallets/transaction-fee`) calls `sell_alpha_for_silt` when a signer's spendable SILT is
short of its fee:

- An exact-output taker sale: the best bids first until the SILT needed is raised. Each
  bid fills with the usual rounding (in the bid's favour).
- No offer is created and no deposit is taken. The SILT comes out of the bids' escrow and
  is credited to the seller in one deposit.
- The seller's own bids are skipped (not cancelled). Bids below the given price floor are
  not used. At most `max_crossings` bids are visited (own bids count).
- All or nothing: if the bids cannot raise the SILT, nothing changes (`FeeNotCovered`).
- Each fill emits a `Trade` with `taker_offer_id = FEE_SALE_OFFER_ID` (`u64::MAX`) and feeds
  the TWAP, then one `FeePaidWithAlpha` is emitted.

The fee handler uses at most 8 crossings and a floor of TWAP × 80%. With no TWAP (no trade
yet) a subnet has no fee market.

## Storage

| Item | Key → value |
|---|---|
| `Offers` | offer id → `Offer { id, owner, netuid, side, amount, price, stake_to, deposit, seq }` |
| `Book` | `(netuid, side)` → 24-byte key → offer id. Key = 16-byte big-endian sort price `floor(n*2^64/d)` (inverted for bids) + 8-byte big-endian `seq`. `Identity` hasher, so iteration is price-time order. |
| `AccountOffers` | owner → open offer ids (bounded by `MaxOffersPerAccount`) |
| `NextOfferId` | the next offer id and priority sequence |
| `PriceCumulative` | netuid → `PriceAccumulator { cum, last_block, last_price }` (TWAP accumulator; `last_price` is the last trade price) |
| `TwapCheckpoints` | netuid → ring of `TwapCheckpoint { block, cum }`, oldest first (at most `TwapCheckpointCount`) |

## RPC (node) and runtime API

`OrderBookRuntimeApi`: `book(netuid, depth)`, `offer(id)`, `offers_of(account)`,
`last_price(netuid)`.

JSON-RPC methods (amounts are rao as JSON numbers; prices are `{ "n", "d" }`):

| Method | Params | Result |
|---|---|---|
| `orderbook_book` | `netuid`, `depth` (optional, default 20, max 1000), `at` | `{ netuid, bids: [{ price, amount, offers }], asks: [...] }`, best first. Bid amounts are SILT rao, ask amounts alpha rao. |
| `orderbook_offer` | `offer_id`, `at` | an offer or `null` |
| `orderbook_offersOf` | `account` (SS58), `at` | the account's open offers |
| `orderbook_lastPrice` | `netuid`, `at` | `{ n, d }` or `null` |

An offer in JSON: `{ id, owner, netuid, side: "buy" | "sell", amount, price: { n, d },
stakeTo, deposit }`.

Example:

```sh
curl -s -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"orderbook_book","params":[1, 10]}' \
  http://127.0.0.1:9944
```

## Weights

Hand estimates marked `// Silt: benchmark` in `src/weights.rs`. Each call is declared at its
worst case (base plus `MaxCrossingsPerCall` crossings) and returns its actual weight (base
plus the crossings it made), so the unused part is refunded after dispatch. The benchmarks in
`src/benchmarking.rs` cover the worst case and run in tests:
`cargo test -p pallet-silt-orderbook --features runtime-benchmarks`.

## Not in this pallet (yet)

Cross-subnet path payments, passive offers and a trading fee.
