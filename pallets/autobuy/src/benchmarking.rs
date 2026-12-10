//! Benchmarks for the auto-buy pallet. A slice's market work is the order book's own
//! `place_offer` benchmark (the runtime's `SliceWeight`); this measures the rest.

#![cfg(feature = "runtime-benchmarks")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use super::*;
use frame_benchmarking::v2::*;
use frame_system::RawOrigin;
use sp_runtime::traits::Get;

fn plan(len: u32) -> Vec<(NetUid, Percent)> {
    (0..len).map(|i| (NetUid::from(i as u16 + 1), Percent::from_percent(10))).collect()
}

#[benchmarks]
mod benches {
    use super::*;

    #[benchmark]
    fn set_plan() {
        let who: T::AccountId = whitelisted_caller();
        let p = plan(MAX_PLAN);
        #[extrinsic_call]
        _(RawOrigin::Signed(who.clone()), p);
        assert!(Plans::<T>::contains_key(&who));
    }

    /// One payout's diversion with the longest plan.
    #[benchmark]
    fn divert() {
        let who: T::AccountId = whitelisted_caller();
        Pallet::<T>::set_plan(RawOrigin::Signed(who.clone()).into(), plan(MAX_PLAN)).unwrap();
        let out;
        #[block]
        {
            out = Pallet::<T>::divert(&who, TaoBalance::from(1_000_000_000u64));
        }
        assert!(out.is_some());
    }

    /// One settlement block of a finished round: `n` contributors paid.
    #[benchmark]
    fn settle(n: Linear<1, { T::MaxSettlementsPerBlock::get() }>) {
        let netuid = NetUid::from(1u16);
        let pot = Pallet::<T>::pot();
        for i in 0..n {
            let who: T::AccountId = account("contributor", i, 0);
            Pending::<T>::insert((netuid, 0u8, &who), 1_000u64);
        }
        let budget = 1_000u64 * u64::from(n);
        let bought = 2_000u64 * u64::from(n);
        T::AlphaLedger::deposit_free(&pot, netuid, AlphaBalance::from(bought)).unwrap();
        Collecting::<T>::insert(netuid, 1u8);
        let round = Round { budget, spent: budget / 2, bought, last: 0, end: 0, settling: true, bucket: 0 };
        Rounds::<T>::insert(netuid, round);
        #[block]
        {
            Pallet::<T>::settle(netuid, round);
        }
        assert_eq!(Pending::<T>::iter_prefix((netuid, 0u8)).count(), 0);
    }

    /// Opening one subnet's round at a period start.
    #[benchmark]
    fn open_round() {
        let netuid = NetUid::from(1u16);
        PendingTotal::<T>::insert(netuid, 0u8, 1_000_000u64);
        OpenCursor::<T>::put(Some(BoundedVec::<u8, ConstU32<128>>::default()));
        let mut budget = 1u32;
        #[block]
        {
            Pallet::<T>::open_rounds(1, &mut budget);
        }
        assert!(Rounds::<T>::contains_key(netuid));
    }

    impl_benchmark_test_suite!(Pallet, crate::mock::new_test_ext(), crate::mock::Test);
}
