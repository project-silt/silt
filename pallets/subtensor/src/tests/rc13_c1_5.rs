//! rc13 (C1-5): calls that walk the staking hotkeys declare the walk.
//! Each test failed on rc12 (a420d3731) before its fix.
#![allow(clippy::indexing_slicing)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::arithmetic_side_effects)]
use super::mock::*;
use crate::*;
use sp_core::U256;
use subtensor_runtime_common::NetUid;

// C1-5: lock_stake, recycle_alpha and burn_alpha walk the coldkey's staking hotkeys (lock
// availability), so their declared weight includes the walk's bound.
#[test]
fn c1_5_stake_exit_calls_declare_the_staking_hotkeys_walk() {
    use frame_support::dispatch::GetDispatchInfo;
    use crate::weights::WeightInfo as _;
    new_test_ext(1).execute_with(|| {
        let (hotkey, netuid, amount) = (U256::from(2), NetUid::from(1), AlphaBalance::from(1u64));
        let walk = SubtensorModule::staking_hotkeys_walk_bound();
        type W = <Test as Config>::WeightInfo;
        for (call, base) in [
            (
                crate::Call::<Test>::lock_stake { hotkey, netuid, amount },
                W::lock_stake(),
            ),
            (
                crate::Call::<Test>::recycle_alpha { hotkey, amount, netuid },
                W::recycle_alpha(),
            ),
            (
                crate::Call::<Test>::burn_alpha { hotkey, amount, netuid },
                W::burn_alpha(),
            ),
        ] {
            let declared = call.get_dispatch_info().call_weight;
            assert!(declared.ref_time() >= base.saturating_add(walk).ref_time(), "{call:?}");
        }
    });
}
