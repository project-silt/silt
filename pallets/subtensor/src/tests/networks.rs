#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::unwrap_used)]

//! Silt: subnet registration. Subnets are permanent and unlimited; registering one burns
//! SILT (no lock, no refund). Dissolution, pruning, the registration queue, the subnet
//! limit and the network rate limit were removed in phase 2, with their tests.

use super::mock::*;
use crate::*;
use frame_support::{assert_err, assert_ok};
use frame_system::Config;
use sp_core::U256;
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::TaoBalance;

const ONE_SILT: u64 = 1_000_000_000;

/// Funds `coldkey` for the current burn cost and registers a subnet owned by it.
fn register_subnet(hotkey: u64, coldkey: u64) -> NetUid {
    add_dynamic_network(&U256::from(hotkey), &U256::from(coldkey))
}

#[test]
fn registration_rejects_short_payment_without_partial_network_state() {
    new_test_ext(0).execute_with(|| {
        let cold = U256::from(90_001);
        let hot = U256::from(90_002);
        let cost = SubtensorModule::get_network_burn_cost();
        // Funding exactly the price cannot pay it while preserving the account.
        add_balance_to_coldkey_account(&cold, cost);
        let root_before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(
            SubtensorModule::set_new_network_state(
                &cold,
                &hot,
                1,
                None,
                cost,
                SubtensorModule::get_median_subnet_alpha_price(),
            )
            .is_err()
        );
        assert_eq!(
            sp_io::storage::root(sp_runtime::StateVersion::V1),
            root_before
        );
    });
}

#[test]
fn registration_zero_payment_does_not_leave_a_phantom_network() {
    new_test_ext(0).execute_with(|| {
        let root_before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(
            SubtensorModule::set_new_network_state(
                &U256::from(90_003),
                &U256::from(90_004),
                1,
                None,
                SubtensorModule::get_network_burn_cost(),
                SubtensorModule::get_median_subnet_alpha_price(),
            )
            .is_err()
        );
        assert_eq!(
            sp_io::storage::root(sp_runtime::StateVersion::V1),
            root_before
        );
    });
}

#[test]
fn test_registration_ok() {
    new_test_ext(1).execute_with(|| {
        let block_number: u64 = 0;
        let netuid = NetUid::from(2);
        let tempo: u16 = 13;
        let hotkey_account_id: U256 = U256::from(1);
        let coldkey_account_id: U256 = U256::from(0);

        add_network(netuid, tempo, 0);

        let reserve: u64 = 1_000_000_000_000;
        add_balance_to_coldkey_account(&coldkey_account_id, TaoBalance::from(reserve));
        add_balance_to_coldkey_account(&hotkey_account_id, TaoBalance::from(reserve));

        let (nonce, work): (u64, Vec<u8>) = SubtensorModule::create_work_for_block_number(
            netuid,
            block_number,
            129123813,
            &hotkey_account_id,
        );

        // PoW register should succeed.
        assert_ok!(SubtensorModule::register(
            <<Test as Config>::RuntimeOrigin>::signed(hotkey_account_id),
            netuid,
            block_number,
            nonce,
            work.clone(),
            hotkey_account_id,
            coldkey_account_id
        ));

        // Silt: subnets are permanent; there is no dissolve call.
        assert!(SubtensorModule::if_subnet_exist(netuid));
    })
}

#[test]
fn test_tempo_greater_than_weight_set_rate_limit() {
    new_test_ext(1).execute_with(|| {
        let netuid = register_subnet(1, 2);
        // Silt: the default weights rate limit (20 minutes) fits in the shortest tempo an
        // owner may set (72 minutes). The mock's own InitialTempo is a test fixture.
        let weights_set_rate_limit = SubtensorModule::get_weights_set_rate_limit(netuid);
        assert!(u64::from(crate::MIN_TEMPO) >= weights_set_rate_limit);
    })
}

