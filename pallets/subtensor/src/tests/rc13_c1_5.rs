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

// C1-5 (W7): a failed call reports the walk of the signer's actual list, not the 256-hotkey
// bound, so a failure can't hold ~92 ms of block space for a discounted fee.
#[test]
fn c1_5_failed_stake_exit_calls_report_the_small_weight() {
    use crate::weights::WeightInfo as _;
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 13, 0);
        register_ok_neuron(netuid, U256::from(2), U256::from(1), 0);
        let (who, hotkey, amount) = (U256::from(77), U256::from(2), AlphaBalance::from(1_000u64));
        type W = <Test as Config>::WeightInfo;
        let walk = SubtensorModule::staking_hotkeys_walk_actual(&who);
        let db = <Test as frame_system::Config>::DbWeight::get();
        let origin = || RuntimeOrigin::signed(who);
        let lock = SubtensorModule::lock_stake(origin(), hotkey, netuid, amount).unwrap_err();
        // (Recycle and burn cap the amount at the stake, so they fail on a missing subnet.)
        let ghost = NetUid::from(200);
        let recycle = SubtensorModule::recycle_alpha(origin(), hotkey, amount, ghost).unwrap_err();
        let burn = SubtensorModule::burn_alpha(origin(), hotkey, amount, ghost).unwrap_err();
        // lock_stake also counted the hotkey's lockers (none: two key reads).
        assert_eq!(lock.post_info.actual_weight, Some(W::lock_stake() + walk + db.reads(2)));
        assert_eq!(recycle.post_info.actual_weight, Some(W::recycle_alpha() + walk));
        assert_eq!(burn.post_info.actual_weight, Some(W::burn_alpha() + walk));
        let bound = SubtensorModule::staking_hotkeys_walk_bound();
        assert!(walk.ref_time() * 10 < bound.ref_time());
    });
}
