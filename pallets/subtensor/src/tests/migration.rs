#![allow(
    unused,
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use super::mock::*;
use crate::migrations::migrate_alpha_v2::retired::{Alpha, TotalHotkeyShares};
use crate::staking::lock::LockState;
use crate::*;
use alloc::collections::BTreeMap;
use approx::{assert_abs_diff_eq, assert_relative_eq};
use codec::{Decode, Encode};
use frame_support::{
    StorageHasher, Twox64Concat, assert_err, assert_ok,
    storage::unhashed::{get, get_raw, put, put_raw},
    storage_alias,
    traits::{Currency, Hooks, StorageInstance, StoredMap, fungible::Inspect},
    weights::Weight,
};
use safe_math::SafeDiv;

#[test]
fn test_restore_staking_hotkeys_is_bounded_and_preserves_live_changes() {
    use crate::migrations::migrate_restore_staking_hotkeys::{
        MIGRATION_NAME, StakingHotkeysRestoreMigration, continue_restore, kickoff,
    };

    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(100);
        let existing = U256::from(200);
        let missing = U256::from(201);
        let fractional = U256::from(202);
        let unrelated = U256::from(204);
        let netuid = NetUid::from(1);
        StakingHotkeys::<Test>::insert(coldkey, vec![existing]);
        for subnet in [netuid, NetUid::from(2)] {
            AlphaV2::<Test>::insert(
                (missing, coldkey, subnet),
                share_pool::SafeFloat::from(7_u64),
            );
        }
        // Keep even stored-zero and retired rows discoverable, matching the
        // fixed removal predicate; zero-valued quotes are not grounds to omit them.
        AlphaV2::<Test>::insert((fractional, coldkey, netuid), share_pool::SafeFloat::zero());
        AlphaSharePoolEpoch::<Test>::insert(fractional, netuid, 1);
        let shares_before: Vec<_> = AlphaV2::<Test>::iter().collect();

        kickoff::<Test>();
        let start = StakingHotkeysRestoreMigration::<Test>::get().unwrap();
        assert_eq!(continue_restore::<Test>(Weight::zero()), Weight::zero());
        assert_eq!(
            StakingHotkeysRestoreMigration::<Test>::get().unwrap(),
            start
        );
        // Enough to peek, but not rewrite a vector: no relationship is skipped.
        let small = <Test as Config>::DbWeight::get().reads_writes(4, 2);
        assert!(continue_restore::<Test>(small).all_lte(small));
        assert_eq!(
            StakingHotkeysRestoreMigration::<Test>::get().unwrap().after,
            None
        );
        kickoff::<Test>();
        assert_eq!(
            StakingHotkeysRestoreMigration::<Test>::get().unwrap().after,
            None
        );

        let limit = <Test as Config>::DbWeight::get().reads_writes(70, 4);
        let mut passes = 0;
        while !HasMigrationRun::<Test>::get(MIGRATION_NAME) {
            assert!(continue_restore::<Test>(limit).all_lte(limit));
            // A normal deposit/index update between batches must survive repair.
            StakingHotkeys::<Test>::mutate(coldkey, |hotkeys| {
                if !hotkeys.contains(&unrelated) {
                    hotkeys.push(unrelated);
                }
            });
            passes += 1;
            assert!(passes < 20);
        }
        assert!(passes > 1);
        let hotkeys = StakingHotkeys::<Test>::get(coldkey);
        for hotkey in [existing, missing, fractional, unrelated] {
            assert_eq!(hotkeys.iter().filter(|key| **key == hotkey).count(), 1);
        }
        assert_eq!(AlphaV2::<Test>::iter().collect::<Vec<_>>(), shares_before);
        let finished = StakingHotkeysRestoreMigration::<Test>::get().unwrap();
        assert_eq!(finished.phase, 2);
        // Silt: basket watermarks no longer restore associations.
        assert_eq!(finished.restored, 2);
        kickoff::<Test>();
        continue_restore::<Test>(Weight::MAX);
        assert_eq!(
            StakingHotkeysRestoreMigration::<Test>::get().unwrap(),
            finished
        );
    });
}

// PROTECTED_REGRESSION: restore staking hotkeys repairs positions at admission cap; changes require explicit human approval.
#[test]
fn test_restore_staking_hotkeys_repairs_positions_at_admission_cap() {
    use crate::migrations::migrate_restore_staking_hotkeys::{
        MIGRATION_NAME, continue_restore, kickoff,
    };

    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(9000);
        let missing = U256::from(9001);
        let full: Vec<_> = (0..MAX_STAKING_HOTKEYS).map(U256::from).collect();
        StakingHotkeys::<Test>::insert(coldkey, full.clone());
        AlphaV2::<Test>::insert(
            (missing, coldkey, NetUid::from(1)),
            share_pool::SafeFloat::from(1_u64),
        );
        kickoff::<Test>();
        continue_restore::<Test>(Weight::MAX);
        let repaired = StakingHotkeys::<Test>::get(coldkey);
        assert_eq!(&repaired[..full.len()], full.as_slice());
        assert_eq!(repaired.last(), Some(&missing));
        assert!(HasMigrationRun::<Test>::get(MIGRATION_NAME));
    });
}

#[test]
fn test_restore_staking_hotkeys_waits_for_destructive_cleanup() {
    use crate::migrations::migrate_restore_staking_hotkeys::kickoff;

    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(100);
        let hotkey = U256::from(200);
        AlphaV2::<Test>::insert(
            (hotkey, coldkey, NetUid::from(1)),
            share_pool::SafeFloat::from(1_u64),
        );
        kickoff::<Test>();
        HasMigrationRun::<Test>::insert(b"migrate_storage_bloat_v3".to_vec(), true);
        SubtensorModule::on_idle(1, Weight::MAX);
        assert!(!StakingHotkeys::<Test>::get(coldkey).contains(&hotkey));
        HasMigrationRun::<Test>::insert(
            crate::migrations::migrate_cleanup_staking_hotkeys::MIGRATION_NAME,
            true,
        );
        SubtensorModule::on_idle(2, Weight::MAX);
        assert!(StakingHotkeys::<Test>::get(coldkey).contains(&hotkey));
    });
}

