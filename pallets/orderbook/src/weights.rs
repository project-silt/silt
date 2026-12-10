//! Weights for `pallet_silt_orderbook`.
//!
//! Silt: benchmark. These are hand estimates, not benchmark output. The benchmarks in
//! `benchmarking.rs` exercise the worst case of each call (every crossing fills a maker,
//! the bought alpha is staked); replace these numbers with generated ones when the
//! benchmark machine runs them.
//!
//! Each call is declared at its worst case: the base work plus `MaxCrossingsPerCall`
//! crossings. The call returns its actual weight (base plus the crossings it really made),
//! so the unused part is refunded after dispatch.

#![cfg_attr(rustfmt, rustfmt_skip)]
#![allow(unused_parens)]
#![allow(unused_imports)]
#![allow(missing_docs)]

use core::marker::PhantomData;
use frame_support::{traits::Get, weights::{Weight, constants::RocksDbWeight}};

/// Weight functions needed for `pallet_silt_orderbook`.
pub trait WeightInfo {
	/// Place an offer that crosses `c` resting offers.
	fn place_offer(c: u32) -> Weight;
	/// Update an offer, which then crosses `c` resting offers.
	fn update_offer(c: u32) -> Weight;
	/// Cancel a resting offer.
	fn cancel_offer() -> Weight;
}

// Silt: benchmark. Base of `place_offer`: subnet check, offer count, two holds (escrow
// and deposit) or an unstake-to-free plus the alpha withdrawal, id counter, the final
// book insert or refund, and events.
const PLACE_BASE_REF_TIME: u64 = 90_000_000;
const PLACE_BASE_READS: u64 = 24;
const PLACE_BASE_WRITES: u64 = 18;
// Silt: benchmark. Base of `update_offer`: the offer, its book key, escrow adjustment,
// re-keying, and the final book insert or refund.
const UPDATE_BASE_REF_TIME: u64 = 60_000_000;
const UPDATE_BASE_READS: u64 = 12;
const UPDATE_BASE_WRITES: u64 = 10;
// Silt: benchmark. One crossing: read the best key and the maker, move SILT on hold to the
// seller (two accounts and the hold), credit the bought alpha (staking it touches the share
// pool, StakingHotkeys and the auto-stake destination), write or remove the maker (offer,
// book key, account index, refund and deposit release), last trade price, events.
const CROSSING_REF_TIME: u64 = 80_000_000;
const CROSSING_READS: u64 = 22;
const CROSSING_WRITES: u64 = 16;
// Silt: benchmark. `cancel_offer`: offer, book key, account index, two releases, event.
const CANCEL_REF_TIME: u64 = 65_000_000;
const CANCEL_READS: u64 = 8;
const CANCEL_WRITES: u64 = 8;

// Silt: a benchmark run on Dec 10 (dev Mac, Docker, --steps 10 --repeat 5) measured
// place_offer 67 us + 76 us per crossing, update_offer 29 us + 16 us per crossing,
// cancel_offer 62 us; the crossing and cancel ref times were raised above those. Its storage
// counts (place 19 + 5c reads, 14 + 5c writes; cancel 4 and 5) are below the estimates here.
fn estimate(db: frame_support::weights::RuntimeDbWeight, ref_time: u64, reads: u64, writes: u64) -> Weight {
	Weight::from_parts(ref_time, 0)
		.saturating_add(db.reads(reads))
		.saturating_add(db.writes(writes))
		// Silt: benchmark. Proof size: one offer, a book key and an account index per
		// storage item touched is well under 512 bytes.
		.saturating_add(Weight::from_parts(0, reads.saturating_add(writes).saturating_mul(512)))
}

fn crossings(db: frame_support::weights::RuntimeDbWeight, c: u32) -> Weight {
	estimate(db, CROSSING_REF_TIME, CROSSING_READS, CROSSING_WRITES).saturating_mul(u64::from(c))
}

/// Weights for `pallet_silt_orderbook` using the runtime's database weights.
pub struct SubstrateWeight<T>(PhantomData<T>);
impl<T: frame_system::Config> WeightInfo for SubstrateWeight<T> {
	fn place_offer(c: u32) -> Weight {
		let db = T::DbWeight::get();
		estimate(db, PLACE_BASE_REF_TIME, PLACE_BASE_READS, PLACE_BASE_WRITES).saturating_add(crossings(db, c))
	}
	fn update_offer(c: u32) -> Weight {
		let db = T::DbWeight::get();
		estimate(db, UPDATE_BASE_REF_TIME, UPDATE_BASE_READS, UPDATE_BASE_WRITES).saturating_add(crossings(db, c))
	}
	fn cancel_offer() -> Weight {
		estimate(T::DbWeight::get(), CANCEL_REF_TIME, CANCEL_READS, CANCEL_WRITES)
	}
}

// For backwards compatibility and tests.
impl WeightInfo for () {
	fn place_offer(c: u32) -> Weight {
		let db = RocksDbWeight::get();
		estimate(db, PLACE_BASE_REF_TIME, PLACE_BASE_READS, PLACE_BASE_WRITES).saturating_add(crossings(db, c))
	}
	fn update_offer(c: u32) -> Weight {
		let db = RocksDbWeight::get();
		estimate(db, UPDATE_BASE_REF_TIME, UPDATE_BASE_READS, UPDATE_BASE_WRITES).saturating_add(crossings(db, c))
	}
	fn cancel_offer() -> Weight {
		estimate(RocksDbWeight::get(), CANCEL_REF_TIME, CANCEL_READS, CANCEL_WRITES)
	}
}
