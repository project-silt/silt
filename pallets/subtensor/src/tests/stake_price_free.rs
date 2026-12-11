//! Silt (Dec 10, binding): no staking rule reads the alpha price. These tests pin the two
//! staking rules that used to read it (the child-key `StakeThreshold`, now per subnet, and the
//! small-nomination minimum): moving the price, even to 0 or to an extreme, changes nothing.
//! A price that a tiny self-trade on a thin order book can move must not decide who keeps a
//! nomination or who may have children (audit O-H1).
#![allow(clippy::unwrap_used)]

use super::mock::*;
use crate::*;
use sp_core::U256;
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{AlphaBalance, NetUid};

const PRICES: [f64; 4] = [0.0, 0.000_000_001, 1.0, 1_000_000_000.0];

#[test]
fn the_child_threshold_counts_stake_on_the_same_subnet_whatever_the_price() {
    // R-M4: only stake on the subnet itself counts, so alpha of a subnet anyone can register
    // cannot qualify a parent elsewhere. And no price is read.
    new_test_ext(1).execute_with(|| {
        let (one, two) = (NetUid::from(1), NetUid::from(2));
        add_network(one, 1, 0);
        add_network(two, 1, 0);
        StakeThreshold::<Test>::put(1_000_000);
        let (hotkey, coldkey) = (U256::from(1), U256::from(2));
        SubtensorModule::create_account_if_non_existent(&coldkey, &hotkey).unwrap();
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            one,
            AlphaBalance::from(999_999),
        );
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            two,
            AlphaBalance::from(1_000_000),
        );
        for price in PRICES {
            set_mock_alpha_price(one, U64F64::from_num(price));
            set_mock_alpha_price(two, U64F64::from_num(price));
            assert!(
                !SubtensorModule::hotkey_meets_childkey_threshold(&hotkey, one),
                "subnet two's alpha must not count on subnet one (price {price})"
            );
            assert!(
                SubtensorModule::hotkey_meets_childkey_threshold(&hotkey, two),
                "price {price}"
            );
        }
    });
}

#[test]
fn the_small_nomination_minimum_is_alpha_whatever_the_price() {
    for price in PRICES {
        new_test_ext(1).execute_with(|| {
            let netuid = NetUid::from(1);
            add_network(netuid, 1, 0);
            NominatorMinRequiredStake::<Test>::put(1_000_000);
            let min = SubtensorModule::get_nominator_min_required_stake();
            assert!(min > 1);
            let (hotkey, owner) = (U256::from(1), U256::from(2));
            let (keeps, cleared) = (U256::from(3), U256::from(4));
            SubtensorModule::create_account_if_non_existent(&owner, &hotkey).unwrap();
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &keeps,
                netuid,
                AlphaBalance::from(min),
            );
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &cleared,
                netuid,
                AlphaBalance::from(min - 1),
            );
            set_mock_alpha_price(netuid, U64F64::from_num(price));

            SubtensorModule::clear_small_nominations();
            run_small_nomination_sweep();

            assert_eq!(
                SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                    &hotkey, &keeps, netuid
                ),
                AlphaBalance::from(min),
                "a nomination at the minimum stays staked at price {price}"
            );
            assert_eq!(
                SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                    &hotkey, &cleared, netuid
                ),
                AlphaBalance::ZERO,
                "a nomination below the minimum is moved to free alpha at price {price}"
            );
        });
    }
}

#[test]
fn the_r_m4_migration_flags_parents_short_on_their_child_subnet() {
    // A parent set up under the old sum-across-subnets rule: enough stake in total, short on
    // the child's subnet, and not flagged. The one-shot migration flags it, so its children
    // there go inert, and it clears a flag on a hotkey that has no children left.
    new_test_ext(1).execute_with(|| {
        let (one, two) = (NetUid::from(1), NetUid::from(2));
        add_network(one, 1, 0);
        add_network(two, 1, 0);
        StakeThreshold::<Test>::put(1_000_000);
        let (parent, coldkey, child, stale) = (U256::from(1), U256::from(2), U256::from(3), U256::from(4));
        SubtensorModule::create_account_if_non_existent(&coldkey, &parent).unwrap();
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(&parent, &coldkey, one, AlphaBalance::from(10));
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(&parent, &coldkey, two, AlphaBalance::from(2_000_000));
        ChildKeys::<Test>::insert(parent, one, vec![(u64::MAX, child)]);
        ParentKeys::<Test>::insert(child, one, vec![(u64::MAX, parent)]);
        ChildkeyThresholdSuspended::<Test>::insert(stale, ());
        assert!(!ChildkeyThresholdSuspended::<Test>::contains_key(parent));

        crate::migrations::migrate_recheck_child_thresholds::migrate_recheck_child_thresholds::<Test>();
        assert!(ChildkeyThresholdSuspended::<Test>::contains_key(parent));
        assert!(SubtensorModule::get_children(&parent, one).is_empty(), "children on the short subnet are inert");
        assert!(!ChildkeyThresholdSuspended::<Test>::contains_key(stale));
        assert!(HasMigrationRun::<Test>::get(b"migrate_recheck_child_thresholds_r_m4".to_vec()));

        // One-shot: a second run changes nothing even if state moved.
        ChildkeyThresholdSuspended::<Test>::remove(parent);
        crate::migrations::migrate_recheck_child_thresholds::migrate_recheck_child_thresholds::<Test>();
        assert!(!ChildkeyThresholdSuspended::<Test>::contains_key(parent));
    });
}

