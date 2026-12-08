#![allow(
    unused,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used
)]
use super::mock::*;

use crate::tests::mock;
use crate::*;
use alloc::collections::BTreeMap;
use approx::assert_abs_diff_eq;
use frame_support::assert_ok;
use sp_core::U256;
use sp_runtime::PerU16;
use substrate_fixed::types::{I64F64, I96F32, U64F64, U96F32};
use subtensor_runtime_common::{AlphaBalance, NetUidStorageIndex, TaoBalance};

#[allow(clippy::arithmetic_side_effects)]
fn close(value: u64, target: u64, eps: u64) {
    assert!(
        (value as i64 - target as i64).abs() < eps as i64,
        "Assertion failed: value = {value}, target = {target}, eps = {eps}"
    )
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_hotkey_take --exact --show-output --nocapture
#[test]
fn test_hotkey_take() {
    new_test_ext(1).execute_with(|| {
        let hotkey = U256::from(1);
        Delegates::<Test>::insert(hotkey, PerU16::from_parts(u16::MAX / 2));
        log::info!(
            "expected: {:?}",
            SubtensorModule::get_hotkey_take_float(&hotkey)
        );
        log::info!(
            "expected: {:?}",
            SubtensorModule::get_hotkey_take_float(&hotkey)
        );
    });
}

// Test the base case of running coinbase with zero emission.
// This test verifies that the coinbase mechanism can handle the edge case
// of zero emission without errors or unexpected behavior.
// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_coinbase_basecase --exact --show-output --nocapture
#[test]
fn test_coinbase_basecase() {
    new_test_ext(1).execute_with(|| {
        let zero_emission = SubtensorModule::mint_tao(0.into());
        SubtensorModule::run_coinbase(zero_emission);
    });
}

#[test]
fn test_dividend_distribution_does_not_store_zero_last_epoch_alpha() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let hotkey = U256::from(1);
        let mut alpha_dividends = BTreeMap::new();
        alpha_dividends.insert(hotkey, U96F32::from_num(0));

        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            AlphaBalance::ZERO,
            BTreeMap::new(),
            alpha_dividends,
        );

        assert!(!TotalHotkeyAlphaLastEpoch::<Test>::contains_key(
            hotkey, netuid
        ));
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_coinbase_tao_issuance_base_low_flow --exact --show-output --nocapture
// #[test]
// fn test_coinbase_tao_issuance_base_low_flow() {
//     new_test_ext(1).execute_with(|| {
//         let emission = TaoBalance::from(1_234_567);
//         let subnet_owner_ck = U256::from(1001);
//         let subnet_owner_hk = U256::from(1002);
//         let netuid = add_dynamic_network(&subnet_owner_hk, &subnet_owner_ck);
//         let emission = TaoBalance::from(1);

//         // 100% tao flow method
//         let block_num = FlowHalfLife::<Test>::get();
//         SubnetEmaTaoFlow::<Test>::insert(netuid, (block_num, I64F64::from_num(1_000_000_000)));
//         System::set_block_number(block_num);

//         let tao_in_before = SubnetTAO::<Test>::get(netuid);
//         let total_stake_before = TotalStake::<Test>::get();
//         SubtensorModule::run_coinbase(U96F32::from_num(emission));
//         assert_eq!(SubnetTAO::<Test>::get(netuid), tao_in_before + emission);
//         assert_eq!(TotalIssuance::<Test>::get(), emission);
//         assert_eq!(TotalStake::<Test>::get(), total_stake_before + emission);
//     });
// }

#[test]
fn test_coinbase_disabled_subnet_emission_redistributes_tao_to_enabled_subnets() {
    new_test_ext(1).execute_with(|| {
        let netuid1 = NetUid::from(1);
        let netuid2 = NetUid::from(2);
        let netuid3 = NetUid::from(3);
        let emission = TaoBalance::from(3_333_333);

        add_network(netuid1, 1, 0);
        add_network(netuid2, 1, 0);
        add_network(netuid3, 1, 0);

        SubnetEmissionEnabled::<Test>::insert(netuid2, false);

        SubnetTaoFlow::<Test>::insert(netuid1, 100_000_000_i64);
        SubnetTaoFlow::<Test>::insert(netuid2, 100_000_000_i64);
        SubnetTaoFlow::<Test>::insert(netuid3, 100_000_000_i64);

        let subnet_emissions = SubtensorModule::get_subnet_block_emissions(
            &[netuid1, netuid2, netuid3],
            U96F32::saturating_from_num(emission.to_u64()),
        );

        assert_abs_diff_eq!(
            subnet_emissions[&netuid1].to_num::<f64>(),
            (emission.to_u64() / 2) as f64,
            epsilon = 2.0,
        );
        assert_abs_diff_eq!(
            subnet_emissions[&netuid2].to_num::<f64>(),
            0.0,
            epsilon = 1.0
        );
        assert_abs_diff_eq!(
            subnet_emissions[&netuid3].to_num::<f64>(),
            (emission.to_u64() / 2) as f64,
            epsilon = 2.0,
        );

        // Silt: SILT never enters a subnet; the disabled subnet still emits alpha.
        let total_issuance_before = TotalIssuance::<Test>::get();
        let emission_credit = SubtensorModule::mint_tao(emission);
        SubtensorModule::run_coinbase(emission_credit);

        assert!(SubnetAlphaOutEmission::<Test>::get(netuid2) > AlphaBalance::ZERO);
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&mock_silt_sink_account()),
            emission
        );
        assert_eq!(
            TotalIssuance::<Test>::get(),
            total_issuance_before + emission
        );
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_coinbase_tao_issuance_different_flows --exact --show-output --nocapture
// #[test]
// fn test_coinbase_tao_issuance_different_flows() {
//     new_test_ext(1).execute_with(|| {
//         let subnet_owner_ck = U256::from(1001);
//         let subnet_owner_hk = U256::from(1002);
//         let netuid1 = add_dynamic_network(&subnet_owner_hk, &subnet_owner_ck);
//         let netuid2 = add_dynamic_network(&subnet_owner_hk, &subnet_owner_ck);
//         let emission = 100_000_000;

//         // Setup prices 0.1 and 0.2
//         let initial_tao: u64 = 100_000_u64;
//         let initial_alpha1: u64 = initial_tao * 10;
//         let initial_alpha2: u64 = initial_tao * 5;
//         mock::setup_reserves(netuid1, initial_tao.into(), initial_alpha1.into());
//         mock::setup_reserves(netuid2, initial_tao.into(), initial_alpha2.into());

//         // Force the swap to initialize
//         <Test as pallet::Config>::SwapInterface::init_swap(netuid1);
//         <Test as pallet::Config>::SwapInterface::init_swap(netuid2);

//         // Set subnet prices to reversed proportion to ensure they don't affect emissions.
//         SubnetMovingPrice::<Test>::insert(netuid1, I96F32::from_num(2));
//         SubnetMovingPrice::<Test>::insert(netuid2, I96F32::from_num(1));

//         // Set subnet tao flow ema.
//         let block_num = FlowHalfLife::<Test>::get();
//         SubnetEmaTaoFlow::<Test>::insert(netuid1, (block_num, I64F64::from_num(1)));
//         SubnetEmaTaoFlow::<Test>::insert(netuid2, (block_num, I64F64::from_num(2)));
//         System::set_block_number(block_num);

//         // Set normalization exponent to 1 for simplicity
//         FlowNormExponent::<Test>::set(U64F64::from(1_u64));

//         // Assert initial TAO reserves.
//         assert_eq!(SubnetTAO::<Test>::get(netuid1), initial_tao.into());
//         assert_eq!(SubnetTAO::<Test>::get(netuid2), initial_tao.into());
//         let total_stake_before = TotalStake::<Test>::get();

//         // Run the coinbase with the emission amount.
//         SubtensorModule::run_coinbase(U96F32::from_num(emission));

//         // Assert tao emission is split evenly.
//         assert_abs_diff_eq!(
//             SubnetTAO::<Test>::get(netuid1),
//             TaoBalance::from(initial_tao + emission / 3),
//             epsilon = 10.into(),
//         );
//         assert_abs_diff_eq!(
//             SubnetTAO::<Test>::get(netuid2),
//             TaoBalance::from(initial_tao + 2 * emission / 3),
//             epsilon = 10.into(),
//         );

//         // Prices are low => we limit tao issued (buy alpha with it)
//         let tao_issued = TaoBalance::from(((0.1 + 0.2) * emission as f64) as u64);
//         assert_abs_diff_eq!(
//             TotalIssuance::<Test>::get(),
//             tao_issued,
//             epsilon = 10.into()
//         );
//         assert_abs_diff_eq!(
//             TotalStake::<Test>::get(),
//             total_stake_before + emission.into(),
//             epsilon = 10.into()
//         );
//     });
// }

// Test moving price updates with different alpha values.
// This test verifies that:
// - Moving price stays constant when alpha is 1.0
// - Moving price converges to real price at expected rate with alpha 0.1
// - Moving price updates correctly over multiple iterations
// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_coinbase_moving_prices --exact --show-output --nocapture
#[test]
fn test_coinbase_moving_prices() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        // Set price to 1.0
        SubnetMechanism::<Test>::insert(netuid, 1);
        SubnetMovingPrice::<Test>::insert(netuid, I96F32::from_num(1));
        FirstEmissionBlockNumber::<Test>::insert(netuid, 1);

        // Updating the moving price keeps it the same.
        assert_eq!(
            SubtensorModule::get_moving_alpha_price(netuid),
            I96F32::from_num(1)
        );
        // Skip some blocks so that EMA price is not slowed down
        System::set_block_number(7_200_000);

        SubtensorModule::update_moving_price(netuid);
        assert_eq!(
            SubtensorModule::get_moving_alpha_price(netuid),
            I96F32::from_num(1)
        );
        // Check alpha of 1.
        // Set price to zero.
        SubnetMovingPrice::<Test>::insert(netuid, I96F32::from_num(0));
        SubnetMovingAlpha::<Test>::set(I96F32::from_num(1.0));
        // Run moving 1 times.
        SubtensorModule::update_moving_price(netuid);
        // Assert price is ~ 100% of the real price.
        assert!(U64F64::from_num(1.0) - SubtensorModule::get_moving_alpha_price(netuid) < 0.05);
        // Set price to zero.
        SubnetMovingPrice::<Test>::insert(netuid, I96F32::from_num(0));
        SubnetMovingAlpha::<Test>::set(I96F32::from_num(0.1));

        // EMA price 28 days after registration
        System::set_block_number(7_200 * 28);

        // Run moving 14 times.
        for _ in 0..14 {
            SubtensorModule::update_moving_price(netuid);
        }

        // Assert price is > 50% of the real price.
        assert_abs_diff_eq!(
            0.512325,
            SubtensorModule::get_moving_alpha_price(netuid).to_num::<f64>(),
            epsilon = 0.001
        );
    });
}

