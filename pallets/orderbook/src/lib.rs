//! # Silt order book (`pallet-silt-orderbook`)
//!
//! One market per subnet: the subnet's alpha against SILT. Offers rest on chain and match by
//! price-time priority, executing at the resting (maker) offer's price. The design follows the
//! Stellar Decentralized Exchange (SDEX) of the Stellar Development Foundation (stellar-core is
//! Apache-2.0); no Stellar code is used. See `README.md` in this crate for the full rules.
//!
//! - Prices are rationals `n / d`: SILT rao per alpha rao.
//! - A `Buy` offer escrows SILT (held with [`HoldReason::OfferEscrow`]); `amount` is the SILT
//!   left to spend. A `Sell` offer escrows alpha (withdrawn from the alpha ledger); `amount`
//!   is the alpha left to sell.
//! - Every offer holds a refundable deposit ([`HoldReason::OfferDeposit`]).
//! - A call crosses at most `MaxCrossingsPerCall` resting offers. The fills made up to then
//!   stand; the remainder rests or is refunded (see [`OnLimit`]). The call is never rejected
//!   for hitting the limit.
//! - Integer math, rounding in favour of the resting offer, exact conservation of SILT and
//!   alpha in every trade.
//! - Self-trade prevention: an incoming offer never trades with an offer of the same owner.
//!   The resting offer is cancelled instead ("expire maker") and matching goes on.
//! - The price oracle is a time-weighted average of the last trade price (Uniswap-v2 style
//!   accumulator with a ring of checkpoints), never the spot price or the book.
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub use pallet::*;
pub use types::*;
pub use weights::WeightInfo;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;
pub mod types;
pub mod weights;

use frame_support::{
    dispatch::DispatchResult,
    ensure,
    pallet_prelude::*,
    traits::{
        fungible::{Inspect, InspectHold, Mutate, MutateHold},
        tokens::{Fortitude, Precision, Restriction},
    },
};
use silt_market_interface::{AlphaLedger, AlphaPriceOracle, AlphaSource, FeeMarket, Price, Side};
use sp_runtime::traits::UniqueSaturatedInto;
use sp_std::vec::Vec;
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{AlphaBalance, NetUid, TaoBalance, Token};

/// Helpers the benchmarks need from the runtime: a tradable subnet and free alpha.
#[cfg(feature = "runtime-benchmarks")]
pub trait BenchmarkHelper<AccountId> {
    /// Make `netuid` exist and be tradable.
    fn setup_market(netuid: NetUid);
    /// Give `who` `amount` free alpha on `netuid`.
    fn fund_alpha(who: &AccountId, netuid: NetUid, amount: AlphaBalance);
    /// Make `hotkey` a hotkey that bought alpha can be staked to, owned by `coldkey`.
    fn register_hotkey(hotkey: &AccountId, coldkey: &AccountId);
}

#[frame_support::pallet]
pub mod pallet {
    use super::*;
    use frame_system::pallet_prelude::*;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    /// Reasons this pallet holds SILT.
    #[pallet::composite_enum]
    pub enum HoldReason {
        /// SILT escrowed by buy offers.
        #[codec(index = 0)]
        OfferEscrow,
        /// The refundable per-offer deposit (Stellar's base reserve).
        #[codec(index = 1)]
        OfferDeposit,
    }

    #[pallet::config]
    pub trait Config: frame_system::Config {
        /// The overarching hold reason.
        type RuntimeHoldReason: From<HoldReason>;

        /// SILT: escrow and deposits are held on the owner's balance.
        type Currency: MutateHold<Self::AccountId, Reason = Self::RuntimeHoldReason, Balance = TaoBalance>
            + InspectHold<Self::AccountId, Balance = TaoBalance>
            + Inspect<Self::AccountId, Balance = TaoBalance>
            + Mutate<Self::AccountId>;

        /// Alpha balances (pallet-subtensor in the runtime).
        type AlphaLedger: AlphaLedger<Self::AccountId>;

        /// The most resting offers one call may cross. Reaching it ends matching; the fills
        /// so far stand.
        #[pallet::constant]
        type MaxCrossingsPerCall: Get<u32>;

        /// The most open offers one account may have.
        #[pallet::constant]
        type MaxOffersPerAccount: Get<u32>;

        /// The smallest offer amount, in rao of what the offer escrows (SILT for a buy,
        /// alpha for a sell).
        #[pallet::constant]
        type MinOfferAmount: Get<u64>;

        /// The refundable deposit held per open offer.
        #[pallet::constant]
        type OfferDeposit: Get<TaoBalance>;

        /// Blocks between two TWAP checkpoints.
        #[pallet::constant]
        type TwapCheckpointInterval: Get<u64>;

        /// TWAP checkpoints kept per market. The TWAP window is at most
        /// `TwapCheckpointInterval * TwapCheckpointCount` blocks.
        #[pallet::constant]
        type TwapCheckpointCount: Get<u32>;

        /// Weight information for extrinsics in this pallet.
        type WeightInfo: WeightInfo;

        /// Benchmark setup.
        #[cfg(feature = "runtime-benchmarks")]
        type BenchmarkHelper: BenchmarkHelper<Self::AccountId>;
    }

    /// Every resting offer, by id.
    #[pallet::storage]
    pub type Offers<T: Config> = StorageMap<_, Twox64Concat, u64, Offer<T::AccountId>, OptionQuery>;

