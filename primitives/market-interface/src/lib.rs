//! Silt market interface.
//!
//! Shared types and traits between `pallet-subtensor` (which owns alpha balances) and the
//! native order book (which trades alpha against SILT, one market per subnet). Neither crate
//! depends on the other: the runtime wires them together through these traits.
//!
//! "TAO" names (`TaoBalance`) mean SILT; the rename comes in a later phase.
#![cfg_attr(not(feature = "std"), no_std)]

use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use frame_support::pallet_prelude::*;
use scale_info::TypeInfo;
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{AlphaBalance, NetUid};

/// A rational price `n / d`: SILT rao per alpha rao. Both parts are non-zero for a valid price.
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
pub struct Price {
    pub n: u32,
    pub d: u32,
}

impl Price {
    /// A price, or `None` when either part is zero.
    pub fn new(n: u32, d: u32) -> Option<Self> {
        (n != 0 && d != 0).then_some(Self { n, d })
    }

    /// Both parts are non-zero.
    pub fn is_valid(&self) -> bool {
        self.n != 0 && self.d != 0
    }

    /// The price as a fixed-point number (0 for an invalid price).
    pub fn to_fixed(&self) -> U64F64 {
        if self.d == 0 {
            return U64F64::from_num(0);
        }
        U64F64::from_num(self.n)
            .checked_div(U64F64::from_num(self.d))
            .unwrap_or_else(|| U64F64::from_num(0))
    }
}

/// The side of an offer, from the point of view of alpha: a `Buy` offer spends SILT to buy
/// alpha, a `Sell` offer sells alpha for SILT.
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
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    /// The other side of the book.
    pub fn opposite(self) -> Self {
        match self {
            Side::Buy => Side::Sell,
            Side::Sell => Side::Buy,
        }
    }
}

/// Alpha balances, implemented by `pallet-subtensor` for the order book.
///
/// Alpha is held either **free** (per coldkey and subnet) or **staked** (per hotkey, coldkey
/// and subnet). None of these functions mint or burn alpha: alpha taken out of the ledger with
/// [`AlphaLedger::withdraw_free`] stays part of the subnet's outstanding alpha
/// (`SubnetAlphaOut`) while the order book escrows it.
pub trait AlphaLedger<AccountId> {
    /// Free alpha that `coldkey` holds on `netuid`.
    fn free_alpha(coldkey: &AccountId, netuid: NetUid) -> AlphaBalance;

    /// Take `amount` free alpha from `coldkey` (for example into a sell offer's escrow).
    /// Fails without side effects when the balance is too small.
    fn withdraw_free(coldkey: &AccountId, netuid: NetUid, amount: AlphaBalance) -> DispatchResult;

    /// Give `amount` free alpha to `coldkey` (for example an escrow refund or alpha sold to
    /// a buyer that is credited free).
    fn deposit_free(coldkey: &AccountId, netuid: NetUid, amount: AlphaBalance) -> DispatchResult;

    /// Move `amount` of `coldkey`'s stake on `hotkey` to its free alpha, with the same
    /// validation as the `unstake_alpha` call (locks, rate limits, minimum stake).
    fn unstake_to_free(
        coldkey: &AccountId,
        hotkey: &AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> DispatchResult;

    /// Credit `amount` alpha bought on the order book with the staked-by-default rule:
    /// stake to `stake_to` when given and usable; else to the coldkey's `AutoStakeDestination`
    /// for `netuid` when usable; else credit it as free alpha. An unusable hotkey falls
    /// through to the next destination instead of failing. Returns the hotkey that received
    /// the stake, or `None` when the alpha was credited as free alpha.
    fn credit_bought(
        coldkey: &AccountId,
        stake_to: Option<&AccountId>,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> Result<Option<AccountId>, DispatchError>;

    /// Whether alpha on `netuid` can be traded now: the subnet exists (it is not
    /// root) and its subtoken is enabled.
    fn subnet_tradable(netuid: NetUid) -> bool;

    /// rc13 (C1-5): the most weight `unstake_to_free` adds for walking a coldkey's staking
    /// hotkeys (lock availability). Charged up front by a sell offer that unstakes.
    fn unstake_walk_bound() -> Weight {
        Weight::zero()
    }

    /// rc13 (C1-5): the weight of that walk for `coldkey`'s actual list, charged after
    /// dispatch in place of [`Self::unstake_walk_bound`].
    fn unstake_walk_actual(_coldkey: &AccountId) -> Weight {
        Weight::zero()
    }
}

// Silt (Dec 10): the `AlphaPriceOracle` trait is removed. No consensus, emission, reward,
// fee or staking rule reads an alpha price (silt/DESIGN.md); the order book's last trade price
// is display-only and is served by its own runtime API (`OrderBookRuntimeApi::last_price`).

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_new_rejects_zero_parts() {
        assert_eq!(Price::new(0, 1), None);
        assert_eq!(Price::new(1, 0), None);
        assert_eq!(Price::new(3, 2), Some(Price { n: 3, d: 2 }));
    }

    #[test]
    fn price_to_fixed() {
        assert_eq!(Price { n: 3, d: 2 }.to_fixed(), U64F64::from_num(1.5));
        assert_eq!(Price { n: 3, d: 0 }.to_fixed(), U64F64::from_num(0));
    }

    #[test]
    fn side_opposite() {
        assert_eq!(Side::Buy.opposite(), Side::Sell);
        assert_eq!(Side::Sell.opposite(), Side::Buy);
    }
}