// PROTECTED_REGRESSION: unstarted subnet keeps slow price zero and starts with a fresh ramp; changes require explicit human approval.
#[test]
fn unstarted_subnet_keeps_slow_price_zero_and_starts_with_a_fresh_ramp() {
    new_test_ext(1).execute_with(|| {
        let owner = U256::from(8001);
        let hotkey = U256::from(8002);
        let netuid = add_dynamic_network_without_emission_block(&hotkey, &owner);
        SubnetMovingPrice::<Test>::insert(netuid, I96F32::from_num(0));
        SubnetMovingAlpha::<Test>::set(I96F32::from_num(0.5));
        EMAPriceHalvingBlocks::<Test>::insert(netuid, 10_000);
        assert!(FirstEmissionBlockNumber::<Test>::get(netuid).is_none());

        // A high mainnet-style block number is not the age of this subnet's emissions.
        System::set_block_number(9_400_000);
        SubtensorModule::update_moving_prices();
        assert_eq!(SubnetMovingPrice::<Test>::get(netuid), I96F32::from_num(0));
        assert_eq!(
            SubnetFastMovingPrice::<Test>::get(netuid),
            Some(U64F64::from_num(1))
        );

        // The fast basket anchor must keep following price changes while the
        // unstarted subnet's slow price remains zero. (Silt: the price comes from the order
        // book, not from doubling the pool's TAO reserve.)
        set_mock_alpha_price(netuid, U64F64::from_num(2));
        for block in 9_400_001..=9_400_032 {
            System::set_block_number(block);
            SubtensorModule::update_moving_prices();
        }
        assert_eq!(SubnetMovingPrice::<Test>::get(netuid), I96F32::from_num(0));
        let fast = SubnetFastMovingPrice::<Test>::get(netuid).unwrap();
        assert!(fast > U64F64::from_num(1) && fast < U64F64::from_num(2));

        assert_ok!(SubtensorModule::do_start_call(
            RuntimeOrigin::signed(owner),
            netuid
        ));
        System::set_block_number(FirstEmissionBlockNumber::<Test>::get(netuid).unwrap());
        SubtensorModule::update_moving_prices();
        let slow = SubnetMovingPrice::<Test>::get(netuid);
        assert!(slow > I96F32::from_num(0) && slow < I96F32::from_num(0.001));
        assert!(SubnetFastMovingPrice::<Test>::get(netuid).unwrap() >= fast);
    });
}

// Test moving price updates slow down at the beginning.
// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_update_moving_price_initial --exact --show-output --nocapture
#[test]
fn test_update_moving_price_initial() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        // Set current price to 1.0
        SubnetMechanism::<Test>::insert(netuid, 1);
        SubnetMovingAlpha::<Test>::set(I96F32::from_num(0.5));
        SubnetMovingPrice::<Test>::insert(netuid, I96F32::from_num(0));

        // Registered recently
        System::set_block_number(510);
        FirstEmissionBlockNumber::<Test>::insert(netuid, 500);

        SubtensorModule::update_moving_price(netuid);

        let new_price = SubnetMovingPrice::<Test>::get(netuid);
        assert!(new_price.to_num::<f64>() < 0.001);
    });
}

// Test moving price updates slow down at the beginning.
// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_update_moving_price_after_time --exact --show-output --nocapture
#[test]
fn test_update_moving_price_after_time() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        // Set current price to 1.0
        SubnetMechanism::<Test>::insert(netuid, 1);
        SubnetMovingAlpha::<Test>::set(I96F32::from_num(0.5));
        SubnetMovingPrice::<Test>::insert(netuid, I96F32::from_num(0));

        // Registered long time ago
        System::set_block_number(144_000_500);
        FirstEmissionBlockNumber::<Test>::insert(netuid, 500);

        SubtensorModule::update_moving_price(netuid);

        let new_price = SubnetMovingPrice::<Test>::get(netuid);
        assert!((new_price.to_num::<f64>() - 0.5).abs() < 0.001);
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_owner_cut_base --exact --show-output --nocapture
#[test]
fn test_owner_cut_base() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        SubtensorModule::set_tempo_unchecked(netuid, 10000); // Large number (dont drain)
        set_subnet_owner_cut_for_test(netuid, 0);
        SubtensorModule::run_coinbase(SubtensorModule::mint_tao(0.into()));
        assert_eq!(PendingOwnerCut::<Test>::get(netuid), 0.into()); // No cut
        set_subnet_owner_cut_for_test(netuid, u16::MAX);
        SubtensorModule::run_coinbase(SubtensorModule::mint_tao(0.into()));
        assert_eq!(PendingOwnerCut::<Test>::get(netuid), 1_000_000_000.into()); // Full cut.
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_pending_emission --exact --show-output --nocapture
#[test]
fn test_pending_emission() {
    new_test_ext(1).execute_with(|| {
        let hotkey = U256::from(1);
        let coldkey = U256::from(2);
        let netuid = add_dynamic_network(&hotkey, &coldkey);
        remove_owner_registration_stake(netuid);
        Tempo::<Test>::insert(netuid, 1);
        FirstEmissionBlockNumber::<Test>::insert(netuid, 0);

        LastEpochBlock::<Test>::insert(netuid, 0);
        System::set_block_number(10);
        SubtensorModule::run_coinbase(SubtensorModule::mint_tao(0.into()));
        System::set_block_number(12);
        SubtensorModule::run_coinbase(SubtensorModule::mint_tao(0.into()));
        SubtensorModule::set_tempo_unchecked(netuid, 10000); // Large number (dont drain)

        // Set moving price > 1.0
        SubnetMovingPrice::<Test>::insert(netuid, I96F32::from_num(2));

        SubtensorModule::run_coinbase(SubtensorModule::mint_tao(0.into()));

        assert_abs_diff_eq!(
            u64::from(PendingServerEmission::<Test>::get(netuid)),
            500_000_000,
            epsilon = 1
        ); // 1 / 2.

        // Silt: no root carve-out; validators get the whole other half.
        assert_abs_diff_eq!(
            u64::from(PendingValidatorEmission::<Test>::get(netuid)),
            500_000_000,
            epsilon = 1
        ); // 1 / 2.
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_drain_base --exact --show-output --nocapture
#[test]
fn test_drain_base() {
    new_test_ext(1).execute_with(|| {
        SubtensorModule::distribute_emission(
            0.into(),
            AlphaBalance::ZERO,
            AlphaBalance::ZERO,
            AlphaBalance::ZERO,
        )
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_drain_base_with_subnet --exact --show-output --nocapture
#[test]
fn test_drain_base_with_subnet() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        SubtensorModule::distribute_emission(
            netuid,
            AlphaBalance::ZERO,
            AlphaBalance::ZERO,
            AlphaBalance::ZERO,
        )
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_drain_base_with_subnet_with_single_staker_not_registered --exact --show-output --nocapture
#[test]
fn test_drain_base_with_subnet_with_single_staker_not_registered() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        let hotkey = U256::from(1);
        let coldkey = U256::from(2);
        let stake_before = AlphaBalance::from(1_000_000_000);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            stake_before,
        );
        let pending_alpha = AlphaBalance::from(1_000_000_000);
        SubtensorModule::distribute_emission(
            netuid,
            pending_alpha.saturating_div(2.into()).into(),
            pending_alpha.saturating_div(2.into()).into(),
            AlphaBalance::ZERO,
        );
        let stake_after =
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid);
        assert_eq!(stake_before, stake_after); // Not registered.
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_drain_base_with_subnet_with_single_staker_registered --exact --show-output --nocapture
#[test]
fn test_drain_base_with_subnet_with_single_staker_registered() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        let hotkey = U256::from(1);
        let coldkey = U256::from(2);
        let stake_before = AlphaBalance::from(1_000_000_000);
        register_ok_neuron(netuid, hotkey, coldkey, 0);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            stake_before,
        );
        let pending_alpha = AlphaBalance::from(1_000_000_000);
        SubtensorModule::distribute_emission(
            netuid,
            pending_alpha.saturating_div(2.into()).into(),
            pending_alpha.saturating_div(2.into()).into(),
            AlphaBalance::ZERO,
        );
        let stake_after =
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid);
        close(
            (stake_before + pending_alpha).into(),
            stake_after.into(),
            10,
        ); // Registered gets all emission.
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_drain_base_with_subnet_with_two_stakers_registered --exact --show-output --nocapture
#[test]
fn test_drain_base_with_subnet_with_two_stakers_registered() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        let hotkey1 = U256::from(1);
        let hotkey2 = U256::from(2);
        let coldkey = U256::from(3);
        let stake_before = AlphaBalance::from(1_000_000_000);
        register_ok_neuron(netuid, hotkey1, coldkey, 0);
        register_ok_neuron(netuid, hotkey2, coldkey, 0);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey1,
            &coldkey,
            netuid,
            stake_before,
        );
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey2,
            &coldkey,
            netuid,
            stake_before,
        );
        let pending_alpha = AlphaBalance::from(1_000_000_000);
        SubtensorModule::distribute_emission(
            netuid,
            pending_alpha.saturating_div(2.into()).into(),
            pending_alpha.saturating_div(2.into()).into(),
            AlphaBalance::ZERO,
        );
        let stake_after1 =
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey1, &coldkey, netuid);
        let stake_after2 =
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey2, &coldkey, netuid);
        close(
            (stake_before + pending_alpha / 2.into()).into(),
            stake_after1.into(),
            10,
        ); // Registered gets 1/2 emission
        close(
            (stake_before + pending_alpha / 2.into()).into(),
            stake_after2.into(),
            10,
        ); // Registered gets 1/2 emission.
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_drain_alpha_childkey_parentkey --exact --show-output --nocapture
#[test]
fn test_drain_alpha_childkey_parentkey() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        SubtensorModule::set_ck_burn(0);
        let parent = U256::from(1);
        let child = U256::from(2);
        let coldkey = U256::from(3);
        let stake_before = AlphaBalance::from(1_000_000_000);
        register_ok_neuron(netuid, child, coldkey, 0);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &parent,
            &coldkey,
            netuid,
            stake_before,
        );
        mock_set_children_no_epochs(netuid, &parent, &[(u64::MAX, child)]);

        // Childkey take is 10%
        ChildkeyTake::<Test>::insert(child, netuid, PerU16::from_parts(u16::MAX / 10));

        let pending_alpha = AlphaBalance::from(1_000_000_000);
        SubtensorModule::distribute_emission(
            netuid,
            pending_alpha.saturating_div(2.into()).into(),
            pending_alpha.saturating_div(2.into()).into(),
            AlphaBalance::ZERO,
        );
        let parent_stake_after = SubtensorModule::get_stake_for_hotkey_on_subnet(&parent, netuid);
        let child_stake_after = SubtensorModule::get_stake_for_hotkey_on_subnet(&child, netuid);

        // Child gets 10%, parent gets 90%
        let expected = I96F32::from_num(stake_before)
            + I96F32::from_num(pending_alpha) * I96F32::from_num(9.0 / 10.0);
        log::info!(
            "expected: {:?}, parent_stake_after: {:?}",
            expected.to_num::<u64>(),
            parent_stake_after
        );
        close(expected.to_num::<u64>(), parent_stake_after.into(), 10_000);
        let expected = I96F32::from_num(u64::from(pending_alpha)) / I96F32::from_num(10);
        close(expected.to_num::<u64>(), child_stake_after.into(), 10_000);
    });
}

// // SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_get_root_children_with_weights --exact --show-output --nocapture
// #[test]
// fn test_get_root_children_with_weights() {
//     new_test_ext(1).execute_with(|| {
//         // Init netuid 1
//         let alpha = NetUid::from(1);
//         add_network(NetUid::ROOT, 1, 0);
//         add_network(alpha, 1, 0);
//         // Set TAO weight to 1.
//         SubtensorModule::set_tao_weight(u64::MAX); // Set TAO weight to 1.
//                                                    // Create keys.
//         let cold = U256::from(0);
//         let alice = U256::from(1);
//         let bob = U256::from(2);
//         // Register Alice and Bob to the root network and alpha subnet.
//         register_ok_neuron(alpha, alice, cold, 0);
//         register_ok_neuron(alpha, bob, cold, 0);
//         assert_ok!(SubtensorModule::root_register(
//             RuntimeOrigin::signed(cold).clone(),
//             alice,
//         ));
//         assert_ok!(SubtensorModule::root_register(
//             RuntimeOrigin::signed(cold).clone(),
//             bob,
//         ));
//         // Add stake for Alice and Bob on root.
//         let alice_root_stake = AlphaBalance::from(1_000_000_000);
//         SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
//             &alice,
//             &cold,
//             NetUid::ROOT,
//             alice_root_stake,
//         );
//         let bob_root_stake = AlphaBalance::from(1_000_000_000);
//         SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
//             &bob,
//             &cold,
//             NetUid::ROOT,
//             alice_root_stake,
//         );
//         // Add stake for Alice and Bob on netuid.
//         let alice_alpha_stake = AlphaBalance::from(1_000_000_000);
//         SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
//             &alice,
//             &cold,
//             alpha,
//             alice_alpha_stake,
//         );
//         let bob_alpha_stake = AlphaBalance::from(1_000_000_000);
//         SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
//             &bob,
//             &cold,
//             alpha,
//             bob_alpha_stake,
//         );
//         // Set Bob as 100% child of Alice on root.
//         mock_set_children_no_epochs(alpha, &alice, &[(u64::MAX, bob)]);

