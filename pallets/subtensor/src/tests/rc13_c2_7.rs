//! rc13 (C2-7): at most 128 coldkeys auto-stake to a hotkey on a subnet.
//! Each test failed on rc12 (a420d3731) before its fix.
#![allow(clippy::indexing_slicing)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::arithmetic_side_effects)]
use super::mock::*;
use crate::*;
use frame_support::assert_ok;
use sp_core::U256;
use subtensor_runtime_common::NetUid;

// C2-7: any coldkey can add itself to a hotkey's auto-stake list, a single value rewritten
// in full under a fixed weight. A 129th coldkey is refused.
#[test]
fn c2_7_auto_stake_list_is_capped() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let hotkey = U256::from(2);
        add_network(netuid, 13, 0);
        register_ok_neuron(netuid, hotkey, U256::from(1), 0);
        let full: Vec<U256> = (0..128u64).map(|i| U256::from(100_000 + i)).collect();
        AutoStakeDestinationColdkeys::<Test>::insert(hotkey, netuid, full);
        assert!(
            SubtensorModule::set_coldkey_auto_stake_hotkey(
                RuntimeOrigin::signed(U256::from(7)),
                netuid,
                hotkey
            )
            .is_err()
        );
        assert_eq!(AutoStakeDestinationColdkeys::<Test>::get(hotkey, netuid).len(), 128);
        // Below the cap a coldkey still joins.
        AutoStakeDestinationColdkeys::<Test>::mutate(hotkey, netuid, |v| {
            v.pop();
        });
        assert_ok!(SubtensorModule::set_coldkey_auto_stake_hotkey(
            RuntimeOrigin::signed(U256::from(7)),
            netuid,
            hotkey
        ));
    });
}
