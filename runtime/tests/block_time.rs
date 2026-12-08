//! Silt phase 2C (C6): 3-second blocks.
//!
//! Durations that upstream wrote in 12-second blocks keep their wall-clock length, and the
//! block compute limit is the Silt runtime's `BLOCK_LIMIT` (2.5 s, 75% for normal
//! transactions). The proof size stays unlimited (see PHASE2.md deviation 31). Values are the production ones (no `fast-runtime`).
#![cfg(not(feature = "fast-runtime"))]
#![allow(clippy::arithmetic_side_effects, clippy::unwrap_used)]

use frame_support::dispatch::{DispatchClass, GetDispatchInfo};
use frame_support::weights::constants::{WEIGHT_REF_TIME_PER_MILLIS, WEIGHT_REF_TIME_PER_SECOND};
use node_subtensor_runtime::{
    BlockWeights, INITIAL_CHILDKEY_TAKE_RATELIMIT, INITIAL_SUBNET_TEMPO,
    InitialColdkeySwapAnnouncementDelay, InitialColdkeySwapReannouncementDelay,
    OrderBookMaxCrossingsPerCall, OrderBookTwapCheckpointInterval, Runtime, RuntimeCall,
    SubtensorInitialTxDelegateTakeRateLimit,
};
use pallet_silt_orderbook::OnLimit;
use silt_market_interface::{Price, Side};
use subtensor_runtime_common::NetUid;
use subtensor_runtime_common::time::{DAYS, HOURS, MILLISECS_PER_BLOCK, MINUTES, SLOT_DURATION};

const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const DAY_MS: u64 = 24 * HOUR_MS;

fn wall_clock_ms(blocks: u64) -> u64 {
    blocks * MILLISECS_PER_BLOCK
}

#[test]
fn blocks_are_three_seconds() {
    assert_eq!(MILLISECS_PER_BLOCK, 3_000);
    assert_eq!(SLOT_DURATION, 3_000);
    assert_eq!(MINUTES, 20);
    assert_eq!(HOURS, 1_200);
    assert_eq!(DAYS, 28_800);
}

#[test]
fn rescaled_durations_keep_their_wall_clock_length() {
    // Tempo: 72 minutes (was 360 blocks at 12 s).
    assert_eq!(INITIAL_SUBNET_TEMPO, 1_440);
    assert_eq!(wall_clock_ms(INITIAL_SUBNET_TEMPO.into()), 72 * MINUTE_MS);
    assert_eq!(pallet_subtensor::MIN_TEMPO, 1_440);
    // Coldkey swap: 5 days to announce, 1 day to re-announce.
    let delay: u32 = InitialColdkeySwapAnnouncementDelay::get();
    assert_eq!(wall_clock_ms(delay.into()), 5 * DAY_MS);
    let redelay: u32 = InitialColdkeySwapReannouncementDelay::get();
    assert_eq!(wall_clock_ms(redelay.into()), DAY_MS);
    // Take rate limits: 30 days.
    assert_eq!(
        wall_clock_ms(SubtensorInitialTxDelegateTakeRateLimit::get()),
        30 * DAY_MS
    );
    assert_eq!(wall_clock_ms(INITIAL_CHILDKEY_TAKE_RATELIMIT), 30 * DAY_MS);
    // TWAP checkpoints: one an hour, 1_200 blocks.
    assert_eq!(OrderBookTwapCheckpointInterval::get(), 1_200);
    assert_eq!(
        wall_clock_ms(OrderBookTwapCheckpointInterval::get()),
        HOUR_MS
    );
    // A gamma spend cap refills in a day; voting power has a 14-day grace period.
    assert_eq!(wall_clock_ms(pallet_subtensor::GAMMA_REFILL_BLOCKS), DAY_MS);
    assert_eq!(
        wall_clock_ms(
            pallet_subtensor::utils::voting_power::VOTING_POWER_DISABLE_GRACE_PERIOD_BLOCKS
        ),
        14 * DAY_MS
    );
}

#[test]
fn silt_halving_constants_are_not_rescaled() {
    use pallet_subtensor::coinbase::halving::{DECAY_BLOCKS, ERA, INITIAL_SUBSIDY};
    assert_eq!(INITIAL_SUBSIDY, 250_000_000);
    assert_eq!(ERA, 42_000_000);
    assert_eq!(DECAY_BLOCKS, 9_600);
}

#[test]
fn block_weight_limits_are_silts() {
    let weights = BlockWeights::get();
    assert_eq!(
        weights.max_block.ref_time(),
        2_500 * WEIGHT_REF_TIME_PER_MILLIS
    );
    assert!(weights.max_block.ref_time() < 3 * WEIGHT_REF_TIME_PER_SECOND);
    assert_eq!(weights.max_block.proof_size(), u64::MAX);
    let normal = weights.get(DispatchClass::Normal);
    assert_eq!(
        normal.max_total.unwrap().ref_time(),
        2_500 * WEIGHT_REF_TIME_PER_MILLIS * 3 / 4
    );
}

#[test]
fn the_order_book_worst_case_fits_a_normal_transaction() {
    assert_eq!(OrderBookMaxCrossingsPerCall::get(), 32);
    let max_extrinsic = BlockWeights::get()
        .get(DispatchClass::Normal)
        .max_extrinsic
        .unwrap();
    let place = RuntimeCall::OrderBook(pallet_silt_orderbook::Call::place_offer {
        netuid: NetUid::from(1),
        side: Side::Buy,
        amount: 1,
        price: Price { n: 1, d: 1 },
        stake_to: None,
        from_hotkey: None,
        on_limit: OnLimit::Rest,
    });
    let update = RuntimeCall::OrderBook(pallet_silt_orderbook::Call::update_offer {
        offer_id: 0,
        new_amount: 1,
        new_price: Price { n: 1, d: 1 },
    });
    for call in [place, update] {
        let weight = call.get_dispatch_info().total_weight();
        assert!(
            weight.all_lte(max_extrinsic),
            "{weight:?} does not fit {max_extrinsic:?}"
        );
    }
    let _ = core::marker::PhantomData::<Runtime>;
}
