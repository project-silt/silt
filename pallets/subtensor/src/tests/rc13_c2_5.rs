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

/// Fills `hotkey`'s locker list on `netuid` with `n` other coldkeys (index rows only, as a
/// lock would leave them).
fn fill_lockers(netuid: NetUid, hotkey: U256, n: u64) {
    for i in 0..n {
        LockingColdkeys::<Test>::insert((netuid, hotkey, U256::from(200_000 + i)), ());
    }
}

fn lock(coldkey: U256, hotkey: U256, netuid: NetUid) -> sp_runtime::DispatchResult {
    SubtensorModule::lock_stake(RuntimeOrigin::signed(coldkey), hotkey, netuid, 1_000u64.into())
        .map(|_| ())
        .map_err(|e| e.error)
}

// C2-5 (W7 ruling A): at most 512 coldkeys lock to one hotkey on one subnet, through
// lock_stake, move_lock or a locked stake transfer; the hotkey's own coldkey can always lock.
#[test]
fn c2_5_lockers_per_hotkey_are_capped_at_512() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (owner, hotkey) = (U256::from(1), U256::from(2));
        let (other_owner, other_hotkey) = (U256::from(4), U256::from(5));
        add_network(netuid, 13, 0);
        register_ok_neuron(netuid, hotkey, owner, 0);
        register_ok_neuron(netuid, other_hotkey, other_owner, 1);
        let (late, mover, recipient) = (U256::from(900), U256::from(901), U256::from(902));
        for coldkey in [owner, late, mover, U256::from(903)] {
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid, 1_000_000u64.into(),
            );
        }
        // One place left: a new locker takes it.
        fill_lockers(netuid, hotkey, 510);
        assert_ok!(lock(late, hotkey, netuid));
        assert_eq!(
            LockingColdkeys::<Test>::iter_key_prefix((netuid, hotkey)).count(),
            crate::MAX_LOCKERS_PER_HOTKEY as usize - 1
        );
        LockingColdkeys::<Test>::insert((netuid, hotkey, U256::from(299_999)), ());
        // Full: a new coldkey is refused, an existing locker can top up.
        assert_eq!(lock(U256::from(903), hotkey, netuid), Err(Error::<Test>::TooManyLockers.into()));
        assert_ok!(lock(late, hotkey, netuid));
        // The hotkey's own coldkey can always lock.
        assert_ok!(lock(owner, hotkey, netuid));
        // move_lock to a full hotkey is refused.
        assert_ok!(lock(mover, other_hotkey, netuid));
        assert_eq!(
            SubtensorModule::move_lock(RuntimeOrigin::signed(mover), hotkey, netuid)
                .map(|_| ())
                .map_err(|e| sp_runtime::DispatchErrorWithPostInfo::<frame_support::dispatch::PostDispatchInfo>::from(e).error),
            Err(Error::<Test>::TooManyLockers.into())
        );
        // Locked alpha that would make a new locker of a full hotkey is refused.
        SubtensorModule::set_accept_locked_alpha(&recipient, true);
        assert_eq!(
            SubtensorModule::transfer_lock(&owner, &recipient, &hotkey, netuid, 1_000_000u64.into()),
            Err(Error::<Test>::TooManyLockers.into())
        );
    });
}

// C2-5: with lockers capped (512 plus the owner) and auto-stakers capped (128), a
// one-subnet swap with keep_stake always fits under MAX_HOTKEY_SWAP_ITEMS.
#[test]
fn c2_5_one_subnet_keep_stake_swap_fits_full_caps() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (coldkey, old_hotkey, new_hotkey) = (U256::from(1), U256::from(2), U256::from(3));
        swap_setup(netuid, coldkey, old_hotkey);
        fill_lockers(netuid, old_hotkey, u64::from(crate::MAX_LOCKERS_PER_HOTKEY));
        LockingColdkeys::<Test>::insert((netuid, old_hotkey, coldkey), ());
        let stakers: Vec<U256> = (0..crate::MAX_AUTO_STAKE_COLDKEYS)
            .map(|i| U256::from(300_000 + u64::from(i)))
            .collect();
        AutoStakeDestinationColdkeys::<Test>::insert(old_hotkey, netuid, stakers);
        assert_ok!(SubtensorModule::do_swap_hotkey(
            RuntimeOrigin::signed(coldkey),
            &old_hotkey,
            &new_hotkey,
            Some(netuid),
            true,
        ));
    });
}
