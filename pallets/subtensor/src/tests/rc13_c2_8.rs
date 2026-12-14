//! rc13 (C2-8): a subnet owner may only name its own hotkey as the owner hotkey.
//! Coinbase burns the owner hotkey's miner reward, so naming a miner's hotkey burned it.
//! Tests a and b failed on 057d8500f before the fix.
#![allow(clippy::unwrap_used)]
use super::mock::*;
use crate::*;
use frame_support::{assert_noop, assert_ok};
use sp_core::U256;

#[test]
fn c2_8_owner_cannot_name_a_miners_hotkey() {
    new_test_ext(1).execute_with(|| {
        let owner = U256::from(1);
        let owner_hotkey = U256::from(2);
        let miner_coldkey = U256::from(3);
        let miner_hotkey = U256::from(4);
        let netuid = add_dynamic_network(&owner_hotkey, &owner);
        register_ok_neuron(netuid, miner_hotkey, miner_coldkey, 0);

        assert_noop!(
            SubtensorModule::do_set_sn_owner_hotkey(
                RuntimeOrigin::signed(owner),
                netuid,
                &miner_hotkey
            ),
            Error::<Test>::NonAssociatedColdKey
        );
        assert_eq!(SubnetOwnerHotkey::<Test>::get(netuid), owner_hotkey);
    });
}

#[test]
fn c2_8_owner_cannot_name_an_unowned_hotkey() {
    new_test_ext(1).execute_with(|| {
        let owner = U256::from(1);
        let owner_hotkey = U256::from(2);
        let unowned = U256::from(5);
        let netuid = add_dynamic_network(&owner_hotkey, &owner);
        assert!(!SubtensorModule::hotkey_account_exists(&unowned));

        assert_noop!(
            SubtensorModule::do_set_sn_owner_hotkey(
                RuntimeOrigin::signed(owner),
                netuid,
                &unowned
            ),
            Error::<Test>::NonAssociatedColdKey
        );
    });
}

#[test]
fn c2_8_owner_can_change_to_its_own_hotkey() {
    new_test_ext(1).execute_with(|| {
        let owner = U256::from(1);
        let owner_hotkey = U256::from(2);
        let new_hotkey = U256::from(6);
        let netuid = add_dynamic_network(&owner_hotkey, &owner);
        // A fresh hotkey is linked first, as any owner would do.
        assert_ok!(SubtensorModule::do_try_associate_hotkey(&owner, &new_hotkey));

        assert_ok!(SubtensorModule::do_set_sn_owner_hotkey(
            RuntimeOrigin::signed(owner),
            netuid,
            &new_hotkey
        ));
        assert_eq!(SubnetOwnerHotkey::<Test>::get(netuid), new_hotkey);
    });
}

#[test]
fn c2_8_root_is_unchanged() {
    new_test_ext(1).execute_with(|| {
        let owner = U256::from(1);
        let owner_hotkey = U256::from(2);
        let other = U256::from(7);
        let netuid = add_dynamic_network(&owner_hotkey, &owner);

        assert_ok!(SubtensorModule::do_set_sn_owner_hotkey(
            RuntimeOrigin::root(),
            netuid,
            &other
        ));
        assert_eq!(SubnetOwnerHotkey::<Test>::get(netuid), other);
    });
}
