#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used
)]

use super::mock::*;
use crate::migrations::migrate_seed_subnet_emission_weights::{
    MIGRATION_NAME, migrate_seed_subnet_emission_weights,
};
use crate::*;
use alloc::collections::BTreeMap;
use approx::assert_abs_diff_eq;
use frame_support::{assert_noop, assert_ok};
use sp_core::U256;
use substrate_fixed::types::U96F32;
use subtensor_runtime_common::{AlphaBalance, NetUid, TaoBalance};

const ONE: u64 = EMISSION_WEIGHT_ONE;
const BURN: u16 = EmissionIndex::Burn as u16;
const RECYCLE: u16 = EmissionIndex::Recycle as u16;
const OWNER: u16 = EmissionIndex::Owner as u16;
const VALIDATOR: u16 = EmissionIndex::Validator as u16;
const MINER: u16 = EmissionIndex::Miner as u16;

#[test]
fn test_subnet_emission_weights_rate_limit_default() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let owner = U256::from(100);
        assert!(!SubnetEmissionWeightsRateLimit::<Test>::exists());
        let limit = DefaultSubnetEmissionWeightsRateLimit::<Test>::get();
        let expected = if cfg!(feature = "fast-runtime") {
            1
        } else {
            360
        };
        assert_eq!(limit, expected);
        assert_eq!(SubnetEmissionWeightsRateLimit::<Test>::get(), expected);

        let limit_tx = TransactionType::from(Hyperparameter::EmissionWeights);
        assert_eq!(limit_tx.rate_limit_on_subnet::<Test>(netuid), expected);
        assert!(limit_tx.passes_rate_limit_on_subnet::<Test>(&owner, netuid));
        let block = 1_000;
        System::set_block_number(block);
        limit_tx.set_last_block_on_subnet::<Test>(&owner, netuid, block.saturating_sub(expected));
        assert!(limit_tx.passes_rate_limit_on_subnet::<Test>(&owner, netuid));
        limit_tx.set_last_block_on_subnet::<Test>(
            &owner,
            netuid,
            block.saturating_sub(expected - 1),
        );
        assert!(!limit_tx.passes_rate_limit_on_subnet::<Test>(&owner, netuid));
    });
}