    /// The books: `(netuid, side) -> sort key -> offer id`. The key is the 16-byte big-endian
    /// sort price then the 8-byte big-endian time-priority sequence (see [`book_key`]). The
    /// `Identity` hasher makes `iter_prefix` walk each side in price-time order.
    #[pallet::storage]
    pub type Book<T: Config> =
        StorageDoubleMap<_, Twox64Concat, (NetUid, Side), Identity, BookKey, u64, OptionQuery>;

    /// Open offer ids per owner.
    #[pallet::storage]
    pub type AccountOffers<T: Config> = StorageMap<
        _,
        Blake2_128Concat,
        T::AccountId,
        BoundedVec<u64, T::MaxOffersPerAccount>,
        ValueQuery,
    >;

    /// The next offer id (and time-priority sequence).
    #[pallet::storage]
    pub type NextOfferId<T: Config> = StorageValue<_, u64, ValueQuery>;

    /// Each market's TWAP accumulator: the running sum of the last trade price over blocks,
    /// and the last trade price. Absent until the market's first trade.
    #[pallet::storage]
    pub type PriceCumulative<T: Config> =
        StorageMap<_, Twox64Concat, NetUid, PriceAccumulator, OptionQuery>;

    /// Each market's TWAP checkpoints, oldest first: one at the first trade, then one at
    /// every `TwapCheckpointInterval` boundary the market passes, at most
    /// `TwapCheckpointCount` (the oldest drops off).
    #[pallet::storage]
    pub type TwapCheckpoints<T: Config> = StorageMap<
        _,
        Twox64Concat,
        NetUid,
        BoundedVec<TwapCheckpoint, T::TwapCheckpointCount>,
        ValueQuery,
    >;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// An offer was placed. Matching follows; see `Trade`, `OfferPartiallyFilled` and
        /// `OfferClosed`. An offer that is not closed in the same call rests on the book.
        OfferPlaced {
            offer_id: u64,
            owner: T::AccountId,
            netuid: NetUid,
            side: Side,
            /// SILT rao for a buy, alpha rao for a sell.
            amount: u64,
            price: Price,
        },
        /// An offer's amount or price was changed. Matching follows, as for a new offer.
        OfferUpdated {
            offer_id: u64,
            owner: T::AccountId,
            /// The new amount (SILT rao for a buy, alpha rao for a sell).
            amount: u64,
            price: Price,
        },
        /// A trade at the maker's price. `alpha` moved from the seller to the buyer and
        /// `silt` from the buyer to the seller.
        Trade {
            netuid: NetUid,
            price: Price,
            alpha: AlphaBalance,
            silt: TaoBalance,
            maker_offer_id: u64,
            maker: T::AccountId,
            taker_offer_id: u64,
            taker: T::AccountId,
            /// The taker's side: `Buy` means the taker bought alpha.
            taker_side: Side,
            /// The hotkey the bought alpha was staked to, or `None` if it was credited free.
            staked_to: Option<T::AccountId>,
        },
        /// An incoming (or updated) offer was partly filled. `filled` and `remaining` are in
        /// the offer's own unit (SILT rao for a buy, alpha rao for a sell).
        OfferPartiallyFilled {
            offer_id: u64,
            owner: T::AccountId,
            netuid: NetUid,
            side: Side,
            filled: u64,
            remaining: u64,
            /// Whether the remainder rests on the book or was refunded.
            remainder: Remainder,
            /// Whether matching stopped at `MaxCrossingsPerCall`.
            crossing_limit_reached: bool,
        },
        /// An offer left the book (or never rested). Its escrow left over (`refunded`, in the
        /// offer's unit) and its deposit were returned.
        OfferClosed {
            offer_id: u64,
            owner: T::AccountId,
            netuid: NetUid,
            side: Side,
            reason: CloseReason,
            refunded: u64,
        },
        /// An incoming offer reached a resting offer of the same owner. The resting offer
        /// was cancelled (see `OfferClosed` with `CloseReason::SelfTrade`) and matching went
        /// on, so no self-trade happened.
        SelfTradePrevented {
            taker_offer: u64,
            cancelled_offer: u64,
        },
        /// A transaction fee was raised by selling `who`'s alpha into resting bids (a fee
        /// sale, see `FeeMarket`). Each bid it filled also has a `Trade` event with
        /// `taker_offer_id` [`FEE_SALE_OFFER_ID`].
        FeePaidWithAlpha {
            who: T::AccountId,
            netuid: NetUid,
            alpha_sold: AlphaBalance,
            silt_received: TaoBalance,
        },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// The subnet does not exist or its alpha is not tradable yet.
        SubnetNotTradable,
        /// Both parts of a price must be non-zero.
        InvalidPrice,
        /// The amount is below `MinOfferAmount`, or cannot trade even one rao on the other
        /// side at its price.
        AmountTooLow,
        /// The account already has `MaxOffersPerAccount` open offers.
        TooManyOffers,
        /// No such offer.
        OfferNotFound,
        /// Only the offer's owner may change it.
        NotOfferOwner,
        /// `stake_to` is only for buy offers and `from_hotkey` only for sell offers.
        ArgumentNotForSide,
        /// A fee sale could not raise the SILT it needed from the bids it may use.
        FeeNotCovered,
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Place an offer on `netuid`'s market.
        ///
        /// - `side`: `Buy` spends SILT for alpha; `Sell` sells alpha for SILT.
        /// - `amount`: SILT rao to spend (buy) or alpha rao to sell (sell). Escrowed now.
        /// - `price`: limit price, SILT rao per alpha rao.
        /// - `stake_to` (buy only): stake the bought alpha to this hotkey. Without it the
        ///   alpha goes to the account's auto-stake hotkey for the subnet, else it is free.
        /// - `from_hotkey` (sell only): unstake `amount` from this hotkey into the offer.
        ///   Without it the alpha comes from free alpha.
        /// - `on_limit`: what to do with the remainder if the call reaches
        ///   `MaxCrossingsPerCall` crossings (see [`OnLimit`]).
        ///
        /// The offer first takes the best crossing offers on the other side at their prices.
        /// What is left rests on the book, unless it is too small to trade or `on_limit`
        /// says otherwise, in which case it is refunded.
        #[pallet::call_index(0)]
        #[pallet::weight(T::WeightInfo::place_offer(T::MaxCrossingsPerCall::get()))]
        #[allow(clippy::too_many_arguments)]
        pub fn place_offer(
            origin: OriginFor<T>,
            netuid: NetUid,
            side: Side,
            amount: u64,
            price: Price,
            stake_to: Option<T::AccountId>,
            from_hotkey: Option<T::AccountId>,
            on_limit: OnLimit,
        ) -> DispatchResultWithPostInfo {
            let who = ensure_signed(origin)?;
            let crossings = Self::do_place_offer(
                &who,
                netuid,
                side,
                amount,
                price,
                stake_to,
                from_hotkey,
                on_limit,
            )?;
            Ok(Some(T::WeightInfo::place_offer(crossings)).into())
        }