// PROTECTED_REGRESSION: staking hotkeys retains zero quote that later receives dividends; changes require explicit human approval.
#[test]
fn test_staking_hotkeys_retains_zero_quote_that_later_receives_dividends() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(100);
        let hotkey = U256::from(200);
        let netuid = NetUid::from(1);
        StakingHotkeys::<Test>::insert(coldkey, vec![hotkey]);
        AlphaV2::<Test>::insert(
            (hotkey, coldkey, netuid),
            share_pool::SafeFloat::from(1_u64),
        );
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, share_pool::SafeFloat::from(1_u64));
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid),
            AlphaBalance::ZERO,
        );
        SubtensorModule::maybe_remove_staking_hotkey(&hotkey, &coldkey);
        SubtensorModule::increase_stake_for_hotkey_on_subnet(&hotkey, netuid, 100_u64.into());
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid),
            100_u64.into(),
        );
        assert_eq!(StakingHotkeys::<Test>::get(coldkey), vec![hotkey]);
    });
}

use crate::migrations::migrate_coldkey_swap_scheduled_to_announcements::deprecated as coldkey_swap_deprecated;
use crate::migrations::migrate_storage;
use frame_support::traits::Bounded;
use frame_system::Config;
use pallet_drand::types::RoundNumber;
use pallet_scheduler::ScheduledOf;
use scale_info::prelude::collections::VecDeque;
use sp_core::{H256, U256, crypto::Ss58Codec};
use sp_io::hashing::twox_128;
use sp_runtime::{
    AccountId32, PerU16,
    traits::{Hash, Zero},
};
use sp_std::marker::PhantomData;
use substrate_fixed::types::{I96F32, U64F64};
use substrate_fixed::{traits::ToFixed, types::extra::U2};
use subtensor_runtime_common::{AlphaBalance, NetUid, NetUidStorageIndex, TaoBalance};

#[allow(clippy::arithmetic_side_effects)]
fn close(value: u64, target: u64, eps: u64) {
    assert!(
        (value as i64 - target as i64).abs() < eps as i64,
        "Assertion failed: value = {value}, target = {target}, eps = {eps}"
    )
}







// Leaving in for reference. Will remove later.
// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::migration::test_migrate_rao --exact --show-output --nocapture
// #[test]
// fn test_migrate_rao() {
//     new_test_ext(1).execute_with(|| {
//         // Setup initial state
//         let netuid_0: u16 = 0;
//         let netuid_1: u16 = 1;
//         let netuid_2: u16 = 2;
//         let netuid_3: u16 = 3;
//         let hotkey1 = U256::from(1);
//         let hotkey2 = U256::from(2);
//         let coldkey1 = U256::from(3);
//         let coldkey2 = U256::from(4);
//         let coldkey3 = U256::from(5);
//         let stake_amount: u64 = 1_000_000_000;
//         let lock_amount: u64 = 500;
//         NetworkMinLockCost::<Test>::set(500);

//         // Add networks root and alpha
//         add_network(netuid_0, 1, 0);
//         add_network(netuid_1, 1, 0);
//         add_network(netuid_2, 1, 0);
//         add_network(netuid_3, 1, 0);

//         // Set subnet lock
//         SubnetLocked::<Test>::insert(netuid_1, lock_amount);

//         // Add some initial stake
//         EmissionValues::<Test>::insert(netuid_1, 1_000_000_000);
//         EmissionValues::<Test>::insert(netuid_2, 2_000_000_000);
//         EmissionValues::<Test>::insert(netuid_3, 3_000_000_000);

//         Owner::<Test>::insert(hotkey1, coldkey1);
//         Owner::<Test>::insert(hotkey2, coldkey2);
//         Stake::<Test>::insert(hotkey1, coldkey1, stake_amount);
//         Stake::<Test>::insert(hotkey1, coldkey2, stake_amount);
//         Stake::<Test>::insert(hotkey2, coldkey2, stake_amount);
//         Stake::<Test>::insert(hotkey2, coldkey3, stake_amount);

//         // Verify initial conditions
//         assert_eq!(SubnetTAO::<Test>::get(netuid_0), 0);
//         assert_eq!(SubnetTAO::<Test>::get(netuid_1), 0);
//         assert_eq!(SubnetAlphaOut::<Test>::get(netuid_0), 0);
//         assert_eq!(SubnetAlphaOut::<Test>::get(netuid_1), 0);
//         assert_eq!(SubnetAlphaIn::<Test>::get(netuid_0), 0);
//         assert_eq!(SubnetAlphaIn::<Test>::get(netuid_1), 0);
//         assert_eq!(TotalHotkeyShares::<Test>::get(hotkey1, netuid_0), 0);
//         assert_eq!(TotalHotkeyShares::<Test>::get(hotkey1, netuid_1), 0);
//         assert_eq!(TotalHotkeyAlpha::<Test>::get(hotkey1, netuid_0), 0);
//         assert_eq!(TotalHotkeyAlpha::<Test>::get(hotkey2, netuid_1), 0);

//         // Run migration
//         crate::migrations::migrate_rao::migrate_rao::<Test>();

//         // Verify root subnet (netuid 0) state after migration
//         assert_eq!(SubnetTAO::<Test>::get(netuid_0), 4 * stake_amount); // Root has everything
//         assert_eq!(SubnetTAO::<Test>::get(netuid_1), 1_000_000_000); // Always 1000000000
//         assert_eq!(SubnetAlphaIn::<Test>::get(netuid_0), 1_000_000_000); // Always 1_000_000_000
//         assert_eq!(SubnetAlphaIn::<Test>::get(netuid_1), 1_000_000_000); // Always 1_000_000_000
//         assert_eq!(SubnetAlphaOut::<Test>::get(netuid_0), 4 * stake_amount); // Root has everything.
//         assert_eq!(SubnetAlphaOut::<Test>::get(netuid_1), 0); // No stake outstanding.