/// Funded budgets remain authoritative through Yuma scoring and actual stake credits.
#[test]
fn test_yuma_credits_funded_miner_budget() {
    let cases = [
        (
            "SN35/36",
            133_199_999_640u64,
            108_000_000_000u64,
            118_800_000_000u64,
        ),
        ("SN41", 180_000_000_000, 144_000_000_000, 36_000_000_000),
        ("SN70", 122_399_999_640, 118_800_000_000, 118_800_000_000),
        ("SN122", 230_399_999_640, 64_800_000_000, 64_800_000_000),
        ("equal-control", 180_000_000_000, 180_000_000_000, 0),
        (
            "validator-heavy",
            118_800_000_000,
            180_000_000_000,
            61_200_000_000,
        ),
        ("one-unit", 1, 1, 1),
        ("zero-miner", 0, 1_000_000, 0),
        ("zero", 0, 0, 0),
    ];
    for yuma3 in [false, true] {
        for has_weights in [false, true] {
            for (label, miner_budget, validator_budget, owner_budget) in cases {
                new_test_ext(1).execute_with(|| {
                    let owner_hot = U256::from(100);
                    let owner_cold = U256::from(101);
                    let validator_hot = U256::from(200);
                    let validator_cold = U256::from(201);
                    let miner_hot = U256::from(300);
                    let miner_cold = U256::from(301);
                    let netuid = add_dynamic_network_disable_commit_reveal(&owner_hot, &owner_cold);
                    remove_owner_registration_stake(netuid);
                    SubtensorModule::set_burn(netuid, TaoBalance::ZERO);
                    register_ok_neuron(netuid, validator_hot, validator_cold, 0);
                    register_ok_neuron(netuid, miner_hot, miner_cold, 0);
                    SubtensorModule::set_yuma3_enabled(netuid, yuma3);
                    SubtensorModule::set_max_allowed_validators(netuid, 1);
                    SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                        &validator_hot, &validator_cold, netuid, 1_000_000_000_000u64.into(),
                    );
                    let validator_uid = Uids::<Test>::get(netuid, validator_hot).unwrap();
                    let miner_uid = Uids::<Test>::get(netuid, miner_hot).unwrap();
                    SubtensorModule::set_validator_permit_for_uid(netuid, validator_uid, true);
                    let index = subtensor_runtime_common::NetUidStorageIndex::from(netuid);
                    if has_weights {
                        Weights::<Test>::insert(index, validator_uid, vec![(miner_uid, u16::MAX)]);
                        SubtensorModule::set_last_update_for_uid(index, validator_uid, 99);
                    }
                    LastMechansimStepBlock::<Test>::insert(netuid, 50);
                    System::set_block_number(100);
                    System::reset_events();
                    let stake = |hot, cold| SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                        &hot, &cold, netuid,
                    ).to_u64();
                    let miner_before = stake(miner_hot, miner_cold);
                    let validator_before = stake(validator_hot, validator_cold);
                    let owner_before = stake(owner_hot, owner_cold);
                    SubtensorModule::distribute_emission(
                        netuid, miner_budget.into(), validator_budget.into(), owner_budget.into(),
                    );
                    let miner_credit = stake(miner_hot, miner_cold) - miner_before;
                    let validator_credit = stake(validator_hot, validator_cold) - validator_before;
                    let owner_credit = stake(owner_hot, owner_cold) - owner_before;
                    let event_total: u64 = System::events().iter().filter_map(|record| {
                        if let RuntimeEvent::SubtensorModule(Event::IncentiveAlphaEmittedToMiners { emissions, .. }) = &record.event {
                            Some(emissions.iter().map(|amount| amount.to_u64()).sum::<u64>())
                        } else { None }
                    }).sum();
                    let expected_miner = if has_weights { miner_budget } else { 0 };
                    let expected_validator = if has_weights {
                        validator_budget
                    } else {
                        validator_budget + miner_budget
                    };
                    assert_eq!(miner_credit, expected_miner,
                        "{label}, yuma3={yuma3}, weights={has_weights}");
                    assert_eq!(event_total, miner_credit);
                    assert!(validator_credit.abs_diff(expected_validator) <= 2,
                        "{label}, yuma3={yuma3}, weights={has_weights}: validator {validator_credit} vs {expected_validator}");
                    assert_eq!(owner_credit, owner_budget);
                    assert!((miner_credit + validator_credit + owner_credit)
                        .abs_diff(miner_budget + validator_budget + owner_budget) <= 2);
                    assert_total_alpha_staked_invariant(netuid);
                });
            }
        }
    }
}

/// `pct` percent of emission in u64 parts.
fn pct(p: u64) -> u64 {
    emission_fraction(p, 100)
}

fn sum(weights: &EmissionWeights) -> u128 {
    weights.iter().map(|w| *w as u128).sum()
}

fn full_vector(owner: u64, validator: u64) -> (Vec<u16>, Vec<u64>) {
    full_vector_with_burn_recycle(0, 0, owner, validator)
}

fn full_vector_with_burn_recycle(
    burn: u64,
    recycle: u64,
    owner: u64,
    validator: u64,
) -> (Vec<u16>, Vec<u64>) {
    let miner = ONE - burn - recycle - owner - validator;
    (
        vec![BURN, RECYCLE, OWNER, VALIDATOR, MINER],
        vec![burn, recycle, owner, validator, miner],
    )
}

fn new_subnet() -> NetUid {
    add_dynamic_network(&U256::from(1), &U256::from(2))
}

// ---------------------------------------------------------------------------
// Defaults and encoding
// ---------------------------------------------------------------------------

#[test]
fn test_constants_are_consistent() {
    assert_eq!(MAX_OWNER_EMISSION, pct(33));
    assert_eq!(MAX_BURN_RECYCLE_EMISSION, pct(33));
    assert_eq!(MAX_VALIDATOR_EMISSION, pct(50));
    assert_eq!(MIN_MINER_EMISSION, pct(33));
    assert_eq!(emission_fraction(1, 1), ONE);
    assert_eq!(emission_fraction(0, 1), 0);
    assert_eq!(EmissionIndex::ALL.len(), EMISSION_WEIGHT_SLOTS as usize);
    for (position, index) in EmissionIndex::ALL.iter().enumerate() {
        assert_eq!(index.position(), position);
        assert_eq!(EmissionIndex::from_u16(position as u16), Some(*index));
    }
    assert_eq!(EmissionIndex::from_u16(EMISSION_WEIGHT_SLOTS as u16), None);
}