        /// Change an open offer's amount and price (Stellar's manage-offer).
        ///
        /// `new_amount` 0 cancels the offer. Otherwise the escrow is topped up or partly
        /// refunded to `new_amount`, and the offer is matched again at `new_price` as if it
        /// were new (with `OnLimit::Rest`). A higher amount or a new price loses the offer's
        /// time priority; a lower amount at the same price keeps it.
        #[pallet::call_index(1)]
        #[pallet::weight(T::WeightInfo::update_offer(T::MaxCrossingsPerCall::get()))]
        pub fn update_offer(
            origin: OriginFor<T>,
            offer_id: u64,
            new_amount: u64,
            new_price: Price,
        ) -> DispatchResultWithPostInfo {
            let who = ensure_signed(origin)?;
            let crossings = Self::do_update_offer(&who, offer_id, new_amount, new_price)?;
            Ok(Some(T::WeightInfo::update_offer(crossings)).into())
        }

        /// Cancel an open offer: its escrow and deposit are returned.
        #[pallet::call_index(2)]
        #[pallet::weight(T::WeightInfo::cancel_offer())]
        pub fn cancel_offer(origin: OriginFor<T>, offer_id: u64) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let offer = Offers::<T>::get(offer_id).ok_or(Error::<T>::OfferNotFound)?;
            ensure!(offer.owner == who, Error::<T>::NotOfferOwner);
            Self::unlist(&offer);
            Self::close(&offer, CloseReason::Cancelled)
        }
    }
}

/// The `taker_offer_id` of the `Trade` events of a fee sale: the taker has no offer.
pub const FEE_SALE_OFFER_ID: u64 = u64::MAX;

/// One trade's quantities: `alpha` moves seller to buyer, `silt` buyer to seller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fill {
    pub alpha: u64,
    pub silt: u64,
}

fn mul_div_floor(a: u64, b: u32, c: u32) -> u128 {
    u128::from(a)
        .saturating_mul(u128::from(b))
        .checked_div(u128::from(c))
        .unwrap_or_default()
}

fn mul_div_ceil(a: u64, b: u32, c: u32) -> u128 {
    let num = u128::from(a).saturating_mul(u128::from(b));
    let c = u128::from(c);
    if c == 0 {
        return 0;
    }
    num.saturating_add(c.saturating_sub(1))
        .checked_div(c)
        .unwrap_or_default()
}

fn to_u64(v: u128) -> u64 {
    u64::try_from(v).unwrap_or(u64::MAX)
}

/// The trade between a taker with `taker_amount` left (SILT for a buy, alpha for a sell) and
/// a maker with `maker_amount` left, at the maker's `price`. `None` when the taker's remainder
/// cannot get even one rao at this price.
///
/// The taker receives the floor of what it buys and pays the ceiling of what that costs, so
/// rounding always favours the resting offer and its loss is under one rao of what it pays:
/// - taker buys: `alpha = min(maker, floor(silt_left * d / n))`, `silt = ceil(alpha * n / d)`,
///   then `alpha` is raised to `min(maker, floor(silt * d / n))`, the most that SILT buys.
/// - taker sells: `silt = min(maker, floor(alpha_left * n / d))`, `alpha = ceil(silt * d / n)`,
///   then `silt` is raised to `min(maker, floor(alpha * n / d))`.
pub fn compute_fill(
    taker_side: Side,
    taker_amount: u64,
    maker_amount: u64,
    price: Price,
) -> Option<Fill> {
    if !price.is_valid() || taker_amount == 0 || maker_amount == 0 {
        return None;
    }
    let (n, d) = (price.n, price.d);
    match taker_side {
        Side::Buy => {
            let alpha = maker_amount.min(to_u64(mul_div_floor(taker_amount, d, n)));
            if alpha == 0 {
                return None;
            }
            let silt = to_u64(mul_div_ceil(alpha, n, d));
            let alpha = maker_amount.min(to_u64(mul_div_floor(silt, d, n)));
            Some(Fill { alpha, silt })
        }
        Side::Sell => {
            let silt = maker_amount.min(to_u64(mul_div_floor(taker_amount, n, d)));
            if silt == 0 {
                return None;
            }
            let alpha = to_u64(mul_div_ceil(silt, d, n));
            let silt = maker_amount.min(to_u64(mul_div_floor(alpha, n, d)));
            Some(Fill { alpha, silt })
        }
    }
}

