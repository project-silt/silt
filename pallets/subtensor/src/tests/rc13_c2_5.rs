//! rc13 (C2-5 / C1-4): a hotkey swap moves at most 1,024 positions, lockers and
//! auto-stake coldkeys under its fixed weight.
//! Each test failed on rc12 (a420d3731) before its fix.
#![allow(clippy::indexing_slicing)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::arithmetic_side_effects)]
use super::mock::*;
use crate::*;
use frame_support::assert_ok;
use sp_core::{Get, U256};
use subtensor_runtime_common::NetUid;

/// A subnet with `old_hotkey` registered by `coldkey`, funded for one hotkey swap.
fn swap_setup(netuid: NetUid, coldkey: U256, old_hotkey: U256) {
    add_network(netuid, 13, 0);
    register_ok_neuron(netuid, old_hotkey, coldkey, 0);
    add_balance_to_coldkey_account(
        &coldkey,
        SubtensorModule::get_key_swap_cost() + ExistentialDeposit::get(),
    );
}

fn swap(coldkey: U256, old_hotkey: U256, new_hotkey: U256, netuid: Option<NetUid>) -> bool {
    SubtensorModule::do_swap_hotkey(
        RuntimeOrigin::signed(coldkey),
        &old_hotkey,
        &new_hotkey,
        netuid,
        false,
    )
    .is_ok()
}

// C2-5 / C1-4: a hotkey swap moves every stake position of the old hotkey under one fixed
// weight (benchmarked at 1,273 positions). Anyone can add positions to any hotkey, so a
// swap above 1,024 positions is refused before any work.
#[test]
fn c2_5_hotkey_swap_refuses_too_many_positions() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (coldkey, old_hotkey, new_hotkey) = (U256::from(1), U256::from(2), U256::from(3));
        swap_setup(netuid, coldkey, old_hotkey);
        for i in 0..1_025u64 {
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &old_hotkey,
                &U256::from(100_000 + i),
                netuid,
                1_000u64.into(),
            );
        }
        assert!(!swap(coldkey, old_hotkey, new_hotkey, None));
        assert!(!swap(coldkey, old_hotkey, new_hotkey, Some(netuid)));
        assert_eq!(SubtensorModule::get_owning_coldkey_for_hotkey(&new_hotkey), DefaultAccount::<Test>::get());
    });
}

// C2-5 / C1-4: the same limit counts the lockers of the old hotkey (anyone can lock to it).
#[test]
fn c2_5_hotkey_swap_refuses_too_many_lockers() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (coldkey, old_hotkey, new_hotkey) = (U256::from(1), U256::from(2), U256::from(3));
        swap_setup(netuid, coldkey, old_hotkey);
        HotkeyLock::<Test>::insert(
            netuid,
            old_hotkey,
            crate::staking::lock::LockState {
                locked_mass: 1_000_000u64.into(),
                conviction: substrate_fixed::types::U64F64::from_num(0),
                last_update: 0,
            },
        );
        for i in 0..1_025u64 {
            LockingColdkeys::<Test>::insert((netuid, old_hotkey, U256::from(100_000 + i)), ());
        }
        assert!(!swap(coldkey, old_hotkey, new_hotkey, None));
        assert!(!swap(coldkey, old_hotkey, new_hotkey, Some(netuid)));
    });
}

// C2-5 / C1-4 / C2-7: the same limit counts the coldkeys auto-staking to the old hotkey.
#[test]
fn c2_5_hotkey_swap_refuses_too_many_auto_stakers() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (coldkey, old_hotkey, new_hotkey) = (U256::from(1), U256::from(2), U256::from(3));
        swap_setup(netuid, coldkey, old_hotkey);
        let stakers: Vec<U256> = (0..1_025u64).map(|i| U256::from(100_000 + i)).collect();
        AutoStakeDestinationColdkeys::<Test>::insert(old_hotkey, netuid, stakers);
        assert!(!swap(coldkey, old_hotkey, new_hotkey, None));
        assert!(!swap(coldkey, old_hotkey, new_hotkey, Some(netuid)));
    });
}