//         // Set Bob childkey take to zero.
//         ChildkeyTake::<Test>::insert(bob, alpha, 0);
//         Delegates::<Test>::insert(alice, 0);
//         Delegates::<Test>::insert(bob, 0);

//         // Set weights on the subnet.
//         assert_ok!(SubtensorModule::set_weights(
//             RuntimeOrigin::signed(alice),
//             alpha,
//             vec![0, 1],
//             vec![1, 1],
//             0,
//         ));
//         assert_ok!(SubtensorModule::set_weights(
//             RuntimeOrigin::signed(bob),
//             alpha,
//             vec![0, 1],
//             vec![1, 1],
//             0,
//         ));

//         // Lets drain!
//         let pending_alpha = AlphaBalance::from(1_000_000_000);
//         SubtensorModule::distribute_emission(alpha, pending_alpha, 0, 0.into());

//         // Alice and Bob make the same amount.
//         close(
//             AlphaDividendsPerSubnet::<Test>::get(alpha, alice),
//             pending_alpha / 2,
//             10,
//         );
//         close(
//             AlphaDividendsPerSubnet::<Test>::get(alpha, bob),
//             pending_alpha / 2,
//             10,
//         );
//     });
// }

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_incentive_to_subnet_owner_is_burned --exact --show-output --nocapture
#[test]
fn test_incentive_to_subnet_owner_is_burned() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_ck = U256::from(0);
        let subnet_owner_hk = U256::from(1);

        let other_ck = U256::from(2);
        let other_hk = U256::from(3);
        Owner::<Test>::insert(other_hk, other_ck);

        let netuid = add_dynamic_network(&subnet_owner_hk, &subnet_owner_ck);
        remove_owner_registration_stake(netuid);

        let pending_tao: u64 = 1_000_000_000;
        let pending_alpha = AlphaBalance::ZERO; // None to valis
        let owner_cut = AlphaBalance::ZERO;
        let mut incentives: BTreeMap<U256, AlphaBalance> = BTreeMap::new();

        // Give incentive to other_hk
        incentives.insert(other_hk, 10_000_000.into());

        // Give incentives to subnet_owner_hk
        incentives.insert(subnet_owner_hk, 10_000_000.into());

        // Verify stake before
        let subnet_owner_stake_before =
            SubtensorModule::get_stake_for_hotkey_on_subnet(&subnet_owner_hk, netuid);
        assert_eq!(subnet_owner_stake_before, 0.into());
        let other_stake_before = SubtensorModule::get_stake_for_hotkey_on_subnet(&other_hk, netuid);
        assert_eq!(other_stake_before, 0.into());
        let total_alpha_staked_before = TotalAlphaStaked::<Test>::get(netuid);

        // Distribute dividends and incentives
        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            owner_cut,
            incentives,
            BTreeMap::new(),
        );

        // Verify stake after
        let subnet_owner_stake_after =
            SubtensorModule::get_stake_for_hotkey_on_subnet(&subnet_owner_hk, netuid);
        assert_eq!(subnet_owner_stake_after, 0.into());
        let other_stake_after = SubtensorModule::get_stake_for_hotkey_on_subnet(&other_hk, netuid);
        assert!(other_stake_after > 0.into());
        // The owner-directed incentive is burned, so only the other miner's
        // credited stake increases the subnet aggregate.
        assert_eq!(
            TotalAlphaStaked::<Test>::get(netuid),
            total_alpha_staked_before.saturating_add(other_stake_after)
        );
        assert_total_alpha_staked_invariant(netuid);
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_incentive_to_subnet_owners_hotkey_is_burned --exact --show-output --nocapture
#[test]
fn test_incentive_to_subnet_owners_hotkey_is_burned() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_ck = U256::from(0);
        let subnet_owner_hk = U256::from(1);

        // Other hk owned by owner
        let other_hk = U256::from(3);
        Owner::<Test>::insert(other_hk, subnet_owner_ck);
        OwnedHotkeys::<Test>::insert(subnet_owner_ck, vec![subnet_owner_hk, other_hk]);

        let netuid = add_dynamic_network(&subnet_owner_hk, &subnet_owner_ck);
        remove_owner_registration_stake(netuid);
        Uids::<Test>::insert(netuid, other_hk, 1);

        // Set the burn key limit to 2
        ImmuneOwnerUidsLimit::<Test>::insert(netuid, 2);

        let pending_tao: u64 = 1_000_000_000;
        let pending_alpha = AlphaBalance::ZERO; // None to valis
        let owner_cut = AlphaBalance::ZERO;
        let mut incentives: BTreeMap<U256, AlphaBalance> = BTreeMap::new();

        // Give incentive to other_hk
        incentives.insert(other_hk, 10_000_000.into());

        // Give incentives to subnet_owner_hk
        incentives.insert(subnet_owner_hk, 10_000_000.into());

        // Verify stake before
        let subnet_owner_stake_before =
            SubtensorModule::get_stake_for_hotkey_on_subnet(&subnet_owner_hk, netuid);
        assert_eq!(subnet_owner_stake_before, 0.into());
        let other_stake_before = SubtensorModule::get_stake_for_hotkey_on_subnet(&other_hk, netuid);
        assert_eq!(other_stake_before, 0.into());
        let total_alpha_staked_before = TotalAlphaStaked::<Test>::get(netuid);

        // Distribute dividends and incentives
        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            owner_cut,
            incentives,
            BTreeMap::new(),
        );

        // Verify stake after
        let subnet_owner_stake_after =
            SubtensorModule::get_stake_for_hotkey_on_subnet(&subnet_owner_hk, netuid);
        assert_eq!(subnet_owner_stake_after, 0.into());
        let other_stake_after = SubtensorModule::get_stake_for_hotkey_on_subnet(&other_hk, netuid);
        assert_eq!(other_stake_after, 0.into());
        // Both incentives target owner-associated hotkeys and are burned.
        assert_eq!(
            TotalAlphaStaked::<Test>::get(netuid),
            total_alpha_staked_before
        );
        assert_total_alpha_staked_invariant(netuid);
    });
}

// Test that if number of sn owner hotkeys is greater than ImmuneOwnerUidsLimit, then the ones with
// higher BlockAtRegistration are used to burn
// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_burn_key_sorting --exact --show-output --nocapture
#[test]
fn test_burn_key_sorting() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_ck = U256::from(0);
        let subnet_owner_hk = U256::from(1);

        // Other hk owned by owner
        let other_hk_1 = U256::from(3);
        let other_hk_2 = U256::from(4);
        let other_hk_3 = U256::from(5);
        Owner::<Test>::insert(other_hk_1, subnet_owner_ck);
        Owner::<Test>::insert(other_hk_2, subnet_owner_ck);
        Owner::<Test>::insert(other_hk_3, subnet_owner_ck);
        OwnedHotkeys::<Test>::insert(
            subnet_owner_ck,
            vec![subnet_owner_hk, other_hk_1, other_hk_2, other_hk_3],
        );

        let netuid = add_dynamic_network(&subnet_owner_hk, &subnet_owner_ck);
        remove_owner_registration_stake(netuid);

        // Set block of registration and UIDs for other hotkeys
        // HK1 has block of registration 2
        // HK2 and HK3 have the same block of registration 1, so they are sorted by UID
        // Set HK2 UID = 3 and HK3 UID = 2 so that HK3 is burned and HK2 is not
        // Summary: HK1 and HK3 should be burned, HK2 should be not.
        // Let's test it now.
        BlockAtRegistration::<Test>::insert(netuid, 1, 2);
        BlockAtRegistration::<Test>::insert(netuid, 3, 1);
        BlockAtRegistration::<Test>::insert(netuid, 2, 1);
        Uids::<Test>::insert(netuid, other_hk_1, 1);
        Uids::<Test>::insert(netuid, other_hk_2, 3);
        Uids::<Test>::insert(netuid, other_hk_3, 2);

        let pending_tao: u64 = 1_000_000_000;
        let pending_alpha = AlphaBalance::ZERO; // None to valis
        let owner_cut = AlphaBalance::ZERO;
        let mut incentives: BTreeMap<U256, AlphaBalance> = BTreeMap::new();

        // Give incentive to hotkeys
        incentives.insert(other_hk_1, 10_000_000.into());
        incentives.insert(other_hk_2, 10_000_000.into());
        incentives.insert(other_hk_3, 10_000_000.into());

        // Give incentives to subnet_owner_hk
        incentives.insert(subnet_owner_hk, 10_000_000.into());

        // Distribute dividends and incentives
        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            owner_cut,
            incentives,
            BTreeMap::new(),
        );

        // SN owner is burned
        let subnet_owner_stake_after =
            SubtensorModule::get_stake_for_hotkey_on_subnet(&subnet_owner_hk, netuid);
        assert_eq!(subnet_owner_stake_after, 0.into());

        // No burn limits, all HKs should be burned
        let other_stake_after_1 =
            SubtensorModule::get_stake_for_hotkey_on_subnet(&other_hk_1, netuid);
        let other_stake_after_2 =
            SubtensorModule::get_stake_for_hotkey_on_subnet(&other_hk_2, netuid);
        let other_stake_after_3 =
            SubtensorModule::get_stake_for_hotkey_on_subnet(&other_hk_3, netuid);
        assert_eq!(other_stake_after_1, 0.into());
        assert_eq!(other_stake_after_2, 0.into());
        assert_eq!(other_stake_after_3, 0.into());
    });
}

#[test]
fn test_calculate_dividend_distribution_totals() {
    new_test_ext(1).execute_with(|| {
        let mut dividends: BTreeMap<U256, U96F32> = BTreeMap::new();

        let pending_validator_alpha = AlphaBalance::from(183_123_567_452_u64);
        let hotkeys = [U256::from(0), U256::from(1)];
        dividends.insert(hotkeys[0], 77_783_738_u64.into());
        dividends.insert(hotkeys[1], 19_283_940_u64.into());

        // Silt: no root dividends; the validator budget is split by alpha dividends only.
        let alpha_dividends =
            SubtensorModule::calculate_dividend_distribution(pending_validator_alpha, dividends);

        let total_alpha_dividends = alpha_dividends.values().sum::<U96F32>();
        assert_abs_diff_eq!(
            total_alpha_dividends.to_num::<u64>(),
            u64::from(pending_validator_alpha),
            epsilon = 1_000
        );
    });
}

#[test]
fn test_calculate_dividend_and_incentive_distribution() {
    new_test_ext(1).execute_with(|| {
        let sn_owner_hk = U256::from(0);
        let sn_owner_ck = U256::from(1);
        let netuid = add_dynamic_network(&sn_owner_hk, &sn_owner_ck);

        // Register a single neuron.
        let hotkey = U256::from(1);
        let coldkey = U256::from(2);
        register_ok_neuron(netuid, hotkey, coldkey, 0);
        // Give non-zero alpha
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            1.into(),
        );

        let pending_alpha = AlphaBalance::from(123_456_789);
        let pending_validator_alpha = pending_alpha / 2.into(); // Pay half to validators.

        // Hotkey, Incentive, Dividend
        let hotkey_emission = vec![(hotkey, pending_alpha / 2.into(), pending_alpha / 2.into())];

        let (incentives, alpha_dividends) =
            SubtensorModule::calculate_dividend_and_incentive_distribution(
                netuid,
                pending_validator_alpha,
                hotkey_emission,
            );

        let incentives_total = incentives.values().copied().map(u64::from).sum::<u64>();
        let dividends_total = alpha_dividends.values().sum::<U96F32>().to_num::<u64>();

        assert_abs_diff_eq!(
            dividends_total + incentives_total,
            u64::from(pending_alpha),
            epsilon = 2
        );
    });
}