#[test]
fn test_new_subnet_is_seeded_with_default_vector() {
    new_test_ext(1).execute_with(|| {
        let netuid = new_subnet();
        let weights = SubtensorModule::get_subnet_emission_weights(netuid);
        let default = SubtensorModule::default_emission_weights();
        assert_eq!(weights, default);
        assert_eq!(sum(&weights), ONE as u128);
        assert_eq!(weights[0], 0);
        assert_eq!(weights[1], 0);
        // Mock owner cut is 0%: the remainder is split 50/50.
        assert_eq!(weights[2], 0);
        assert_eq!(weights[3], ONE / 2);
        assert_eq!(weights[4], ONE - ONE / 2);
        assert!(!SubtensorModule::get_owner_cut_enabled(netuid));
    });
}

#[test]
fn test_default_vector_tracks_initial_owner_cut() {
    new_test_ext(1).execute_with(|| {
        InitialSubnetOwnerCut::set(11_796); // mainnet 18%
        let owner = SubtensorModule::default_owner_emission();
        assert_eq!(
            owner,
            SubtensorModule::scale_u16_fraction_to_emission_weight(11_796)
        );
        let weights = SubtensorModule::default_emission_weights();
        assert_eq!(weights[2], owner);
        assert_eq!(weights[3], (ONE - owner) / 2);
        assert_eq!(sum(&weights), ONE as u128);

        let netuid = new_subnet();
        assert_eq!(
            SubtensorModule::get_subnet_emission_weights(netuid),
            weights
        );
        assert!(SubtensorModule::get_owner_cut_enabled(netuid));
        InitialSubnetOwnerCut::set(0);
    });
}

#[test]
fn test_named_getters_mirror_slots() {
    new_test_ext(1).execute_with(|| {
        let netuid = new_subnet();
        let weights = [0, 0, pct(10), pct(45), ONE - pct(10) - pct(45)];
        SubtensorModule::set_subnet_emission_weights_unchecked(netuid, weights);
        assert_eq!(SubtensorModule::get_subnet_burn_emission(netuid), 0);
        assert_eq!(SubtensorModule::get_subnet_recycle_emission(netuid), 0);
        assert_eq!(
            SubtensorModule::get_subnet_owner_emission_cut(netuid),
            pct(10)
        );
        assert_eq!(
            SubtensorModule::get_subnet_validator_emission_cut(netuid),
            pct(45)
        );
        assert_eq!(
            SubtensorModule::get_subnet_miner_emission_cut(netuid),
            weights[4]
        );
        assert_abs_diff_eq!(
            SubtensorModule::get_float_subnet_owner_emission_cut(netuid).to_num::<f64>(),
            0.10,
            epsilon = 1e-9
        );
        assert_abs_diff_eq!(
            SubtensorModule::get_float_subnet_validator_emission_cut(netuid).to_num::<f64>(),
            0.45,
            epsilon = 1e-9
        );
        assert_abs_diff_eq!(
            SubtensorModule::get_float_subnet_miner_emission_cut(netuid).to_num::<f64>(),
            0.45,
            epsilon = 1e-9
        );
        assert!(SubtensorModule::get_owner_cut_enabled(netuid));
    });
}

// ---------------------------------------------------------------------------
// Sparse merge semantics
// ---------------------------------------------------------------------------

#[test]
fn test_merge_keeps_omitted_slots_including_burn_and_recycle() {
    let current = [7, 9, pct(10), pct(45), pct(45)];
    let merged =
        SubtensorModule::merge_emission_weight_updates(current, &[VALIDATOR], &[pct(40)]).unwrap();
    assert_eq!(merged, [7, 9, pct(10), pct(40), pct(45)]);
}