/// Whether an offer of `amount` (SILT for a buy, alpha for a sell) at `price` cannot trade
/// even one rao on the other side at its own price.
pub fn is_dust(side: Side, amount: u64, price: &Price) -> bool {
    match side {
        // floor(amount * d / n) == 0
        Side::Buy => mul_div_floor(amount, price.d, price.n.max(1)) == 0,
        // floor(amount * n / d) == 0
        Side::Sell => mul_div_floor(amount, price.n, price.d.max(1)) == 0,
    }
}

/// Whether a `taker_side` offer at `taker` crosses a resting offer at `maker`.
pub fn crosses(taker_side: Side, taker: &Price, maker: &Price) -> bool {
    let maker_x_taker_d = u64::from(maker.n).saturating_mul(u64::from(taker.d));
    let taker_x_maker_d = u64::from(taker.n).saturating_mul(u64::from(maker.d));
    match taker_side {
        // ask <= bid
        Side::Buy => maker_x_taker_d <= taker_x_maker_d,
        // bid >= ask
        Side::Sell => taker_x_maker_d <= maker_x_taker_d,
    }
}

impl<T: Config> Pallet<T> {
    fn next_sequence() -> Result<u64, DispatchError> {
        NextOfferId::<T>::try_mutate(|next| {
            let id = *next;
            *next = id
                .checked_add(1)
                .ok_or(sp_runtime::ArithmeticError::Overflow)?;
            Ok(id)
        })
    }

    fn validate_terms(
        netuid: NetUid,
        side: Side,
        amount: u64,
        price: &Price,
    ) -> Result<(), DispatchError> {
        ensure!(
            T::AlphaLedger::subnet_tradable(netuid),
            Error::<T>::SubnetNotTradable
        );
        ensure!(price.is_valid(), Error::<T>::InvalidPrice);
        ensure!(
            amount >= T::MinOfferAmount::get() && !is_dust(side, amount, price),
            Error::<T>::AmountTooLow
        );
        Ok(())
    }

    /// Escrow `amount` more of what an offer on `side` sells.
    fn escrow(who: &T::AccountId, netuid: NetUid, side: Side, amount: u64) -> DispatchResult {
        if amount == 0 {
            return Ok(());
        }
        match side {
            Side::Buy => T::Currency::hold(
                &HoldReason::OfferEscrow.into(),
                who,
                TaoBalance::from(amount),
            ),
            Side::Sell => T::AlphaLedger::withdraw_free(who, netuid, AlphaBalance::from(amount)),
        }
    }

    /// Return `amount` of an offer's escrow to its owner.
    fn refund_escrow(
        who: &T::AccountId,
        netuid: NetUid,
        side: Side,
        amount: u64,
    ) -> DispatchResult {
        if amount == 0 {
            return Ok(());
        }
        match side {
            Side::Buy => T::Currency::release(
                &HoldReason::OfferEscrow.into(),
                who,
                TaoBalance::from(amount),
                Precision::Exact,
            )
            .map(|_| ()),
            Side::Sell => T::AlphaLedger::deposit_free(who, netuid, AlphaBalance::from(amount)),
        }
    }

    fn release_deposit(who: &T::AccountId, deposit: TaoBalance) -> DispatchResult {
        if deposit.is_zero() {
            return Ok(());
        }
        T::Currency::release(
            &HoldReason::OfferDeposit.into(),
            who,
            deposit,
            Precision::Exact,
        )
        .map(|_| ())
    }

    /// Put an offer on the book (its `Offers` entry and book key).
    fn list(offer: &Offer<T::AccountId>) {
        Book::<T>::insert(
            (offer.netuid, offer.side),
            book_key(offer.side, &offer.price, offer.seq),
            offer.id,
        );
        Offers::<T>::insert(offer.id, offer);
    }

    /// Take an offer's book key off the book (its `Offers` entry stays).
    fn unlist(offer: &Offer<T::AccountId>) {
        Book::<T>::remove(
            (offer.netuid, offer.side),
            book_key(offer.side, &offer.price, offer.seq),
        );
    }

    /// Close an offer that is off the book: refund what is left of its escrow and its
    /// deposit, drop its storage and emit `OfferClosed`.
    fn close(offer: &Offer<T::AccountId>, reason: CloseReason) -> DispatchResult {
        Self::refund_escrow(&offer.owner, offer.netuid, offer.side, offer.amount)?;
        Self::release_deposit(&offer.owner, offer.deposit)?;
        Offers::<T>::remove(offer.id);
        let now_empty = AccountOffers::<T>::mutate(&offer.owner, |ids| {
            ids.retain(|id| *id != offer.id);
            ids.is_empty()
        });
        if now_empty {
            AccountOffers::<T>::remove(&offer.owner);
        }
        Self::deposit_event(Event::OfferClosed {
            offer_id: offer.id,
            owner: offer.owner.clone(),
            netuid: offer.netuid,
            side: offer.side,
            reason,
            refunded: offer.amount,
        });
        Ok(())
    }

