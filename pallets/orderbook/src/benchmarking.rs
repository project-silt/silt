//! Benchmarks for `pallet_silt_orderbook`. Each one sets up the worst case for its call:
//! every crossing fills a whole maker offer (closing it, refunding its deposit) and the
//! bought alpha is staked to a hotkey.
#![cfg(feature = "runtime-benchmarks")]
#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::unwrap_used
)]

use super::*;
use crate::Pallet as OrderBook;
use frame_benchmarking::v2::*;
use frame_support::traits::fungible::Mutate;
use frame_system::RawOrigin;

const SEED: u32 = 0;

fn market() -> NetUid {
    NetUid::from(1)
}

/// An account with plenty of SILT for escrow, deposits and the existential deposit.
fn funded<T: Config>(name: &'static str, index: u32) -> T::AccountId {
    let who: T::AccountId = account(name, index, SEED);
    T::Currency::set_balance(&who, TaoBalance::from(1_000_000_000_000_000_u64));
    who
}

/// The amount each maker offers: comfortably above the minimum.
fn lot<T: Config>() -> u64 {
    T::MinOfferAmount::get().max(1_000).saturating_mul(10)
}

fn unit_price() -> Price {
    Price { n: 1, d: 1 }
}

/// `count` sell offers of one lot each at price 1, from distinct makers.
fn resting_asks<T: Config>(count: u32) {
    let netuid = market();
    for i in 0..count {
        let maker = funded::<T>("maker", i);
        T::BenchmarkHelper::fund_alpha(&maker, netuid, AlphaBalance::from(lot::<T>()));
        OrderBook::<T>::do_place_offer(
            &maker,
            netuid,
            Side::Sell,
            lot::<T>(),
            unit_price(),
            None,
            None,
            OnLimit::Rest,
        )
        .expect("maker offer rests");
    }
}

fn staking_hotkey<T: Config>(owner: &T::AccountId) -> T::AccountId {
    let hotkey: T::AccountId = account("hotkey", 0, SEED);
    T::BenchmarkHelper::register_hotkey(&hotkey, owner);
    hotkey
}

#[benchmarks]
mod benchmarks {
    use super::*;

    #[benchmark]
    fn place_offer(c: Linear<0, { T::MaxCrossingsPerCall::get() }>) {
        let netuid = market();
        T::BenchmarkHelper::setup_market(netuid);
        resting_asks::<T>(c);
        let caller = funded::<T>("caller", 0);
        let hotkey = staking_hotkey::<T>(&caller);
        let amount = lot::<T>().saturating_mul(u64::from(c.max(1)));

        #[extrinsic_call]
        _(
            RawOrigin::Signed(caller.clone()),
            netuid,
            Side::Buy,
            amount,
            unit_price(),
            Some(hotkey),
            None,
            OnLimit::Rest,
        );

        // Every ask was taken; with no ask the bid rests.
        assert!(OrderBook::<T>::best_offer(netuid, Side::Sell).is_none());
        assert_eq!(AccountOffers::<T>::get(&caller).len(), usize::from(c == 0));
    }

    #[benchmark]
    fn update_offer(c: Linear<0, { T::MaxCrossingsPerCall::get() }>) {
        let netuid = market();
        T::BenchmarkHelper::setup_market(netuid);
        resting_asks::<T>(c);
        let caller = funded::<T>("caller", 0);
        let hotkey = staking_hotkey::<T>(&caller);
        let amount = lot::<T>().saturating_mul(u64::from(c.max(1)));
        // A bid at 1/2 does not cross the asks at 1.
        OrderBook::<T>::do_place_offer(
            &caller,
            netuid,
            Side::Buy,
            amount,
            Price { n: 1, d: 2 },
            Some(hotkey),
            None,
            OnLimit::Rest,
        )
        .expect("bid rests");
        let offer_id = AccountOffers::<T>::get(&caller)
            .first()
            .copied()
            .expect("resting bid");

        #[extrinsic_call]
        _(
            RawOrigin::Signed(caller.clone()),
            offer_id,
            amount,
            unit_price(),
        );

        assert!(OrderBook::<T>::best_offer(netuid, Side::Sell).is_none());
        assert_eq!(Offers::<T>::contains_key(offer_id), c == 0);
    }

    #[benchmark]
    fn cancel_offer() {
        let netuid = market();
        T::BenchmarkHelper::setup_market(netuid);
        let caller = funded::<T>("caller", 0);
        OrderBook::<T>::do_place_offer(
            &caller,
            netuid,
            Side::Buy,
            lot::<T>(),
            unit_price(),
            None,
            None,
            OnLimit::Rest,
        )
        .expect("bid rests");
        let offer_id = AccountOffers::<T>::get(&caller)
            .first()
            .copied()
            .expect("resting bid");

        #[extrinsic_call]
        _(RawOrigin::Signed(caller.clone()), offer_id);

        assert!(!Offers::<T>::contains_key(offer_id));
    }

    impl_benchmark_test_suite!(OrderBook, crate::mock::new_test_ext(), crate::mock::Test);
}
