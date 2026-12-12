#![allow(clippy::arithmetic_side_effects, clippy::unwrap_used)]
//! Silt (phase 2C, C2 and C5): no price in emissions; block-height halvings for SILT and
//! for each subnet's alpha, with monotonic minted counters.
use super::mock::*;
use crate::coinbase::halving::*;
use crate::*;
use frame_support::traits::Imbalance;
use sp_core::U256;
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{AlphaBalance, NetUid, TaoBalance};

const I: u64 = INITIAL_SUBSIDY;

/// One block of alpha emission for `netuids`; returns each subnet's `alpha_out`.
fn emit(netuids: &[NetUid]) -> Vec<u64> {
    SubtensorModule::emit_to_subnets(netuids, SubtensorModule::mint_tao(0.into()));
    netuids
        .iter()
        .map(|n| SubnetAlphaOutEmission::<Test>::get(*n).to_u64())
        .collect()
}

fn subnet_registered_at(netuid: NetUid, block: u64) {
    add_network(netuid, 1, 0);
    NetworkRegisteredAt::<Test>::insert(netuid, block);
}

// ----- the schedule (ported from the Silt runtime) -----

#[test]
fn subsidy_is_height_based_and_clipped_at_integer_grain() {
    // Silt runtime `subsidy_is_height_based_and_clipped_at_integer_grain`, verbatim.
    assert_eq!(issued_through(1), INITIAL_SUBSIDY);
    assert_eq!(
        issued_through(ERA + 1),
        INITIAL_SUBSIDY * ERA + INITIAL_SUBSIDY / 2
    );
    assert_eq!(issued_through(u64::from(u32::MAX)), 20_999_999_454_000_000);
}

#[test]
fn constants_are_silts() {
    assert_eq!(GRAIN_UNIT, 1_000_000_000);
    assert_eq!(INITIAL_SUBSIDY, 250_000_000);
    assert_eq!(ERA, 42_000_000);
    assert_eq!(MAX_ISSUED_GRAINS, 21_000_000 * GRAIN_UNIT);
    assert_eq!(DECAY_BLOCKS, 9_600);
}

#[test]
fn halving_boundary_is_exact() {
    assert_eq!(subsidy(0), 0);
    assert_eq!(subsidy(1), I);
    assert_eq!(subsidy(ERA), I);
    assert_eq!(subsidy(ERA + 1), I / 2);
    assert_eq!(subsidy(2 * ERA), I / 2);
    assert_eq!(subsidy(2 * ERA + 1), I / 4);
    assert_eq!(issued_through(0), 0);
    assert_eq!(issued_through(ERA), I * ERA);
    assert_eq!(issued_through(ERA + 1) - issued_through(ERA), I / 2);
    // The shift runs out: no reward after 28 halvings (250_000_000 >> 28 == 0).
    assert_eq!(subsidy(28 * ERA + 1), 0);
    assert_eq!(subsidy(u64::MAX), 0);
}

#[test]
fn total_issuance_never_reaches_the_cap() {
    let all = issued_through(u64::MAX);
    assert!(all < MAX_ISSUED_GRAINS);
    assert_eq!(all, issued_through(28 * ERA));
}

#[test]
fn mintable_clips_to_issued_through_and_the_cap() {
    assert_eq!(mintable(5, 0), I);
    assert_eq!(mintable(5, issued_through(5) - 7), 7);
    assert_eq!(mintable(5, issued_through(5)), 0);
    assert_eq!(mintable(ERA + 1, MAX_ISSUED_GRAINS), 0);
}

// ----- alpha, per subnet, by age since registration -----

#[test]
fn alpha_emission_is_the_subsidy_by_subnet_age() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        subnet_registered_at(netuid, 100);
        // Age 1 at the registration block.
        System::set_block_number(100);
        assert_eq!(SubtensorModule::subnet_age(netuid), 1);
        assert_eq!(emit(&[netuid]), vec![I]);
        assert_eq!(AlphaMinted::<Test>::get(netuid), I);
        // The last block of the first era.
        System::set_block_number(100 + ERA - 1);
        assert_eq!(SubtensorModule::subnet_age(netuid), ERA);
        assert_eq!(emit(&[netuid]), vec![I]);
        // The first block of the second era: exactly half.
        System::set_block_number(100 + ERA);
        assert_eq!(emit(&[netuid]), vec![I / 2]);
        assert_eq!(AlphaMinted::<Test>::get(netuid), 2 * I + I / 2);
    });
}