//         // Assert share information for hotkey1 on netuid_0
//         assert_eq!(
//             TotalHotkeyShares::<Test>::get(hotkey1, netuid_0),
//             2 * stake_amount
//         ); // Shares
//         // Assert no shares for hotkey1 on netuid_1
//         assert_eq!(TotalHotkeyShares::<Test>::get(hotkey1, netuid_1), 0); // No shares
//         // Assert alpha for hotkey1 on netuid_0
//         assert_eq!(
//             TotalHotkeyAlpha::<Test>::get(hotkey1, netuid_0),
//             2 * stake_amount
//         ); // Alpha
//         // Assert no alpha for hotkey1 on netuid_1
//         assert_eq!(TotalHotkeyAlpha::<Test>::get(hotkey1, netuid_1), 0); // No alpha.
//         // Assert share information for hotkey2 on netuid_0
//         assert_eq!(
//             TotalHotkeyShares::<Test>::get(hotkey2, netuid_0),
//             2 * stake_amount
//         ); // Shares
//         // Assert no shares for hotkey2 on netuid_1
//         assert_eq!(TotalHotkeyShares::<Test>::get(hotkey2, netuid_1), 0); // No shares
//         // Assert alpha for hotkey2 on netuid_0
//         assert_eq!(
//             TotalHotkeyAlpha::<Test>::get(hotkey2, netuid_0),
//             2 * stake_amount
//         ); // Alpha
//         // Assert no alpha for hotkey2 on netuid_1
//         assert_eq!(TotalHotkeyAlpha::<Test>::get(hotkey2, netuid_1), 0); // No alpha.

//         // Assert stake balances for hotkey1 and coldkey1 on netuid_0
//         assert_eq!(
//             SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
//                 &hotkey1, &coldkey1, netuid_0
//             ),
//             stake_amount
//         );
//         // Assert stake balances for hotkey1 and coldkey2 on netuid_0
//         assert_eq!(
//             SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
//                 &hotkey1, &coldkey2, netuid_0
//             ),
//             stake_amount
//         );
//         // Assert stake balances for hotkey2 and coldkey2 on netuid_0
//         assert_eq!(
//             SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
//                 &hotkey2, &coldkey2, netuid_0
//             ),
//             stake_amount
//         );
//         // Assert stake balances for hotkey2 and coldkey3 on netuid_0
//         assert_eq!(
//             SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
//                 &hotkey2, &coldkey3, netuid_0
//             ),
//             stake_amount
//         );
//         // Assert total stake for hotkey1 on netuid_0
//         assert_eq!(
//             SubtensorModule::get_stake_for_hotkey_on_subnet(&hotkey1, netuid_0),
//             2 * stake_amount
//         );
//         // Assert total stake for hotkey2 on netuid_0
//         assert_eq!(
//             SubtensorModule::get_stake_for_hotkey_on_subnet(&hotkey2, netuid_0),
//             2 * stake_amount
//         );
//         // Increase stake for hotkey1 and coldkey1 on netuid_0
//         mock_increase_stake_for_hotkey_and_coldkey_on_subnet(
//             &hotkey1,
//             &coldkey1,
//             netuid_0,
//             stake_amount,
//         );
//         // Assert updated stake for hotkey1 and coldkey1 on netuid_0
//         assert_eq!(
//             SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
//                 &hotkey1, &coldkey1, netuid_0
//             ),
//             2 * stake_amount
//         );
//         // Assert updated total stake for hotkey1 on netuid_0
//         assert_eq!(
//             SubtensorModule::get_stake_for_hotkey_on_subnet(&hotkey1, netuid_0),
//             3 * stake_amount
//         );
//         // Increase stake for hotkey1 and coldkey1 on netuid_1
//         mock_increase_stake_for_hotkey_and_coldkey_on_subnet(
//             &hotkey1,
//             &coldkey1,
//             netuid_1,
//             stake_amount,
//         );
//         // Assert updated stake for hotkey1 and coldkey1 on netuid_1
//         assert_eq!(
//             SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
//                 &hotkey1, &coldkey1, netuid_1
//             ),
//             stake_amount
//         );
//         // Assert updated total stake for hotkey1 on netuid_1
//         assert_eq!(
//             SubtensorModule::get_stake_for_hotkey_on_subnet(&hotkey1, netuid_1),
//             stake_amount
//         );

//         // Run the coinbase
//         let emission: u64 = 1_000_000_000;
//         SubtensorModule::run_coinbase(I96F32::from_num(emission));
//         close(
//             SubnetTaoInEmission::<Test>::get(netuid_1),
//             emission / 6,
//             100,
//         );
//         close(
//             SubnetTaoInEmission::<Test>::get(netuid_2),
//             2 * (emission / 6),
//             100,
//         );
//         close(
//             SubnetTaoInEmission::<Test>::get(netuid_3),
//             3 * (emission / 6),
//             100,
//         );
//     });
// }












#[allow(clippy::arithmetic_side_effects)]
fn test_remove_storage_item<F: FnOnce() -> Weight>(
    migration_name: &'static str,
    pallet_name: &'static str,
    storage_name: &'static str,
    migration: F,
    test_entries_number: i32,
) {
    new_test_ext(1).execute_with(|| {
        let pallet_name = twox_128(pallet_name.as_bytes());
        let storage_name = twox_128(storage_name.as_bytes());
        let prefix = [pallet_name, storage_name].concat();

        // Set up entries to be deleted.
        for i in 0..test_entries_number {
            let hotkey = U256::from(i as u64);
            let coldkey = U256::from(i as u64);
            let key = [prefix.clone(), hotkey.encode(), coldkey.encode()].concat();
            let value = (100 + i, 200 + i);
            put_raw(&key, &value.encode());
        }

        assert!(
            frame_support::storage::unhashed::contains_prefixed_key(&prefix),
            "Entries should exist before migration."
        );
        assert!(
            !HasMigrationRun::<Test>::get(migration_name.as_bytes().to_vec()),
            "Migration should not have run yet."
        );

        // Run migration
        let weight = migration();

        assert!(
            !frame_support::storage::unhashed::contains_prefixed_key(&prefix),
            "All entries should have been removed."
        );
        assert!(
            HasMigrationRun::<Test>::get(migration_name.as_bytes().to_vec()),
            "Migration should be marked as run."
        );
        assert!(!weight.is_zero(), "Migration weight should be non-zero.");
    });
}





