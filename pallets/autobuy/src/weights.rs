//! Weights for `pallet-silt-autobuy`.
//!
//! Hand-set values, each at or above a benchmark run of `benchmarking.rs` (Dec 10, dev Mac,
//! Docker, `--steps 10 --repeat 5`): set_plan 5 us, 0 reads 1 write; divert (8 subnets)
//! 63 us, 25 reads 16 writes; settle 9 us + 31 us per contributor, 5 + 4n reads, 2 + 3n
//! writes; open_round 13 us, 5 reads 4 writes. Replace with output from the reference
//! machine before mainnet (silt/NPOS.md 8).

#![allow(unused_parens, unused_imports)]

use core::marker::PhantomData;
use frame_support::{traits::Get, weights::Weight};

pub trait WeightInfo {
    fn set_plan() -> Weight;
    fn divert() -> Weight;
    fn settle(n: u32) -> Weight;
    fn open_round() -> Weight;
}

pub struct SubstrateWeight<T>(PhantomData<T>);
impl<T: frame_system::Config> WeightInfo for SubstrateWeight<T> {
    fn set_plan() -> Weight {
        Weight::from_parts(40_000_000, 1_000).saturating_add(T::DbWeight::get().writes(1))
    }
    fn divert() -> Weight {
        // Plan read; per subnet: Collecting read, Pending and PendingTotal read-modify-write.
        Weight::from_parts(70_000_000, 10_000)
            .saturating_add(T::DbWeight::get().reads(1 + 3 * 8))
            .saturating_add(T::DbWeight::get().writes(2 * 8))
    }
    fn settle(n: u32) -> Weight {
        Weight::from_parts(30_000_000, 5_000)
            .saturating_add(Weight::from_parts(80_000_000, 10_000).saturating_mul(u64::from(n)))
            .saturating_add(T::DbWeight::get().reads(2 + 8 * u64::from(n)))
            .saturating_add(T::DbWeight::get().writes(2 + 8 * u64::from(n)))
    }
    fn open_round() -> Weight {
        Weight::from_parts(30_000_000, 3_000).saturating_add(T::DbWeight::get().reads_writes(5, 4))
    }
}

impl WeightInfo for () {
    fn set_plan() -> Weight {
        Weight::from_parts(40_000_000, 1_000)
    }
    fn divert() -> Weight {
        Weight::from_parts(70_000_000, 10_000)
    }
    fn settle(n: u32) -> Weight {
        Weight::from_parts(30_000_000, 5_000).saturating_add(Weight::from_parts(80_000_000, 10_000).saturating_mul(u64::from(n)))
    }
    fn open_round() -> Weight {
        Weight::from_parts(30_000_000, 3_000)
    }
}