// C2-5: with keep_stake the positions stay on the old hotkey and are not counted, so a
// hotkey above the limit can still be swapped that way.
#[test]
fn c2_5_hotkey_swap_keep_stake_works_above_the_limit() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (coldkey, old_hotkey, new_hotkey) = (U256::from(1), U256::from(2), U256::from(3));
        swap_setup(netuid, coldkey, old_hotkey);
        for i in 0..1_025u64 {
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &old_hotkey,
                &U256::from(100_000 + i),
                netuid,
                1_000u64.into(),
            );
        }
        assert!(!swap(coldkey, old_hotkey, new_hotkey, None));
        assert_ok!(SubtensorModule::do_swap_hotkey(
            RuntimeOrigin::signed(coldkey),
            &old_hotkey,
            &new_hotkey,
            None,
            true,
        ));
        assert_eq!(SubtensorModule::get_owning_coldkey_for_hotkey(&new_hotkey), coldkey);
    });
}

// C2-7: a swap merges the old hotkey's auto-stake list into the new hotkey's. It is refused,
// before any write, if the merged list would pass 128.
#[test]
fn c2_7_hotkey_swap_refuses_auto_stake_merge_above_cap() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (coldkey, old_hotkey, new_hotkey) = (U256::from(1), U256::from(2), U256::from(3));
        swap_setup(netuid, coldkey, old_hotkey);
        assert_ok!(SubtensorModule::create_account_if_non_existent(&coldkey, &new_hotkey));
        let old_list: Vec<U256> = (0..30u64).map(|i| U256::from(100_000 + i)).collect();
        let new_list: Vec<U256> = (0..100u64).map(|i| U256::from(200_000 + i)).collect();
        for ck in &old_list {
            AutoStakeDestination::<Test>::insert(ck, netuid, old_hotkey);
        }
        AutoStakeDestinationColdkeys::<Test>::insert(old_hotkey, netuid, old_list.clone());
        AutoStakeDestinationColdkeys::<Test>::insert(new_hotkey, netuid, new_list.clone());
        assert!(!swap(coldkey, old_hotkey, new_hotkey, Some(netuid)));
        assert!(!swap(coldkey, old_hotkey, new_hotkey, None));
        assert_eq!(AutoStakeDestinationColdkeys::<Test>::get(old_hotkey, netuid), old_list);
        assert_eq!(AutoStakeDestinationColdkeys::<Test>::get(new_hotkey, netuid), new_list);
        // At the cap exactly, the swap goes through.
        AutoStakeDestinationColdkeys::<Test>::insert(
            new_hotkey,
            netuid,
            new_list[..98].to_vec(),
        );
        assert!(swap(coldkey, old_hotkey, new_hotkey, Some(netuid)));
    });
}

// C2-5: below the limit the swap still works.
#[test]
fn c2_5_hotkey_swap_below_limit_still_works() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (coldkey, old_hotkey, new_hotkey) = (U256::from(1), U256::from(2), U256::from(3));
        swap_setup(netuid, coldkey, old_hotkey);
        for i in 0..1_000u64 {
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &old_hotkey,
                &U256::from(100_000 + i),
                netuid,
                1_000u64.into(),
            );
        }
        assert!(swap(coldkey, old_hotkey, new_hotkey, None));
        assert_eq!(SubtensorModule::get_owning_coldkey_for_hotkey(&new_hotkey), coldkey);
    });
}

// C2-5: a hotkey with 100,000 stake positions is swapped.
#[test]
#[ignore = "load timing, run by hand"]
fn rc13_load_swap_100k_positions() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (coldkey, old_hotkey, new_hotkey) = (U256::from(1), U256::from(2), U256::from(3));
        swap_setup(netuid, coldkey, old_hotkey);
        for i in 0..100_000u64 {
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &old_hotkey,
                &U256::from(1_000_000 + i),
                netuid,
                1_000u64.into(),
            );
        }
        let t = std::time::Instant::now();
        let ok = swap(coldkey, old_hotkey, new_hotkey, None);
        println!("C2-5 100k positions: swap ok={ok} in {:?}", t.elapsed());
    });
}