#[test]
fn test_merge_rejects_malformed_updates() {
    let current = SubtensorModule::default_emission_weights();
    assert_eq!(
        SubtensorModule::merge_emission_weight_updates(current, &[OWNER], &[]),
        Err(Error::<Test>::EmissionWeightsLengthMismatch)
    );
    assert_eq!(
        SubtensorModule::merge_emission_weight_updates(current, &[5], &[1]),
        Err(Error::<Test>::EmissionWeightIndexOutOfRange)
    );
    assert_eq!(
        SubtensorModule::merge_emission_weight_updates(current, &[OWNER, OWNER], &[1, 2]),
        Err(Error::<Test>::EmissionWeightIndexDuplicated)
    );
}

// ---------------------------------------------------------------------------
// Rules: one error per constraint
// ---------------------------------------------------------------------------

#[test]
fn test_set_rejects_unknown_or_root_subnet() {
    new_test_ext(1).execute_with(|| {
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(NetUid::from(42), vec![OWNER], vec![0]),
            Error::<Test>::SubnetNotExists
        );
        add_network(NetUid::ROOT, 1, 0);
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(NetUid::ROOT, vec![OWNER], vec![0]),
            Error::<Test>::EmissionWeightsNotSettableOnRoot
        );
    });
}

#[test]
fn test_set_accepts_nonzero_burn_and_recycle_within_combined_cap() {
    new_test_ext(1).execute_with(|| {
        let netuid = new_subnet();
        // Burn alone at the 33% combined cap, with room for miner >= 33%.
        let (uids, values) =
            full_vector_with_burn_recycle(MAX_BURN_RECYCLE_EMISSION, 0, 0, pct(34));
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid, uids, values
        ));
        assert_eq!(
            SubtensorModule::get_subnet_burn_emission(netuid),
            MAX_BURN_RECYCLE_EMISSION
        );
        assert_eq!(SubtensorModule::get_subnet_recycle_emission(netuid), 0);

        // Recycle alone at the same inclusive bound.
        let (uids, values) =
            full_vector_with_burn_recycle(0, MAX_BURN_RECYCLE_EMISSION, 0, pct(34));
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid, uids, values
        ));
        assert_eq!(SubtensorModule::get_subnet_burn_emission(netuid), 0);
        assert_eq!(
            SubtensorModule::get_subnet_recycle_emission(netuid),
            MAX_BURN_RECYCLE_EMISSION
        );

        // Split across both slots: 20% + 13% = 33%.
        let (uids, values) = full_vector_with_burn_recycle(pct(20), pct(13), 0, pct(34));
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid, uids, values
        ));
        assert_eq!(SubtensorModule::get_subnet_burn_emission(netuid), pct(20));
        assert_eq!(
            SubtensorModule::get_subnet_recycle_emission(netuid),
            pct(13)
        );
    });
}

#[test]
fn test_set_rejects_burn_plus_recycle_above_combined_maximum() {
    new_test_ext(1).execute_with(|| {
        let netuid = new_subnet();
        // Exactly one part over the 33% combined cap.
        let (uids, values) =
            full_vector_with_burn_recycle(MAX_BURN_RECYCLE_EMISSION + 1, 0, 0, pct(34));
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(netuid, uids, values),
            Error::<Test>::BurnRecycleEmissionAboveMaximum
        );
        let (uids, values) =
            full_vector_with_burn_recycle(0, MAX_BURN_RECYCLE_EMISSION + 1, 0, pct(34));
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(netuid, uids, values),
            Error::<Test>::BurnRecycleEmissionAboveMaximum
        );
        // Split that exceeds: 20% + 14% = 34%.
        let (uids, values) = full_vector_with_burn_recycle(pct(20), pct(14), 0, pct(33));
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(netuid, uids, values),
            Error::<Test>::BurnRecycleEmissionAboveMaximum
        );
    });
}