#[test]
fn median_subnet_alpha_price_returns_one_when_no_eligible_subnet_prices() {
    new_test_ext(0).execute_with(|| {
        let one = U64F64::from_num(1u64);

        // Empty state.
        assert_eq!(SubtensorModule::get_median_subnet_alpha_price(), one);

        // ROOT must be ignored.
        NetworksAdded::<Test>::insert(NetUid::ROOT, true);
        set_mock_alpha_price(NetUid::ROOT, U64F64::from_num(9u64));
        assert_eq!(SubtensorModule::get_median_subnet_alpha_price(), one);

        // A subnet with no market (oracle price 0) must be ignored.
        let zero_netuid = register_subnet(102, 101);
        set_mock_alpha_price(zero_netuid, U64F64::from_num(0u64));
        assert_eq!(SubtensorModule::get_median_subnet_alpha_price(), one);

        // added=false subnet must be ignored as well.
        let hidden_netuid = register_subnet(104, 103);
        set_mock_alpha_price(hidden_netuid, U64F64::from_num(3u64));
        NetworksAdded::<Test>::insert(hidden_netuid, false);
        assert_eq!(SubtensorModule::get_median_subnet_alpha_price(), one);
    });
}

#[test]
fn median_subnet_alpha_price_returns_middle_value_for_odd_unsorted_prices() {
    new_test_ext(0).execute_with(|| {
        let n1 = register_subnet(201, 200);
        let n2 = register_subnet(203, 202);
        let n3 = register_subnet(205, 204);

        // Unsorted prices: 7, 2, 5 -> median should be 5.
        set_mock_alpha_price(n1, U64F64::from_num(7u64));
        set_mock_alpha_price(n2, U64F64::from_num(2u64));
        set_mock_alpha_price(n3, U64F64::from_num(5u64));

        assert_eq!(
            SubtensorModule::get_median_subnet_alpha_price(),
            U64F64::from_num(5u64)
        );
    });
}

#[test]
fn median_subnet_alpha_price_averages_even_prices_and_ignores_root_zero_and_unadded() {
    new_test_ext(0).execute_with(|| {
        NetworksAdded::<Test>::insert(NetUid::ROOT, true);
        set_mock_alpha_price(NetUid::ROOT, U64F64::from_num(1u64));

        let n1 = register_subnet(301, 300); // eligible, price 2
        let n2 = register_subnet(303, 302); // hidden,   price 4
        let n3 = register_subnet(305, 304); // eligible, price 8
        let n4 = register_subnet(307, 306); // no market, price 0
        set_mock_alpha_price(n4, U64F64::from_num(0u64));

        set_mock_alpha_price(n1, U64F64::from_num(2u64));
        set_mock_alpha_price(n2, U64F64::from_num(4u64));
        set_mock_alpha_price(n3, U64F64::from_num(8u64));
        NetworksAdded::<Test>::insert(n2, false);

        // Eligible prices are only {2, 8}, so the median is (2 + 8) / 2 = 5.
        assert_eq!(
            SubtensorModule::get_median_subnet_alpha_price(),
            U64F64::from_num(5u64)
        );
    });
}

#[test]
fn register_network_burns_cost_and_starts_with_no_alpha() {
    new_test_ext(1).execute_with(|| {
        let new_cold = U256::from(1001);
        let new_hot = U256::from(1002);
        let new_netuid = SubtensorModule::get_next_netuid();
        let cost = SubtensorModule::get_network_burn_cost();
        assert_eq!(cost, TaoBalance::from(ONE_SILT));

        add_balance_to_coldkey_account(&new_cold, cost.saturating_mul(2.into()));
        let balance_before = SubtensorModule::get_coldkey_balance(&new_cold);

        assert_ok!(SubtensorModule::do_register_network(
            RuntimeOrigin::signed(new_cold),
            &new_hot,
            1,
            None,
        ));

        assert!(SubtensorModule::if_subnet_exist(new_netuid));
        assert_eq!(TotalNetworks::<Test>::get(), 1);
        assert_eq!(SubnetOwner::<Test>::get(new_netuid), new_cold);
        assert_eq!(SubnetOwnerHotkey::<Test>::get(new_netuid), new_hot);
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&new_cold),
            balance_before.saturating_sub(cost)
        );
        // No pool and no owner alpha: the subnet's alpha starts at zero.
        assert_eq!(SubnetAlphaOut::<Test>::get(new_netuid), AlphaBalance::ZERO);
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &new_hot, &new_cold, new_netuid,
            ),
            AlphaBalance::ZERO
        );
        assert_eq!(
            RAORecycledForRegistration::<Test>::get(new_netuid),
            TaoBalance::ZERO
        );
        assert_eq!(NetworkLastBurnCost::<Test>::get(), cost);

        System::assert_last_event(Event::NetworkAdded(new_netuid, 1).into());
    });
}