#[allow(deprecated)]
// PerU16 must SCALE-encode byte-identically to u16, so the take/epoch storages
// retyped from u16 to PerU16 require no storage migration.
#[test]
fn test_per_u16_encodes_identically_to_u16() {
    assert_eq!(PerU16::from_parts(5).encode(), 5u16.encode());
    assert_eq!(PerU16::from_parts(u16::MAX).encode(), u16::MAX.encode());
    assert_eq!(PerU16::zero().encode(), 0u16.encode());
}






// PROTECTED_REGRESSION: migrate fix staking hot keys; changes require explicit human approval.
#[test]
fn test_migrate_fix_staking_hot_keys() {
    new_test_ext(1).execute_with(|| {
        const MIGRATION_NAME: &[u8] = b"migrate_fix_staking_hot_keys";

        assert!(
            !HasMigrationRun::<Test>::get(MIGRATION_NAME.to_vec()),
            "Migration should not have run yet"
        );

        // Add some data
        Alpha::<Test>::insert(
            (U256::from(1), U256::from(2), NetUid::ROOT),
            U64F64::from(1_u64),
        );
        // Run migration
        let weight =
            migrations::migrate_fix_staking_hot_keys::migrate_fix_staking_hot_keys::<Test>();

        assert!(
            HasMigrationRun::<Test>::get(MIGRATION_NAME.to_vec()),
            "Migration should be marked as completed"
        );

        // Check migration has been marked as run
        assert!(HasMigrationRun::<Test>::get(MIGRATION_NAME.to_vec()));

        // Verify results
        assert_eq!(
            StakingHotkeys::<Test>::get(U256::from(2)),
            vec![U256::from(1)]
        );
    });
}




#[test]
fn test_migrate_crv3_commits_add_block() {
    new_test_ext(1).execute_with(|| {
        // ------------------------------
        // 0. Constants / helpers
        // ------------------------------
        const MIG_NAME: &[u8] = b"crv3_commits_add_block_v1";
        let netuid = NetUid::from(99);
        let epoch: u64 = 7;
        let tempo: u16 = 360;

        // ------------------------------
        // 1. Create a network so helper can compute first‑block
        // ------------------------------
        add_network(netuid, tempo, 0);

        // ------------------------------
        // 2. Simulate OLD storage (3‑tuple)
        // ------------------------------
        let who: U256 = U256::from(0xdeadbeef_u64);
        let ciphertext: BoundedVec<u8, ConstU32<MAX_CRV3_COMMIT_SIZE_BYTES>> =
            vec![1u8, 2, 3].try_into().unwrap();
        let round: RoundNumber = 42;

        let old_queue: VecDeque<_> = VecDeque::from(vec![(who, ciphertext.clone(), round)]);

        CRV3WeightCommits::<Test>::insert(
            NetUidStorageIndex::from(netuid),
            epoch,
            old_queue.clone(),
        );

        // Sanity: entry decodes under old alias
        assert_eq!(
            CRV3WeightCommits::<Test>::get(NetUidStorageIndex::from(netuid), epoch),
            old_queue
        );

        assert!(
            !HasMigrationRun::<Test>::get(MIG_NAME.to_vec()),
            "migration flag should be false before run"
        );

        // ------------------------------
        // 3. Run migration
        // ------------------------------
        let w = crate::migrations::migrate_crv3_commits_add_block::migrate_crv3_commits_add_block::<
            Test,
        >();
        assert!(!w.is_zero(), "weight must be non-zero");

        // ------------------------------
        // 4. Verify results
        // ------------------------------
        assert!(
            HasMigrationRun::<Test>::get(MIG_NAME.to_vec()),
            "migration flag not set"
        );

        // Old storage must be empty (drained)
        assert!(
            CRV3WeightCommits::<Test>::get(NetUidStorageIndex::from(netuid), epoch).is_empty(),
            "old queue should have been drained"
        );

        let new_q = CRV3WeightCommitsV2::<Test>::get(NetUidStorageIndex::from(netuid), epoch);
        assert_eq!(new_q.len(), 1, "exactly one migrated element expected");

        let (who2, commit_block, cipher2, round2) = new_q.front().cloned().unwrap();
        assert_eq!(who2, who);
        assert_eq!(cipher2, ciphertext);
        assert_eq!(round2, round);

        let expected_block = Pallet::<Test>::get_first_block_of_epoch(netuid, epoch);
        assert_eq!(
            commit_block, expected_block,
            "commit_block should equal first block of epoch key"
        );
    });
}