#[test]
fn test_sparse_update_preserves_omitted_burn_and_recycle() {
    new_test_ext(1).execute_with(|| {
        let netuid = new_subnet();
        let (uids, values) = full_vector_with_burn_recycle(pct(10), pct(5), pct(10), pct(40));
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid, uids, values
        ));
        // Touch only owner/validator/miner; burn and recycle must stay.
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid,
            vec![OWNER, VALIDATOR, MINER],
            vec![pct(5), pct(40), ONE - pct(10) - pct(5) - pct(5) - pct(40)]
        ));
        let weights = SubtensorModule::get_subnet_emission_weights(netuid);
        assert_eq!(weights[0], pct(10));
        assert_eq!(weights[1], pct(5));
        assert_eq!(weights[2], pct(5));
        assert_eq!(weights[3], pct(40));
        assert_eq!(sum(&weights), ONE as u128);
    });
}

#[test]
fn test_set_rejects_owner_above_maximum() {
    new_test_ext(1).execute_with(|| {
        let netuid = new_subnet();
        let (uids, values) = full_vector(MAX_OWNER_EMISSION + 1, pct(34));
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(netuid, uids, values),
            Error::<Test>::OwnerEmissionAboveMaximum
        );
        // The bound is inclusive.
        let (uids, values) = full_vector(MAX_OWNER_EMISSION, pct(34));
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid, uids, values
        ));
        assert_eq!(
            SubtensorModule::get_subnet_owner_emission_cut(netuid),
            MAX_OWNER_EMISSION
        );
    });
}

#[test]
fn test_set_rejects_validator_above_maximum() {
    new_test_ext(1).execute_with(|| {
        let netuid = new_subnet();
        let (uids, values) = full_vector(0, MAX_VALIDATOR_EMISSION + 1);
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(netuid, uids, values),
            Error::<Test>::ValidatorEmissionAboveMaximum
        );
        let (uids, values) = full_vector(0, MAX_VALIDATOR_EMISSION);
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid, uids, values
        ));
    });
}

#[test]
fn test_set_rejects_miner_below_minimum() {
    new_test_ext(1).execute_with(|| {
        let netuid = new_subnet();
        // owner 33% + validator 34.1% leaves the miner below 33%.
        let (uids, values) = full_vector(pct(33), pct(34) + pct(1));
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(netuid, uids, values),
            Error::<Test>::MinerEmissionBelowMinimum
        );
        let (uids, values) = full_vector(pct(33), pct(34));
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid, uids, values
        ));
        assert!(SubtensorModule::get_subnet_miner_emission_cut(netuid) >= MIN_MINER_EMISSION);
    });
}

#[test]
fn test_set_rejects_vector_not_summing_to_one() {
    new_test_ext(1).execute_with(|| {
        let netuid = new_subnet();
        // Each slot individually valid, but the total is one ulp short.
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(
                netuid,
                vec![OWNER, VALIDATOR, MINER],
                vec![pct(10), pct(45), ONE - pct(10) - pct(45) - 1]
            ),
            Error::<Test>::EmissionWeightsDoNotSumToOne
        );
        // ...and one ulp over.
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(
                netuid,
                vec![OWNER, VALIDATOR, MINER],
                vec![pct(10), pct(45), ONE - pct(10) - pct(45) + 1]
            ),
            Error::<Test>::EmissionWeightsDoNotSumToOne
        );
        // A sparse update that only touches the validator slot must also renormalise.
        assert_noop!(
            SubtensorModule::do_set_subnet_emission_weights(netuid, vec![VALIDATOR], vec![pct(40)]),
            Error::<Test>::EmissionWeightsDoNotSumToOne
        );
    });
}

// ---------------------------------------------------------------------------
// Silt: no root; the validator slot goes entirely to subnet validators
// ---------------------------------------------------------------------------

const TAO: u64 = 1_000_000_000;

#[test]
fn test_set_emits_full_vector_event() {
    new_test_ext(1).execute_with(|| {
        let netuid = new_subnet();
        let (uids, values) = full_vector(pct(10), pct(40));
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid,
            uids,
            values.clone()
        ));
        assert_eq!(
            last_event(),
            RuntimeEvent::SubtensorModule(Event::SubnetEmissionWeightsSet {
                netuid,
                weights: values,
            })
        );
    });
}