#[test]
fn register_network_fails_without_balance_and_does_not_write_state() {
    new_test_ext(0).execute_with(|| {
        let cold = U256::from(2001);
        let hot = U256::from(2002);
        let would_be_netuid = SubtensorModule::get_next_netuid();

        assert_eq!(
            SubtensorModule::get_coldkey_balance(&cold),
            TaoBalance::ZERO
        );

        assert_err!(
            SubtensorModule::do_register_network(RuntimeOrigin::signed(cold), &hot, 1, None,),
            Error::<Test>::CannotAffordLockCost
        );

        assert!(!SubtensorModule::if_subnet_exist(would_be_netuid));
        assert!(!SubtensorModule::hotkey_account_exists(&hot));
        assert_eq!(TotalNetworks::<Test>::get(), 0);
        assert_eq!(
            SubnetAlphaOut::<Test>::get(would_be_netuid),
            AlphaBalance::ZERO
        );
    });
}

#[test]
fn register_network_non_associated_hotkey_does_not_withdraw_or_write_state() {
    new_test_ext(0).execute_with(|| {
        let original_cold = U256::from(3001);
        let shared_hot = U256::from(3002);
        let existing_netuid = add_dynamic_network(&shared_hot, &original_cold);
        let original_alpha_out_before = SubnetAlphaOut::<Test>::get(existing_netuid);

        let attacker_cold = U256::from(3003);
        let would_be_netuid = SubtensorModule::get_next_netuid();
        let cost = SubtensorModule::get_network_burn_cost();

        add_balance_to_coldkey_account(&attacker_cold, cost.saturating_mul(2.into()));
        let attacker_balance_before = SubtensorModule::get_coldkey_balance(&attacker_cold);

        assert_err!(
            SubtensorModule::do_register_network(
                RuntimeOrigin::signed(attacker_cold),
                &shared_hot,
                1,
                None,
            ),
            Error::<Test>::NonAssociatedColdKey
        );

        // Attacker was not charged.
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&attacker_cold),
            attacker_balance_before
        );

        // Existing owner state is untouched.
        assert_eq!(
            SubnetAlphaOut::<Test>::get(existing_netuid),
            original_alpha_out_before
        );
        assert_eq!(SubnetOwner::<Test>::get(existing_netuid), original_cold);

        // No new subnet state was written.
        assert!(!SubtensorModule::if_subnet_exist(would_be_netuid));
        assert_eq!(TotalNetworks::<Test>::get(), 1);
    });
}

#[test]
fn registered_subnet_counter_bumps_on_first_registration() {
    new_test_ext(1).execute_with(|| {
        let netuid = register_subnet(2, 1);
        assert_eq!(
            SubtensorModule::get_registered_subnet_counter(netuid),
            1,
            "first registration of a netuid must leave counter == 1"
        );
    });
}

#[test]
fn registered_subnet_counter_is_independent_per_netuid() {
    new_test_ext(1).execute_with(|| {
        let n1 = register_subnet(10, 11);
        let n2 = register_subnet(20, 21);

        assert_ne!(n1, n2);
        assert_eq!(SubtensorModule::get_registered_subnet_counter(n1), 1);
        assert_eq!(SubtensorModule::get_registered_subnet_counter(n2), 1);
    });
}

#[test]
fn set_new_network_state_registers_subnet_with_expected_state() {
    new_test_ext(1).execute_with(|| {
        let cold = U256::from(9001);
        let hot = U256::from(9002);
        let burn = SubtensorModule::get_network_burn_cost();
        add_balance_to_coldkey_account(&cold, burn.saturating_mul(2.into()));

        let median_price = SubtensorModule::get_median_subnet_alpha_price();
        let netuid = SubtensorModule::get_next_netuid();

        assert_ok!(SubtensorModule::set_new_network_state(
            &cold,
            &hot,
            1,
            None,
            burn,
            median_price,
        ));

        assert!(SubtensorModule::if_subnet_exist(netuid));
        assert_eq!(SubnetOwner::<Test>::get(netuid), cold);
        assert_eq!(SubnetMechanism::<Test>::get(netuid), 1);
        assert_eq!(NetworkLastBurnCost::<Test>::get(), burn);
        assert_eq!(
            SubtensorModule::get_network_last_registered_block(),
            System::block_number()
        );
        assert_eq!(
            SubtensorModule::get_uid_for_net_and_hotkey(netuid, &hot),
            Ok(0)
        );
    });
}