#[test]
fn subnets_registered_at_different_heights_halve_at_different_times() {
    new_test_ext(1).execute_with(|| {
        let (a, b) = (NetUid::from(1), NetUid::from(2));
        subnet_registered_at(a, 100);
        subnet_registered_at(b, 1_000);
        System::set_block_number(100 + ERA);
        assert_eq!(emit(&[a, b]), vec![I / 2, I]);
        System::set_block_number(1_000 + ERA - 1);
        assert_eq!(emit(&[a, b]), vec![I / 2, I]);
        System::set_block_number(1_000 + ERA);
        assert_eq!(emit(&[a, b]), vec![I / 2, I / 2]);
    });
}

#[test]
fn burns_and_recycles_never_lower_minted_or_change_the_next_emission() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        subnet_registered_at(netuid, 1);
        System::set_block_number(10);
        assert_eq!(emit(&[netuid]), vec![I]);
        let minted = AlphaMinted::<Test>::get(netuid);
        SubtensorModule::burn_subnet_alpha(netuid, AlphaBalance::from(I / 2));
        SubtensorModule::recycle_subnet_alpha(netuid, AlphaBalance::from(I / 4));
        assert_eq!(AlphaMinted::<Test>::get(netuid), minted);
        System::set_block_number(11);
        assert_eq!(emit(&[netuid]), vec![I]);
        assert_eq!(AlphaMinted::<Test>::get(netuid), minted + I);
    });
}

#[test]
fn alpha_emission_is_clipped_at_the_cap() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        subnet_registered_at(netuid, 1);
        System::set_block_number(ERA * 20);
        // Almost everything is minted already (a burn would not free any room).
        AlphaMinted::<Test>::insert(netuid, issued_through(ERA * 20) - 10);
        assert_eq!(emit(&[netuid]), vec![10]);
        assert_eq!(AlphaMinted::<Test>::get(netuid), issued_through(ERA * 20));
        System::set_block_number(ERA * 20 + 1);
        AlphaMinted::<Test>::insert(netuid, MAX_ISSUED_GRAINS);
        assert_eq!(emit(&[netuid]), vec![0]);
        assert_eq!(AlphaMinted::<Test>::get(netuid), MAX_ISSUED_GRAINS);
    });
}

#[test]
fn price_changes_do_not_change_any_emission() {
    new_test_ext(1).execute_with(|| {
        let (a, b) = (NetUid::from(1), NetUid::from(2));
        subnet_registered_at(a, 1);
        subnet_registered_at(b, 1);
        System::set_block_number(5);
        set_mock_alpha_price(a, U64F64::from_num(0.001));
        set_mock_alpha_price(b, U64F64::from_num(1_000));
        let silt = SubtensorModule::calculate_block_emission().unwrap();
        assert_eq!(emit(&[a, b]), vec![I, I]);
        System::set_block_number(6);
        set_mock_alpha_price(a, U64F64::from_num(1_000));
        set_mock_alpha_price(b, U64F64::from_num(0));
        assert_eq!(SubtensorModule::calculate_block_emission().unwrap(), silt);
        assert_eq!(emit(&[a, b]), vec![I, I]);
    });
}

// ----- SILT, by mainnet height -----

#[test]
fn silt_follows_mainnet_height_through_the_offset() {
    new_test_ext(1).execute_with(|| {
        SiltHeightOffset::<Test>::put(ERA - 2);
        System::set_block_number(1);
        assert_eq!(SubtensorModule::silt_height(), ERA - 1);
        assert_eq!(
            SubtensorModule::calculate_block_emission().unwrap(),
            TaoBalance::from(I)
        );
        System::set_block_number(2);
        assert_eq!(
            SubtensorModule::calculate_block_emission().unwrap(),
            TaoBalance::from(I)
        );
        System::set_block_number(3);
        assert_eq!(SubtensorModule::silt_height(), ERA + 1);
        assert_eq!(
            SubtensorModule::calculate_block_emission().unwrap(),
            TaoBalance::from(I / 2)
        );
    });
}