#[test]
fn test_calculate_dividend_and_incentive_distribution_all_to_validators() {
    new_test_ext(1).execute_with(|| {
        let sn_owner_hk = U256::from(0);
        let sn_owner_ck = U256::from(1);
        let netuid = add_dynamic_network(&sn_owner_hk, &sn_owner_ck);

        // Register a single neuron.
        let hotkey = U256::from(1);
        let coldkey = U256::from(2);
        register_ok_neuron(netuid, hotkey, coldkey, 0);
        // Give non-zero alpha
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            1.into(),
        );

        let pending_alpha = AlphaBalance::from(123_456_789);
        let pending_validator_alpha = pending_alpha; // Pay all to validators.

        // Hotkey, Incentive, Dividend
        let hotkey_emission = vec![(hotkey, 0.into(), pending_alpha)];

        let (incentives, alpha_dividends) =
            SubtensorModule::calculate_dividend_and_incentive_distribution(
                netuid,
                pending_validator_alpha,
                hotkey_emission,
            );

        let incentives_total = incentives.values().copied().map(u64::from).sum::<u64>();
        let dividends_total = alpha_dividends.values().sum::<U96F32>().to_num::<u64>();

        assert_eq!(
            AlphaBalance::from(dividends_total + incentives_total),
            pending_alpha
        );
    });
}

#[test]
fn test_calculate_dividends_and_incentives() {
    new_test_ext(1).execute_with(|| {
        let sn_owner_hk = U256::from(0);
        let sn_owner_ck = U256::from(1);
        let netuid = add_dynamic_network(&sn_owner_hk, &sn_owner_ck);

        // Register a single neuron.
        let hotkey = U256::from(1);
        let coldkey = U256::from(2);
        register_ok_neuron(netuid, hotkey, coldkey, 0);
        // Give non-zero alpha
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            1.into(),
        );

        let divdends = AlphaBalance::from(123_456_789);
        let incentive = AlphaBalance::from(683_051_923);
        let total_emission = divdends + incentive;

        // Hotkey, Incentive, Dividend
        let hotkey_emission = vec![(hotkey, incentive, divdends)];

        let (incentives, dividends) =
            SubtensorModule::calculate_dividends_and_incentives(netuid, hotkey_emission);

        let incentives_total = incentives
            .values()
            .copied()
            .fold(AlphaBalance::ZERO, |acc, x| acc + x);
        let dividends_total =
            AlphaBalance::from(dividends.values().sum::<U96F32>().to_num::<u64>());

        assert_eq!(dividends_total + incentives_total, total_emission);
    });
}

#[test]
fn test_calculate_dividends_and_incentives_only_validators() {
    new_test_ext(1).execute_with(|| {
        let sn_owner_hk = U256::from(0);
        let sn_owner_ck = U256::from(1);
        let netuid = add_dynamic_network(&sn_owner_hk, &sn_owner_ck);

        // Register a single neuron.
        let hotkey = U256::from(1);
        let coldkey = U256::from(2);
        register_ok_neuron(netuid, hotkey, coldkey, 0);
        // Give non-zero alpha
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            1.into(),
        );

        let divdends = AlphaBalance::from(123_456_789);
        let incentive = AlphaBalance::ZERO;

        // Hotkey, Incentive, Dividend
        let hotkey_emission = vec![(hotkey, incentive, divdends)];

        let (incentives, dividends) =
            SubtensorModule::calculate_dividends_and_incentives(netuid, hotkey_emission);

        let incentives_total = incentives
            .values()
            .copied()
            .fold(AlphaBalance::ZERO, |acc, x| acc + x);
        let dividends_total =
            AlphaBalance::from(dividends.values().sum::<U96F32>().to_num::<u64>());

        assert_eq!(dividends_total, divdends);
        assert_eq!(incentives_total, AlphaBalance::ZERO);
    });
}

#[test]
fn test_calculate_dividends_and_incentives_only_miners() {
    new_test_ext(1).execute_with(|| {
        let sn_owner_hk = U256::from(0);
        let sn_owner_ck = U256::from(1);
        let netuid = add_dynamic_network(&sn_owner_hk, &sn_owner_ck);

        // Register a single neuron.
        let hotkey = U256::from(1);
        let coldkey = U256::from(2);
        register_ok_neuron(netuid, hotkey, coldkey, 0);
        // Give non-zero alpha
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            1.into(),
        );

        let divdends = AlphaBalance::ZERO;
        let incentive = AlphaBalance::from(123_456_789);

        // Hotkey, Incentive, Dividend
        let hotkey_emission = vec![(hotkey, incentive, divdends)];

        let (incentives, dividends) =
            SubtensorModule::calculate_dividends_and_incentives(netuid, hotkey_emission);

        let incentives_total = incentives
            .values()
            .copied()
            .fold(AlphaBalance::ZERO, |acc, x| acc + x);
        let dividends_total =
            AlphaBalance::from(dividends.values().sum::<U96F32>().to_num::<u64>());

        assert_eq!(incentives_total, incentive);
        assert_eq!(dividends_total, divdends);
    });
}

#[test]
fn test_distribute_emission_no_miners_all_drained() {
    new_test_ext(1).execute_with(|| {
        let netuid = add_dynamic_network(&U256::from(1), &U256::from(2));
        remove_owner_registration_stake(netuid);
        let hotkey = U256::from(3);
        let coldkey = U256::from(4);
        let init_stake = 1;
        SubtensorModule::set_burn(netuid, TaoBalance::from(0));
        register_ok_neuron(netuid, hotkey, coldkey, 0);
        // Give non-zero stake
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            init_stake.into(),
        );
        assert_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey),
            init_stake.into()
        );

        // Set the weight of root TAO to be 0%, so only alpha is effective.

        // Set the emission to be 1 million.
        let emission = AlphaBalance::from(1_000_000);
        // Run drain pending without any miners.
        SubtensorModule::distribute_emission(
            netuid,
            emission.saturating_div(2.into()).into(),
            emission.saturating_div(2.into()).into(),
            AlphaBalance::ZERO,
        );

        // Get the new stake of the hotkey.
        let new_stake = SubtensorModule::get_total_stake_for_hotkey(&hotkey);
        // We expect this neuron to get *all* the emission.
        // Slight epsilon due to rounding (hotkey_take).
        assert_abs_diff_eq!(
            new_stake,
            u64::from(emission + init_stake.into()).into(),
            epsilon = 1.into()
        );
        assert_total_alpha_staked_invariant(netuid);
    });
}

// cargo test --package pallet-subtensor --lib -- tests::coinbase::test_distribute_emission_zero_emission --exact --show-output
#[test]
fn test_distribute_emission_zero_emission() {
    new_test_ext(1).execute_with(|| {
        let netuid = add_dynamic_network_disable_commit_reveal(&U256::from(1), &U256::from(2));
        let hotkey = U256::from(3);
        let coldkey = U256::from(4);
        let miner_hk = U256::from(5);
        let miner_ck = U256::from(6);
        let init_stake: u64 = 100_000_000_000_000;
        let tempo = 2;
        SubtensorModule::set_tempo_unchecked(netuid, tempo);
        // Set weight-set limit to 0.
        SubtensorModule::set_weights_set_rate_limit(netuid, 0);

        register_ok_neuron(netuid, hotkey, coldkey, 0);
        register_ok_neuron(netuid, miner_hk, miner_ck, 0);
        // Give non-zero stake
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            init_stake.into(),
        );
        assert_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey),
            init_stake.into()
        );

        // Set the weight of root TAO to be 0%, so only alpha is effective.

        run_to_block_no_epoch(netuid, 50);

        // Run epoch for initial setup.
        SubtensorModule::epoch(netuid, AlphaBalance::ZERO);

        // Set weights on miner
        assert_ok!(SubtensorModule::set_weights(
            RuntimeOrigin::signed(hotkey),
            netuid,
            vec![0, 1, 2],
            vec![0, 0, 1],
            0,
        ));

        run_to_block_no_epoch(netuid, 50);

        // Clear incentive and dividends.
        Incentive::<Test>::remove(NetUidStorageIndex::from(netuid));
        Dividends::<Test>::remove(netuid);

        // Capture stake right before the zero-emission distribution so the assertion
        // isolates that call (the subnet legitimately accrues emission during the
        // preceding block runs under price-based shares).
        let stake_before_distribute = SubtensorModule::get_total_stake_for_hotkey(&hotkey);

        // Set the emission to be ZERO.
        SubtensorModule::distribute_emission(
            netuid,
            AlphaBalance::ZERO,
            AlphaBalance::ZERO,
            AlphaBalance::ZERO,
        );

        // Get the new stake of the hotkey.
        let new_stake = SubtensorModule::get_total_stake_for_hotkey(&hotkey);
        // We expect the stake to remain unchanged by the zero-emission distribution.
        assert_eq!(new_stake, stake_before_distribute);

        // Check that the incentive and dividends are set by epoch.
        assert!(
            Incentive::<Test>::get(NetUidStorageIndex::from(netuid))
                .iter()
                .map(|p| p.deconstruct())
                .sum::<u16>()
                > 0
        );
        assert!(
            Dividends::<Test>::get(netuid)
                .iter()
                .map(|p| p.deconstruct())
                .sum::<u16>()
                > 0
        );
    });
}

#[test]
fn test_run_coinbase_not_started() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let tempo = 2;

        let sn_owner_hk = U256::from(7);
        let sn_owner_ck = U256::from(8);

        add_network_without_emission_block(netuid, tempo, 0);
        SubtensorModule::set_commit_reveal_weights_enabled(netuid, false);
        assert_eq!(FirstEmissionBlockNumber::<Test>::get(netuid), None);

        SubnetOwner::<Test>::insert(netuid, sn_owner_ck);
        SubnetOwnerHotkey::<Test>::insert(netuid, sn_owner_hk);

        let hotkey = U256::from(3);
        let coldkey = U256::from(4);
        let miner_hk = U256::from(5);
        let miner_ck = U256::from(6);
        let init_stake: u64 = 100_000_000_000_000;
        let tempo = 2;
        SubtensorModule::set_tempo_unchecked(netuid, tempo);
        // Set weight-set limit to 0.
        SubtensorModule::set_weights_set_rate_limit(netuid, 0);

        let reserve = init_stake * 1000;

        register_ok_neuron(netuid, hotkey, coldkey, 0);
        register_ok_neuron(netuid, miner_hk, miner_ck, 0);
        register_ok_neuron(netuid, sn_owner_hk, sn_owner_ck, 0);
        // Give non-zero stake
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            init_stake.into(),
        );
        assert_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey),
            init_stake.into()
        );

        // Set the weight of root TAO to be 0%, so only alpha is effective.

        run_to_block_no_epoch(netuid, 30);

        // Run epoch for initial setup.
        SubtensorModule::epoch(netuid, AlphaBalance::ZERO);

        // Set weights on miner
        assert_ok!(SubtensorModule::set_weights(
            RuntimeOrigin::signed(hotkey),
            netuid,
            vec![0, 1, 2],
            vec![0, 0, 1],
            0,
        ));

        // Clear incentive and dividends.
        Incentive::<Test>::remove(NetUidStorageIndex::from(netuid));
        Dividends::<Test>::remove(netuid);

        // Step so tempo should run.
        next_block_no_epoch(netuid);
        next_block_no_epoch(netuid);
        next_block_no_epoch(netuid);
        let current_block = System::block_number();
        assert!(SubtensorModule::should_run_epoch(netuid, current_block));

        // Run coinbase with emission.
        let emission_credit = SubtensorModule::mint_tao(100_000_000.into());
        SubtensorModule::run_coinbase(emission_credit);

        // We expect that the epoch ran.
        assert_eq!(BlocksSinceLastStep::<Test>::get(netuid), 0);

        // Get the new stake of the hotkey. We expect no emissions.
        let new_stake = SubtensorModule::get_total_stake_for_hotkey(&hotkey);
        // We expect the stake to remain unchanged.
        assert_eq!(new_stake, init_stake.into());

        // Check that the incentive and dividends are set.
        assert!(
            Incentive::<Test>::get(NetUidStorageIndex::from(netuid))
                .iter()
                .map(|p| p.deconstruct())
                .sum::<u16>()
                > 0
        );
        assert!(
            Dividends::<Test>::get(netuid)
                .iter()
                .map(|p| p.deconstruct())
                .sum::<u16>()
                > 0
        );
    });
}

