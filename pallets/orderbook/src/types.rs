//! Order-book types: offers, the book key, and the read-only views served by the runtime API.

use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use scale_info::TypeInfo;
use silt_market_interface::{Price, Side};
use sp_std::vec::Vec;
use subtensor_macros::freeze_struct;
use subtensor_runtime_common::{NetUid, TaoBalance};

/// What happens to the unfilled part of an incoming offer when the call reaches
/// `MaxCrossingsPerCall` resting offers. The fills made so far always stand.
#[derive(
    Clone,
    Copy,
    Debug,
    Decode,
    DecodeWithMemTracking,
    Default,
    Encode,
    Eq,
    MaxEncodedLen,
    PartialEq,
    TypeInfo,
)]
pub enum OnLimit {
    /// Put the remainder on the book if it no longer crosses; refund it if it still does.
    #[default]
    Rest,
    /// Refund the remainder.
    Cancel,
}

/// Where the unfilled part of a partly filled offer went.
#[derive(
    Clone,
    Copy,
    Debug,
    Decode,
    DecodeWithMemTracking,
    Encode,
    Eq,
    MaxEncodedLen,
    PartialEq,
    TypeInfo,
)]
pub enum Remainder {
    /// It rests on the book.
    Rested,
    /// It was returned to the owner (escrow and deposit).
    Refunded,
}

/// Why an offer left the book (or never rested on it).
#[derive(
    Clone,
    Copy,
    Debug,
    Decode,
    DecodeWithMemTracking,
    Encode,
    Eq,
    MaxEncodedLen,
    PartialEq,
    TypeInfo,
)]
pub enum CloseReason {
    /// Nothing is left to trade.
    Filled,
    /// The owner cancelled it (`cancel_offer`, or `update_offer` with amount 0).
    Cancelled,
    /// What is left cannot trade even one rao on the other side at its price.
    Dust,
    /// The call hit `MaxCrossingsPerCall` and the remainder was refunded: the offer asked
    /// for `OnLimit::Cancel`, or it still crossed the book.
    CrossingLimit,
    /// An incoming offer of the same owner reached it: self-trade prevention cancels the
    /// resting offer ("expire maker") and matching goes on.
    SelfTrade,
}

/// An offer. `amount` is what is left in escrow: **SILT rao** for a `Buy` (SILT to spend),
/// **alpha rao** for a `Sell` (alpha to sell). `price` is SILT rao per alpha rao.
#[freeze_struct("3af065bf8361b6cd")]
#[derive(Clone, Debug, Decode, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo)]
pub struct Offer<AccountId> {
    /// Offer id, unique for the life of the chain.
    pub id: u64,
    /// The coldkey that placed the offer and receives its proceeds.
    pub owner: AccountId,
    /// The subnet whose alpha is traded against SILT.
    pub netuid: NetUid,
    /// `Buy` spends SILT for alpha; `Sell` sells alpha for SILT.
    pub side: Side,
    /// What is left in escrow (SILT rao for `Buy`, alpha rao for `Sell`).
    pub amount: u64,
    /// Limit price, SILT rao per alpha rao.
    pub price: Price,
    /// Buy offers only: the hotkey the bought alpha is staked to (staked by default).
    pub stake_to: Option<AccountId>,
    /// The refundable deposit held for this offer.
    pub deposit: TaoBalance,
    /// Time priority among offers at the same price: drawn from the offer-id counter when
    /// the offer is placed, and again when `update_offer` raises its amount or changes its
    /// price.
    pub seq: u64,
}

/// The `Book` storage key: the 16-byte big-endian sort price, then the 8-byte big-endian
/// time-priority sequence. With the `Identity` hasher, iterating a side of the book walks
/// it best price first, then oldest first.
pub type BookKey = [u8; 24];

/// `floor(n * 2^64 / d)`. Distinct prices with 32-bit parts never share a sort price, so
/// the book order is exact; crossing checks still use cross-multiplication.
pub fn sort_price(price: &Price) -> u128 {
    let n = u128::from(price.n);
    let d = u128::from(price.d.max(1));
    (n << 64).checked_div(d).unwrap_or_default()
}

/// The `Book` key of an offer on `side` at `price` with sequence `seq`. Bids store the
/// inverted sort price so the best (highest) bid comes first.
pub fn book_key(side: Side, price: &Price, seq: u64) -> BookKey {
    let sp = sort_price(price);
    let sp = match side {
        Side::Sell => sp,
        Side::Buy => u128::MAX.wrapping_sub(sp),
    };
    let mut key = [0u8; 24];
    let (head, tail) = key.split_at_mut(16);
    head.copy_from_slice(&sp.to_be_bytes());
    tail.copy_from_slice(&seq.to_be_bytes());
    key
}

/// One aggregated price level of one side of the book.
#[freeze_struct("4ab5d27441b15bb9")]
#[derive(Clone, Debug, Decode, Encode, Eq, PartialEq, TypeInfo)]
pub struct PriceLevel {
    /// The level's price, SILT rao per alpha rao (as the first offer at this level wrote it).
    pub price: Price,
    /// Summed escrow at this level: SILT rao on the bid side, alpha rao on the ask side.
    pub amount: u64,
    /// Number of offers at this level.
    pub offers: u32,
}

/// Both sides of a market, best level first.
#[freeze_struct("fdfe9f2cba076e4c")]
#[derive(Clone, Debug, Decode, Default, Encode, Eq, PartialEq, TypeInfo)]
pub struct BookDepth {
    /// Buy offers, highest price first. Amounts are SILT rao.
    pub bids: Vec<PriceLevel>,
    /// Sell offers, lowest price first. Amounts are alpha rao.
    pub asks: Vec<PriceLevel>,
}

/// The TWAP accumulator of one market (Uniswap-v2 style). `cum` is the running sum of the
/// last trade price, as a Q64.64 number ([`sort_price`]), times the blocks it held. It wraps
/// on overflow; differences over a window are exact as long as the window's sum fits in
/// `u128`, which it always does (price < 2^96, window < 2^32 blocks).
#[freeze_struct("280413331e2997dc")]
#[derive(Clone, Copy, Debug, Decode, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo)]
pub struct PriceAccumulator {
    /// The running price sum up to `last_block`.
    pub cum: u128,
    /// The block of the last trade (the last update of `cum`).
    pub last_block: u64,
    /// The last trade price, held constant until the next trade.
    pub last_price: Price,
}

impl PriceAccumulator {
    /// The running sum at `block` (not before `last_block`): the last price holds from
    /// `last_block` on.
    pub fn cum_at(&self, block: u64) -> u128 {
        let blocks = u128::from(block.saturating_sub(self.last_block));
        self.cum
            .wrapping_add(sort_price(&self.last_price).wrapping_mul(blocks))
    }
}

/// One TWAP checkpoint: the accumulator's running sum at `block`.
#[freeze_struct("110fc0c7a9e43143")]
#[derive(Clone, Copy, Debug, Decode, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo)]
pub struct TwapCheckpoint {
    pub block: u64,
    pub cum: u128,
}