#[test]
fn silt_minted_is_monotonic_and_clips_emission() {
    new_test_ext(1).execute_with(|| {
        System::set_block_number(10);
        let before = SiltMinted::<Test>::get();
        let credit = SubtensorModule::get_block_emission();
        assert_eq!(credit.peek(), TaoBalance::from(I));
        drop(credit); // burned: SiltMinted does not go back
        assert_eq!(SiltMinted::<Test>::get(), before + I);
        // Already minted up to issued_through(height): nothing more this block.
        SiltMinted::<Test>::put(issued_through(10));
        assert_eq!(
            SubtensorModule::calculate_block_emission().unwrap(),
            TaoBalance::ZERO
        );
        SiltMinted::<Test>::put(MAX_ISSUED_GRAINS);
        System::set_block_number(ERA * 30);
        assert_eq!(
            SubtensorModule::calculate_block_emission().unwrap(),
            TaoBalance::ZERO
        );
    });
}

#[test]
fn silt_emission_never_reaches_subnets() {
    new_test_ext(1).execute_with(|| {
        let netuid = add_dynamic_network(&U256::from(1002), &U256::from(1001));
        System::set_block_number(10);
        let subnet_account = SubtensorModule::get_subnet_account_id(netuid).unwrap();
        let owner_before = SubtensorModule::get_coldkey_balance(&U256::from(1001));
        let subnet_before = SubtensorModule::get_coldkey_balance(&subnet_account);
        let sink_before = SubtensorModule::get_coldkey_balance(&mock_silt_sink_account());
        let credit = SubtensorModule::get_block_emission();
        let silt = credit.peek();
        assert_eq!(silt, TaoBalance::from(I));
        SubtensorModule::run_coinbase(credit);
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&mock_silt_sink_account()),
            sink_before + silt
        );
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&subnet_account),
            subnet_before
        );
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&U256::from(1001)),
            owner_before
        );
    });
}

// ----- subnet registration price (Silt's `registration_price`) -----

#[test]
fn registration_price_doubles_decays_and_floors_exactly() {
    new_test_ext(1).execute_with(|| {
        let silt = GRAIN_UNIT;
        NETWORK_BURN_DECAY_INTERVAL.with(|v| v.set(DECAY_BLOCKS));
        // Before any registration: the 1 SILT floor.
        assert_eq!(
            SubtensorModule::get_network_burn_cost(),
            TaoBalance::from(silt)
        );
        // The last registration paid 4 SILT at block 1_000.
        SubtensorModule::set_network_last_burn(TaoBalance::from(4 * silt));
        SubtensorModule::set_network_last_registered_block(1_000);
        let at = |block: u64| {
            System::set_block_number(block);
            SubtensorModule::get_network_burn_cost().to_u64()
        };
        // Doubling.
        assert_eq!(at(1_000), 8 * silt);
        // max(2 * paid - paid * elapsed / DECAY_BLOCKS, 1 SILT), floor division.
        assert_eq!(at(1_003), 8 * silt - 4 * silt * 3 / DECAY_BLOCKS);
        assert_eq!(at(1_000 + DECAY_BLOCKS / 2), 6 * silt);
        assert_eq!(at(1_000 + DECAY_BLOCKS), 4 * silt);
        assert_eq!(at(1_000 + 7 * DECAY_BLOCKS / 4), silt);
        assert_eq!(at(1_000 + 2 * DECAY_BLOCKS), silt);
        assert_eq!(at(1_000 + 10 * DECAY_BLOCKS), silt);
        // A 1 SILT registration doubles to 2 SILT.
        SubtensorModule::set_network_last_burn(TaoBalance::from(silt));
        SubtensorModule::set_network_last_registered_block(50_000);
        assert_eq!(at(50_000), 2 * silt);
    });
}