#[test]
fn test_migrate_coldkey_swap_scheduled_to_announcements() {
    new_test_ext(1000).execute_with(|| {
        use crate::migrations::migrate_coldkey_swap_scheduled_to_announcements::*;
        use coldkey_swap_deprecated as deprecated;

        const MIGRATION_NAME: &[u8] = b"migrate_coldkey_swap_scheduled_to_announcements";
        let now = frame_system::Pallet::<Test>::block_number();

        // Set the schedule duration and reschedule duration
        deprecated::ColdkeySwapScheduleDuration::<Test>::set(Some(now + 100));
        deprecated::ColdkeySwapRescheduleDuration::<Test>::set(Some(now + 200));

        let make_swap_task = |who: U256, new_coldkey: U256| -> ScheduledOf<Test> {
            let call_bytes = deprecated::RuntimeCall::<Test>::SubtensorCall(
                deprecated::SubtensorCall::SwapColdkey {
                    old_coldkey: who,
                    new_coldkey,
                    swap_cost: 1000.into(),
                },
            )
            .encode();
            pallet_scheduler::Scheduled {
                maybe_id: None,
                priority: 63,
                call: Bounded::Inline(BoundedVec::truncate_from(call_bytes)),
                maybe_periodic: None,
                origin: OriginCaller::system(frame_system::RawOrigin::Root),
                _phantom: PhantomData,
            }
        };

        let make_other_task = || -> ScheduledOf<Test> {
            let call_bytes = RuntimeCall::SubtensorModule(crate::Call::burned_register {
                netuid: 1u16.into(),
                hotkey: U256::from(999),
            })
            .encode();
            pallet_scheduler::Scheduled {
                maybe_id: None,
                priority: 63,
                call: Bounded::Inline(BoundedVec::truncate_from(call_bytes)),
                maybe_periodic: None,
                origin: OriginCaller::system(frame_system::RawOrigin::Root),
                _phantom: PhantomData,
            }
        };

        deprecated::ColdkeySwapScheduled::<Test>::insert(
            U256::from(1),
            (now + 100, U256::from(10)),
        );
        pallet_scheduler::Agenda::<Test>::insert(
            now + 100,
            BoundedVec::truncate_from(vec![
                Some(make_swap_task(U256::from(1), U256::from(10))),
                Some(make_other_task()),
            ]),
        );

        deprecated::ColdkeySwapScheduled::<Test>::insert(
            U256::from(2),
            (now - 200, U256::from(20)),
        );

        deprecated::ColdkeySwapScheduled::<Test>::insert(
            U256::from(3),
            (now + 200, U256::from(30)),
        );
        pallet_scheduler::Agenda::<Test>::insert(
            now + 200,
            BoundedVec::truncate_from(vec![Some(make_swap_task(U256::from(3), U256::from(30)))]),
        );

        deprecated::ColdkeySwapScheduled::<Test>::insert(
            U256::from(4),
            (now - 400, U256::from(40)),
        );

        deprecated::ColdkeySwapScheduled::<Test>::insert(
            U256::from(5),
            (now + 300, U256::from(50)),
        );
        pallet_scheduler::Agenda::<Test>::insert(
            now + 300,
            BoundedVec::truncate_from(vec![
                Some(make_other_task()),
                Some(make_swap_task(U256::from(5), U256::from(50))),
            ]),
        );

        let w = migrate_coldkey_swap_scheduled_to_announcements::<Test>();

        assert!(!w.is_zero(), "weight must be non-zero");
        assert!(HasMigrationRun::<Test>::get(MIGRATION_NAME));

        // Ensure the deprecated storage is cleared
        assert!(!deprecated::ColdkeySwapScheduleDuration::<Test>::exists());
        assert!(!deprecated::ColdkeySwapRescheduleDuration::<Test>::exists());
        assert_eq!(deprecated::ColdkeySwapScheduled::<Test>::iter().count(), 0);

        assert_eq!(
            pallet_scheduler::Agenda::<Test>::get(now + 100),
            vec![None, Some(make_other_task())],
            "swap task for who=1 should be cancelled"
        );

        assert_eq!(
            pallet_scheduler::Agenda::<Test>::get(now + 200),
            vec![None],
            "swap task for who=3 should be cancelled"
        );

        assert_eq!(
            pallet_scheduler::Agenda::<Test>::get(now + 300),
            vec![Some(make_other_task()), None],
            "swap task for who=5 should be cancelled"
        );

        let delay = ColdkeySwapAnnouncementDelay::<Test>::get();
        assert_eq!(ColdkeySwapAnnouncements::<Test>::iter().count(), 3);
        assert!(!ColdkeySwapAnnouncements::<Test>::contains_key(U256::from(
            2
        )));
        assert!(!ColdkeySwapAnnouncements::<Test>::contains_key(U256::from(
            4
        )));
        assert_eq!(
            ColdkeySwapAnnouncements::<Test>::get(U256::from(1)),
            Some((
                now + 100 - delay,
                <Test as frame_system::Config>::Hashing::hash_of(&U256::from(10))
            ))
        );
        assert_eq!(
            ColdkeySwapAnnouncements::<Test>::get(U256::from(3)),
            Some((
                now + 200 - delay,
                <Test as frame_system::Config>::Hashing::hash_of(&U256::from(30))
            ))
        );
        assert_eq!(
            ColdkeySwapAnnouncements::<Test>::get(U256::from(5)),
            Some((
                now + 300 - delay,
                <Test as frame_system::Config>::Hashing::hash_of(&U256::from(50))
            ))
        );
    });
}




fn decode_account_id32<T: Config>(ss58_string: &str) -> Option<T::AccountId> {
    let account_id32: AccountId32 = AccountId32::from_ss58check(ss58_string).ok()?;
    let mut account_id32_slice: &[u8] = account_id32.as_ref();
    T::AccountId::decode(&mut account_id32_slice).ok()
}





fn decode_account_id32_test(ss58_string: &str) -> U256 {
    let account_id32: AccountId32 = AccountId32::from_ss58check(ss58_string).unwrap();
    let mut account_id32_slice: &[u8] = account_id32.as_ref();
    U256::decode(&mut account_id32_slice).unwrap()
}


