#[test]
fn set_new_network_state_stores_identity_and_emits_events() {
    new_test_ext(1).execute_with(|| {
        let cold = U256::from(10_101);
        let hot = U256::from(10_102);
        let burn = SubtensorModule::get_network_burn_cost();
        add_balance_to_coldkey_account(&cold, burn.saturating_mul(2.into()));

        let identity = SubnetIdentityOfV3 {
            subnet_name: b"my subnet".to_vec(),
            github_repo: b"https://github.com/example/repo".to_vec(),
            subnet_contact: b"contact@example.com".to_vec(),
            subnet_url: b"https://example.com".to_vec(),
            discord: b"discord".to_vec(),
            description: b"description".to_vec(),
            logo_url: b"https://example.com/logo.png".to_vec(),
            additional: b"".to_vec(),
        };

        let netuid = SubtensorModule::get_next_netuid();
        System::reset_events();

        assert_ok!(SubtensorModule::set_new_network_state(
            &cold,
            &hot,
            1,
            Some(identity.clone()),
            burn,
            SubtensorModule::get_median_subnet_alpha_price(),
        ));

        assert_eq!(SubnetIdentitiesV3::<Test>::get(netuid), Some(identity));
        let events = System::events();
        assert!(events.iter().any(|e| matches!(
            &e.event,
            RuntimeEvent::SubtensorModule(Event::SubnetIdentitySet(n)) if *n == netuid
        )));
        assert!(events.iter().any(|e| matches!(
            &e.event,
            RuntimeEvent::SubtensorModule(Event::NetworkAdded(n, m)) if *n == netuid && *m == 1
        )));
    });
}

// ---- Silt: burn pricing -------------------------------------------------------------------

#[test]
fn first_subnet_registration_costs_one_silt() {
    new_test_ext(1).execute_with(|| {
        assert_eq!(
            SubtensorModule::get_network_burn_cost(),
            TaoBalance::from(ONE_SILT)
        );
        let cold = U256::from(1);
        add_balance_to_coldkey_account(&cold, TaoBalance::from(10 * ONE_SILT));
        assert_ok!(SubtensorModule::register_network(
            RuntimeOrigin::signed(cold),
            U256::from(2)
        ));
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&cold),
            TaoBalance::from(9 * ONE_SILT)
        );
        assert_eq!(
            NetworkLastBurnCost::<Test>::get(),
            TaoBalance::from(ONE_SILT)
        );
    });
}

#[test]
fn subnet_registration_cost_doubles_per_registration() {
    new_test_ext(1).execute_with(|| {
        let cold = U256::from(1);
        add_balance_to_coldkey_account(&cold, TaoBalance::from(100 * ONE_SILT));
        let mut expected = ONE_SILT;
        for i in 0..4u64 {
            assert_eq!(
                SubtensorModule::get_network_burn_cost(),
                TaoBalance::from(expected)
            );
            let before = SubtensorModule::get_coldkey_balance(&cold);
            assert_ok!(SubtensorModule::register_network(
                RuntimeOrigin::signed(cold),
                U256::from(100 + i)
            ));
            assert_eq!(
                before.saturating_sub(SubtensorModule::get_coldkey_balance(&cold)),
                TaoBalance::from(expected)
            );
            expected = expected.saturating_mul(2);
        }
        // 1 + 2 + 4 + 8 SILT burned in the same block.
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&cold),
            TaoBalance::from(85 * ONE_SILT)
        );
    });
}

