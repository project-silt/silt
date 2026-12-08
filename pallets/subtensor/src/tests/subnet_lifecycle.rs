#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use super::mock::*;
use crate::*;
use frame_support::assert_ok;
use sp_core::U256;

#[test]
fn lifecycle_tracks_registration_and_start() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let coldkey = U256::from(10);

        SubtensorModule::init_new_network(netuid, 13);
        assert_eq!(
            SubnetState::<Test>::get(netuid),
            Some(SubnetLifecycleState::Registered)
        );

        SubnetOwner::<Test>::insert(netuid, coldkey);
        System::set_block_number(StartCallDelay::<Test>::get());
        assert_ok!(SubtensorModule::start_call(
            RuntimeOrigin::signed(coldkey),
            netuid
        ));
        assert_eq!(
            SubnetState::<Test>::get(netuid),
            Some(SubnetLifecycleState::Started)
        );

        // Silt: subnets are permanent. There is no dissolution, so `Started` is final.
        assert!(SubtensorModule::if_subnet_exist(netuid));
    });
}

#[test]
fn migration_classifies_and_is_idempotent() {
    new_test_ext(1).execute_with(|| {
        let root = NetUid::ROOT;
        let registered = NetUid::from(1);
        let emission_started = NetUid::from(2);
        let subtoken_started = NetUid::from(3);

        for netuid in [root, registered, emission_started, subtoken_started] {
            NetworksAdded::<Test>::insert(netuid, true);
        }
        FirstEmissionBlockNumber::<Test>::insert(emission_started, 10);
        SubtokenEnabled::<Test>::insert(subtoken_started, true);

        crate::migrations::migrate_subnet_state::migrate_subnet_state::<Test>();

        assert_eq!(
            SubnetState::<Test>::get(root),
            Some(SubnetLifecycleState::Started)
        );
        assert_eq!(
            SubnetState::<Test>::get(registered),
            Some(SubnetLifecycleState::Registered)
        );
        assert_eq!(
            SubnetState::<Test>::get(emission_started),
            Some(SubnetLifecycleState::Started)
        );
        assert_eq!(
            SubnetState::<Test>::get(subtoken_started),
            Some(SubnetLifecycleState::Started)
        );
        assert!(HasMigrationRun::<Test>::get(
            b"backfill_subnet_lifecycle_state_v1".to_vec()
        ));

        let before = SubnetState::<Test>::iter().collect::<Vec<_>>();
        crate::migrations::migrate_subnet_state::migrate_subnet_state::<Test>();
        assert_eq!(SubnetState::<Test>::iter().collect::<Vec<_>>(), before);
    });
}