#[test]
fn test_run_coinbase_not_started_start_after() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let tempo = 2;

        let sn_owner_hk = U256::from(7);
        let sn_owner_ck = U256::from(8);

        add_network_without_emission_block(netuid, tempo, 0);
        SubtensorModule::set_commit_reveal_weights_enabled(netuid, false);
        assert_eq!(FirstEmissionBlockNumber::<Test>::get(netuid), None);

        SubnetOwner::<Test>::insert(netuid, sn_owner_ck);
        SubnetOwnerHotkey::<Test>::insert(netuid, sn_owner_hk);

        let hotkey = U256::from(3);
        let coldkey = U256::from(4);
        let miner_hk = U256::from(5);
        let miner_ck = U256::from(6);
        let init_stake: u64 = 100_000_000_000_000;
        let tempo = 2;
        SubtensorModule::set_tempo_unchecked(netuid, tempo);
        // Set weight-set limit to 0.
        SubtensorModule::set_weights_set_rate_limit(netuid, 0);

        register_ok_neuron(netuid, hotkey, coldkey, 0);
        register_ok_neuron(netuid, miner_hk, miner_ck, 0);
        register_ok_neuron(netuid, sn_owner_hk, sn_owner_ck, 0);
        // Give non-zero stake
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            init_stake.into(),
        );
        assert_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey),
            init_stake.into()
        );

        // Set the weight of root TAO to be 0%, so only alpha is effective.

        run_to_block_no_epoch(netuid, 30);

        // Run epoch for initial setup.
        SubtensorModule::epoch(netuid, AlphaBalance::ZERO);

        // Set weights on miner
        assert_ok!(SubtensorModule::set_weights(
            RuntimeOrigin::signed(hotkey),
            netuid,
            vec![0, 1, 2],
            vec![0, 0, 1],
            0,
        ));

        // Clear incentive and dividends.
        Incentive::<Test>::remove(NetUidStorageIndex::from(netuid));
        Dividends::<Test>::remove(netuid);

        // Step so tempo should run.
        next_block_no_epoch(netuid);
        next_block_no_epoch(netuid);
        next_block_no_epoch(netuid);
        let current_block = System::block_number();
        assert!(SubtensorModule::should_run_epoch(netuid, current_block));

        // Run coinbase with emission.
        let emission_credit = SubtensorModule::mint_tao(100_000_000.into());
        SubtensorModule::run_coinbase(emission_credit);
        // We expect that the epoch ran.
        assert_eq!(BlocksSinceLastStep::<Test>::get(netuid), 0);

        let block_number = StartCallDelay::<Test>::get();
        run_to_block_no_epoch(netuid, block_number);

        let current_block = System::block_number();

        // Run start call.
        assert_ok!(SubtensorModule::start_call(
            RuntimeOrigin::signed(sn_owner_ck),
            netuid
        ));
        assert_eq!(
            FirstEmissionBlockNumber::<Test>::get(netuid),
            Some(current_block + 1)
        );

        // Advance the block past `LastEpochBlock + tempo` so the state-based
        // scheduler is due again (the previous `run_coinbase` advanced it).
        next_block_no_epoch(netuid);
        next_block_no_epoch(netuid);
        next_block_no_epoch(netuid);

        // Run coinbase with emission.
        let emission_credit = SubtensorModule::mint_tao(100_000_000.into());
        SubtensorModule::run_coinbase(emission_credit);
        // We expect that the epoch ran.
        assert_eq!(BlocksSinceLastStep::<Test>::get(netuid), 0);

        // Get the new stake of the hotkey. We expect no emissions.
        let new_stake = SubtensorModule::get_total_stake_for_hotkey(&hotkey);
        // We expect the stake to remain unchanged.
        assert!(new_stake > init_stake.into());
        log::info!("new_stake: {new_stake}");
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_drain_alpha_childkey_parentkey_with_burn --exact --show-output --nocapture
#[test]
fn test_drain_alpha_childkey_parentkey_with_burn() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        let parent = U256::from(1);
        let child = U256::from(2);
        let coldkey = U256::from(3);
        let stake_before = AlphaBalance::from(1_000_000_000);
        register_ok_neuron(netuid, child, coldkey, 0);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &parent,
            &coldkey,
            netuid,
            stake_before,
        );
        mock_set_children_no_epochs(netuid, &parent, &[(u64::MAX, child)]);

        // Childkey take is 10%
        ChildkeyTake::<Test>::insert(child, netuid, PerU16::from_parts(u16::MAX / 10));

        let burn_rate = SubtensorModule::get_ck_burn();
        let parent_stake_before = SubtensorModule::get_stake_for_hotkey_on_subnet(&parent, netuid);
        let child_stake_before = SubtensorModule::get_stake_for_hotkey_on_subnet(&child, netuid);

        let pending_alpha = AlphaBalance::from(1_000_000_000);
        SubtensorModule::distribute_emission(
            netuid,
            pending_alpha.saturating_div(2.into()).into(),
            pending_alpha.saturating_div(2.into()).into(),
            AlphaBalance::ZERO,
        );
        let parent_stake_after = SubtensorModule::get_stake_for_hotkey_on_subnet(&parent, netuid);
        let child_stake_after = SubtensorModule::get_stake_for_hotkey_on_subnet(&child, netuid);

        let expected_ck_burn = I96F32::from_num(pending_alpha)
            * I96F32::from_num(9.0 / 10.0)
            * I96F32::from_num(burn_rate);

        let expected_total = I96F32::from_num(pending_alpha) - expected_ck_burn;
        let parent_ratio = (I96F32::from_num(pending_alpha) * I96F32::from_num(9.0 / 10.0)
            - expected_ck_burn)
            / expected_total;
        let child_ratio = (I96F32::from_num(pending_alpha) / I96F32::from_num(10)) / expected_total;

        let expected =
            I96F32::from_num(stake_before) + I96F32::from_num(pending_alpha) * parent_ratio;
        log::info!(
            "expected: {:?}, parent_stake_after: {:?}",
            expected.to_num::<u64>(),
            parent_stake_after
        );

        close(
            expected.to_num::<u64>(),
            parent_stake_after.into(),
            3_000_000,
        );
        let expected = I96F32::from_num(u64::from(pending_alpha)) * child_ratio;
        close(
            expected.to_num::<u64>(),
            child_stake_after.into(),
            3_000_000,
        );
    });
}

#[test]
fn test_incentive_is_autostaked_to_owner_destination() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_ck = U256::from(0);
        let subnet_owner_hk = U256::from(1);

        let miner_ck = U256::from(10);
        let miner_hk = U256::from(11);
        let dest_hk = U256::from(12);

        Owner::<Test>::insert(miner_hk, miner_ck);
        Owner::<Test>::insert(dest_hk, miner_ck);
        OwnedHotkeys::<Test>::insert(miner_ck, vec![miner_hk, dest_hk]);

        let netuid = add_dynamic_network(&subnet_owner_hk, &subnet_owner_ck);

        Uids::<Test>::insert(netuid, miner_hk, 1);
        Uids::<Test>::insert(netuid, dest_hk, 2);

        // Set autostake destination for the miner's coldkey
        assert_ok!(SubtensorModule::set_coldkey_auto_stake_hotkey(
            RuntimeOrigin::signed(miner_ck),
            netuid,
            dest_hk,
        ));

        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_on_subnet(&miner_hk, netuid),
            0.into()
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_on_subnet(&dest_hk, netuid),
            0.into()
        );

        // Distribute an incentive to the miner hotkey
        let mut incentives: BTreeMap<U256, AlphaBalance> = BTreeMap::new();
        let incentive: AlphaBalance = 10_000_000u64.into();
        incentives.insert(miner_hk, incentive);

        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            AlphaBalance::ZERO, // owner_cut
            incentives,
            BTreeMap::new(), // alpha_dividends
        );

        // Expect the stake to land on the destination hotkey (not the original miner hotkey)
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_on_subnet(&miner_hk, netuid),
            0.into()
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_on_subnet(&dest_hk, netuid),
            incentive
        );
    });
}

#[test]
fn test_incentive_goes_to_hotkey_when_no_autostake_destination() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_ck = U256::from(0);
        let subnet_owner_hk = U256::from(1);

        let miner_ck = U256::from(20);
        let miner_hk = U256::from(21);

        Owner::<Test>::insert(miner_hk, miner_ck);
        OwnedHotkeys::<Test>::insert(miner_ck, vec![miner_hk]);

        let netuid = add_dynamic_network(&subnet_owner_hk, &subnet_owner_ck);

        Uids::<Test>::insert(netuid, miner_hk, 1);

        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_on_subnet(&miner_hk, netuid),
            0.into()
        );

        // Distribute an incentive to the miner hotkey
        let mut incentives: BTreeMap<U256, AlphaBalance> = BTreeMap::new();
        let incentive: AlphaBalance = 5_000_000u64.into();
        incentives.insert(miner_hk, incentive);

        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            AlphaBalance::ZERO, // owner_cut
            incentives,
            BTreeMap::new(), // alpha_dividends
        );

        // With no autostake destination, the incentive should be staked to the original hotkey
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_on_subnet(&miner_hk, netuid),
            incentive
        );
    });
}

#[test]
fn test_coinbase_subnets_with_no_reg_get_no_emission() {
    new_test_ext(1).execute_with(|| {
        let zero = U96F32::saturating_from_num(0);
        let netuid0 = add_dynamic_network(&U256::from(1), &U256::from(2));
        let netuid1 = add_dynamic_network(&U256::from(3), &U256::from(4));

        // Setup initial state
        SubtokenEnabled::<Test>::insert(netuid0, true);
        SubtokenEnabled::<Test>::insert(netuid1, true);
        FirstEmissionBlockNumber::<Test>::insert(netuid0, 0);
        FirstEmissionBlockNumber::<Test>::insert(netuid1, 0);
        // Explicitly allow registration for both subnets
        NetworkRegistrationAllowed::<Test>::insert(netuid0, true);
        NetworkRegistrationAllowed::<Test>::insert(netuid1, true);
        NetworkPowRegistrationAllowed::<Test>::insert(netuid0, false);
        NetworkPowRegistrationAllowed::<Test>::insert(netuid1, true);

        // Note that netuid0 has only one method allowed
        // And, netuid1 has *both* methods allowed
        // Both should be in the list.
        let subnets_to_emit_to_0 = SubtensorModule::get_subnets_to_emit_to(&[netuid0, netuid1]);
        // Check that both subnets are in the list
        assert_eq!(subnets_to_emit_to_0.len(), 2);
        assert!(subnets_to_emit_to_0.contains(&netuid0));
        assert!(subnets_to_emit_to_0.contains(&netuid1));

        // Disabled registration of both methods on ONLY netuid0
        NetworkRegistrationAllowed::<Test>::insert(netuid0, false);
        NetworkPowRegistrationAllowed::<Test>::insert(netuid0, false);

        // Check that netuid0 is not in the list
        let subnets_to_emit_to_1 = SubtensorModule::get_subnets_to_emit_to(&[netuid0, netuid1]);
        assert_eq!(subnets_to_emit_to_1.len(), 1);
        assert!(!subnets_to_emit_to_1.contains(&netuid0));
        // Netuid1 still in the list
        assert!(subnets_to_emit_to_1.contains(&netuid1));
    });
}