    /// The best resting offer on `(netuid, side)`.
    pub fn best_offer(netuid: NetUid, side: Side) -> Option<Offer<T::AccountId>> {
        Book::<T>::iter_prefix_values((netuid, side))
            .next()
            .and_then(Offers::<T>::get)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn do_place_offer(
        who: &T::AccountId,
        netuid: NetUid,
        side: Side,
        amount: u64,
        price: Price,
        stake_to: Option<T::AccountId>,
        from_hotkey: Option<T::AccountId>,
        on_limit: OnLimit,
    ) -> Result<u32, DispatchError> {
        Self::validate_terms(netuid, side, amount, &price)?;
        match side {
            Side::Buy => ensure!(from_hotkey.is_none(), Error::<T>::ArgumentNotForSide),
            Side::Sell => ensure!(stake_to.is_none(), Error::<T>::ArgumentNotForSide),
        }
        ensure!(
            (AccountOffers::<T>::decode_len(who).unwrap_or_default() as u64)
                < u64::from(T::MaxOffersPerAccount::get()),
            Error::<T>::TooManyOffers
        );

        let deposit = T::OfferDeposit::get();
        if !deposit.is_zero() {
            T::Currency::hold(&HoldReason::OfferDeposit.into(), who, deposit)?;
        }
        if let Some(hotkey) = from_hotkey.as_ref() {
            T::AlphaLedger::unstake_to_free(who, hotkey, netuid, AlphaBalance::from(amount))?;
        }
        Self::escrow(who, netuid, side, amount)?;

        let id = Self::next_sequence()?;
        let mut offer = Offer {
            id,
            owner: who.clone(),
            netuid,
            side,
            amount,
            price,
            stake_to,
            deposit,
            seq: id,
        };
        Self::deposit_event(Event::OfferPlaced {
            offer_id: id,
            owner: who.clone(),
            netuid,
            side,
            amount,
            price,
        });
        Self::match_offer(&mut offer, on_limit, false)
    }

    pub fn do_update_offer(
        who: &T::AccountId,
        offer_id: u64,
        new_amount: u64,
        new_price: Price,
    ) -> Result<u32, DispatchError> {
        let mut offer = Offers::<T>::get(offer_id).ok_or(Error::<T>::OfferNotFound)?;
        ensure!(offer.owner == *who, Error::<T>::NotOfferOwner);
        if new_amount == 0 {
            Self::unlist(&offer);
            Self::close(&offer, CloseReason::Cancelled)?;
            return Ok(0);
        }
        Self::validate_terms(offer.netuid, offer.side, new_amount, &new_price)?;

        Self::unlist(&offer);
        if new_amount > offer.amount {
            Self::escrow(
                who,
                offer.netuid,
                offer.side,
                new_amount.saturating_sub(offer.amount),
            )?;
        } else {
            Self::refund_escrow(
                who,
                offer.netuid,
                offer.side,
                offer.amount.saturating_sub(new_amount),
            )?;
        }
        if new_amount > offer.amount || new_price != offer.price {
            offer.seq = Self::next_sequence()?;
        }
        offer.amount = new_amount;
        offer.price = new_price;
        Self::deposit_event(Event::OfferUpdated {
            offer_id,
            owner: who.clone(),
            amount: new_amount,
            price: new_price,
        });
        Self::match_offer(&mut offer, OnLimit::Rest, true)
    }

    /// Match an incoming offer (already escrowed, off the book) against the other side, then
    /// rest or refund what is left. `listed` says whether the offer already has `Offers` and
    /// `AccountOffers` entries (an update). Returns the number of crossings.
    fn match_offer(
        offer: &mut Offer<T::AccountId>,
        on_limit: OnLimit,
        listed: bool,
    ) -> Result<u32, DispatchError> {
        let start = offer.amount;
        let (crossings, limit_reached) = Self::take(offer)?;
        let filled = start.saturating_sub(offer.amount);
        let remaining = offer.amount;

        let outcome = if remaining == 0 {
            Some(CloseReason::Filled)
        } else if is_dust(offer.side, remaining, &offer.price) {
            Some(CloseReason::Dust)
        } else if limit_reached && (on_limit == OnLimit::Cancel || Self::crosses_book(offer)) {
            Some(CloseReason::CrossingLimit)
        } else {
            None
        };

        match outcome {
            None => {
                if !listed {
                    AccountOffers::<T>::try_mutate(&offer.owner, |ids| ids.try_push(offer.id))
                        .map_err(|_| Error::<T>::TooManyOffers)?;
                }
                Self::list(offer);
            }
            Some(reason) => {
                // A fresh offer has no storage yet; `close` only drops what exists.
                Self::close(offer, reason)?;
            }
        }

        if filled > 0 && remaining > 0 {
            Self::deposit_event(Event::OfferPartiallyFilled {
                offer_id: offer.id,
                owner: offer.owner.clone(),
                netuid: offer.netuid,
                side: offer.side,
                filled,
                remaining,
                remainder: if outcome.is_none() {
                    Remainder::Rested
                } else {
                    Remainder::Refunded
                },
                crossing_limit_reached: limit_reached,
            });
        }
        Ok(crossings)
    }

    /// Whether `offer` crosses the best offer on the other side.
    fn crosses_book(offer: &Offer<T::AccountId>) -> bool {
        Self::best_offer(offer.netuid, offer.side.opposite())
            .is_some_and(|maker| crosses(offer.side, &offer.price, &maker.price))
    }

    /// Take liquidity for `taker` from the best crossing offers, at most
    /// `MaxCrossingsPerCall` of them. Returns the crossings made and whether matching stopped
    /// because the limit was reached (with something left to fill).
    fn take(taker: &mut Offer<T::AccountId>) -> Result<(u32, bool), DispatchError> {
        let max = T::MaxCrossingsPerCall::get();
        let book = (taker.netuid, taker.side.opposite());
        let mut crossings: u32 = 0;
        while taker.amount > 0 {
            if crossings >= max {
                return Ok((crossings, true));
            }
            let Some((key, maker_id)) = Book::<T>::iter_prefix(book).next() else {
                break;
            };
            let Some(mut maker) = Offers::<T>::get(maker_id) else {
                // Defensive: a key without an offer. Drop it; it still counts as work.
                Book::<T>::remove(book, key);
                crossings = crossings.saturating_add(1);
                continue;
            };
            if !crosses(taker.side, &taker.price, &maker.price) {
                break;
            }
            crossings = crossings.saturating_add(1);
            if maker.owner == taker.owner {
                // Self-trade prevention ("expire maker"): cancel the resting offer and go
                // on. It counts as a crossing.
                Book::<T>::remove(book, key);
                Self::close(&maker, CloseReason::SelfTrade)?;
                Self::deposit_event(Event::SelfTradePrevented {
                    taker_offer: taker.id,
                    cancelled_offer: maker.id,
                });
                continue;
            }
            let Some(fill) = compute_fill(taker.side, taker.amount, maker.amount, maker.price)
            else {
                // The taker's remainder is too small for even one rao at the best price; it
                // is no better at worse prices.
                break;
            };
            Self::settle(taker, &mut maker, fill)?;

            if maker.amount == 0 || is_dust(maker.side, maker.amount, &maker.price) {
                Book::<T>::remove(book, key);
                let reason = if maker.amount == 0 {
                    CloseReason::Filled
                } else {
                    CloseReason::Dust
                };
                Self::close(&maker, reason)?;
            } else {
                Offers::<T>::insert(maker.id, &maker);
            }
        }
        Ok((crossings, false))
    }

    /// Execute one trade between `taker` and `maker` at the maker's price.
    fn settle(
        taker: &mut Offer<T::AccountId>,
        maker: &mut Offer<T::AccountId>,
        fill: Fill,
    ) -> DispatchResult {
        let netuid = taker.netuid;
        let (buyer, seller) = match taker.side {
            Side::Buy => (&*taker, &*maker),
            Side::Sell => (&*maker, &*taker),
        };
        // SILT: buyer's escrow to the seller.
        if fill.silt > 0 {
            T::Currency::transfer_on_hold(
                &HoldReason::OfferEscrow.into(),
                &buyer.owner,
                &seller.owner,
                TaoBalance::from(fill.silt),
                Precision::Exact,
                Restriction::Free,
                Fortitude::Polite,
            )?;
        }
        // Alpha: the seller's escrow (already out of the ledger) to the buyer, staked by
        // default.
        let staked_to = T::AlphaLedger::credit_bought(
            &buyer.owner,
            buyer.stake_to.as_ref(),
            netuid,
            AlphaBalance::from(fill.alpha),
        )?;
        let (taker_spent, maker_spent) = match taker.side {
            Side::Buy => (fill.silt, fill.alpha),
            Side::Sell => (fill.alpha, fill.silt),
        };
        taker.amount = taker.amount.saturating_sub(taker_spent);
        maker.amount = maker.amount.saturating_sub(maker_spent);

        Self::record_trade(netuid, maker.price);
        Self::deposit_event(Event::Trade {
            netuid,
            price: maker.price,
            alpha: AlphaBalance::from(fill.alpha),
            silt: TaoBalance::from(fill.silt),
            maker_offer_id: maker.id,
            maker: maker.owner.clone(),
            taker_offer_id: taker.id,
            taker: taker.owner.clone(),
            taker_side: taker.side,
            staked_to,
        });
        Ok(())
    }

    // ----- Read-only views (runtime API) -----

    /// Both sides of `netuid`'s book, aggregated by price, at most `depth` levels per side.
    pub fn book_depth(netuid: NetUid, depth: u32) -> BookDepth {
        BookDepth {
            bids: Self::levels(netuid, Side::Buy, depth),
            asks: Self::levels(netuid, Side::Sell, depth),
        }
    }

    fn levels(netuid: NetUid, side: Side, depth: u32) -> Vec<PriceLevel> {
        let mut levels: Vec<PriceLevel> = Vec::new();
        let mut last_sort: Option<u128> = None;
        for id in Book::<T>::iter_prefix_values((netuid, side)) {
            let Some(offer) = Offers::<T>::get(id) else {
                continue;
            };
            let sort = sort_price(&offer.price);
            if last_sort == Some(sort) {
                if let Some(level) = levels.last_mut() {
                    level.amount = level.amount.saturating_add(offer.amount);
                    level.offers = level.offers.saturating_add(1);
                }
                continue;
            }
            if levels.len() >= depth as usize {
                break;
            }
            last_sort = Some(sort);
            levels.push(PriceLevel {
                price: offer.price,
                amount: offer.amount,
                offers: 1,
            });
        }
        levels
    }

    /// An offer by id.
    pub fn offer(id: u64) -> Option<Offer<T::AccountId>> {
        Offers::<T>::get(id)
    }

    /// Every open offer of `who`.
    pub fn offers_of(who: &T::AccountId) -> Vec<Offer<T::AccountId>> {
        AccountOffers::<T>::get(who)
            .into_iter()
            .filter_map(Offers::<T>::get)
            .collect()
    }

    /// The last trade price on `netuid` (for display; the oracle is [`Self::twap`]).
    pub fn last_price(netuid: NetUid) -> Option<Price> {
        PriceCumulative::<T>::get(netuid).map(|acc| acc.last_price)
    }

    // ----- TWAP -----

    fn now() -> u64 {
        frame_system::Pallet::<T>::block_number().unique_saturated_into()
    }

    /// Record a trade at `price` in the TWAP accumulator. The running sum first catches up
    /// to this block with the previous price, so a trade only counts from the next block
    /// on: the last trade of a block sets the price that the following blocks accumulate.
    fn record_trade(netuid: NetUid, price: Price) {
        let now = Self::now();
        let acc = match PriceCumulative::<T>::get(netuid) {
            None => {
                Self::push_checkpoint(netuid, TwapCheckpoint { block: now, cum: 0 });
                PriceAccumulator {
                    cum: 0,
                    last_block: now,
                    last_price: price,
                }
            }
            Some(mut acc) => {
                if now > acc.last_block {
                    Self::write_checkpoints(netuid, &acc, now);
                    acc.cum = acc.cum_at(now);
                    acc.last_block = now;
                }
                acc.last_price = price;
                acc
            }
        };
        PriceCumulative::<T>::insert(netuid, acc);
    }

    /// Write the checkpoints for the interval boundaries in `(acc.last_block, now]` (only
    /// the last `TwapCheckpointCount` of them; older ones would drop off anyway).
    fn write_checkpoints(netuid: NetUid, acc: &PriceAccumulator, now: u64) {
        let interval = T::TwapCheckpointInterval::get().max(1);
        let count = u64::from(T::TwapCheckpointCount::get());
        let first = (acc.last_block / interval).saturating_add(1);
        let last = now / interval;
        if last < first || count == 0 {
            return;
        }
        let first = first.max(last.saturating_add(1).saturating_sub(count));
        for k in first..=last {
            let block = k.saturating_mul(interval);
            Self::push_checkpoint(
                netuid,
                TwapCheckpoint {
                    block,
                    cum: acc.cum_at(block),
                },
            );
        }
    }

    fn push_checkpoint(netuid: NetUid, checkpoint: TwapCheckpoint) {
        TwapCheckpoints::<T>::mutate(netuid, |ring| {
            if ring.is_full() && !ring.is_empty() {
                ring.remove(0);
            }
            // Cannot fail after the removal above (a zero-capacity ring keeps nothing).
            let _ = ring.try_push(checkpoint);
        });
    }

    /// The time-weighted average of the last trade price on `netuid`, in SILT per alpha,
    /// over the longest window available up to `TwapCheckpointInterval *
    /// TwapCheckpointCount` blocks ending now. 0 before the first trade, and in the block
    /// of the first trade (an empty window).
    pub fn twap(netuid: NetUid) -> U64F64 {
        let zero = U64F64::from_num(0);
        let Some(acc) = PriceCumulative::<T>::get(netuid) else {
            return zero;
        };
        let now = Self::now().max(acc.last_block);
        let window = T::TwapCheckpointInterval::get()
            .saturating_mul(u64::from(T::TwapCheckpointCount::get()));
        let earliest = now.saturating_sub(window);
        let (start_block, start_cum) = if acc.last_block <= earliest {
            // No trade in the window: the last price held throughout.
            (earliest, acc.cum_at(earliest))
        } else {
            TwapCheckpoints::<T>::get(netuid)
                .iter()
                .find(|c| c.block >= earliest && c.block < acc.last_block)
                .map(|c| (c.block, c.cum))
                .unwrap_or((acc.last_block, acc.cum))
        };
        let blocks = now.saturating_sub(start_block);
        if blocks == 0 {
            return zero;
        }
        let avg = acc
            .cum_at(now)
            .wrapping_sub(start_cum)
            .checked_div(u128::from(blocks))
            .unwrap_or_default();
        U64F64::from_bits(avg)
    }
}

impl<T: Config> AlphaPriceOracle for Pallet<T> {
    /// The TWAP ([`Pallet::twap`]). Book quotes are never used: they cost nothing to place.
    fn alpha_price(netuid: NetUid) -> U64F64 {
        Self::twap(netuid)
    }

