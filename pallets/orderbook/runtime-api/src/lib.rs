//! Runtime API of the Silt order book.
#![cfg_attr(not(feature = "std"), no_std)]

use codec::Codec;
use sp_std::vec::Vec;

pub use pallet_silt_orderbook::{BookDepth, Offer, PriceLevel};
pub use silt_market_interface::{Price, Side};
use subtensor_runtime_common::NetUid;

sp_api::decl_runtime_apis! {
    /// Read-only views of the order book.
    pub trait OrderBookRuntimeApi<AccountId> where AccountId: Codec {
        /// Both sides of `netuid`'s book aggregated by price, at most `depth` levels per side,
        /// best first. Bid amounts are SILT rao, ask amounts alpha rao.
        fn book(netuid: NetUid, depth: u32) -> BookDepth;
        /// An open offer by id.
        fn offer(offer_id: u64) -> Option<Offer<AccountId>>;
        /// Every open offer of `account`.
        fn offers_of(account: AccountId) -> Vec<Offer<AccountId>>;
        /// The price of the last trade on `netuid`, SILT rao per alpha rao.
        fn last_price(netuid: NetUid) -> Option<Price>;
    }
}