#[test]
fn the_r_m4_migration_past_its_cap_is_not_stamped() {
    // W7 note 1: hitting the cap must not mark the migration done, so the next upgrade
    // finishes it instead of silently leaving parents unchecked.
    use crate::migrations::migrate_recheck_child_thresholds::{
        MAX_RELATIONS, migrate_recheck_child_thresholds,
    };
    new_test_ext(1).execute_with(|| {
        let one = NetUid::from(1);
        add_network(one, 1, 0);
        for i in 0..=MAX_RELATIONS as u64 {
            ChildKeys::<Test>::insert(U256::from(10_000 + i), one, vec![(u64::MAX, U256::from(1))]);
        }
        let name = b"migrate_recheck_child_thresholds_r_m4".to_vec();
        let weight = migrate_recheck_child_thresholds::<Test>();
        assert!(!HasMigrationRun::<Test>::get(&name), "truncated: not stamped");
        // Every re-checked parent's per-subnet reads are in the weight.
        let reads = <Test as frame_system::Config>::DbWeight::get().reads(MAX_RELATIONS as u64 * 6);
        assert!(weight.ref_time() >= reads.ref_time());

        ChildKeys::<Test>::remove(U256::from(10_000u64), one);
        migrate_recheck_child_thresholds::<Test>();
        assert!(HasMigrationRun::<Test>::get(&name), "within the cap: stamped");
    });
}

#[test]
fn the_small_nomination_sweep_runs_in_on_idle_in_batches() {
    // R-L3 (W7): raising the nominator minimum only sets a cursor; on_idle clears small
    // nominations a bounded batch at a time and removes the cursor at the end.
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        let owner_cold = U256::from(1);
        let hot = U256::from(2);
        SubtensorModule::create_account_if_non_existent(&owner_cold, &hot).unwrap();
        let nominators: Vec<U256> = (100..110).map(U256::from).collect();
        for n in &nominators {
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(&hot, n, netuid, AlphaBalance::from(10));
        }
        NominatorMinRequiredStake::<Test>::put(1_000_000);
        SubtensorModule::clear_small_nominations();
        assert!(SmallNominationSweep::<Test>::exists());
        for n in &nominators {
            assert!(SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hot, n, netuid) > AlphaBalance::ZERO, "nothing cleared in the call");
        }
        // A budget for about 3 checks per block.
        let per = <Test as frame_system::Config>::DbWeight::get().reads_writes(10, 8);
        let limit = <Test as frame_system::Config>::DbWeight::get()
            .reads_writes(1, 1)
            .saturating_add(per.saturating_mul(3));
        let mut blocks = 0;
        while SmallNominationSweep::<Test>::exists() {
            let used = SubtensorModule::continue_small_nomination_sweep(limit);
            assert!(used.all_lte(limit));
            blocks += 1;
            assert!(blocks < 50, "the sweep ends");
        }
        assert!(blocks >= 2, "batched over several blocks, not all at once");
        for n in &nominators {
            assert_eq!(SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hot, n, netuid), AlphaBalance::ZERO);
        }
    });
}

#[test]
fn every_stake_decrease_queues_the_parents_threshold_recheck() {
    // R-L5 (W7): recycle and burn lowered a parent's stake without queuing the child-key
    // threshold re-check. The queue now sits in the one function every decrease goes through.
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        let (parent, coldkey, child) = (U256::from(1), U256::from(2), U256::from(3));
        SubtensorModule::create_account_if_non_existent(&coldkey, &parent).unwrap();
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(&parent, &coldkey, netuid, AlphaBalance::from(1_000));
        ChildKeys::<Test>::insert(parent, netuid, vec![(u64::MAX, child)]);
        ChildkeyThresholdChecks::<Test>::remove(parent);

        SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(&parent, &coldkey, netuid, AlphaBalance::from(10));
        assert!(ChildkeyThresholdChecks::<Test>::contains_key(parent));

        // A hotkey with no child relations is not queued.
        ChildkeyThresholdChecks::<Test>::remove(parent);
        ChildKeys::<Test>::remove(parent, netuid);
        SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(&parent, &coldkey, netuid, AlphaBalance::from(10));
        assert!(!ChildkeyThresholdChecks::<Test>::contains_key(parent));
    });
}