#[test]
fn test_storage_bloat_cleanup_is_bounded_and_preserves_nonzero_state() {
    use crate::migrations::migrate_storage_bloat_v2::{
        StorageBloatCleanupMigration, continue_storage_bloat_cleanup,
        kickoff_storage_bloat_cleanup, storage_bloat_cleanup_complete,
    };

    new_test_ext(1).execute_with(|| {
        const MIGRATION_NAME: &[u8] = b"migrate_storage_bloat_v3";
        let netuid = NetUid::from(1);
        let hot_zero = U256::from(10);
        let hot_nonzero = U256::from(11);
        let coldkey = U256::from(12);

        let raw_key = |pallet: &str, item: &str, suffix: u8| {
            let mut key = [twox_128(pallet.as_bytes()), twox_128(item.as_bytes())].concat();
            key.push(suffix);
            key
        };
        let dead_items = [
            "TotalHotkeyStake",
            "PendingdHotkeyEmission",
            "PendingdHotkeyEmissionUntouchable",
            "LastHotkeyEmissionDrain",
            "StakeDeltaSinceLastEmissionDrain",
            "TotalColdkeyStake",
            "LastAddStakeIncrease",
            "ColdkeyArbitrationBlock",
        ];
        let dead_keys: Vec<_> = dead_items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let key = raw_key("SubtensorModule", item, index as u8);
                sp_io::storage::set(&key, &[1]);
                key
            })
            .collect();

        Alpha::<Test>::insert((hot_zero, coldkey, netuid), U64F64::from_num(0));
        Alpha::<Test>::insert((hot_nonzero, coldkey, netuid), U64F64::from_num(7));
        AlphaV2::<Test>::insert((hot_zero, coldkey, netuid), share_pool::SafeFloat::zero());
        AlphaV2::<Test>::insert(
            (hot_nonzero, coldkey, netuid),
            share_pool::SafeFloat::from(8_u64),
        );
        TotalHotkeyShares::<Test>::insert(hot_zero, netuid, U64F64::from_num(0));
        TotalHotkeyShares::<Test>::insert(hot_nonzero, netuid, U64F64::from_num(9));
        TotalHotkeyAlpha::<Test>::insert(hot_zero, netuid, AlphaBalance::ZERO);
        TotalHotkeyAlpha::<Test>::insert(hot_nonzero, netuid, AlphaBalance::from(13));
        TotalHotkeyAlphaLastEpoch::<Test>::insert(hot_zero, netuid, AlphaBalance::ZERO);
        TotalHotkeyAlphaLastEpoch::<Test>::insert(hot_nonzero, netuid, AlphaBalance::from(15));
        StakingHotkeys::<Test>::insert(hot_zero, Vec::<U256>::new());
        StakingHotkeys::<Test>::insert(hot_nonzero, vec![coldkey]);
        let used_work = vec![1, 2, 3, 4];
        UsedWork::<Test>::insert(&used_work, 41);

        let kickoff_weight = kickoff_storage_bloat_cleanup::<Test>();
        assert!(!kickoff_weight.is_zero());
        assert!(StorageBloatCleanupMigration::<Test>::exists());
        assert!(!storage_bloat_cleanup_complete::<Test>());

        let limit = <Test as Config>::DbWeight::get().reads_writes(8, 5);
        let mut passes = 0;
        while StorageBloatCleanupMigration::<Test>::exists() {
            let used = continue_storage_bloat_cleanup::<Test>(limit);
            assert!(used.all_lte(limit));
            passes += 1;
            assert!(passes < 100, "bounded cleanup did not converge");
        }
        assert!(passes > 1, "test must exercise resumable progress");
        assert!(HasMigrationRun::<Test>::get(MIGRATION_NAME));
        assert!(storage_bloat_cleanup_complete::<Test>());

        for key in dead_keys {
            assert!(sp_io::storage::get(&key).is_none());
        }
        assert!(!Alpha::<Test>::contains_key((hot_zero, coldkey, netuid)));
        assert_eq!(
            Alpha::<Test>::get((hot_nonzero, coldkey, netuid)),
            U64F64::from_num(7)
        );
        assert!(!AlphaV2::<Test>::contains_key((hot_zero, coldkey, netuid)));
        assert_eq!(
            AlphaV2::<Test>::get((hot_nonzero, coldkey, netuid)),
            share_pool::SafeFloat::from(8_u64)
        );
        assert!(!TotalHotkeyShares::<Test>::contains_key(hot_zero, netuid));
        assert_eq!(
            TotalHotkeyShares::<Test>::get(hot_nonzero, netuid),
            U64F64::from_num(9)
        );
        assert!(!TotalHotkeyAlpha::<Test>::contains_key(hot_zero, netuid));
        assert_eq!(
            TotalHotkeyAlpha::<Test>::get(hot_nonzero, netuid),
            AlphaBalance::from(13)
        );
        assert!(!TotalHotkeyAlphaLastEpoch::<Test>::contains_key(
            hot_zero, netuid
        ));
        assert_eq!(
            TotalHotkeyAlphaLastEpoch::<Test>::get(hot_nonzero, netuid),
            AlphaBalance::from(15)
        );
        assert!(!StakingHotkeys::<Test>::contains_key(hot_zero));
        assert_eq!(StakingHotkeys::<Test>::get(hot_nonzero), vec![coldkey]);
        assert_eq!(UsedWork::<Test>::get(&used_work), 41);

        // Once marked complete, an upgrade cannot restart the sweep.
        kickoff_storage_bloat_cleanup::<Test>();
        assert!(!StorageBloatCleanupMigration::<Test>::exists());
    });
}

// PROTECTED_REGRESSION: staking hotkeys removal follows last alpha key; changes require explicit human approval.
#[test]
fn test_staking_hotkeys_removal_follows_last_alpha_key() {
    new_test_ext(1).execute_with(|| {
        let hotkey = U256::from(200);
        let coldkey = U256::from(100);
        let first = NetUid::from(1);
        let second = NetUid::from(2);
        StakingHotkeys::<Test>::insert(coldkey, vec![hotkey]);
        // A historical fractional position may quote zero, but its stored shares
        // must stay discoverable until the alpha cleanup removes them.
        Alpha::<Test>::insert((hotkey, coldkey, first), U64F64::from_num(0.01));
        AlphaV2::<Test>::insert((hotkey, coldkey, second), share_pool::SafeFloat::zero());
        SubtensorModule::maybe_remove_staking_hotkey(&hotkey, &coldkey);
        assert_eq!(StakingHotkeys::<Test>::get(coldkey), vec![hotkey]);

        Alpha::<Test>::remove((hotkey, coldkey, first));
        SubtensorModule::maybe_remove_staking_hotkey(&hotkey, &coldkey);
        assert_eq!(StakingHotkeys::<Test>::get(coldkey), vec![hotkey]);

        AlphaV2::<Test>::remove((hotkey, coldkey, second));
        // Silt: basket watermarks no longer keep the association.
        SubtensorModule::maybe_remove_staking_hotkey(&hotkey, &coldkey);
        assert!(!StakingHotkeys::<Test>::contains_key(coldkey));
    });
}