#[test]
fn test_emission_weights_info_reports_vector() {
    new_test_ext(1).execute_with(|| {
        assert!(SubtensorModule::get_subnet_emission_weights_info(NetUid::from(42)).is_none());
        let netuid = new_subnet();
        let (uids, values) = full_vector(pct(10), pct(25));
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid,
            uids,
            values.clone()
        ));
        let info = SubtensorModule::get_subnet_emission_weights_info(netuid).unwrap();
        assert_eq!(info.netuid, netuid.into());
        assert_eq!(
            info.weights.iter().map(|w| w.0).collect::<Vec<u64>>(),
            values
        );
        assert_eq!(info.burn.0, 0);
        assert_eq!(info.recycle.0, 0);
        assert_eq!(info.owner.0, pct(10));
        assert_eq!(info.validator.0, pct(25));
        assert_eq!(info.miner.0, ONE - pct(10) - pct(25));
    });
}

/// The read-once view (what a metered getter charges `EMISSION_WEIGHTS_VIEW_READS`
/// reads for) must agree with the per-netuid helpers.
#[test]
fn test_emission_weights_view_matches_per_netuid_helpers() {
    new_test_ext(1).execute_with(|| {
        assert_eq!(EMISSION_WEIGHTS_VIEW_READS, 1);
        let netuid = new_subnet();
        let (uids, values) = full_vector(pct(10), pct(40));
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid, uids, values
        ));
        let view = SubtensorModule::read_subnet_emission_weights_view(netuid);
        assert_eq!(
            view.weights,
            SubtensorModule::get_subnet_emission_weights(netuid)
        );
    });
}

// ---------------------------------------------------------------------------
// Coinbase: slots are honoured exactly
// ---------------------------------------------------------------------------

/// Run one `emit_to_subnets` on a fresh subnet and return
/// `(alpha_emission, owner, server, validator, root_divs)`.
fn emit_once(validator_share: Option<u64>) -> (u64, u64, u64, u64, u64) {
    let netuid = new_subnet();
    if let Some(validator) = validator_share {
        let (uids, values) = full_vector(pct(10), validator);
        assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
            netuid, uids, values
        ));
    }

    let tao_emission = U96F32::from_num(12_345_678);
    let subnet_emissions = BTreeMap::from([(netuid, tao_emission)]);
    let alpha_emission = SubtensorModule::get_block_emission_for_issuance(
        SubtensorModule::get_alpha_issuance(netuid).into(),
    )
    .unwrap_or(0);
    let credit = SubtensorModule::mint_tao(12_345_678.into());
    SubtensorModule::emit_to_subnets(&[netuid], &subnet_emissions, credit);
    (
        alpha_emission,
        PendingOwnerCut::<Test>::get(netuid).to_u64(),
        PendingServerEmission::<Test>::get(netuid).to_u64(),
        PendingValidatorEmission::<Test>::get(netuid).to_u64(),
        // Silt: no root dividends.
        0,
    )
}

#[test]
fn test_coinbase_honours_emission_weight_slots_exactly() {
    new_test_ext(1).execute_with(|| {
        let validator = pct(40);
        let (alpha_emission, owner, server, validator_divs, root_divs) = emit_once(Some(validator));
        let alpha = alpha_emission as f64;
        assert_abs_diff_eq!(owner as f64, alpha * 0.10, epsilon = 200.0);
        // Miner slot = 1 - 0.10 - 0.40 = 0.50 of emission, untouched by root.
        assert_abs_diff_eq!(server as f64, alpha * 0.50, epsilon = 200.0);
        // Validator slot = 0.40 of emission, all of it to subnet validators.
        assert_abs_diff_eq!(
            (validator_divs + root_divs) as f64,
            alpha * 0.40,
            epsilon = 200.0
        );
        assert_eq!(root_divs, 0);
        // Nothing is created or lost.
        assert_abs_diff_eq!(
            (owner + server + validator_divs + root_divs) as f64,
            alpha,
            epsilon = 400.0
        );
    });
}