    /// For display only: consensus code reads `alpha_price`.
    fn last_trade_price(netuid: NetUid) -> Option<Price> {
        Self::last_price(netuid)
    }
}

impl<T: Config> Pallet<T> {
    /// The fee sale behind [`FeeMarket::sell_alpha_for_silt`]: plan the fills (read only),
    /// then move the alpha and SILT. Runs in its own storage layer, so a failure changes
    /// nothing.
    fn do_fee_sale(
        seller: &T::AccountId,
        netuid: NetUid,
        source: AlphaSource<T::AccountId>,
        silt_needed: u64,
        max_crossings: u32,
        price_floor: U64F64,
    ) -> Result<(u64, u64), DispatchError> {
        ensure!(
            T::AlphaLedger::subnet_tradable(netuid),
            Error::<T>::SubnetNotTradable
        );
        let floor = price_floor.to_bits();
        ensure!(silt_needed > 0 && floor > 0, Error::<T>::FeeNotCovered);

        // Plan: the best bids first, own bids skipped (each visit counts toward
        // `max_crossings`), none below the floor.
        let book = (netuid, Side::Buy);
        let mut remaining = silt_needed;
        let mut visited: u32 = 0;
        let mut fills: Vec<(BookKey, Offer<T::AccountId>, Fill)> = Vec::new();
        for (key, maker_id) in Book::<T>::iter_prefix(book) {
            if remaining == 0 || visited >= max_crossings {
                break;
            }
            visited = visited.saturating_add(1);
            let Some(maker) = Offers::<T>::get(maker_id) else {
                continue;
            };
            if sort_price(&maker.price) < floor {
                // Bids are sorted best first: every later bid is lower still.
                break;
            }
            if maker.owner == *seller {
                // Self-trade prevention: the seller's own bids are never used.
                continue;
            }
            // The alpha that raises `want` SILT at the bid's price, rounded up.
            let want = remaining.min(maker.amount);
            let alpha = to_u64(mul_div_ceil(want, maker.price.d, maker.price.n));
            let Some(fill) = compute_fill(Side::Sell, alpha, maker.amount, maker.price) else {
                continue;
            };
            remaining = remaining.saturating_sub(fill.silt);
            fills.push((key, maker, fill));
        }
        ensure!(remaining == 0, Error::<T>::FeeNotCovered);

        let alpha_sold = fills
            .iter()
            .fold(0u64, |total, (_, _, fill)| total.saturating_add(fill.alpha));
        let silt_received = fills
            .iter()
            .fold(0u64, |total, (_, _, fill)| total.saturating_add(fill.silt));

        // Alpha: from the source into the sale (out of the ledger).
        if let AlphaSource::Stake(hotkey) = &source {
            T::AlphaLedger::unstake_to_free(
                seller,
                hotkey,
                netuid,
                AlphaBalance::from(alpha_sold),
            )?;
        }
        T::AlphaLedger::withdraw_free(seller, netuid, AlphaBalance::from(alpha_sold))?;

        for (key, mut maker, fill) in fills {
            // SILT: out of the bid's escrow; credited to the seller in one deposit below
            // (a payer with no SILT may need more than one bid to reach the existential
            // deposit).
            T::Currency::burn_held(
                &HoldReason::OfferEscrow.into(),
                &maker.owner,
                TaoBalance::from(fill.silt),
                Precision::Exact,
                Fortitude::Polite,
            )?;
            let staked_to = T::AlphaLedger::credit_bought(
                &maker.owner,
                maker.stake_to.as_ref(),
                netuid,
                AlphaBalance::from(fill.alpha),
            )?;
            maker.amount = maker.amount.saturating_sub(fill.silt);
            Self::record_trade(netuid, maker.price);
            Self::deposit_event(Event::Trade {
                netuid,
                price: maker.price,
                alpha: AlphaBalance::from(fill.alpha),
                silt: TaoBalance::from(fill.silt),
                maker_offer_id: maker.id,
                maker: maker.owner.clone(),
                taker_offer_id: FEE_SALE_OFFER_ID,
                taker: seller.clone(),
                taker_side: Side::Sell,
                staked_to,
            });
            if maker.amount == 0 || is_dust(maker.side, maker.amount, &maker.price) {
                Book::<T>::remove(book, key);
                let reason = if maker.amount == 0 {
                    CloseReason::Filled
                } else {
                    CloseReason::Dust
                };
                Self::close(&maker, reason)?;
            } else {
                Offers::<T>::insert(maker.id, &maker);
            }
        }
        T::Currency::mint_into(seller, TaoBalance::from(silt_received))?;

        Self::deposit_event(Event::FeePaidWithAlpha {
            who: seller.clone(),
            netuid,
            alpha_sold: AlphaBalance::from(alpha_sold),
            silt_received: TaoBalance::from(silt_received),
        });
        Ok((alpha_sold, silt_received))
    }
}

impl<T: Config> FeeMarket<T::AccountId> for Pallet<T> {
    fn sell_alpha_for_silt(
        seller: &T::AccountId,
        netuid: NetUid,
        source: AlphaSource<T::AccountId>,
        silt_needed: TaoBalance,
        max_crossings: u32,
        price_floor: U64F64,
    ) -> Result<(AlphaBalance, TaoBalance), DispatchError> {
        frame_support::storage::with_storage_layer(|| {
            Self::do_fee_sale(
                seller,
                netuid,
                source,
                silt_needed.to_u64(),
                max_crossings,
                price_floor,
            )
            .map(|(alpha, silt)| (AlphaBalance::from(alpha), TaoBalance::from(silt)))
        })
    }
}