#[test]
fn test_storage_bloat_cleanup_removes_index_with_last_alpha_key() {
    use crate::migrations::migrate_storage_bloat_v2::{
        StorageBloatCleanupMigration, continue_storage_bloat_cleanup, kickoff_storage_bloat_cleanup,
    };

    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(100);
        let empty = U256::from(200);
        let live = U256::from(201);
        let legacy_only = U256::from(203);
        let first = NetUid::from(1);
        let second = NetUid::from(2);
        StakingHotkeys::<Test>::insert(coldkey, vec![empty, live, legacy_only]);
        Alpha::<Test>::insert((legacy_only, coldkey, first), U64F64::from_num(0));
        for hotkey in [empty, live] {
            Alpha::<Test>::insert((hotkey, coldkey, first), U64F64::from_num(0));
            AlphaV2::<Test>::insert((hotkey, coldkey, first), share_pool::SafeFloat::zero());
        }
        // One alpha-rao on another subnet is enough: the transaction minimum is
        // not a reason to hide a retained position.
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &live,
            &coldkey,
            second,
            1_u64.into(),
        );
        kickoff_storage_bloat_cleanup::<Test>();
        let limit = <Test as Config>::DbWeight::get().reads_writes(8, 5);
        for _ in 0..100 {
            let used = continue_storage_bloat_cleanup::<Test>(limit);
            assert!(used.all_lte(limit));
            if !StorageBloatCleanupMigration::<Test>::exists() {
                break;
            }
        }
        assert!(!StorageBloatCleanupMigration::<Test>::exists());
        assert!(!Alpha::<Test>::contains_key((legacy_only, coldkey, first)));
        assert!(!AlphaV2::<Test>::contains_key((empty, coldkey, first)));
        // No separate StakingHotkeys sweep was run: deletion updates the index itself.
        assert_eq!(StakingHotkeys::<Test>::get(coldkey), vec![live]);
    });
}

#[test]
fn test_staking_hotkeys_cleanup_is_bounded_and_preserves_live_relationships() {
    use crate::migrations::migrate_cleanup_staking_hotkeys::{
        MIGRATION_NAME, StakingHotkeysCleanupMigration, continue_staking_hotkeys_cleanup,
        kickoff_staking_hotkeys_cleanup,
    };

    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(100);
        let all_stale_coldkey = U256::from(101);
        let empty_coldkey = U256::from(102);
        let stale = U256::from(200);
        let legacy = U256::from(201);
        let v2 = U256::from(202);
        let other_stale = U256::from(204);
        let zero_v2 = U256::from(205);
        let netuid = NetUid::from(1);

        // Previous cleanups must not suppress the new pass.
        HasMigrationRun::<Test>::insert(&b"migrate_cleanup_staking_hotkeys"[..], true);
        HasMigrationRun::<Test>::insert(&b"migrate_cleanup_staking_hotkeys_v2"[..], true);
        StakingHotkeys::<Test>::insert(coldkey, vec![stale, legacy, v2, zero_v2]);
        StakingHotkeys::<Test>::insert(all_stale_coldkey, vec![other_stale]);
        StakingHotkeys::<Test>::insert(empty_coldkey, Vec::<U256>::new());
        Alpha::<Test>::insert((legacy, coldkey, netuid), U64F64::from_num(0.01));
        AlphaV2::<Test>::insert((v2, coldkey, netuid), share_pool::SafeFloat::from(1_u64));
        AlphaV2::<Test>::insert((zero_v2, coldkey, netuid), share_pool::SafeFloat::zero());

        crate::migrations::migrate_storage_bloat_v2::kickoff_storage_bloat_cleanup::<Test>();
        crate::migrations::migrate_storage_bloat_v2::continue_storage_bloat_cleanup::<Test>(
            Weight::MAX,
        );
        assert!(!AlphaV2::<Test>::contains_key((zero_v2, coldkey, netuid)));

        let kickoff_weight = kickoff_staking_hotkeys_cleanup::<Test>();
        assert!(!kickoff_weight.is_zero());
        assert!(StakingHotkeysCleanupMigration::<Test>::exists());

        let before_tiny_pass = StakingHotkeysCleanupMigration::<Test>::get().unwrap();
        let tiny_limit = <Test as Config>::DbWeight::get().reads_writes(1, 1);
        assert!(continue_staking_hotkeys_cleanup::<Test>(tiny_limit).is_zero());
        assert_eq!(
            StakingHotkeysCleanupMigration::<Test>::get().unwrap(),
            before_tiny_pass,
            "a pass below fixed overhead must not advance the cursor"
        );

        // This budget admits at most one relationship plus a possible vector rewrite per pass.
        let limit = <Test as Config>::DbWeight::get().reads_writes(7, 3);
        let mut passes = 0;
        while StakingHotkeysCleanupMigration::<Test>::exists() {
            let used = continue_staking_hotkeys_cleanup::<Test>(limit);
            assert!(used.all_lte(limit));
            passes += 1;
            assert!(passes < 20, "bounded cleanup did not converge");
        }

        assert!(passes > 1, "test must exercise resumable progress");
        assert_eq!(StakingHotkeys::<Test>::get(coldkey), vec![legacy, v2]);
        assert!(!StakingHotkeys::<Test>::contains_key(all_stale_coldkey));
        assert!(!StakingHotkeys::<Test>::contains_key(empty_coldkey));
        assert!(HasMigrationRun::<Test>::get(MIGRATION_NAME));

        // Completion is idempotent across later runtime upgrades.
        kickoff_staking_hotkeys_cleanup::<Test>();
        assert!(!StakingHotkeysCleanupMigration::<Test>::exists());
    });
}