#[test]
fn subnet_registration_cost_decays_to_the_floor_like_silt() {
    new_test_ext(1).execute_with(|| {
        NetworkBurnDecayInterval::<Test>::put(100);
        let cold = U256::from(1);
        add_balance_to_coldkey_account(&cold, TaoBalance::from(100 * ONE_SILT));
        // Two registrations: the last burn is 2 SILT, so the next peak is 4 SILT.
        assert_ok!(SubtensorModule::register_network(
            RuntimeOrigin::signed(cold),
            U256::from(10)
        ));
        assert_ok!(SubtensorModule::register_network(
            RuntimeOrigin::signed(cold),
            U256::from(11)
        ));
        let start = System::block_number();
        assert_eq!(
            SubtensorModule::get_network_burn_cost(),
            TaoBalance::from(4 * ONE_SILT)
        );

        // Silt's registration_price: 2 * paid - paid * elapsed / interval.
        // A quarter of the interval: 4 - 2 / 4 = 3.5 SILT.
        System::set_block_number(start + 25);
        assert_eq!(
            SubtensorModule::get_network_burn_cost(),
            TaoBalance::from(3_500_000_000_u64)
        );
        // Half: 4 - 1 = 3 SILT.
        System::set_block_number(start + 50);
        assert_eq!(
            SubtensorModule::get_network_burn_cost(),
            TaoBalance::from(3_000_000_000_u64)
        );
        // One interval: back to the last price paid.
        System::set_block_number(start + 100);
        assert_eq!(
            SubtensorModule::get_network_burn_cost(),
            TaoBalance::from(2 * ONE_SILT)
        );
        // 1.5 intervals: at the 1 SILT floor, and never below it.
        System::set_block_number(start + 150);
        assert_eq!(
            SubtensorModule::get_network_burn_cost(),
            TaoBalance::from(ONE_SILT)
        );
        System::set_block_number(start + 10_000);
        assert_eq!(
            SubtensorModule::get_network_burn_cost(),
            TaoBalance::from(ONE_SILT)
        );

        // A registration at the floor makes the next peak 2 SILT.
        assert_ok!(SubtensorModule::register_network(
            RuntimeOrigin::signed(cold),
            U256::from(12)
        ));
        assert_eq!(
            SubtensorModule::get_network_burn_cost(),
            TaoBalance::from(2 * ONE_SILT)
        );
    });
}

#[test]
fn subnet_registration_burn_reduces_issuance() {
    new_test_ext(1).execute_with(|| {
        let cold = U256::from(1);
        add_balance_to_coldkey_account(&cold, TaoBalance::from(10 * ONE_SILT));
        let cost = SubtensorModule::get_network_burn_cost();
        let pallet_issuance_before = TotalIssuance::<Test>::get();
        let balances_issuance_before = Balances::total_issuance();

        assert_ok!(SubtensorModule::register_network(
            RuntimeOrigin::signed(cold),
            U256::from(2)
        ));

        assert_eq!(
            TotalIssuance::<Test>::get(),
            pallet_issuance_before.saturating_sub(cost)
        );
        assert_eq!(
            Balances::total_issuance(),
            balances_issuance_before.saturating_sub(cost)
        );
        // Nobody receives the burn.
        let burn_account: U256 =
            sp_runtime::traits::AccountIdConversion::into_account_truncating(&BurnAccountId::get());
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&burn_account),
            TaoBalance::ZERO
        );
    });
}

#[test]
fn subnet_registration_waits_for_the_start_block() {
    new_test_ext(1).execute_with(|| {
        SubnetRegistrationStartBlock::<Test>::put(50);
        let cold = U256::from(1);
        add_balance_to_coldkey_account(&cold, TaoBalance::from(10 * ONE_SILT));
        let balance_before = SubtensorModule::get_coldkey_balance(&cold);

        System::set_block_number(49);
        assert_err!(
            SubtensorModule::register_network(RuntimeOrigin::signed(cold), U256::from(2)),
            Error::<Test>::SubnetRegistrationNotOpen
        );
        assert_eq!(TotalNetworks::<Test>::get(), 0);
        assert_eq!(SubtensorModule::get_coldkey_balance(&cold), balance_before);

        System::set_block_number(50);
        assert_ok!(SubtensorModule::register_network(
            RuntimeOrigin::signed(cold),
            U256::from(2)
        ));
        assert_eq!(TotalNetworks::<Test>::get(), 1);
    });
}

#[test]
fn subnet_registrations_are_unlimited() {
    new_test_ext(1).execute_with(|| {
        // Well past the old 128-subnet limit. Let the cost decay to the floor between
        // registrations so the test needs little SILT.
        let count: u16 = 200;
        let cold = U256::from(1);
        add_balance_to_coldkey_account(&cold, TaoBalance::from(ONE_SILT * (count as u64 + 1)));
        let interval = NetworkBurnDecayInterval::<Test>::get();
        let mut seen = sp_std::collections::btree_set::BTreeSet::new();
        for i in 0..count {
            let netuid = SubtensorModule::get_next_netuid();
            assert_ok!(SubtensorModule::register_network(
                RuntimeOrigin::signed(cold),
                U256::from(1_000 + u64::from(i))
            ));
            assert!(SubtensorModule::if_subnet_exist(netuid));
            assert!(seen.insert(netuid));
            System::set_block_number(System::block_number() + interval);
        }
        assert_eq!(TotalNetworks::<Test>::get(), count);
    });
}