/// One `emit_to_subnets` with an explicit burn/recycle/owner/validator vector.
/// Returns `(alpha_emission, owner, server, validator, root, burned_delta,
/// recycled_delta, alpha_out_delta, issuance_delta)`.
fn emit_once_with_burn_recycle(
    burn: u64,
    recycle: u64,
    owner: u64,
    validator: u64,
) -> (u64, u64, u64, u64, u64, u64, u64, i128, i128) {
    let netuid = new_subnet();
    let (uids, values) = full_vector_with_burn_recycle(burn, recycle, owner, validator);
    assert_ok!(SubtensorModule::do_set_subnet_emission_weights(
        netuid, uids, values
    ));

    let tao_emission = U96F32::from_num(12_345_678);
    let subnet_emissions = BTreeMap::from([(netuid, tao_emission)]);
    let alpha_emission = SubtensorModule::get_block_emission_for_issuance(
        SubtensorModule::get_alpha_issuance(netuid).into(),
    )
    .unwrap_or(0);
    let burned_before = pallet_alpha_assets::AlphaBurned::<Test>::get(netuid).to_u64();
    let recycled_before = pallet_alpha_assets::AlphaRecycled::<Test>::get(netuid).to_u64();
    let alpha_out_before = SubnetAlphaOut::<Test>::get(netuid).to_u64();
    let issuance_before = pallet_alpha_assets::TotalAlphaIssuance::<Test>::get(netuid).to_u64();
    let credit = SubtensorModule::mint_tao(12_345_678.into());
    SubtensorModule::emit_to_subnets(&[netuid], &subnet_emissions, credit);
    (
        alpha_emission,
        PendingOwnerCut::<Test>::get(netuid).to_u64(),
        PendingServerEmission::<Test>::get(netuid).to_u64(),
        PendingValidatorEmission::<Test>::get(netuid).to_u64(),
        // Silt: no root dividends.
        0,
        pallet_alpha_assets::AlphaBurned::<Test>::get(netuid).to_u64() - burned_before,
        pallet_alpha_assets::AlphaRecycled::<Test>::get(netuid).to_u64() - recycled_before,
        SubnetAlphaOut::<Test>::get(netuid).to_u64() as i128 - alpha_out_before as i128,
        pallet_alpha_assets::TotalAlphaIssuance::<Test>::get(netuid).to_u64() as i128
            - issuance_before as i128,
    )
}

#[test]
fn test_coinbase_burn_raises_alpha_burned_and_pays_remaining_slots() {
    new_test_ext(1).execute_with(|| {
        let burn = pct(10);
        let owner = pct(10);
        let validator = pct(40);
        let (
            alpha_emission,
            owner_paid,
            server,
            validator_divs,
            root_divs,
            burned,
            recycled,
            _alpha_out_delta,
            _issuance_delta,
        ) = emit_once_with_burn_recycle(burn, 0, owner, validator);
        let alpha = alpha_emission as f64;
        assert_abs_diff_eq!(burned as f64, alpha * 0.10, epsilon = 200.0);
        assert_eq!(recycled, 0);
        assert_abs_diff_eq!(owner_paid as f64, alpha * 0.10, epsilon = 200.0);
        // Miner = 1 - 0.10 burn - 0.10 owner - 0.40 validator = 0.40.
        assert_abs_diff_eq!(server as f64, alpha * 0.40, epsilon = 200.0);
        assert_abs_diff_eq!(
            (validator_divs + root_divs) as f64,
            alpha * 0.40,
            epsilon = 200.0
        );
        assert_abs_diff_eq!(
            (burned + owner_paid + server + validator_divs + root_divs) as f64,
            alpha,
            epsilon = 400.0
        );
    });
}