#[test]
fn test_staking_hotkeys_cleanup_preserves_stake_added_between_passes() {
    use crate::migrations::migrate_cleanup_staking_hotkeys::{
        StakingHotkeysCleanupMigration, continue_staking_hotkeys_cleanup,
        kickoff_staking_hotkeys_cleanup,
    };

    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(300);
        let revived = U256::from(400);
        let stale_one = U256::from(401);
        let stale_two = U256::from(402);
        let added_later = U256::from(403);
        let netuid = NetUid::from(1);

        StakingHotkeys::<Test>::insert(coldkey, vec![revived, stale_one, stale_two]);
        kickoff_staking_hotkeys_cleanup::<Test>();

        let limit = <Test as Config>::DbWeight::get().reads_writes(7, 3);
        let first_used = continue_staking_hotkeys_cleanup::<Test>(limit);
        assert!(first_used.all_lte(limit));
        assert!(StakingHotkeysCleanupMigration::<Test>::exists());

        // Both a snapshotted candidate and a newly appended relationship become live while the
        // migration cursor is paused. Neither may be overwritten by the old row snapshot.
        AlphaV2::<Test>::insert(
            (revived, coldkey, netuid),
            share_pool::SafeFloat::from(1_u64),
        );
        AlphaV2::<Test>::insert(
            (added_later, coldkey, netuid),
            share_pool::SafeFloat::from(1_u64),
        );
        StakingHotkeys::<Test>::mutate(coldkey, |hotkeys| hotkeys.push(added_later));

        let mut passes = 0;
        while StakingHotkeysCleanupMigration::<Test>::exists() {
            let used = continue_staking_hotkeys_cleanup::<Test>(limit);
            assert!(used.all_lte(limit));
            passes += 1;
            assert!(passes < 20, "bounded cleanup did not converge");
        }

        assert_eq!(
            StakingHotkeys::<Test>::get(coldkey),
            vec![revived, added_later]
        );
    });
}

// ---------------------------------------------------------------- G-C1 (W7, Dec 10)

/// The modules `on_runtime_upgrade` may call. Each is a Silt v2 migration with a test that
/// applies it to a copy of a real v2 chain's state (runtime/tests/upgrade_from_spec.rs).
const ALLOWED_UPGRADE_MIGRATIONS: &[&str] = &["migrate_recheck_child_thresholds"];

#[test]
fn on_runtime_upgrade_calls_only_silt_v2_migrations() {
    // G-C1: upstream migrations are guarded only by stamps; on a v2 chain they would run
    // against live v2 state at the first set_code. None may be wired back in.
    let hooks = include_str!("../macros/hooks.rs");
    let start = hooks.find("fn on_runtime_upgrade()").expect("the hook");
    let end = start + hooks[start..].find("\n        }\n").expect("its end");
    let body = &hooks[start..end];
    let mut called = Vec::new();
    let mut rest = body;
    while let Some(i) = rest.find("migrations::") {
        let tail = &rest[i + "migrations::".len()..];
        let name: String = tail.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        called.push(name);
        rest = tail;
    }
    for name in &called {
        assert!(ALLOWED_UPGRADE_MIGRATIONS.contains(&name.as_str()), "on_runtime_upgrade calls {name}, not a Silt v2 migration");
    }
    assert_eq!(called.len(), ALLOWED_UPGRADE_MIGRATIONS.len());
}

#[test]
fn every_migration_name_is_listed() {
    // A new migration's `HasMigrationRun` name must be in UPSTREAM_MIGRATION_NAMES or
    // SILT_MIGRATION_NAMES, so the v2 genesis stamps it as done.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/migrations");
    let listed: Vec<&[u8]> = crate::migrations::UPSTREAM_MIGRATION_NAMES
        .iter()
        .chain(crate::migrations::SILT_MIGRATION_NAMES)
        .copied()
        .collect();
    let mut checked = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        if path.file_name().unwrap() == "mod.rs" {
            continue;
        }
        for quote in ["b\"", "let migration_name = \""] {
            for (i, _) in text.match_indices(quote) {
                let tail = &text[i + quote.len()..];
                let name: String = tail.chars().take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_').collect();
                if name.is_empty() || !tail[name.len()..].starts_with('"') {
                    continue;
                }
                checked += 1;
                assert!(listed.contains(&name.as_bytes()), "{}: {name} is not listed", path.display());
            }
        }
    }
    // 57 upstream modules were deleted (W7 note 2); the 11 kept carry about a dozen names.
    assert!(checked >= 10, "only {checked} names found: is the scan still reading the files?");
}

#[test]
fn the_v2_genesis_stamps_every_migration_as_done() {
    use sp_runtime::BuildStorage;
    let storage = crate::GenesisConfig::<Test>::default().build_storage().unwrap();
    sp_io::TestExternalities::new(storage).execute_with(|| {
        for name in crate::migrations::UPSTREAM_MIGRATION_NAMES.iter().chain(crate::migrations::SILT_MIGRATION_NAMES) {
            assert!(HasMigrationRun::<Test>::get(name.to_vec()), "{}", String::from_utf8_lossy(name));
        }
    });
}

/// The upstream on_idle continuations kept in the code (W7 note 2, Dec 10) are dormant on
/// Silt v2 only because nothing creates their cursors. Every one of them returns at once
/// when its cursor is absent; this pins that no cursor exists at genesis, after the first
/// runtime upgrade, or after on_idle runs with a full block's weight.
#[test]
fn no_on_idle_continuation_is_kicked_off_at_genesis_or_by_an_upgrade() {
    use crate::migrations::{
        migrate_alpha_v2::AlphaV2Migration,
        migrate_cleanup_staking_hotkeys::StakingHotkeysCleanupMigration,
        migrate_restore_staking_hotkeys::StakingHotkeysRestoreMigration,
        migrate_storage_bloat_v2::StorageBloatCleanupMigration,
        migrate_total_alpha_staked::TotalAlphaStakedMigration,
    };
    use frame_support::traits::{Hooks, OnRuntimeUpgrade};
    use sp_runtime::BuildStorage;
    fn no_cursor() {
        assert!(!AlphaV2Migration::<Test>::exists(), "alpha v2");
        assert!(!TotalAlphaStakedMigration::<Test>::exists(), "total alpha staked");
        assert!(!StorageBloatCleanupMigration::<Test>::exists(), "storage bloat");
        assert!(!StakingHotkeysCleanupMigration::<Test>::exists(), "staking hotkeys cleanup");
        assert!(!StakingHotkeysRestoreMigration::<Test>::exists(), "staking hotkeys restore");
    }
    let storage = crate::GenesisConfig::<Test>::default().build_storage().unwrap();
    sp_io::TestExternalities::new(storage).execute_with(|| {
        no_cursor();
        <SubtensorModule as OnRuntimeUpgrade>::on_runtime_upgrade();
        no_cursor();
        let all = Weight::from_parts(u64::MAX / 4, u64::MAX / 4);
        <SubtensorModule as Hooks<u64>>::on_idle(1, all);
        no_cursor();
    });
}
