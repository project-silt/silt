//! Weights for pallet-silt-seats.
//!
//! Hand-set from the ML-DSA-65 cost measured for `authorize_mldsa65`
//! (`pallets/hashed-accounts/src/weights.rs`, about 0.22 ms per verification in wasm),
//! rounded up to 0.3 ms, plus storage access. Replace with benchmarked values later.

use frame_support::weights::{Weight, constants::RocksDbWeight};

/// One ML-DSA-65 verification in wasm, rounded up.
pub const MLDSA_VERIFY: Weight = Weight::from_parts(300_000_000, 4_000);

pub trait WeightInfo {
    fn bond_seat() -> Weight;
    fn check_in() -> Weight;
    fn rotate_seat_key() -> Weight;
    fn note_finality(precommits: u32) -> Weight;
    fn report_equivocation() -> Weight;
    fn emergency_redraw() -> Weight;
}

pub struct SubstrateWeight<T>(core::marker::PhantomData<T>);
impl<T> WeightInfo for SubstrateWeight<T> {
    fn bond_seat() -> Weight {
        MLDSA_VERIFY.saturating_add(RocksDbWeight::get().reads_writes(6, 8))
    }
    fn check_in() -> Weight {
        // + FoundingDeadline take, + the founding queue entry and tail (hand-added, Dec 8).
        MLDSA_VERIFY.saturating_add(RocksDbWeight::get().reads_writes(7, 8))
    }
    fn rotate_seat_key() -> Weight {
        MLDSA_VERIFY.saturating_add(RocksDbWeight::get().reads_writes(6, 5))
    }
    fn note_finality(precommits: u32) -> Weight {
        MLDSA_VERIFY
            .saturating_mul(u64::from(precommits))
            .saturating_add(RocksDbWeight::get().reads_writes(
                10u64.saturating_add(u64::from(precommits).saturating_mul(3)),
                8u64.saturating_add(u64::from(precommits).saturating_mul(2)),
            ))
    }
    fn report_equivocation() -> Weight {
        MLDSA_VERIFY
            .saturating_mul(2)
            .saturating_add(RocksDbWeight::get().reads_writes(12, 12))
    }
    fn emergency_redraw() -> Weight {
        // Scans the eligible array (bounded by the seat count; one read per seat).
        MLDSA_VERIFY.saturating_add(RocksDbWeight::get().reads_writes(2_000, 1_200))
    }
}

impl WeightInfo for () {
    fn bond_seat() -> Weight {
        SubstrateWeight::<()>::bond_seat()
    }
    fn check_in() -> Weight {
        SubstrateWeight::<()>::check_in()
    }
    fn rotate_seat_key() -> Weight {
        SubstrateWeight::<()>::rotate_seat_key()
    }
    fn note_finality(p: u32) -> Weight {
        SubstrateWeight::<()>::note_finality(p)
    }
    fn report_equivocation() -> Weight {
        SubstrateWeight::<()>::report_equivocation()
    }
    fn emergency_redraw() -> Weight {
        SubstrateWeight::<()>::emergency_redraw()
    }
}