#[test]
fn test_coinbase_recycle_lowers_issuance_and_raises_alpha_recycled() {
    new_test_ext(1).execute_with(|| {
        let recycle = pct(10);
        let owner = pct(10);
        let validator = pct(40);
        let (
            alpha_emission,
            owner_paid,
            server,
            validator_divs,
            root_divs,
            burned,
            recycled,
            alpha_out_delta,
            issuance_delta,
        ) = emit_once_with_burn_recycle(0, recycle, owner, validator);
        let alpha = alpha_emission as f64;
        assert_eq!(burned, 0);
        assert_abs_diff_eq!(recycled as f64, alpha * 0.10, epsilon = 200.0);
        // Recycle removes alpha from SubnetAlphaOut and TotalAlphaIssuance after mint.
        // Net alpha_out rise is mint − recycle; issuance rise is mint − recycle
        // (plus any pool-side alpha_in mint, which is identical across runs).
        assert!(recycled > 0);
        assert_abs_diff_eq!(owner_paid as f64, alpha * 0.10, epsilon = 200.0);
        assert_abs_diff_eq!(server as f64, alpha * 0.40, epsilon = 200.0);
        assert_abs_diff_eq!(
            (validator_divs + root_divs) as f64,
            alpha * 0.40,
            epsilon = 200.0
        );
        // Compared to a no-recycle run, SubnetAlphaOut and issuance are lower by ~recycle.
        let (alpha_control, _, _, _, _, _, recycled_control, alpha_out_control, issuance_control) =
            emit_once_with_burn_recycle(0, 0, owner, validator);
        assert_eq!(alpha_emission, alpha_control);
        assert_eq!(recycled_control, 0);
        assert_abs_diff_eq!(
            (alpha_out_control - alpha_out_delta) as f64,
            recycled as f64,
            epsilon = 2.0
        );
        assert_abs_diff_eq!(
            (issuance_control - issuance_delta) as f64,
            recycled as f64,
            epsilon = 2.0
        );
    });
}

// Silt: the pool-side tests (tao_in / alpha_in / injection cap) were removed with the pools.

// ---------------------------------------------------------------------------
// Consensus stake weighting uses the global TaoWeight, as before etao
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Migration
// ---------------------------------------------------------------------------

#[test]
fn test_migration_seeds_from_legacy_owner_cut_state() {
    new_test_ext(1).execute_with(|| {
        InitialSubnetOwnerCut::set(11_796); // mainnet 18% → V0 = 41%
        let enabled = NetUid::from(1);
        let disabled = NetUid::from(2);
        for netuid in [enabled, disabled] {
            add_network(netuid, 1, 0);
            // Wipe whatever registration seeded so the migration is observable.
            SubnetEmissionWeights::<Test>::remove(netuid);
        }
        add_network(NetUid::ROOT, 1, 0);
        SubnetAlphaOut::<Test>::insert(enabled, AlphaBalance::from(1_000_000 * TAO));
        SubnetAlphaOut::<Test>::insert(disabled, AlphaBalance::from(2_000_000 * TAO));
        SubnetOwnerCut::<Test>::put(11_796u16);
        OwnerCutEnabled::<Test>::insert(disabled, false);
        assert!(!HasMigrationRun::<Test>::get(MIGRATION_NAME.to_vec()));

        let weight = migrate_seed_subnet_emission_weights::<Test>();
        assert!(weight.ref_time() > 0);
        assert!(HasMigrationRun::<Test>::get(MIGRATION_NAME.to_vec()));

        let owner = SubtensorModule::scale_u16_fraction_to_emission_weight(11_796);
        let on = SubtensorModule::get_subnet_emission_weights(enabled);
        assert_eq!(
            on,
            [
                0,
                0,
                owner,
                (ONE - owner) / 2,
                ONE - owner - (ONE - owner) / 2
            ]
        );
        assert_eq!(sum(&on), ONE as u128);

        let off = SubtensorModule::get_subnet_emission_weights(disabled);
        assert_eq!(off, [0, 0, 0, ONE / 2, ONE - ONE / 2]);

        assert!(!SubnetEmissionWeights::<Test>::contains_key(NetUid::ROOT));

        // Silt: no accrued owner cut is seeded: it only fed the dissolution lock refund.

        // A re-run is a stamped no-op.
        SubtensorModule::set_subnet_emission_weights_unchecked(
            enabled,
            [0, 0, 0, ONE / 2, ONE / 2 + 1],
        );
        let rerun = migrate_seed_subnet_emission_weights::<Test>();
        assert_eq!(
            rerun,
            <Test as frame_system::Config>::DbWeight::get().reads(1)
        );
        assert_eq!(
            SubtensorModule::get_subnet_emission_weights(enabled),
            [0, 0, 0, ONE / 2, ONE / 2 + 1]
        );
        InitialSubnetOwnerCut::set(0);
    });
}

// ---------------------------------------------------------------------------
// Owner-cut history and netuid reuse
// ---------------------------------------------------------------------------