#[test]
fn test_coinbase_drain_pending_increments_blockssincelaststep() {
    new_test_ext(1).execute_with(|| {
        let zero = U96F32::saturating_from_num(0);
        let netuid0 = add_dynamic_network(&U256::from(1), &U256::from(2));

        let blocks_since_last_step_before = BlocksSinceLastStep::<Test>::get(netuid0);

        // Check that blockssincelaststep is incremented
        SubtensorModule::drain_pending(&[netuid0], 1);

        let blocks_since_last_step_after = BlocksSinceLastStep::<Test>::get(netuid0);
        assert!(blocks_since_last_step_after > blocks_since_last_step_before);
        assert_eq!(
            blocks_since_last_step_after,
            blocks_since_last_step_before + 1
        );
    });
}

#[test]
fn test_coinbase_drain_pending_caps_blockssincelaststep_when_epoch_is_deferred() {
    new_test_ext(1).execute_with(|| {
        let netuid = add_dynamic_network(&U256::from(1), &U256::from(2));
        let tempo = 1;
        Tempo::<Test>::insert(netuid, tempo);
        PendingEpochAt::<Test>::insert(netuid, 1);
        SubtensorModule::set_max_epochs_per_block(0);

        for block in 1..=10 {
            SubtensorModule::drain_pending(&[netuid], block);
        }

        assert_eq!(
            BlocksSinceLastStep::<Test>::get(netuid),
            u64::from(tempo) + 1
        );
        assert!(SubtensorModule::should_run_epoch(netuid, 11));
    });
}

#[test]
fn test_coinbase_drain_pending_caps_blockssincelaststep_for_inconsistent_epoch() {
    new_test_ext(1).execute_with(|| {
        let netuid = add_dynamic_network(&U256::from(1), &U256::from(2));
        let tempo = 1;
        Tempo::<Test>::insert(netuid, tempo);
        PendingEpochAt::<Test>::insert(netuid, 1);

        let duplicate_hotkey = U256::from(99);
        Keys::<Test>::insert(netuid, 0, duplicate_hotkey);
        Keys::<Test>::insert(netuid, 1, duplicate_hotkey);
        assert!(!SubtensorModule::is_epoch_input_state_consistent(netuid));

        for block in 1..=10 {
            SubtensorModule::drain_pending(&[netuid], block);
        }

        assert_eq!(
            BlocksSinceLastStep::<Test>::get(netuid),
            u64::from(tempo) + 1
        );
        assert!(SubtensorModule::should_run_epoch(netuid, 11));
    });
}

#[test]
fn test_should_run_epoch_uses_subnet_tempo_for_step_age_safety_net() {
    new_test_ext(1).execute_with(|| {
        let netuid = add_dynamic_network(&U256::from(1), &U256::from(2));
        let tempo = 1;
        Tempo::<Test>::insert(netuid, tempo);
        LastEpochBlock::<Test>::insert(netuid, 100);
        PendingEpochAt::<Test>::insert(netuid, 0);
        BlocksSinceLastStep::<Test>::insert(netuid, u64::from(tempo) + 1);

        assert!(SubtensorModule::should_run_epoch(netuid, 2));
    });
}

#[test]
fn test_coinbase_drain_pending_resets_blockssincelaststep() {
    new_test_ext(1).execute_with(|| {
        let zero = U96F32::saturating_from_num(0);
        let netuid0 = add_dynamic_network(&U256::from(1), &U256::from(2));
        Tempo::<Test>::insert(netuid0, 100);
        LastEpochBlock::<Test>::insert(netuid0, 0);
        let block_number = 102;
        assert!(SubtensorModule::should_run_epoch(netuid0, block_number));

        let blocks_since_last_step_before = 12345678;
        BlocksSinceLastStep::<Test>::insert(netuid0, blocks_since_last_step_before);
        LastMechansimStepBlock::<Test>::insert(netuid0, 12345); // garbage value

        // Check that blockssincelaststep is reset to 0 on tempo
        SubtensorModule::drain_pending(&[netuid0], block_number);

        let blocks_since_last_step_after = BlocksSinceLastStep::<Test>::get(netuid0);
        assert_eq!(blocks_since_last_step_after, 0);
        assert_eq!(LastMechansimStepBlock::<Test>::get(netuid0), 12345);
    });
}

#[test]
fn test_coinbase_drain_pending_gets_counters_and_resets_them() {
    new_test_ext(1).execute_with(|| {
        let zero = U96F32::saturating_from_num(0);
        let netuid0 = add_dynamic_network(&U256::from(1), &U256::from(2));
        Tempo::<Test>::insert(netuid0, 100);
        LastEpochBlock::<Test>::insert(netuid0, 0);
        let block_number = 102;
        assert!(SubtensorModule::should_run_epoch(netuid0, block_number));

        let pending_server_em = AlphaBalance::from(123434534);
        let pending_validator_em = AlphaBalance::from(111111);
        let pending_owner_cut = AlphaBalance::from(12345678);

        PendingServerEmission::<Test>::insert(netuid0, pending_server_em);
        PendingValidatorEmission::<Test>::insert(netuid0, pending_validator_em);
        PendingOwnerCut::<Test>::insert(netuid0, pending_owner_cut);

        let emissions_to_distribute = SubtensorModule::drain_pending(&[netuid0], block_number);
        assert_eq!(emissions_to_distribute.len(), 1);
        assert_eq!(
            emissions_to_distribute[&netuid0],
            (pending_server_em, pending_validator_em, pending_owner_cut)
        );

        // Check that the pending emissions are reset
        assert_eq!(
            PendingServerEmission::<Test>::get(netuid0),
            AlphaBalance::ZERO
        );
        assert_eq!(
            PendingValidatorEmission::<Test>::get(netuid0),
            AlphaBalance::ZERO
        );
        assert_eq!(PendingOwnerCut::<Test>::get(netuid0), AlphaBalance::ZERO);
    });
}

#[test]
fn test_coinbase_emit_to_subnets_splits_pending_emission() {
    new_test_ext(1).execute_with(|| {
        let zero = U96F32::saturating_from_num(0);
        let netuid0 = add_dynamic_network(&U256::from(1), &U256::from(2));
        // Set owner cut to ~10%
        set_subnet_owner_cut_for_test(netuid0, u16::MAX / 10);

        let tao_emission = U96F32::saturating_from_num(12345678);
        let subnet_emissions = BTreeMap::from([(netuid0, tao_emission)]);

        let alpha_emission = U96F32::saturating_from_num(
            SubtensorModule::get_block_emission_for_issuance(
                SubtensorModule::get_alpha_issuance(netuid0).into(),
            )
            .unwrap_or(0),
        );
        // ==== Run the emit to subnets =====
        let credit = SubtensorModule::mint_tao(12345678.into());
        SubtensorModule::emit_to_subnets(&[netuid0], &subnet_emissions, credit);

        // Find the owner cut expected
        let owner_cut: U96F32 = SubtensorModule::get_float_subnet_owner_emission_cut(netuid0);
        let owner_cut_expected: U96F32 = owner_cut.saturating_mul(alpha_emission);
        log::info!("owner_cut_expected: {owner_cut_expected:?}");
        log::info!("alpha_emission: {alpha_emission:?}");
        log::info!("owner_cut: {owner_cut:?}");

        // ===== Check that the pending emissions are set correctly =====
        // Owner cut is as expected
        assert_abs_diff_eq!(
            PendingOwnerCut::<Test>::get(netuid0).to_u64(),
            owner_cut_expected.saturating_to_num::<u64>(),
            epsilon = 200_u64
        );
        // Should be alpha_emission minus the owner cut,
        assert_abs_diff_eq!(
            PendingServerEmission::<Test>::get(netuid0).to_u64(),
            alpha_emission
                .saturating_sub(owner_cut_expected)
                .saturating_div(U96F32::saturating_from_num(2))
                .saturating_to_num::<u64>(),
            epsilon = 200_u64
        );
        // Silt: no root carve-out; validators get the other half.
        assert_abs_diff_eq!(
            PendingValidatorEmission::<Test>::get(netuid0).to_u64(),
            alpha_emission
                .saturating_sub(owner_cut_expected)
                .saturating_div(U96F32::saturating_from_num(2))
                .saturating_to_num::<u64>(),
            epsilon = 200_u64
        );
    });
}

// cargo test --package pallet-subtensor --lib -- tests::coinbase::test_disabling_owner_cut_sends_subnet_emission_to_miners_and_validators --exact --nocapture
#[test]
fn test_disabling_owner_cut_sends_subnet_emission_to_miners_and_validators() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1001);
        let subnet_owner_hotkey = U256::from(1002);
        let validator_coldkey = U256::from(1);
        let validator_hotkey = U256::from(2);
        let miner_coldkey = U256::from(5);
        let miner_hotkey = U256::from(6);
        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        LastEpochBlock::<Test>::insert(netuid, SubtensorModule::get_current_block_as_u64());
        let subnet_tempo = 10;
        let stake = 100_000_000_000u64;

        SubtensorModule::set_tempo_unchecked(netuid, subnet_tempo);

        register_ok_neuron(netuid, validator_hotkey, validator_coldkey, 0);
        register_ok_neuron(netuid, miner_hotkey, miner_coldkey, 1);

        add_balance_to_coldkey_account(
            &validator_coldkey,
            TaoBalance::from(stake) + ExistentialDeposit::get(),
        );

        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(validator_coldkey),
            validator_hotkey,
            netuid,
            stake.into()
        ));

        SubtensorModule::set_weights_set_rate_limit(netuid, 0);
        SubtensorModule::set_max_allowed_validators(netuid, 1);
        step_block(subnet_tempo);

        // Owner slot zero: the owner cut is disabled.
        set_subnet_owner_cut_for_test(netuid, 0);

        let owner_uid =
            SubtensorModule::get_uid_for_net_and_hotkey(netuid, &subnet_owner_hotkey).unwrap();
        let validator_uid =
            SubtensorModule::get_uid_for_net_and_hotkey(netuid, &validator_hotkey).unwrap();
        let miner_uid = SubtensorModule::get_uid_for_net_and_hotkey(netuid, &miner_hotkey).unwrap();
        let uid_count = [
            owner_uid as usize,
            validator_uid as usize,
            miner_uid as usize,
        ]
        .into_iter()
        .max()
        .unwrap()
            + 1;

        Weights::<Test>::insert(
            NetUidStorageIndex::from(netuid),
            validator_uid,
            vec![(miner_uid, 0xFFFF)],
        );
        BlockAtRegistration::<Test>::set(netuid, owner_uid, 1);
        BlockAtRegistration::<Test>::set(netuid, validator_uid, 1);
        BlockAtRegistration::<Test>::set(netuid, miner_uid, 1);
        LastUpdate::<Test>::set(NetUidStorageIndex::from(netuid), vec![2; uid_count]);
        Kappa::<Test>::set(netuid, u16::MAX / 5);
        ActivityCutoff::<Test>::set(netuid, u16::MAX);
        let mut validator_permit = vec![false; uid_count];
        validator_permit[validator_uid as usize] = true;
        ValidatorPermit::<Test>::insert(netuid, validator_permit);

        let owner_stake_before = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &subnet_owner_hotkey,
            &subnet_owner_coldkey,
            netuid,
        );
        let validator_stake_before = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &validator_hotkey,
            &validator_coldkey,
            netuid,
        );
        let miner_stake_before = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &miner_hotkey,
            &miner_coldkey,
            netuid,
        );

        // Disabling owner cut removes the subnet owner from emission distribution, so the
        // subnet emission is fully distributed across the validator and miner paths instead.
        step_block(subnet_tempo);

        let owner_stake_after = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &subnet_owner_hotkey,
            &subnet_owner_coldkey,
            netuid,
        );
        let validator_stake_after = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &validator_hotkey,
            &validator_coldkey,
            netuid,
        );
        let miner_stake_after = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &miner_hotkey,
            &miner_coldkey,
            netuid,
        );

        assert_eq!(owner_stake_after, owner_stake_before);
        assert!(validator_stake_after > validator_stake_before);
        assert!(miner_stake_after > miner_stake_before);
        assert_eq!(PendingOwnerCut::<Test>::get(netuid), AlphaBalance::ZERO);
        assert!(
            Lock::<Test>::iter_prefix((subnet_owner_coldkey, netuid))
                .next()
                .is_none()
        );
    });
}

// SKIP_WASM_BUILD=1 RUST_LOG=debug cargo test --package pallet-subtensor --lib -- tests::coinbase::test_pending_emission_start_call_not_done --exact --show-output --nocapture
#[test]
fn test_pending_emission_start_call_not_done() {
    new_test_ext(1).execute_with(|| {
        let validator_coldkey = U256::from(1);
        let validator_hotkey = U256::from(2);
        let subnet_tempo = 10;
        let stake: u64 = 100_000_000_000;

        // Add network, register hotkeys, and setup network parameters
        let owner_hotkey = U256::from(10);
        let owner_coldkey = U256::from(11);
        let netuid = add_dynamic_network(&owner_hotkey, &owner_coldkey);
        // Remove FirstEmissionBlockNumber
        FirstEmissionBlockNumber::<Test>::remove(netuid);
        Tempo::<Test>::insert(netuid, subnet_tempo);

        register_ok_neuron(netuid, validator_hotkey, validator_coldkey, 0);
        add_balance_to_coldkey_account(
            &validator_coldkey,
            TaoBalance::from(stake) + ExistentialDeposit::get(),
        );
        SubtensorModule::set_weights_set_rate_limit(netuid, 0);
        step_block(subnet_tempo);
        set_subnet_owner_cut_for_test(netuid, u16::MAX / 10);
        // There are two validators and three neurons
        MaxAllowedUids::<Test>::set(netuid, 3);
        SubtensorModule::set_max_allowed_validators(netuid, 2);

        // Set moving price > 1.0
        // Set price > 1.0
        let tao = TaoBalance::from(10_000_000_000_u64);
        let alpha = AlphaBalance::from(1_000_000_000_u64);

        SubnetMovingPrice::<Test>::insert(netuid, I96F32::from_num(2));

        // !!! Check that the subnet FirstEmissionBlockNumber is None -- no entry
        assert!(FirstEmissionBlockNumber::<Test>::get(netuid).is_none());

        // Run run_coinbase until emissions are accumulated
        step_block(subnet_tempo - 2);

        // Verify that all pending emissions are zero
        assert_eq!(
            PendingServerEmission::<Test>::get(netuid),
            AlphaBalance::ZERO
        );
        assert_eq!(
            PendingValidatorEmission::<Test>::get(netuid),
            AlphaBalance::ZERO
        );
    });
}

#[test]
fn test_null_epoch_cap_matches_reveal_deferral_and_emission_drain() {
    new_test_ext(1).execute_with(|| {
        SubtensorModule::set_max_epochs_per_block(2);
        let subnets = vec![NetUid::from(1), NetUid::from(2), NetUid::from(3)];
        for &netuid in &subnets {
            add_network(netuid, 100, 0);
            PendingEpochAt::<Test>::insert(netuid, 1);
            PendingServerEmission::<Test>::insert(netuid, AlphaBalance::from(7u64));
        }
        SubtensorModule::set_epoch_consensus(subnets[0], EpochConsensus::Null);
        let deferred = SubtensorModule::epochs_deferred_this_block(&subnets, 1);
        assert_eq!(deferred, subnets[1..].iter().copied().collect());
        let drained = SubtensorModule::drain_pending(&subnets, 1);
        assert_eq!(
            drained.keys().copied().collect::<Vec<_>>(),
            vec![subnets[0]]
        );
        for &netuid in &subnets[1..] {
            assert_eq!(
                PendingServerEmission::<Test>::get(netuid),
                AlphaBalance::from(7u64)
            );
            assert_eq!(PendingEpochAt::<Test>::get(netuid), 2);
        }

        // A future Null epoch must not reduce the configured Yuma capacity.
        PendingEpochAt::<Test>::insert(subnets[0], 100);
        for &netuid in &subnets[1..] {
            PendingEpochAt::<Test>::insert(netuid, 1);
        }
        assert!(SubtensorModule::epochs_deferred_this_block(&subnets, 1).is_empty());
        let drained = SubtensorModule::drain_pending(&subnets, 1);
        assert_eq!(drained.keys().copied().collect::<Vec<_>>(), subnets[1..]);
    });
}

// A due Null subnet settles alone in its block. A subnet earlier in `NetworksAdded` order
// that is due in every block must not keep that slot: the Null subnet would stay due, the
// cap would stay at 1, and every later subnet would starve.
#[test]
fn test_due_null_epoch_takes_slot_before_earlier_due_subnets() {
    new_test_ext(1).execute_with(|| {
        SubtensorModule::set_max_epochs_per_block(8);
        let front = NetUid::from(1);
        let null = NetUid::from(2);
        let later = NetUid::from(3);
        add_network(front, 1, 0);
        add_network(null, 100, 0);
        add_network(later, 100, 0);
        SubtensorModule::set_epoch_consensus(null, EpochConsensus::Null);
        // All three are due in block 1; `front` (tempo 1) is due again in every block.
        for &netuid in &[front, null, later] {
            PendingEpochAt::<Test>::insert(netuid, 1);
        }
        let subnets = vec![front, null, later];

        // Block 1: the Null epoch runs alone and the others wait one block.
        System::set_block_number(1);
        assert_eq!(
            SubtensorModule::epochs_deferred_this_block(&subnets, 1),
            [front, later].into_iter().collect()
        );
        let drained = SubtensorModule::drain_pending(&subnets, 1);
        assert_eq!(drained.keys().copied().collect::<Vec<_>>(), vec![null]);
        assert!(SubtensorModule::ensure_admin_window_open(null).is_ok());

        // Block 2: no Null epoch is due, so the configured cap applies again.
        System::set_block_number(2);
        assert!(SubtensorModule::epochs_deferred_this_block(&subnets, 2).is_empty());
        let drained = SubtensorModule::drain_pending(&subnets, 2);
        assert_eq!(
            drained.keys().copied().collect::<Vec<_>>(),
            vec![front, later]
        );

        // Every subnet keeps stepping, no due epoch waits more than one block, and the
        // reveal path predicts every deferral.
        for block in 3..=1_000u64 {
            System::set_block_number(block);
            let predicted = SubtensorModule::epochs_deferred_this_block(&subnets, block);
            SubtensorModule::drain_pending(&subnets, block);
            let deferred: alloc::collections::BTreeSet<NetUid> = subnets
                .iter()
                .copied()
                .filter(|netuid| PendingEpochAt::<Test>::get(*netuid) == block + 1)
                .collect();
            assert_eq!(predicted, deferred, "block {block}");
            // An epoch deferred once has waited `tempo` blocks; a second deferral would exceed it.
            for &netuid in &subnets {
                let waited = block - LastEpochBlock::<Test>::get(netuid);
                assert!(
                    waited <= u64::from(SubtensorModule::get_tempo(netuid)),
                    "netuid {netuid} at block {block}"
                );
            }
        }
        // `null` ran in blocks 1, 101, ..., 901 and `later` one block after each of them;
        // `front` ran in all remaining blocks.
        assert_eq!(SubnetEpochIndex::<Test>::get(null), 10);
        assert_eq!(SubnetEpochIndex::<Test>::get(later), 10);
        assert_eq!(SubnetEpochIndex::<Test>::get(front), 990);
    });
}

// Due Null subnets each settle alone, in consecutive blocks, ahead of the Yuma subnets that
// were due with them.
#[test]
fn test_due_null_epochs_settle_in_consecutive_blocks() {
    new_test_ext(1).execute_with(|| {
        SubtensorModule::set_max_epochs_per_block(8);
        let subnets: Vec<NetUid> = (1..=4u16).map(NetUid::from).collect();
        for &netuid in &subnets {
            add_network(netuid, 100, 0);
            PendingEpochAt::<Test>::insert(netuid, 1);
        }
        SubtensorModule::set_epoch_consensus(subnets[1], EpochConsensus::Null);
        SubtensorModule::set_epoch_consensus(subnets[3], EpochConsensus::Null);

        let expected = [
            vec![subnets[1]],
            vec![subnets[3]],
            vec![subnets[0], subnets[2]],
        ];
        for (block, ran) in (1u64..).zip(expected) {
            System::set_block_number(block);
            let drained = SubtensorModule::drain_pending(&subnets, block);
            assert_eq!(
                drained.keys().copied().collect::<Vec<_>>(),
                ran,
                "block {block}"
            );
        }
    });
}

#[test]
fn test_epochs_deferred_this_block_respects_cap() {
    new_test_ext(1).execute_with(|| {
        let cap = SubtensorModule::get_max_epochs_per_block() as usize;
        let n = cap + 2;

        for i in 0..n {
            let netuid = NetUid::from((i + 1) as u16);
            add_network(netuid, 100, 0);
            // Force "due this block".
            PendingEpochAt::<Test>::insert(netuid, 1);
        }

        let block = SubtensorModule::get_current_block_as_u64();
        let subnets: Vec<NetUid> = SubtensorModule::get_all_subnet_netuids()
            .into_iter()
            .filter(|x| *x != NetUid::ROOT)
            .collect();

        // All `n` subnets are due, but only `cap` may fire — the rest are deferred.
        let deferred = SubtensorModule::epochs_deferred_this_block(&subnets, block);
        assert_eq!(
            deferred.len(),
            n - cap,
            "exactly the due subnets beyond MaxEpochsPerBlock are deferred"
        );
        for netuid in &deferred {
            assert!(SubtensorModule::should_run_epoch(*netuid, block));
        }
    });
}

// Regression test for the dynamic-tempo / CR-v3 interaction: when a subnet's epoch
// is deferred by the per-block cap, its timelock reveal must be held back to the
// deferred fire-block (not run on the originally-scheduled block, which would
// surface weights before the epoch consumes them).
//
// Crypto-free probe: the reveal path removes *expired* commits only when it runs
// for a subnet, so a retained expired (epoch-0) commit means the reveal was skipped.
#[test]
fn test_reveal_crv3_defers_with_capped_epoch() {
    new_test_ext(1).execute_with(|| {
        let cap = SubtensorModule::get_max_epochs_per_block() as usize;
        let n = cap + 2;
        let mec0 = subtensor_runtime_common::MechId::from(0);

        for i in 0..n {
            let netuid = NetUid::from((i + 1) as u16);
            add_network(netuid, 100, 0);
            PendingEpochAt::<Test>::insert(netuid, 1); // due this block
            SubnetEpochIndex::<Test>::insert(netuid, 10); // cur_epoch >> reveal_period
            // Plant an expired commit at epoch 0 (field types inferred from the queue).
            let idx = SubtensorModule::get_mechanism_storage_index(netuid, mec0);
            TimelockedWeightCommits::<Test>::mutate(idx, 0u64, |q| {
                q.push_back((U256::from(1u64), 0u64, Default::default(), 0u64));
            });
        }

        let subnets: Vec<NetUid> = SubtensorModule::get_all_subnet_netuids()
            .into_iter()
            .filter(|x| *x != NetUid::ROOT)
            .collect();

        let still_holds = |netuid: NetUid| -> bool {
            let idx = SubtensorModule::get_mechanism_storage_index(netuid, mec0);
            TimelockedWeightCommits::<Test>::contains_key(idx, 0u64)
        };
        let retained = |subnets: &[NetUid]| subnets.iter().filter(|n| still_holds(**n)).count();

        // --- Phase 1: cap-deferred subnets must NOT reveal this block.
        SubtensorModule::reveal_crv3_commits();
        assert_eq!(
            retained(&subnets),
            n - cap,
            "only cap-deferred subnets keep their commit (their reveal was skipped)"
        );

        let deferred: Vec<NetUid> = subnets
            .iter()
            .copied()
            .filter(|n| still_holds(*n))
            .collect();

        // --- Phase 2: drop the cap pressure so only the deferred subnets are due;
        // they should now reveal (and clean their expired commit).
        for netuid in &subnets {
            if !deferred.contains(netuid) {
                PendingEpochAt::<Test>::insert(*netuid, 0);
                LastEpochBlock::<Test>::insert(*netuid, 1); // blocks_since < tempo => not due
            }
        }
        SubtensorModule::reveal_crv3_commits();
        assert_eq!(
            retained(&subnets),
            0,
            "deferred subnets reveal once they actually fire"
        );
    });
}

// SKIP_WASM_BUILD=1 cargo test -p pallet-subtensor --lib alpha_dividends -- --nocapture
#[test]
fn test_alpha_dividends_release_collateral_on_full_emission() {
    new_test_ext(1).execute_with(|| {
        let owner_ck = U256::from(10);
        let owner_hk = U256::from(11);
        let sn_owner_ck = U256::from(0);
        let sn_owner_hk = U256::from(1);

        Owner::<Test>::insert(owner_hk, owner_ck);
        OwnedHotkeys::<Test>::insert(owner_ck, vec![owner_hk]);

        let netuid = add_dynamic_network(&sn_owner_hk, &sn_owner_ck);
        Uids::<Test>::insert(netuid, owner_hk, 1);
        Delegates::<Test>::insert(owner_hk, PerU16::from_parts(u16::MAX / 2));

        let locked: AlphaBalance = 5_000_000u64.into();
        MinerCollateral::<Test>::insert(
            (netuid, owner_hk, owner_ck),
            MinerCollateralState {
                locked,
                drain_ratio: U64F64::from_num(1),
                min_locked: AlphaBalance::ZERO,
                earned: AlphaBalance::ZERO,
            },
        );
        ColdkeyMinerCollateral::<Test>::insert(netuid, owner_ck, locked);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &owner_hk, &owner_ck, netuid, locked,
        );
        let stake_before = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &owner_hk, &owner_ck, netuid,
        );
        let available_before =
            SubtensorModule::available_to_unstake_from_hotkey(&owner_ck, &owner_hk, netuid);
        assert_eq!(stake_before, locked);
        assert_eq!(available_before, AlphaBalance::ZERO);

        let dividend: U96F32 = U96F32::from_num(1_000_000u64);
        let mut alpha_dividends: BTreeMap<U256, U96F32> = BTreeMap::new();
        alpha_dividends.insert(owner_hk, dividend);

        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            AlphaBalance::ZERO,
            BTreeMap::new(),
            alpha_dividends,
        );

        let alpha_take = SubtensorModule::get_hotkey_take_float(&owner_hk).saturating_mul(dividend);
        let take: AlphaBalance = alpha_take.saturating_to_num::<u64>().into();
        let nominator: AlphaBalance = dividend
            .saturating_sub(alpha_take)
            .saturating_to_num::<u64>()
            .into();
        let state =
            MinerCollateral::<Test>::get((netuid, owner_hk, owner_ck)).expect("still locked");
        let released: AlphaBalance = 1_000_000u64.into();
        assert_eq!(state.locked, locked.saturating_sub(released));
        assert_eq!(state.earned, 1_000_000u64.into());
        assert_eq!(
            AlphaDividendsPerSubnet::<Test>::get(netuid, owner_hk),
            nominator
        );

        let stake_after = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &owner_hk, &owner_ck, netuid,
        );
        let available_after =
            SubtensorModule::available_to_unstake_from_hotkey(&owner_ck, &owner_hk, netuid);

        // Collateral is already included in stake. Releasing it only reclassifies alpha from
        // locked to withdrawable; decreasing stake here would destroy alpha because no sale or
        // payout accompanies the release. Total stake therefore changes only by this dividend.
        let credited_dividend = take.saturating_add(nominator);
        assert_eq!(stake_after, stake_before.saturating_add(credited_dividend));
        assert_eq!(
            available_after,
            available_before
                .saturating_add(credited_dividend)
                .saturating_add(released)
        );
    });
}

#[test]
fn test_alpha_dividends_floor_capture_only_from_take() {
    new_test_ext(1).execute_with(|| {
        let owner_ck = U256::from(20);
        let owner_hk = U256::from(21);
        let sn_owner_ck = U256::from(0);
        let sn_owner_hk = U256::from(1);

        Owner::<Test>::insert(owner_hk, owner_ck);
        OwnedHotkeys::<Test>::insert(owner_ck, vec![owner_hk]);

        let netuid = add_dynamic_network(&sn_owner_hk, &sn_owner_ck);
        Uids::<Test>::insert(netuid, owner_hk, 1);
        Delegates::<Test>::insert(owner_hk, PerU16::from_parts(u16::MAX / 2));

        let locked: AlphaBalance = 100u64.into();
        let min_locked: AlphaBalance = 10_000_000u64.into();
        MinerCollateral::<Test>::insert(
            (netuid, owner_hk, owner_ck),
            MinerCollateralState {
                locked,
                drain_ratio: U64F64::from_num(1),
                min_locked,
                earned: AlphaBalance::ZERO,
            },
        );
        ColdkeyMinerCollateral::<Test>::insert(netuid, owner_ck, locked);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &owner_hk,
            &owner_ck,
            netuid,
            1_000_000u64.into(),
        );
        let owner_stake_before = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &owner_hk, &owner_ck, netuid,
        );

        let dividend: U96F32 = U96F32::from_num(1_000_000u64);
        let alpha_take = SubtensorModule::get_hotkey_take_float(&owner_hk).saturating_mul(dividend);
        let take: AlphaBalance = alpha_take.saturating_to_num::<u64>().into();
        let nominator: AlphaBalance = dividend
            .saturating_sub(alpha_take)
            .saturating_to_num::<u64>()
            .into();
        let mut alpha_dividends: BTreeMap<U256, U96F32> = BTreeMap::new();
        alpha_dividends.insert(owner_hk, dividend);

        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            AlphaBalance::ZERO,
            BTreeMap::new(),
            alpha_dividends,
        );

        let state =
            MinerCollateral::<Test>::get((netuid, owner_hk, owner_ck)).expect("still locked");
        assert_eq!(state.locked, locked.saturating_add(take));
        assert_eq!(state.earned, 1_000_000u64.into());
        assert_eq!(
            AlphaDividendsPerSubnet::<Test>::get(netuid, owner_hk),
            nominator
        );

        let owner_stake_after = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &owner_hk, &owner_ck, netuid,
        );
        let gained = owner_stake_after.saturating_sub(owner_stake_before);
        assert!(
            gained >= 999_999u64.into() && gained <= 1_000_000u64.into(),
            "unexpected owner stake gain: {gained:?}"
        );
    });
}

// Nominator dividends paid to a hotkey whose share pool has no members must not be left
// unowned in `TotalHotkeyAlpha`, where the next depositor would be quoted all of them.
// PROTECTED_REGRESSION: nominator dividends to memberless pool go to owner; changes require explicit human approval.
#[test]
fn test_nominator_dividends_to_memberless_pool_go_to_owner() {
    new_test_ext(1).execute_with(|| {
        let owner_hk = U256::from(1);
        let owner_ck = U256::from(2);
        let validator_hk = U256::from(10);
        let validator_ck = U256::from(11);
        let depositor = U256::from(99);

        let netuid = add_dynamic_network(&owner_hk, &owner_ck);
        register_ok_neuron(netuid, validator_hk, validator_ck, 0);
        // A 0% take routes the whole dividend to the nominator path.
        Delegates::<Test>::insert(validator_hk, PerU16::from_parts(0));
        assert!(!SubtensorModule::hotkey_share_pool_has_members(
            &validator_hk,
            netuid
        ));

        let divs: u64 = 1_000_000_000;
        let mut alpha_dividends: BTreeMap<U256, U96F32> = BTreeMap::new();
        alpha_dividends.insert(validator_hk, U96F32::saturating_from_num(divs));
        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            AlphaBalance::ZERO,
            BTreeMap::new(),
            alpha_dividends,
        );

        // The dividend is owned by the hotkey's owner and the pool now has members.
        assert_eq!(
            TotalHotkeyAlpha::<Test>::get(validator_hk, netuid).to_u64(),
            divs
        );
        assert!(SubtensorModule::hotkey_share_pool_has_members(
            &validator_hk,
            netuid
        ));
        let owner_quote = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &validator_hk,
            &validator_ck,
            netuid,
        );
        assert_eq!(owner_quote.to_u64(), divs);
        assert_eq!(
            AlphaDividendsPerSubnet::<Test>::get(netuid, validator_hk).to_u64(),
            divs
        );

        // A later depositor is quoted only what it bought.
        let tao_in: u64 = 100_000_000;
        add_balance_to_coldkey_account(&depositor, TaoBalance::from(tao_in));
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(depositor),
            validator_hk,
            netuid,
            TaoBalance::from(tao_in)
        ));
        let depositor_alpha = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &validator_hk,
            &depositor,
            netuid,
        );
        assert!(depositor_alpha.to_u64() < divs / 2);
        let owner_after = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &validator_hk,
            &validator_ck,
            netuid,
        );
        assert!(owner_after.to_u64() + 1 >= divs);

        // Once the pool has members, further dividends are shared pool-wide.
        let mut alpha_dividends: BTreeMap<U256, U96F32> = BTreeMap::new();
        alpha_dividends.insert(validator_hk, U96F32::saturating_from_num(divs));
        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            AlphaBalance::ZERO,
            BTreeMap::new(),
            alpha_dividends,
        );
        let depositor_after = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &validator_hk,
            &depositor,
            netuid,
        );
        assert!(depositor_after > depositor_alpha);
    });
}

// ---- Silt: SILT block emission goes to the emission sink ----------------------------

#[test]
fn silt_block_emission_goes_to_the_sink_and_alpha_to_participants() {
    new_test_ext(1).execute_with(|| {
        let emission = TaoBalance::from(1_234_567);
        let netuid = add_dynamic_network(&U256::from(1002), &U256::from(1001));
        SubnetEmissionEnabled::<Test>::insert(netuid, true);
        SubnetMovingPrice::<Test>::insert(netuid, I96F32::from_num(1));
        let total_issuance_before = TotalIssuance::<Test>::get();
        let balances_issuance_before = Balances::total_issuance();
        let subnet_account = SubtensorModule::get_subnet_account_id(netuid).unwrap();
        let subnet_balance_before = SubtensorModule::get_coldkey_balance(&subnet_account);

        SubtensorModule::run_coinbase(SubtensorModule::mint_tao(emission));

        // The whole SILT credit reaches the sink; no SILT enters the subnet.
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&mock_silt_sink_account()),
            emission
        );
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&subnet_account),
            subnet_balance_before
        );
        assert_eq!(
            TotalIssuance::<Test>::get(),
            total_issuance_before + emission
        );
        assert_eq!(
            Balances::total_issuance(),
            balances_issuance_before + emission
        );
        // Alpha is still emitted to the subnet's participants.
        assert!(SubnetAlphaOutEmission::<Test>::get(netuid) > AlphaBalance::ZERO);
    });
}

#[test]
fn silt_emission_dropped_by_the_sink_leaves_issuance_unchanged() {
    new_test_ext(1).execute_with(|| {
        set_mock_silt_sink_burns(true);
        let emission = TaoBalance::from(1_000_000);
        let _netuid = add_dynamic_network(&U256::from(1002), &U256::from(1001));
        let total_issuance_before = TotalIssuance::<Test>::get();
        let balances_issuance_before = Balances::total_issuance();

        SubtensorModule::run_coinbase(SubtensorModule::mint_tao(emission));

        // A burning sink drops the credit: both issuance counters fall back together.
        assert_eq!(Balances::total_issuance(), balances_issuance_before);
        assert_eq!(TotalIssuance::<Test>::get(), total_issuance_before);
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&mock_silt_sink_account()),
            TaoBalance::ZERO
        );
    });
}
