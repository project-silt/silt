#![allow(clippy::unwrap_used)]
#![allow(clippy::arithmetic_side_effects)]

use crate::migrations::migrate_alpha_v2::retired::{Alpha, TotalHotkeyShares};
use approx::assert_abs_diff_eq;
use frame_support::dispatch::{DispatchClass, GetDispatchInfo, Pays};
use frame_support::sp_runtime::DispatchError;
use frame_support::{assert_err, assert_noop, assert_ok, traits::Currency};
use frame_system::RawOrigin;
use share_pool::SafeFloat;
use sp_core::{Get, H256, U256};
use sp_runtime::PerU16;
use substrate_fixed::types::{U64F64, U96F32};
use subtensor_runtime_common::{AlphaBalance, NetUid, NetUidStorageIndex, TaoBalance, Token};

use super::mock;
use super::mock::*;
use crate::weights::WeightInfo;
use crate::*;

/***********************************************************
    staking::add_stake() tests
************************************************************/

#[test]
fn test_delegate_take_dispatch_info_pays_fee() {
    new_test_ext(1).execute_with(|| {
        let hotkey = U256::from(1);
        let take = PerU16::from_parts(SubtensorModule::get_min_delegate_take());

        let decrease_take_call =
            RuntimeCall::SubtensorModule(SubtensorCall::decrease_take { hotkey, take });
        let decrease_take_dispatch_info = decrease_take_call.get_dispatch_info();
        assert_eq!(decrease_take_dispatch_info.class, DispatchClass::Normal);
        assert_eq!(decrease_take_dispatch_info.pays_fee, Pays::Yes);

        let increase_take_call =
            RuntimeCall::SubtensorModule(SubtensorCall::increase_take { hotkey, take });
        let increase_take_dispatch_info = increase_take_call.get_dispatch_info();
        assert_eq!(increase_take_dispatch_info.class, DispatchClass::Normal);
        assert_eq!(increase_take_dispatch_info.pays_fee, Pays::Yes);
    });
}

#[test]
fn test_stake_alpha_dispatch_info_ok() {
    new_test_ext(1).execute_with(|| {
        let hotkey = U256::from(0);
        let amount = AlphaBalance::from(5000);
        let netuid = NetUid::from(1);
        let call = RuntimeCall::SubtensorModule(SubtensorCall::stake_alpha {
            hotkey,
            netuid,
            amount,
        });
        let di = call.get_dispatch_info();
        assert_eq!(di.extension_weight, frame_support::weights::Weight::zero(),);
        assert_eq!(di.class, DispatchClass::Normal,);
        assert_eq!(di.pays_fee, Pays::Yes,);
    });
}
#[test]
fn test_add_stake_ok_no_emission() {
    new_test_ext(1).execute_with(|| {
        let hotkey_account_id = U256::from(533453);
        let coldkey_account_id = U256::from(55453);
        let amount = DefaultMinStake::<Test>::get().to_u64() * 10;

        //add network
        let netuid = add_dynamic_network(&hotkey_account_id, &coldkey_account_id);
        remove_owner_registration_stake(netuid);

        // Give it some $$$ in his coldkey balance
        add_balance_to_coldkey_account(&coldkey_account_id, amount.into());

        // Check we have zero staked before transfer
        assert_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey_account_id),
            TaoBalance::ZERO
        );

        // Also total stake should be equal to the network initial lock

        // Transfer to hotkey account, and check if the result is ok
        let (alpha_staked, fee) = mock::swap_tao_to_alpha(netuid, amount.into());
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey_account_id),
            hotkey_account_id,
            netuid,
            amount.into()
        ));

        let (tao_expected, _) = mock::swap_alpha_to_tao(netuid, alpha_staked);
        let approx_fee = Default::default();

        assert_abs_diff_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey_account_id),
            tao_expected + approx_fee, // swap returns value after fee, so we need to compensate it
            epsilon = 10000.into(),
        );

        // Check if stake has increased
        assert_abs_diff_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey_account_id),
            (amount - fee).into(),
            epsilon = 10000.into()
        );

        // Check if balance has decreased
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&coldkey_account_id),
            1.into()
        );

        // Check if total stake has increased accordingly (the swap fee goes to the block
        // author and is not stake).
    });
}

#[test]
fn test_dividends_with_run_to_block() {
    new_test_ext(1).execute_with(|| {
        let neuron_src_hotkey_id = U256::from(1);
        let neuron_dest_hotkey_id = U256::from(2);
        let coldkey_account_id = U256::from(667);
        let hotkey_account_id = U256::from(668);
        let initial_stake: u64 = 5000;

        // add network
        let netuid = add_dynamic_network(&hotkey_account_id, &coldkey_account_id);
        Tempo::<Test>::insert(netuid, 13);

        // Register neuron(s)
        SubtensorModule::set_max_registrations_per_block(netuid, 3);
        SubtensorModule::set_max_allowed_uids(1.into(), 5);

        register_ok_neuron(netuid, neuron_src_hotkey_id, coldkey_account_id, 192213123);
        register_ok_neuron(netuid, neuron_dest_hotkey_id, coldkey_account_id, 12323);

        // Add some stake to src in ALPHA units.
        let src_alpha_before = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &neuron_src_hotkey_id,
            &coldkey_account_id,
            netuid,
        );

        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &neuron_src_hotkey_id,
            &coldkey_account_id,
            netuid,
            AlphaBalance::from(initial_stake),
        );

        let src_alpha_after_add = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &neuron_src_hotkey_id,
            &coldkey_account_id,
            netuid,
        );

        assert_eq!(
            src_alpha_after_add,
            src_alpha_before + AlphaBalance::from(initial_stake),
            "Src alpha stake did not increase correctly"
        );

        // Check if all three neurons are registered (dynamic subnet owner + 2 registrations).
        assert_eq!(SubtensorModule::get_subnetwork_n(netuid), 3);

        // Run a couple of blocks (may change prices / emission, but shouldn't move stake away).
        run_to_block(2);

        // Re-check ALPHA stake (not TAO value).
        let src_alpha_after_blocks = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &neuron_src_hotkey_id,
            &coldkey_account_id,
            netuid,
        );
        let dest_alpha_after_blocks = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &neuron_dest_hotkey_id,
            &coldkey_account_id,
            netuid,
        );

        // Src stake should not decrease; dest stake should still be zero (no stake transfer/dividends).
        assert!(
            src_alpha_after_blocks >= src_alpha_after_add,
            "Src alpha stake unexpectedly decreased"
        );
        assert!(
            dest_alpha_after_blocks.is_zero(),
            "Dest alpha stake unexpectedly increased"
        );
    });
}

#[test]
fn test_add_stake_err_signature() {
    new_test_ext(1).execute_with(|| {
        let hotkey_account_id = U256::from(654); // bogus
        let amount = 20000; // Not used
        let netuid = NetUid::from(1);

        assert_err!(
            buy_and_stake(
                RawOrigin::None.into(),
                hotkey_account_id,
                netuid,
                amount.into()
            ),
            DispatchError::BadOrigin
        );
    });
}

#[test]
fn test_add_stake_not_registered_key_pair() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1);
        let subnet_owner_hotkey = U256::from(2);
        let coldkey_account_id = U256::from(435445);
        let hotkey_account_id = U256::from(54544);
        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        let amount = DefaultMinStake::<Test>::get().to_u64() * 10;
        add_balance_to_coldkey_account(&coldkey_account_id, amount.into());
        assert_err!(
            buy_and_stake(
                RuntimeOrigin::signed(coldkey_account_id),
                hotkey_account_id,
                netuid,
                amount.into()
            ),
            Error::<Test>::HotKeyAccountNotExists
        );
    });
}

#[test]
fn test_add_stake_ok_neuron_does_not_belong_to_coldkey() {
    new_test_ext(1).execute_with(|| {
        let coldkey_id = U256::from(544);
        let hotkey_id = U256::from(54544);
        let other_cold_key = U256::from(99498);
        let netuid = add_dynamic_network(&hotkey_id, &coldkey_id);
        let stake = DefaultMinStake::<Test>::get() * 10.into();

        // Give it some $$$ in his coldkey balance
        add_balance_to_coldkey_account(&other_cold_key, stake.into());

        // Perform the request which is signed by a different cold key
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(other_cold_key),
            hotkey_id,
            netuid,
            stake,
        ));
    });
}

#[test]
fn test_add_stake_err_not_enough_belance() {
    new_test_ext(1).execute_with(|| {
        let coldkey_id = U256::from(544);
        let hotkey_id = U256::from(54544);
        let stake = DefaultMinStake::<Test>::get() * 10.into();
        let netuid = add_dynamic_network(&hotkey_id, &coldkey_id);

        // Lets try to stake with 0 balance in cold key account
        assert!(SubtensorModule::get_coldkey_balance(&coldkey_id) < stake);
        assert_err!(
            buy_and_stake(RuntimeOrigin::signed(coldkey_id), hotkey_id, netuid, stake,),
            Error::<Test>::NotEnoughBalanceToStake
        );
    });
}

#[test]
#[ignore]
fn test_add_stake_total_issuance_no_change() {
    // When we add stake, the total issuance of the balances pallet should not change
    //    this is because the stake should be part of the coldkey account balance (reserved/locked)
    new_test_ext(1).execute_with(|| {
        let hotkey_account_id = U256::from(561337);
        let coldkey_account_id = U256::from(61337);
        let netuid = add_dynamic_network(&hotkey_account_id, &coldkey_account_id);

        // Give it some $$$ in his coldkey balance
        let initial_balance = 10000;
        add_balance_to_coldkey_account(&coldkey_account_id, initial_balance.into());

        // Check we have zero staked before transfer
        let initial_stake = SubtensorModule::get_total_stake_for_hotkey(&hotkey_account_id);
        assert_eq!(initial_stake, TaoBalance::ZERO);

        // Check total balance is equal to initial balance
        let initial_total_balance = Balances::total_balance(&coldkey_account_id);
        assert_eq!(initial_total_balance, initial_balance.into());

        // Check total issuance is equal to initial balance
        let initial_total_issuance = Balances::total_issuance();
        assert_eq!(initial_total_issuance, initial_balance.into());

        // Also total stake should be zero

        // Stake to hotkey account, and check if the result is ok
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey_account_id),
            hotkey_account_id,
            netuid,
            10000.into()
        ));

        // Check if stake has increased
        let new_stake = SubtensorModule::get_total_stake_for_hotkey(&hotkey_account_id);
        assert_eq!(new_stake, 10000.into());

        // Check if free balance has decreased
        let new_free_balance = SubtensorModule::get_coldkey_balance(&coldkey_account_id);
        assert_eq!(new_free_balance, 0.into());

        // Check if total stake has increased accordingly.

        // Check if total issuance has remained the same. (no fee, includes reserved/locked balance)
        let total_issuance = Balances::total_issuance();
        assert_eq!(total_issuance, initial_total_issuance);
    });
}

// Regression: a divergent share pool (S/D > 1) must not let a coldkey withdraw more alpha
// than the hotkey pool really holds.
// SKIP_WASM_BUILD=1 cargo test --package pallet-subtensor --lib -- tests::staking::test_remove_stake_cannot_exceed_real_pool_value --exact
// PROTECTED_REGRESSION: Unstaking must not extract more alpha than the pool holds; changes require explicit human approval.
#[test]
fn test_remove_stake_cannot_exceed_real_pool_value() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1001);
        let subnet_owner_hotkey = U256::from(1002);
        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);
        let stake_amount = DefaultMinStake::<Test>::get() * 10.into();

        let _ = SubtensorModule::create_account_if_non_existent(&coldkey, &hotkey);
        add_balance_to_coldkey_account(&coldkey, stake_amount);
        stake_into_subnet_for_test(&hotkey, &coldkey, netuid, stake_amount).unwrap();

        // The hotkey pool holds exactly this much alpha in total (V).
        let real_alpha = TotalHotkeyAlpha::<Test>::get(hotkey, netuid);
        assert!(!real_alpha.is_zero());

        // Drive the coldkey's share to S = 3D, so the raw quote V * S / D = 3V.
        inflate_alpha_share(&hotkey, &coldkey, netuid, 3);

        // FIX 1: the quote is capped at the pool value.
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid),
            real_alpha
        );

        let alpha_out_before = SubnetAlphaOut::<Test>::get(netuid);
        let balance_before = SubtensorModule::get_coldkey_balance(&coldkey);

        // Ask for three times the pool. Silt: `unstake_alpha` refuses an amount above the
        // (capped) quote instead of capping it, so only the real pool value can leave.
        assert_noop!(
            unstake_and_sell(
                RuntimeOrigin::signed(coldkey),
                hotkey,
                netuid,
                real_alpha.saturating_mul(3.into()),
            ),
            Error::<Test>::NotEnoughStakeToWithdraw
        );
        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(coldkey),
            hotkey,
            netuid,
            real_alpha,
        ));

        let tao_received = SubtensorModule::get_coldkey_balance(&coldkey) - balance_before;
        assert!(!tao_received.is_zero());
        // Silt: sold at a fixed test price with no pool fee, so equality is allowed.
        assert!(
            tao_received <= stake_amount,
            "unstaking cannot return more TAO than was staked: {tao_received} > {stake_amount}"
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid),
            AlphaBalance::ZERO
        );
        assert_eq!(
            TotalHotkeyAlpha::<Test>::get(hotkey, netuid),
            AlphaBalance::ZERO
        );
        assert!(
            alpha_out_before.saturating_sub(SubnetAlphaOut::<Test>::get(netuid)) <= real_alpha,
            "no more alpha may leave circulation than the pool held"
        );

        // Nothing is left to withdraw, even though the stale share entry may still exist.
        assert!(
            unstake_and_sell(RuntimeOrigin::signed(coldkey), hotkey, netuid, 1.into()).is_err()
        );
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&coldkey) - balance_before,
            tao_received
        );
        assert_total_alpha_staked_invariant(netuid);
    });
}

// Regression for the two-member PoC: even when every member's raw quote exceeds the pool,
// the total that can leave the hotkey pool is bounded by what the pool really holds.
// SKIP_WASM_BUILD=1 cargo test --package pallet-subtensor --lib -- tests::staking::test_two_inflated_members_cannot_extract_more_than_pool --exact
// PROTECTED_REGRESSION: Inflated member shares must not drain unbacked TAO; changes require explicit human approval.
#[test]
fn test_two_inflated_members_cannot_extract_more_than_pool() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1001);
        let subnet_owner_hotkey = U256::from(1002);
        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        let coldkey_a = U256::from(1);
        let coldkey_b = U256::from(2);
        let hotkey = U256::from(3);
        let stake_amount = DefaultMinStake::<Test>::get() * 10.into();

        let _ = SubtensorModule::create_account_if_non_existent(&coldkey_a, &hotkey);
        let _ = SubtensorModule::create_account_if_non_existent(&coldkey_b, &hotkey);
        let mut tao_in = TaoBalance::ZERO;
        for coldkey in [&coldkey_a, &coldkey_b] {
            add_balance_to_coldkey_account(coldkey, stake_amount);
            stake_into_subnet_for_test(&hotkey, coldkey, netuid, stake_amount).unwrap();
            tao_in += stake_amount;
        }

        let real_alpha = TotalHotkeyAlpha::<Test>::get(hotkey, netuid);
        assert!(!real_alpha.is_zero());

        // Both members' shares are driven to S = 2D: each raw quote is 2V, capped to V.
        inflate_alpha_share(&hotkey, &coldkey_a, netuid, 2);
        inflate_alpha_share(&hotkey, &coldkey_b, netuid, 2);
        for coldkey in [&coldkey_a, &coldkey_b] {
            assert_eq!(
                SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                    &hotkey, coldkey, netuid
                ),
                real_alpha
            );
        }

        let alpha_out_before = SubnetAlphaOut::<Test>::get(netuid);
        let balance_a_before = SubtensorModule::get_coldkey_balance(&coldkey_a);
        let balance_b_before = SubtensorModule::get_coldkey_balance(&coldkey_b);

        // Each member tries to take the whole pool.
        let result_a =
            unstake_and_sell(RuntimeOrigin::signed(coldkey_a), hotkey, netuid, real_alpha);
        let result_b =
            unstake_and_sell(RuntimeOrigin::signed(coldkey_b), hotkey, netuid, real_alpha);
        assert!(result_a.is_ok() || result_b.is_ok());

        let tao_out = (SubtensorModule::get_coldkey_balance(&coldkey_a) - balance_a_before)
            + (SubtensorModule::get_coldkey_balance(&coldkey_b) - balance_b_before);
        // Silt: sold at a fixed test price with no pool fee, so equality is allowed.
        assert!(
            tao_out <= tao_in,
            "unstaking cannot return more TAO than was staked: {tao_out} > {tao_in}"
        );
        assert!(
            alpha_out_before.saturating_sub(SubnetAlphaOut::<Test>::get(netuid)) <= real_alpha,
            "no more alpha may leave circulation than the pool held"
        );
        // The pool is fully drained and quotes nothing further to anyone.
        assert_eq!(
            TotalHotkeyAlpha::<Test>::get(hotkey, netuid),
            AlphaBalance::ZERO
        );
        for coldkey in [&coldkey_a, &coldkey_b] {
            assert_eq!(
                SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                    &hotkey, coldkey, netuid
                ),
                AlphaBalance::ZERO
            );
        }
        assert_total_alpha_staked_invariant(netuid);
    });
}

// The debit reports the alpha it really removed: zero when the position cannot cover the
// request, the full amount otherwise.
// SKIP_WASM_BUILD=1 cargo test --package pallet-subtensor --lib -- tests::staking::test_decrease_stake_reports_actual_alpha_removed --exact
#[test]
fn test_decrease_stake_reports_actual_alpha_removed() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1001);
        let subnet_owner_hotkey = U256::from(1002);
        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);
        let amount: AlphaBalance = 1_000_000_000.into();

        let _ = SubtensorModule::create_account_if_non_existent(&coldkey, &hotkey);

        // No position yet: nothing can be removed.
        assert_eq!(
            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid, amount
            ),
            AlphaBalance::ZERO
        );

        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &coldkey, netuid, amount,
        );

        // Over-ask: no-op, reported as zero, position untouched.
        assert_eq!(
            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &coldkey,
                netuid,
                amount.saturating_add(1.into())
            ),
            AlphaBalance::ZERO
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid),
            amount
        );

        // Partial and then full debit report exactly what left the pool.
        let half: AlphaBalance = (amount.to_u64() / 2).into();
        assert_eq!(
            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid, half
            ),
            half
        );
        let remaining =
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid);
        assert_eq!(
            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid, remaining
            ),
            remaining
        );
        assert_eq!(
            TotalHotkeyAlpha::<Test>::get(hotkey, netuid),
            AlphaBalance::ZERO
        );
    });
}

/// Raw (uncapped) `S / D` of a coldkey's stored share against the pool denominator.
fn raw_share_ratio(hotkey: &U256, coldkey: &U256, netuid: NetUid) -> f64 {
    let share = AlphaV2::<Test>::get((hotkey, coldkey, netuid));
    let denominator = TotalHotkeySharesV2::<Test>::get(hotkey, netuid);
    if denominator.is_zero() {
        return 0.0;
    }
    share
        .div(&denominator)
        .map(f64::from)
        .unwrap_or(f64::INFINITY)
}

// Root-cause regression for the share-pool drift: pool-wide dividends interleaved with tiny
// member deposits and partial withdrawals used to push a member's raw S/D above 1 without
// bound (audit measurement: 1458x in 299 ops), which the value cap then turned into a claim
// on the whole pool. With the denominator-derived share update the raw ratio never exceeds
// 1 and the members are never quoted more than the pool holds.
// SKIP_WASM_BUILD=1 cargo test --package pallet-subtensor --lib -- tests::staking::test_share_pool_grind_keeps_member_share_within_denominator --exact
// PROTECTED_REGRESSION: Runtime share-pool accounting must prevent unbacked alpha; changes require explicit human approval.
#[test]
fn test_share_pool_grind_keeps_member_share_within_denominator() {
    new_test_ext(1).execute_with(|| {
        const RAO: u64 = 1_000_000_000;
        let owner_coldkey = U256::from(9001);
        let owner_hotkey = U256::from(9002);
        let netuid = add_dynamic_network(&owner_hotkey, &owner_coldkey);
        let hotkey = U256::from(3);
        let members = [U256::from(1), U256::from(2)];
        for coldkey in &members {
            let _ = SubtensorModule::create_account_if_non_existent(coldkey, &hotkey);
        }

        let mut peak_ratio = 0.0_f64;
        for seed in 0..40_u64 {
            // Fresh pool per seed, tiny genuine seeds as in the audit.
            TotalHotkeyAlpha::<Test>::remove(hotkey, netuid);
            TotalHotkeySharesV2::<Test>::remove(hotkey, netuid);
            for coldkey in &members {
                AlphaV2::<Test>::remove((hotkey, coldkey, netuid));
                SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                    &hotkey,
                    coldkey,
                    netuid,
                    AlphaBalance::from(6 * RAO / 1000),
                );
            }

            let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let mut next = || {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                state
            };
            for _ in 0..1500 {
                let who = if next() % 2 == 0 {
                    members[0]
                } else {
                    members[1]
                };
                match next() % 3 {
                    0 => SubtensorModule::increase_stake_for_hotkey_on_subnet(
                        &hotkey,
                        netuid,
                        AlphaBalance::from(1 + next() % (100 * RAO)),
                    ),
                    1 => SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                        &hotkey,
                        &who,
                        netuid,
                        AlphaBalance::from(1 + next() % (RAO / 1000)),
                    ),
                    _ => {
                        let quote = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                            &hotkey, &who, netuid,
                        )
                        .to_u64();
                        if quote > 0 {
                            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                                &hotkey,
                                &who,
                                netuid,
                                AlphaBalance::from(1 + next() % quote),
                            );
                        }
                    }
                }
                let pool_value = TotalHotkeyAlpha::<Test>::get(hotkey, netuid).to_u64();
                let denominator = TotalHotkeySharesV2::<Test>::get(hotkey, netuid);
                let mut quoted = 0_u128;
                for coldkey in &members {
                    peak_ratio = peak_ratio.max(raw_share_ratio(&hotkey, coldkey, netuid));
                    quoted += SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                        &hotkey, coldkey, netuid,
                    )
                    .to_u64() as u128;
                    // The uncapped quote is already within the pool; the value cap is a
                    // backstop that a reachable state never needs.
                    let uncapped: u64 = SafeFloat::from(pool_value)
                        .mul_div(
                            &AlphaV2::<Test>::get((hotkey, coldkey, netuid)),
                            &denominator,
                        )
                        .map(u64::from)
                        .unwrap_or_default();
                    assert!(
                        uncapped <= pool_value,
                        "seed {seed}: uncapped quote {uncapped} exceeds pool value {pool_value}"
                    );
                }
                assert!(
                    quoted <= pool_value as u128,
                    "seed {seed}: members quoted {quoted} but pool holds {pool_value}"
                );
            }
        }
        assert!(
            peak_ratio <= 1.0,
            "raw S/D must stay bounded by 1, got {peak_ratio}"
        );
    });
}

// A pool that was left with inflated stored shares (S = 2D for two coldkeys, the state the
// old drift produced) is drained by one of them through the value cap. That closes the pool,
// so the other inflated share is retired: an innocent later depositor owns the whole pool,
// the stale share is quoted zero and cannot withdraw, and the depositor recovers its stake.
// SKIP_WASM_BUILD=1 cargo test --package pallet-subtensor --lib -- tests::staking::test_later_depositor_recovers_stake_after_pool_drained_through_cap --exact
// PROTECTED_REGRESSION: Stale shares must not steal a later depositor stake; changes require explicit human approval.
#[test]
fn test_later_depositor_recovers_stake_after_pool_drained_through_cap() {
    new_test_ext(1).execute_with(|| {
        let owner_coldkey = U256::from(9001);
        let owner_hotkey = U256::from(9002);
        let netuid = add_dynamic_network(&owner_hotkey, &owner_coldkey);

        let hotkey = U256::from(3);
        let coldkey_a = U256::from(1);
        let coldkey_b = U256::from(2);
        let coldkey_c = U256::from(4);
        for coldkey in [&coldkey_a, &coldkey_b, &coldkey_c] {
            let _ = SubtensorModule::create_account_if_non_existent(coldkey, &hotkey);
        }
        let stake = DefaultMinStake::<Test>::get() * 100.into();
        for coldkey in [&coldkey_a, &coldkey_b] {
            add_balance_to_coldkey_account(coldkey, stake * 2.into());
            stake_into_subnet_for_test(&hotkey, coldkey, netuid, stake).unwrap();
        }
        let pool_before = TotalHotkeyAlpha::<Test>::get(hotkey, netuid);
        assert!(!pool_before.is_zero());
        inflate_alpha_share(&hotkey, &coldkey_a, netuid, 2);
        inflate_alpha_share(&hotkey, &coldkey_b, netuid, 2);
        let epoch_before = AlphaSharePoolEpoch::<Test>::get(hotkey, netuid);

        // A drains the whole pool through the cap.
        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(coldkey_a),
            hotkey,
            netuid,
            pool_before,
        ));
        assert_eq!(
            TotalHotkeyAlpha::<Test>::get(hotkey, netuid),
            AlphaBalance::ZERO
        );
        assert!(!TotalHotkeySharesV2::<Test>::contains_key(hotkey, netuid));
        assert_eq!(
            AlphaSharePoolEpoch::<Test>::get(hotkey, netuid),
            epoch_before + 1,
            "closing the pool moves it to a new epoch"
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey_b, netuid
            ),
            AlphaBalance::ZERO,
            "stale share is retired"
        );
        // A dividend landing on the closed pool must not revive the leftover row.
        SubtensorModule::increase_stake_for_hotkey_on_subnet(&hotkey, netuid, 1_000.into());
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey_b, netuid
            ),
            AlphaBalance::ZERO
        );
        assert!(SubtensorModule::alpha_share_is_retired(
            &hotkey, &coldkey_b, netuid
        ));

        // Innocent C stakes fresh TAO into the same hotkey.
        let c_tao_in = DefaultMinStake::<Test>::get() * 50.into();
        add_balance_to_coldkey_account(&coldkey_c, c_tao_in * 2.into());
        let c_balance_before = SubtensorModule::get_coldkey_balance(&coldkey_c);
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey_c),
            hotkey,
            netuid,
            c_tao_in,
        ));
        let c_paid = c_balance_before - SubtensorModule::get_coldkey_balance(&coldkey_c);
        assert_eq!(
            AlphaSharePoolEpoch::<Test>::get(hotkey, netuid),
            epoch_before + 2,
            "re-opening the pool moves it to a new epoch again"
        );
        let pool_after_c = TotalHotkeyAlpha::<Test>::get(hotkey, netuid);
        let quote_c = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &coldkey_c, netuid,
        );
        let quote_b = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &coldkey_b, netuid,
        );
        assert_eq!(
            quote_c, pool_after_c,
            "the new depositor owns the whole pool"
        );
        assert_eq!(quote_b, AlphaBalance::ZERO);
        assert_eq!(
            TotalHotkeySharesV2::<Test>::get(hotkey, netuid),
            AlphaV2::<Test>::get((hotkey, coldkey_c, netuid)),
            "denominator equals the only live share"
        );

        // The dormant share cannot take anything.
        let b_balance_before = SubtensorModule::get_coldkey_balance(&coldkey_b);
        assert!(
            unstake_and_sell(RuntimeOrigin::signed(coldkey_b), hotkey, netuid, 1.into()).is_err()
        );
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&coldkey_b),
            b_balance_before
        );

        // C recovers its stake (less swap fees).
        let c_balance_before_exit = SubtensorModule::get_coldkey_balance(&coldkey_c);
        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(coldkey_c),
            hotkey,
            netuid,
            quote_c,
        ));
        let c_recovered = SubtensorModule::get_coldkey_balance(&coldkey_c) - c_balance_before_exit;
        assert!(
            c_recovered.to_u64() as u128 * 100 >= c_paid.to_u64() as u128 * 99,
            "depositor must recover its stake: paid {c_paid}, recovered {c_recovered}"
        );
        assert_eq!(
            TotalHotkeyAlpha::<Test>::get(hotkey, netuid),
            AlphaBalance::ZERO
        );

        // The former stale member can stake again and gets exactly its new position.
        add_balance_to_coldkey_account(&coldkey_b, c_tao_in * 2.into());
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey_b),
            hotkey,
            netuid,
            c_tao_in,
        ));
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey_b, netuid
            ),
            TotalHotkeyAlpha::<Test>::get(hotkey, netuid)
        );
        assert_total_alpha_staked_invariant(netuid);
    });
}

// A pool with recorded shares but no value cannot price a deposit. Instead of handing the
// depositor nothing (and the dormant shares everything), the deposit re-opens the pool.
// SKIP_WASM_BUILD=1 cargo test --package pallet-subtensor --lib -- tests::staking::test_deposit_into_valueless_pool_with_dormant_shares --exact
// PROTECTED_REGRESSION: deposit into valueless pool with dormant shares; changes require explicit human approval.
#[test]
fn test_deposit_into_valueless_pool_with_dormant_shares() {
    new_test_ext(1).execute_with(|| {
        let owner_coldkey = U256::from(9001);
        let owner_hotkey = U256::from(9002);
        let netuid = add_dynamic_network(&owner_hotkey, &owner_coldkey);
        let hotkey = U256::from(3);
        let dormant = U256::from(1);
        let depositor = U256::from(2);
        let _ = SubtensorModule::create_account_if_non_existent(&dormant, &hotkey);
        let _ = SubtensorModule::create_account_if_non_existent(&depositor, &hotkey);

        // Legacy state: shares without value.
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, SafeFloat::from(1_000_u64));
        AlphaV2::<Test>::insert((hotkey, dormant, netuid), SafeFloat::from(3_000_u64));
        assert_eq!(
            TotalHotkeyAlpha::<Test>::get(hotkey, netuid),
            AlphaBalance::ZERO
        );

        let amount: AlphaBalance = 5_000_000_000_u64.into();
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &depositor, netuid, amount,
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &depositor, netuid
            ),
            amount
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &dormant, netuid),
            AlphaBalance::ZERO
        );
        // Closed (shares without value) and re-opened: two transitions.
        assert_eq!(AlphaSharePoolEpoch::<Test>::get(hotkey, netuid), 2);
        assert_eq!(
            AlphaShareEpoch::<Test>::get((hotkey, depositor, netuid)),
            2,
            "the live row is stamped with the new epoch"
        );

        // Dividends go to the live member only.
        SubtensorModule::increase_stake_for_hotkey_on_subnet(&hotkey, netuid, amount);
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &depositor, netuid
            ),
            amount * 2.into()
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &dormant, netuid),
            AlphaBalance::ZERO
        );
    });
}

// Pre-upgrade state: a pool drained through the cap under the old code left inflated rows
// behind with no denominator and no epoch stamps. Re-opening it must retire those rows.
// SKIP_WASM_BUILD=1 cargo test --package pallet-subtensor --lib -- tests::staking::test_legacy_leftover_rows_cannot_claim_reopened_pool --exact
// PROTECTED_REGRESSION: legacy leftover rows cannot claim reopened pool; changes require explicit human approval.
#[test]
fn test_legacy_leftover_rows_cannot_claim_reopened_pool() {
    new_test_ext(1).execute_with(|| {
        let owner_coldkey = U256::from(9001);
        let owner_hotkey = U256::from(9002);
        let netuid = add_dynamic_network(&owner_hotkey, &owner_coldkey);
        let hotkey = U256::from(3);
        let leftover = U256::from(1);
        let depositor = U256::from(2);
        let _ = SubtensorModule::create_account_if_non_existent(&leftover, &hotkey);
        let _ = SubtensorModule::create_account_if_non_existent(&depositor, &hotkey);

        // Legacy drained pool: no denominator, no value, an inflated row, no epoch rows.
        AlphaV2::<Test>::insert(
            (hotkey, leftover, netuid),
            SafeFloat::from(10_000_000_000_u64),
        );
        assert!(!TotalHotkeySharesV2::<Test>::contains_key(hotkey, netuid));
        assert_eq!(AlphaSharePoolEpoch::<Test>::get(hotkey, netuid), 0);

        let amount: AlphaBalance = 5_000_000_000_u64.into();
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &depositor, netuid, amount,
        );
        assert_eq!(AlphaSharePoolEpoch::<Test>::get(hotkey, netuid), 1);
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &depositor, netuid
            ),
            amount,
            "the depositor owns the whole re-opened pool"
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &leftover, netuid),
            AlphaBalance::ZERO,
            "pre-epoch leftover row is retired"
        );
        assert_eq!(
            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &leftover,
                netuid,
                1.into()
            ),
            AlphaBalance::ZERO
        );
        // Dividends go to the live member only.
        SubtensorModule::increase_stake_for_hotkey_on_subnet(&hotkey, netuid, amount);
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &depositor, netuid
            ),
            amount * 2.into()
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &leftover, netuid),
            AlphaBalance::ZERO
        );
    });
}

#[test]
fn test_remove_stake_ok_no_emission() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1);
        let subnet_owner_hotkey = U256::from(2);
        let coldkey_account_id = U256::from(4343);
        let hotkey_account_id = U256::from(4968585);
        let amount = DefaultMinStake::<Test>::get() * 10.into();

        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        register_ok_neuron(netuid, hotkey_account_id, coldkey_account_id, 192213123);

        // Clear any implicit existing stake so we can fully remove exactly `amount`
        let existing = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_account_id,
            &coldkey_account_id,
            netuid,
        );
        if !existing.is_zero() {
            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_account_id,
                &coldkey_account_id,
                netuid,
                existing,
            );
        }

        // Create stake without relying on any emission/weights assumptions
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_account_id,
            &coldkey_account_id,
            netuid,
            amount.to_u64().into(),
        );

        let expected_stake: AlphaBalance = amount.to_u64().into();
        let epsilon_stake: AlphaBalance = (amount.to_u64() / 1000).into();

        assert_abs_diff_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_account_id,
                &coldkey_account_id,
                netuid
            ),
            expected_stake,
            epsilon = epsilon_stake
        );

        // Snapshot baselines before we top up SubnetTAO / TotalStake
        let balance_before = SubtensorModule::get_coldkey_balance(&coldkey_account_id);

        // Add subnet TAO so remove_stake can pay out (keep original pattern)
        let (_amount_tao, fee) = mock::swap_alpha_to_tao(netuid, amount.to_u64().into());

        // Do the magic
        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(coldkey_account_id),
            hotkey_account_id,
            netuid,
            amount.to_u64().into()
        ));

        // we do not expect the exact amount due to slippage, but it must increase meaningfully
        let balance_after = SubtensorModule::get_coldkey_balance(&coldkey_account_id);
        assert!(balance_after > balance_before);
        assert!(
            (balance_after - balance_before) > amount / 10.into() * 9.into() - fee.into(),
            "Payout lower than expected lower bound"
        );

        // All stake removed
        assert!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_account_id,
                &coldkey_account_id,
                netuid
            )
            .is_zero()
        );

        // Total stake should net-increase only by fee (everything else returned)
    });
}

#[test]
fn test_remove_stake_amount_too_low() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1);
        let subnet_owner_hotkey = U256::from(2);
        let coldkey_account_id = U256::from(4343);
        let hotkey_account_id = U256::from(4968585);
        let amount: u64 = 10_000;

        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        register_ok_neuron(netuid, hotkey_account_id, coldkey_account_id, 192213123);

        // Ensure deterministic starting stake for this (hotkey,coldkey,netuid)
        let existing = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_account_id,
            &coldkey_account_id,
            netuid,
        );
        if !existing.is_zero() {
            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_account_id,
                &coldkey_account_id,
                netuid,
                existing,
            );
        }

        // Give the neuron some stake to remove
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_account_id,
            &coldkey_account_id,
            netuid,
            amount.into(),
        );

        // Removing zero should fail
        crate::assert_noop_ignore_postinfo!(
            unstake_and_sell(
                RuntimeOrigin::signed(coldkey_account_id),
                hotkey_account_id,
                netuid,
                AlphaBalance::ZERO
            ),
            Error::<Test>::AmountTooLow
        );
    });
}

#[test]
fn test_remove_stake_below_min_stake() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1);
        let subnet_owner_hotkey = U256::from(2);
        let coldkey_account_id = U256::from(4343);
        let hotkey_account_id = U256::from(4968585);

        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        register_ok_neuron(netuid, hotkey_account_id, coldkey_account_id, 192213123);

        // Clear any implicit existing stake so the test always starts below-min
        let existing = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_account_id,
            &coldkey_account_id,
            netuid,
        );
        if !existing.is_zero() {
            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_account_id,
                &coldkey_account_id,
                netuid,
                existing,
            );
        }

        let min_stake = DefaultMinStake::<Test>::get();
        let amount = AlphaBalance::from(min_stake.to_u64() / 2);

        // Give the neuron some *below-min* stake to remove
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_account_id,
            &coldkey_account_id,
            netuid,
            amount,
        );

        // Unstake less than full stake -> leaves a non-zero remainder below min -> errors
        crate::assert_noop_ignore_postinfo!(
            unstake_and_sell(
                RuntimeOrigin::signed(coldkey_account_id),
                hotkey_account_id,
                netuid,
                amount - 1.into()
            ),
            Error::<Test>::AmountTooLow
        );

        // Unstaking full stake - works
        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(coldkey_account_id),
            hotkey_account_id,
            netuid,
            amount
        ));
        assert!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_account_id,
                &coldkey_account_id,
                netuid,
            )
            .is_zero()
        );
    });
}

#[test]
fn test_remove_stake_err_signature() {
    new_test_ext(1).execute_with(|| {
        let hotkey_account_id = U256::from(4968585);
        let amount = AlphaBalance::from(10000); // Amount to be removed
        let netuid = NetUid::from(1);

        assert_err!(
            unstake_and_sell(RawOrigin::None.into(), hotkey_account_id, netuid, amount,),
            DispatchError::BadOrigin
        );
    });
}

#[test]
fn test_remove_stake_ok_hotkey_does_not_belong_to_coldkey() {
    new_test_ext(1).execute_with(|| {
        let coldkey_id = U256::from(544);
        let hotkey_id = U256::from(54544);
        let other_cold_key = U256::from(99498);
        let amount = DefaultMinStake::<Test>::get().to_u64() * 10;
        let netuid = add_dynamic_network(&hotkey_id, &coldkey_id);

        // Give the neuron some stake to remove
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &other_cold_key,
            netuid,
            amount.into(),
        );

        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(other_cold_key),
            hotkey_id,
            netuid,
            amount.into(),
        ));
    });
}

#[test]
fn test_remove_stake_no_enough_stake() {
    new_test_ext(1).execute_with(|| {
        let coldkey_id = U256::from(544);
        let hotkey_id = U256::from(54544);
        let amount = DefaultMinStake::<Test>::get().to_u64() * 10;
        let netuid = add_dynamic_network(&hotkey_id, &coldkey_id);
        remove_owner_registration_stake(netuid);

        assert_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey_id),
            TaoBalance::ZERO
        );

        assert_err!(
            unstake_and_sell(
                RuntimeOrigin::signed(coldkey_id),
                hotkey_id,
                netuid,
                amount.into(),
            ),
            Error::<Test>::NotEnoughStakeToWithdraw
        );
    });
}

#[test]
fn test_remove_stake_total_balance_no_change() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1);
        let subnet_owner_hotkey = U256::from(2);
        let hotkey_account_id = U256::from(571337);
        let coldkey_account_id = U256::from(71337);
        let amount: u64 = DefaultMinStake::<Test>::get().to_u64() * 10;

        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        register_ok_neuron(netuid, hotkey_account_id, coldkey_account_id, 192213123);

        // Set fee rate to 0 so that alpha fee is not moved to block producer
        let fee: u64 = 0;

        // Clear any implicit existing stake so the test is deterministic
        let existing = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_account_id,
            &coldkey_account_id,
            netuid,
        );
        if !existing.is_zero() {
            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_account_id,
                &coldkey_account_id,
                netuid,
                existing,
            );
        }

        let balance_before = SubtensorModule::get_coldkey_balance(&coldkey_account_id);
        let total_balance_before = Balances::total_balance(&coldkey_account_id);

        // Give the neuron some stake to remove
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_account_id,
            &coldkey_account_id,
            netuid,
            amount.into(),
        );

        // Add subnet TAO for the equivalent amount added at price
        let amount_tao = U96F32::from_num(amount) * U96F32::from_num(current_alpha_price(netuid));
        let amount_tao: TaoBalance = amount_tao.to_num::<u64>().into();

        // Remove stake
        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(coldkey_account_id),
            hotkey_account_id,
            netuid,
            amount.into()
        ));

        let balance_after = SubtensorModule::get_coldkey_balance(&coldkey_account_id);
        let total_balance_after = Balances::total_balance(&coldkey_account_id);

        // Free balance should increase by roughly the TAO paid out (net of swap mechanics)
        assert!(balance_after > balance_before);
        assert!(
            (balance_after - balance_before) > amount_tao / 10.into() * 9.into() - fee.into(),
            "Payout lower than expected lower bound"
        );

        // Total balance should track the same change (since stake becomes free)
        assert!(total_balance_after > total_balance_before);

        // Total stake should net-increase only by fee

        assert_abs_diff_eq!(
            total_balance_after - total_balance_before,
            amount_tao - fee.into(),
            epsilon = TaoBalance::from(amount) / 1000.into()
        );
    });
}

#[test]
fn test_remove_stake_total_issuance_no_change() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1);
        let subnet_owner_hotkey = U256::from(2);
        let hotkey_account_id = U256::from(581337);
        let coldkey_account_id = U256::from(81337);
        let amount: u64 = DefaultMinStake::<Test>::get().to_u64() * 10;

        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        register_ok_neuron(netuid, hotkey_account_id, coldkey_account_id, 192213123);

        // Set fee rate to 0 so that alpha fee is not moved to block producer

        // Ensure the coldkey has at least 'amount' more balance available for staking
        add_balance_to_coldkey_account(&coldkey_account_id, amount.into());

        // Baselines (after registration + funding)
        let balance_before_stake = SubtensorModule::get_coldkey_balance(&coldkey_account_id);
        let issuance_before = Balances::total_issuance();

        // Stake exactly `amount` TAO
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey_account_id),
            hotkey_account_id,
            netuid,
            TaoBalance::from(amount),
        ));

        let issuance_after_stake = Balances::total_issuance();

        // Staking burns `amount` from balances issuance in this system design.
        assert_abs_diff_eq!(issuance_before, issuance_after_stake, epsilon = 1.into());

        // Remove all stake
        let stake_alpha = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_account_id,
            &coldkey_account_id,
            netuid,
        );

        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(coldkey_account_id),
            hotkey_account_id,
            netuid,
            stake_alpha,
        ));

        let issuance_after_unstake = Balances::total_issuance();

        // Ground-truth fee/loss is the net issuance reduction after stake+unstake.
        let fee_balance = issuance_before.saturating_sub(issuance_after_unstake);
        let total_fee_actual: u64 = fee_balance.into();

        // Final coldkey balance should be baseline minus the effective fee.
        let balance_after = SubtensorModule::get_coldkey_balance(&coldkey_account_id);
        assert_abs_diff_eq!(
            balance_after,
            (balance_before_stake.saturating_sub(total_fee_actual.into())).into(),
            epsilon = 50.into()
        );

        // Stake should be cleared.
        assert!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_account_id,
                &coldkey_account_id,
                netuid
            )
            .is_zero()
        );

        // Total stake should only increase by what stayed in pools (fees/rounding).
    });
}

// cargo test --package pallet-subtensor --lib -- tests::staking::test_remove_prev_epoch_stake --exact --show-output --nocapture
#[test]
fn test_remove_prev_epoch_stake() {
    new_test_ext(1).execute_with(|| {
        // Test case: (amount_to_stake, AlphaDividendsPerSubnet, TotalHotkeyAlphaLastEpoch, expected_fee)
        [
            // No previous epoch stake and low hotkey stake
            (
                DefaultMinStake::<Test>::get().to_u64() * 10,
                0_u64,
                1000_u64,
            ),
            // Same, but larger amount to stake - we get 0.005% for unstake
            (1_000_000_000, 0_u64, 1000_u64),
            (100_000_000_000, 0_u64, 1000_u64),
            // Lower previous epoch stake than current stake
            // Staking/unstaking 100 TAO, divs / total = 0.1 => fee is 1 TAO
            (100_000_000_000, 1_000_000_000_u64, 10_000_000_000_u64),
            // Staking/unstaking 100 TAO, divs / total = 0.001 => fee is 0.01 TAO
            (100_000_000_000, 10_000_000_u64, 10_000_000_000_u64),
            // Higher previous epoch stake than current stake
            (1_000_000_000, 100_000_000_000_u64, 100_000_000_000_000_u64),
        ]
        .into_iter()
        .for_each(|(amount_to_stake, alpha_divs, hotkey_alpha)| {
            let alpha_divs = AlphaBalance::from(alpha_divs);
            let hotkey_alpha = AlphaBalance::from(hotkey_alpha);
            let subnet_owner_coldkey = U256::from(1);
            let subnet_owner_hotkey = U256::from(2);
            let hotkey_account_id = U256::from(581337);
            let coldkey_account_id = U256::from(81337);
            let amount = amount_to_stake;
            let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
            register_ok_neuron(netuid, hotkey_account_id, coldkey_account_id, 192213123);

            // Give it some $$$ in his coldkey balance
            add_balance_to_coldkey_account(&coldkey_account_id, amount.into());
            AlphaDividendsPerSubnet::<Test>::insert(netuid, hotkey_account_id, alpha_divs);
            TotalHotkeyAlphaLastEpoch::<Test>::insert(hotkey_account_id, netuid, hotkey_alpha);
            let balance_before = SubtensorModule::get_coldkey_balance(&coldkey_account_id);

            // Stake to hotkey account, and check if the result is ok
            let (_, fee) = mock::swap_tao_to_alpha(netuid, amount.into());
            assert_ok!(buy_and_stake(
                RuntimeOrigin::signed(coldkey_account_id),
                hotkey_account_id,
                netuid,
                amount.into()
            ));

            // Remove all stake
            let stake = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_account_id,
                &coldkey_account_id,
                netuid,
            );

            let fee = mock::swap_alpha_to_tao(netuid, stake).1 + fee;
            assert_ok!(unstake_and_sell(
                RuntimeOrigin::signed(coldkey_account_id),
                hotkey_account_id,
                netuid,
                stake
            ));

            // Measure actual fee
            let balance_after = SubtensorModule::get_coldkey_balance(&coldkey_account_id);
            let actual_fee = balance_before - balance_after;

            assert_abs_diff_eq!(actual_fee, fee.into(), epsilon = (fee / 100).into());
        });
    });
}

// cargo test --package pallet-subtensor --lib -- tests::staking::test_staking_sets_div_variables --exact --show-output --nocapture
#[test]
fn test_staking_sets_div_variables() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1);
        let subnet_owner_hotkey = U256::from(2);
        let hotkey_account_id = U256::from(581337);
        let coldkey_account_id = U256::from(81337);
        let amount = 100_000_000_000_u64;
        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        remove_owner_registration_stake(netuid);
        let tempo = 10;
        Tempo::<Test>::insert(netuid, tempo);
        register_ok_neuron(netuid, hotkey_account_id, coldkey_account_id, 192213123);

        // Give it some $$$ in his coldkey balance
        add_balance_to_coldkey_account(&coldkey_account_id, amount.into());

        // Verify that divident variables are clear in the beginning
        assert_eq!(
            AlphaDividendsPerSubnet::<Test>::get(netuid, hotkey_account_id),
            AlphaBalance::ZERO
        );
        assert_eq!(
            TotalHotkeyAlphaLastEpoch::<Test>::get(hotkey_account_id, netuid),
            AlphaBalance::ZERO
        );

        // Stake to hotkey account, and check if the result is ok
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey_account_id),
            hotkey_account_id,
            netuid,
            amount.into()
        ));

        // Verify that divident variables are still clear in the beginning
        assert_eq!(
            AlphaDividendsPerSubnet::<Test>::get(netuid, hotkey_account_id),
            AlphaBalance::ZERO
        );
        assert_eq!(
            TotalHotkeyAlphaLastEpoch::<Test>::get(hotkey_account_id, netuid),
            AlphaBalance::ZERO
        );

        // Wait for 1 epoch
        step_epochs(1, netuid);

        // Verify that divident variables have been set
        let stake = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_account_id,
            &coldkey_account_id,
            netuid,
        );

        assert!(
            AlphaDividendsPerSubnet::<Test>::get(netuid, hotkey_account_id) > AlphaBalance::ZERO
        );
        assert_abs_diff_eq!(
            TotalHotkeyAlphaLastEpoch::<Test>::get(hotkey_account_id, netuid),
            stake,
            epsilon = stake / 100_000.into()
        );
    });
}

/***********************************************************
    staking::get_coldkey_balance() tests
************************************************************/
#[test]
fn test_get_coldkey_balance_no_balance() {
    new_test_ext(1).execute_with(|| {
        let coldkey_account_id = U256::from(5454); // arbitrary
        let result = SubtensorModule::get_coldkey_balance(&coldkey_account_id);

        // Arbitrary account should have 0 balance
        assert_eq!(result, 0.into());
    });
}

#[test]
fn test_get_coldkey_balance_with_balance() {
    new_test_ext(1).execute_with(|| {
        let coldkey_account_id = U256::from(5454); // arbitrary
        let amount = 1337;

        // Put the balance on the account
        add_balance_to_coldkey_account(&coldkey_account_id, amount.into());

        let result = SubtensorModule::get_coldkey_balance(&coldkey_account_id);

        // Arbitrary account should have 0 balance
        assert_eq!(result, amount.into());
    });
}

// /***********************************************************
// 	staking::increase_stake_for_hotkey_and_coldkey_on_subnet() tests
// ************************************************************/
#[test]
fn test_add_stake_to_hotkey_account_ok() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1);
        let subnet_owner_hotkey = U256::from(2);
        let hotkey_id = U256::from(5445);
        let coldkey_id = U256::from(5443433);
        let amount: u64 = 10_000;

        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        register_ok_neuron(netuid, hotkey_id, coldkey_id, 192213123);

        // Check stake in ALPHA units for this hotkey/coldkey/netuid triple.
        let alpha_before = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
        );

        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
            AlphaBalance::from(amount),
        );

        let alpha_after = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
        );

        assert_eq!(
            alpha_after,
            alpha_before + AlphaBalance::from(amount),
            "Alpha stake did not increase by the expected amount"
        );
    });
}

/************************************************************
    staking::remove_stake_from_hotkey_account() tests
************************************************************/
#[test]
fn test_remove_stake_from_hotkey_account() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1);
        let subnet_owner_hotkey = U256::from(2);
        let hotkey_id = U256::from(5445);
        let coldkey_id = U256::from(5443433);
        let amount: AlphaBalance = 10_000u64.into();

        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        register_ok_neuron(netuid, hotkey_id, coldkey_id, 192213123);

        // Baselines before adding stake.
        let alpha_before = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
        );
        let total_before = SubtensorModule::get_total_stake_for_hotkey(&hotkey_id);

        // Add alpha stake directly through the internal helper.
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
            amount,
        );

        // Alpha stake should increase by exactly the credited alpha amount.
        let alpha_after_add = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
        );
        assert_eq!(alpha_after_add, alpha_before.saturating_add(amount));

        // Tao-equivalent total stake should have increased from baseline.
        assert!(SubtensorModule::get_total_stake_for_hotkey(&hotkey_id) > total_before);

        // Remove exactly the same alpha amount.
        SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
            amount,
        );

        // Alpha stake should return to its original baseline.
        let alpha_after_remove = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
        );
        assert_eq!(alpha_after_remove, alpha_before);

        // Tao-equivalent total stake should also return to baseline.
        assert_abs_diff_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey_id),
            total_before,
            epsilon = 10.into()
        );
    });
}

#[test]
fn test_remove_stake_from_hotkey_account_registered_in_various_networks() {
    new_test_ext(1).execute_with(|| {
        let hotkey_id = U256::from(5445);
        let coldkey_id = U256::from(5443433);
        let amount: u64 = 10_000;
        let netuid = add_dynamic_network(&hotkey_id, &coldkey_id);
        remove_owner_registration_stake(netuid);
        let netuid_ex = add_dynamic_network(&hotkey_id, &coldkey_id);
        remove_owner_registration_stake(netuid_ex);

        let neuron_uid = match SubtensorModule::get_uid_for_net_and_hotkey(netuid, &hotkey_id) {
            Ok(k) => k,
            Err(e) => panic!("Error: {e:?}"),
        };

        let neuron_uid_ex = match SubtensorModule::get_uid_for_net_and_hotkey(netuid_ex, &hotkey_id)
        {
            Ok(k) => k,
            Err(e) => panic!("Error: {e:?}"),
        };

        // Add some stake that can be removed
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
            amount.into(),
        );

        assert_eq!(
            SubtensorModule::get_stake_for_uid_and_subnetwork(netuid, neuron_uid),
            amount.into()
        );
        assert_eq!(
            SubtensorModule::get_stake_for_uid_and_subnetwork(netuid_ex, neuron_uid_ex),
            AlphaBalance::ZERO
        );

        // Remove all stake
        SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
            amount.into(),
        );

        //
        assert_eq!(
            SubtensorModule::get_stake_for_uid_and_subnetwork(netuid, neuron_uid),
            AlphaBalance::ZERO
        );
        assert_eq!(
            SubtensorModule::get_stake_for_uid_and_subnetwork(netuid_ex, neuron_uid_ex),
            AlphaBalance::ZERO
        );
    });
}

// /************************************************************
// 	staking::add_balance_to_coldkey_account() tests
// ************************************************************/
#[test]
fn test_add_balance_to_coldkey_account_ok() {
    new_test_ext(1).execute_with(|| {
        let coldkey_id = U256::from(4444322);
        let amount = 50000;
        add_balance_to_coldkey_account(&coldkey_id, amount.into());
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&coldkey_id),
            amount.into()
        );
    });
}

// /***********************************************************
// 	staking::remove_balance_from_coldkey_account() tests
// ************************************************************/
#[test]
fn test_remove_balance_from_coldkey_account_ok() {
    new_test_ext(1).execute_with(|| {
        let coldkey_account_id = U256::from(434324); // Random
        let amount = 10000; // Arbitrary
        let netuid = NetUid::from(1);
        // Put some $$ on the bank
        add_balance_to_coldkey_account(&coldkey_account_id, amount.into());
        NetworksAdded::<Test>::insert(netuid, true);
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&coldkey_account_id),
            amount.into()
        );
        // Should be able to withdraw without hassle
        let result =
            SubtensorModule::transfer_tao_to_subnet(netuid, &coldkey_account_id, amount.into());
        assert!(result.is_ok());
    });
}

#[test]
fn test_remove_balance_from_coldkey_account_failed() {
    new_test_ext(1).execute_with(|| {
        let coldkey_account_id = U256::from(434324); // Random
        let amount = 10000; // Arbitrary

        let netuid = NetUid::from(1);
        NetworksAdded::<Test>::insert(netuid, true);

        // Try to remove stake from the coldkey account. This should fail,
        // as there is no balance, nor does the account exist
        let result =
            SubtensorModule::transfer_tao_to_subnet(netuid, &coldkey_account_id, amount.into());
        assert_eq!(result, Err(Error::<Test>::InsufficientTaoBalance.into()));
    });
}

//************************************************************
// 	staking::hotkey_belongs_to_coldkey() tests
// ************************************************************/
#[test]
fn test_hotkey_belongs_to_coldkey_ok() {
    new_test_ext(1).execute_with(|| {
        let hotkey_id = U256::from(4434334);
        let coldkey_id = U256::from(34333);
        let netuid = NetUid::from(1);
        let tempo: u16 = 13;
        let start_nonce: u64 = 0;
        add_network(netuid, tempo, 0);
        register_ok_neuron(netuid, hotkey_id, coldkey_id, start_nonce);
        assert_eq!(
            SubtensorModule::get_owning_coldkey_for_hotkey(&hotkey_id),
            coldkey_id
        );
    });
}
// /************************************************************
// 	staking::can_remove_balance_from_coldkey_account() tests
// ************************************************************/
#[test]
fn test_can_remove_balane_from_coldkey_account_ok() {
    new_test_ext(1).execute_with(|| {
        let coldkey_id = U256::from(87987984);
        let initial_amount = 10000;
        let remove_amount = 5000;
        add_balance_to_coldkey_account(&coldkey_id, initial_amount.into());
        assert!(SubtensorModule::can_remove_balance_from_coldkey_account(
            &coldkey_id,
            remove_amount.into()
        ));
    });
}

#[test]
fn test_can_remove_balance_from_coldkey_account_err_insufficient_balance() {
    new_test_ext(1).execute_with(|| {
        let coldkey_id = U256::from(87987984);
        let initial_amount = 10000;
        let remove_amount = 20000;
        add_balance_to_coldkey_account(&coldkey_id, initial_amount.into());
        assert!(!SubtensorModule::can_remove_balance_from_coldkey_account(
            &coldkey_id,
            remove_amount.into()
        ));
    });
}
/************************************************************
    staking::has_enough_stake() tests
************************************************************/
#[test]
fn test_has_enough_stake_yes() {
    new_test_ext(1).execute_with(|| {
        let hotkey_id = U256::from(4334);
        let coldkey_id = U256::from(87989);
        let intial_amount = 10_000;
        let netuid = NetUid::from(add_dynamic_network(&hotkey_id, &coldkey_id));
        remove_owner_registration_stake(netuid);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
            intial_amount.into(),
        );

        assert_abs_diff_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey_id),
            intial_amount.into(),
            epsilon = 2.into()
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_id,
                &coldkey_id,
                netuid
            ),
            intial_amount.into()
        );
        assert_ok!(SubtensorModule::calculate_reduced_stake_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
            (intial_amount / 2).into()
        ));
    });
}

#[test]
fn test_has_enough_stake_no() {
    new_test_ext(1).execute_with(|| {
        let hotkey_id = U256::from(4334);
        let coldkey_id = U256::from(87989);
        let intial_amount = 10_000;
        let netuid = add_dynamic_network(&hotkey_id, &coldkey_id);
        remove_owner_registration_stake(netuid);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey_id,
            &coldkey_id,
            netuid,
            intial_amount.into(),
        );

        assert_abs_diff_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey_id),
            intial_amount.into(),
            epsilon = 2.into()
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_id,
                &coldkey_id,
                netuid
            ),
            intial_amount.into()
        );
        assert_err!(
            SubtensorModule::calculate_reduced_stake_on_subnet(
                &hotkey_id,
                &coldkey_id,
                netuid,
                (intial_amount * 2).into()
            ),
            Error::<Test>::NotEnoughStakeToWithdraw
        );
    });
}

#[test]
fn test_has_enough_stake_no_for_zero() {
    new_test_ext(1).execute_with(|| {
        let hotkey_id = U256::from(4334);
        let coldkey_id = U256::from(87989);
        let intial_amount = 0;
        let netuid = add_dynamic_network(&hotkey_id, &coldkey_id);
        remove_owner_registration_stake(netuid);

        assert_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&hotkey_id),
            intial_amount.into()
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey_id,
                &coldkey_id,
                netuid
            ),
            intial_amount.into()
        );
        assert_err!(
            SubtensorModule::calculate_reduced_stake_on_subnet(
                &hotkey_id,
                &coldkey_id,
                netuid,
                1_000.into()
            ),
            Error::<Test>::NotEnoughStakeToWithdraw
        );
    });
}

#[test]
fn test_non_existent_account() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &U256::from(0),
            &(U256::from(0)),
            netuid,
            10.into(),
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &U256::from(0),
                &U256::from(0),
                netuid
            ),
            10.into()
        );
        // No subnets => no iteration => zero total stake
        assert_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&(U256::from(0))),
            TaoBalance::ZERO
        );
    });
}

/************************************************************
    staking::delegating
************************************************************/

#[test]
fn test_faucet_ok() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(123560);

        log::info!("Creating work for submission to faucet...");

        let block_number = SubtensorModule::get_current_block_as_u64();
        let difficulty: U256 = U256::from(10_000_000);
        let mut nonce: u64 = 0;
        let mut work: H256 = SubtensorModule::create_seal_hash(block_number, nonce, &coldkey);
        while !SubtensorModule::hash_meets_difficulty(&work, difficulty) {
            nonce += 1;
            work = SubtensorModule::create_seal_hash(block_number, nonce, &coldkey);
        }
        let vec_work: Vec<u8> = SubtensorModule::hash_to_vec(work);

        log::info!("Faucet state: {}", cfg!(feature = "pow-faucet"));

        #[cfg(feature = "pow-faucet")]
        assert_ok!(SubtensorModule::do_faucet(
            RuntimeOrigin::signed(coldkey),
            block_number,
            nonce,
            vec_work
        ));

        #[cfg(not(feature = "pow-faucet"))]
        assert_ok!(SubtensorModule::do_faucet(
            RuntimeOrigin::signed(coldkey),
            block_number,
            nonce,
            vec_work
        ));
    });
}

/// This test ensures that the clear_small_nominations function works as expected.
/// It creates a network with two hotkeys and two coldkeys, and then registers a nominator account for each hotkey.
/// When we call set_nominator_min_required_stake, it should clear all small nominations that are below the minimum required stake.
///
/// cargo test --package pallet-subtensor --lib -- tests::staking::test_clear_small_nominations --exact --show-output
#[test]
fn test_clear_small_nominations() {
    new_test_ext(0).execute_with(|| {
        // Create subnet and accounts.
        let subnet_owner_coldkey = U256::from(10);
        let subnet_owner_hotkey = U256::from(20);
        let hot1 = U256::from(1);
        let hot2 = U256::from(2);
        let cold1 = U256::from(3);
        let cold2 = U256::from(4);
        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        let amount = DefaultMinStake::<Test>::get() * 10.into();
        let fee = DefaultMinStake::<Test>::get();
        let init_balance = amount + fee + ExistentialDeposit::get();

        // Set fee rate to 0 so that alpha fee is not moved to block producer

        // Register hot1.
        register_ok_neuron(netuid, hot1, cold1, 0);
        Delegates::<Test>::insert(
            hot1,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take()),
        );
        assert_eq!(SubtensorModule::get_owning_coldkey_for_hotkey(&hot1), cold1);

        // Register hot2.
        register_ok_neuron(netuid, hot2, cold2, 0);
        Delegates::<Test>::insert(
            hot2,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take()),
        );
        assert_eq!(SubtensorModule::get_owning_coldkey_for_hotkey(&hot2), cold2);

        // Add stake cold1 --> hot1 (non delegation.)
        add_balance_to_coldkey_account(&cold1, init_balance);
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(cold1),
            hot1,
            netuid,
            amount.into()
        ));
        let alpha_stake1 =
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hot1, &cold1, netuid);
        let unstake_amount1 = AlphaBalance::from(alpha_stake1.to_u64() * 997 / 1000);
        let small1 = alpha_stake1 - unstake_amount1;
        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(cold1),
            hot1,
            netuid,
            unstake_amount1
        ));
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hot1, &cold1, netuid),
            small1
        );

        // Add stake cold2 --> hot1 (is delegation.)
        add_balance_to_coldkey_account(&cold2, init_balance);
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(cold2),
            hot1,
            netuid,
            amount.into()
        ));
        let alpha_stake2 =
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hot1, &cold2, netuid);
        let unstake_amount2 = AlphaBalance::from(alpha_stake2.to_u64() * 997 / 1000);
        let small2 = alpha_stake2 - unstake_amount2;
        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(cold2),
            hot1,
            netuid,
            unstake_amount2
        ));
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hot1, &cold2, netuid),
            small2
        );

        let balance1_before_cleaning = Balances::free_balance(cold1);
        let balance2_before_cleaning = Balances::free_balance(cold2);

        // Run clear all small nominations when min stake is zero (noop)
        SubtensorModule::set_nominator_min_required_stake(0);
        assert_eq!(SubtensorModule::get_nominator_min_required_stake(), 0);
        SubtensorModule::clear_small_nominations();
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hot1, &cold1, netuid),
            small1
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hot1, &cold2, netuid),
            small2
        );

        // Set min nomination to above small1 and small2
        let total_hot1_stake_before = TotalHotkeyAlpha::<Test>::get(hot1, netuid);
        SubtensorModule::set_nominator_min_required_stake(
            (small1.to_u64().min(small2.to_u64()) * 2).into(),
        );

        // Run clear all small nominations (removes delegations under 10)
        SubtensorModule::clear_small_nominations();
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hot1, &cold1, netuid),
            small1
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hot1, &cold2, netuid),
            AlphaBalance::ZERO
        );

        // Silt: no pool to sell into, so the cleared nomination becomes free alpha and SILT
        // balances do not change.
        let balance1_after_cleaning = Balances::free_balance(cold1);
        let balance2_after_cleaning = Balances::free_balance(cold2);
        assert_eq!(balance1_before_cleaning, balance1_after_cleaning);
        assert_eq!(balance2_before_cleaning, balance2_after_cleaning);
        assert_eq!(SubtensorModule::get_free_alpha(&cold2, netuid), small2);

        assert_abs_diff_eq!(
            TotalHotkeyAlpha::<Test>::get(hot1, netuid),
            total_hot1_stake_before - small2,
            epsilon = 1.into()
        );
    });
}

#[test]
fn test_clear_small_nomination_removes_staking_hotkey_after_failed_unstake() {
    new_test_ext(1).execute_with(|| {
        let owner = U256::from(1);
        let hotkey = U256::from(2);
        let coldkey = U256::from(3);
        let netuid = add_dynamic_network(&hotkey, &owner);
        // Keep a nonzero price but force the dust swap to fail with ReservesTooLow.
        SubtensorModule::set_nominator_min_required_stake(10);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            1.into(),
        );
        assert!(StakingHotkeys::<Test>::get(coldkey).contains(&hotkey));

        SubtensorModule::clear_small_nomination_if_required(&hotkey, &coldkey, netuid);

        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid),
            AlphaBalance::ZERO
        );
        assert!(!StakingHotkeys::<Test>::contains_key(coldkey));
    });
}

// Verify delegate take can be decreased
#[test]
fn test_delegate_take_can_be_decreased() {
    new_test_ext(1).execute_with(|| {
        // Make account
        let hotkey0 = U256::from(1);
        let coldkey0 = U256::from(3);

        // Add balance
        add_balance_to_coldkey_account(&coldkey0, 100000.into());

        // Register the neuron to a new network
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, hotkey0, coldkey0, 124124);

        // Coldkey / hotkey 0 become delegates with 9% take
        Delegates::<Test>::insert(
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take()),
        );
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );

        // Coldkey / hotkey 0 decreases take to 5%. This should fail as the minimum take is 9%
        assert_err!(
            SubtensorModule::do_decrease_take(
                RuntimeOrigin::signed(coldkey0),
                hotkey0,
                PerU16::from_parts(u16::MAX / 20)
            ),
            Error::<Test>::DelegateTakeTooLow
        );
    });
}

// Verify delegate take can be decreased
#[test]
fn test_can_set_min_take_ok() {
    new_test_ext(1).execute_with(|| {
        // Make account
        let hotkey0 = U256::from(1);
        let coldkey0 = U256::from(3);

        // Add balance
        add_balance_to_coldkey_account(&coldkey0, 100000.into());

        // Register the neuron to a new network
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, hotkey0, coldkey0, 124124);

        // Coldkey / hotkey 0 become delegates
        Delegates::<Test>::insert(hotkey0, PerU16::from_parts(u16::MAX / 10));

        // Coldkey / hotkey 0 decreases take to min
        assert_ok!(SubtensorModule::do_decrease_take(
            RuntimeOrigin::signed(coldkey0),
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take())
        ));
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );
    });
}

// Verify delegate take can not be increased with do_decrease_take
#[test]
fn test_delegate_take_can_not_be_increased_with_decrease_take() {
    new_test_ext(1).execute_with(|| {
        // Make account
        let hotkey0 = U256::from(1);
        let coldkey0 = U256::from(3);

        // Add balance
        add_balance_to_coldkey_account(&coldkey0, 100000.into());

        // Register the neuron to a new network
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, hotkey0, coldkey0, 124124);

        // Set min take
        Delegates::<Test>::insert(
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take()),
        );

        // Coldkey / hotkey 0 tries to increase take to 12.5%
        assert_eq!(
            SubtensorModule::do_decrease_take(
                RuntimeOrigin::signed(coldkey0),
                hotkey0,
                PerU16::from_parts(SubtensorModule::get_max_delegate_take())
            ),
            Err(Error::<Test>::DelegateTakeTooLow.into())
        );
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );
    });
}

// Verify delegate take can be increased
#[test]
fn test_delegate_take_can_be_increased() {
    new_test_ext(1).execute_with(|| {
        // Make account
        let hotkey0 = U256::from(1);
        let coldkey0 = U256::from(3);

        // Add balance
        add_balance_to_coldkey_account(&coldkey0, 100000.into());

        // Register the neuron to a new network
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, hotkey0, coldkey0, 124124);

        // Coldkey / hotkey 0 become delegates with 9% take
        Delegates::<Test>::insert(
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take()),
        );
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );

        step_block(1 + InitialTxDelegateTakeRateLimit::get() as u16);

        // Coldkey / hotkey 0 decreases take to 12.5%
        assert_ok!(SubtensorModule::do_increase_take(
            RuntimeOrigin::signed(coldkey0),
            hotkey0,
            PerU16::from_parts(u16::MAX / 8)
        ));
        assert_eq!(SubtensorModule::get_hotkey_take(&hotkey0), u16::MAX / 8);
    });
}

// Verify delegate take can not be decreased with increase_take
#[test]
fn test_delegate_take_can_not_be_decreased_with_increase_take() {
    new_test_ext(1).execute_with(|| {
        // Make account
        let hotkey0 = U256::from(1);
        let coldkey0 = U256::from(3);

        // Add balance
        add_balance_to_coldkey_account(&coldkey0, 100000.into());

        // Register the neuron to a new network
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, hotkey0, coldkey0, 124124);

        // Coldkey / hotkey 0 become delegates with 9% take
        Delegates::<Test>::insert(
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take()),
        );
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );

        // Coldkey / hotkey 0 tries to decrease take to 5%
        assert_eq!(
            SubtensorModule::do_increase_take(
                RuntimeOrigin::signed(coldkey0),
                hotkey0,
                PerU16::from_parts(u16::MAX / 20)
            ),
            Err(Error::<Test>::DelegateTakeTooLow.into())
        );
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );
    });
}

// Verify delegate take can be increased up to InitialDefaultDelegateTake (18%)
#[test]
fn test_delegate_take_can_be_increased_to_limit() {
    new_test_ext(1).execute_with(|| {
        // Make account
        let hotkey0 = U256::from(1);
        let coldkey0 = U256::from(3);

        // Add balance
        add_balance_to_coldkey_account(&coldkey0, 100000.into());

        // Register the neuron to a new network
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, hotkey0, coldkey0, 124124);

        // Coldkey / hotkey 0 become delegates with 9% take
        Delegates::<Test>::insert(
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take()),
        );
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );

        step_block(1 + InitialTxDelegateTakeRateLimit::get() as u16);

        // Coldkey / hotkey 0 tries to increase take to InitialDefaultDelegateTake+1
        assert_ok!(SubtensorModule::do_increase_take(
            RuntimeOrigin::signed(coldkey0),
            hotkey0,
            PerU16::from_parts(InitialDefaultDelegateTake::get())
        ));
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            InitialDefaultDelegateTake::get()
        );
    });
}

// Verify delegate take can not be increased above InitialDefaultDelegateTake (18%)
#[test]
fn test_delegate_take_can_not_be_increased_beyond_limit() {
    new_test_ext(1).execute_with(|| {
        // Make account
        let hotkey0 = U256::from(1);
        let coldkey0 = U256::from(3);

        // Add balance
        add_balance_to_coldkey_account(&coldkey0, 100000.into());

        // Register the neuron to a new network
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, hotkey0, coldkey0, 124124);

        // Coldkey / hotkey 0 become delegates with 9% take
        Delegates::<Test>::insert(
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take()),
        );
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );

        // Coldkey / hotkey 0 tries to increase take to InitialDefaultDelegateTake+1
        // (Disable this check if InitialDefaultDelegateTake is u16::MAX)
        if InitialDefaultDelegateTake::get() != u16::MAX {
            assert_eq!(
                SubtensorModule::do_increase_take(
                    RuntimeOrigin::signed(coldkey0),
                    hotkey0,
                    PerU16::from_parts(InitialDefaultDelegateTake::get() + 1)
                ),
                Err(Error::<Test>::DelegateTakeTooHigh.into())
            );
        }
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );
    });
}

// Test rate-limiting on increase_take
#[test]
fn test_rate_limits_enforced_on_increase_take() {
    new_test_ext(1).execute_with(|| {
        // Make account
        let hotkey0 = U256::from(1);
        let coldkey0 = U256::from(3);

        // Add balance
        add_balance_to_coldkey_account(&coldkey0, 100000.into());

        // Register the neuron to a new network
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, hotkey0, coldkey0, 124124);

        // Coldkey / hotkey 0 become delegates with 9% take
        Delegates::<Test>::insert(
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take()),
        );
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );

        // Increase take first time
        assert_ok!(SubtensorModule::do_increase_take(
            RuntimeOrigin::signed(coldkey0),
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take() + 1)
        ));

        // Increase again
        assert_eq!(
            SubtensorModule::do_increase_take(
                RuntimeOrigin::signed(coldkey0),
                hotkey0,
                PerU16::from_parts(SubtensorModule::get_min_delegate_take() + 2)
            ),
            Err(Error::<Test>::DelegateTxRateLimitExceeded.into())
        );
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take() + 1
        );

        step_block(1 + InitialTxDelegateTakeRateLimit::get() as u16);

        // Can increase after waiting
        assert_ok!(SubtensorModule::do_increase_take(
            RuntimeOrigin::signed(coldkey0),
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take() + 2)
        ));
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take() + 2
        );
    });
}

// Test rate-limiting on an increase take just after a decrease take
// Prevents a Validator from decreasing take and then increasing it immediately after.
#[test]
fn test_rate_limits_enforced_on_decrease_before_increase_take() {
    new_test_ext(1).execute_with(|| {
        // Make account
        let hotkey0 = U256::from(1);
        let coldkey0 = U256::from(3);

        // Add balance
        add_balance_to_coldkey_account(&coldkey0, 100000.into());

        // Register the neuron to a new network
        let netuid = NetUid::from(1);
        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, hotkey0, coldkey0, 124124);

        // Coldkey / hotkey 0 become delegates with 9% take
        Delegates::<Test>::insert(
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take() + 1),
        );
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take() + 1
        );

        // Decrease take
        assert_ok!(SubtensorModule::do_decrease_take(
            RuntimeOrigin::signed(coldkey0),
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take())
        )); // Verify decrease
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );

        // Increase take immediately after
        assert_eq!(
            SubtensorModule::do_increase_take(
                RuntimeOrigin::signed(coldkey0),
                hotkey0,
                PerU16::from_parts(SubtensorModule::get_min_delegate_take() + 1)
            ),
            Err(Error::<Test>::DelegateTxRateLimitExceeded.into())
        ); // Verify no change
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take()
        );

        step_block(1 + InitialTxDelegateTakeRateLimit::get() as u16);

        // Can increase after waiting
        assert_ok!(SubtensorModule::do_increase_take(
            RuntimeOrigin::signed(coldkey0),
            hotkey0,
            PerU16::from_parts(SubtensorModule::get_min_delegate_take() + 1)
        )); // Verify increase
        assert_eq!(
            SubtensorModule::get_hotkey_take(&hotkey0),
            SubtensorModule::get_min_delegate_take() + 1
        );
    });
}

// cargo test --package pallet-subtensor --lib -- tests::staking::test_get_total_delegated_stake_after_unstaking --exact --show-output
#[test]
fn test_get_total_delegated_stake_after_unstaking() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1001);
        let subnet_owner_hotkey = U256::from(1002);
        let delegate_coldkey = U256::from(1);
        let delegate_hotkey = U256::from(2);
        let delegator = U256::from(3);
        let initial_stake = DefaultMinStake::<Test>::get().to_u64() * 10;
        let existential_deposit = ExistentialDeposit::get();
        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);

        register_ok_neuron(netuid, delegate_hotkey, delegate_coldkey, 0);

        // Add balance to delegator
        add_balance_to_coldkey_account(&delegator, initial_stake.into());

        // Delegate stake
        let (_, fee) = mock::swap_tao_to_alpha(netuid, initial_stake.into());
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(delegator),
            delegate_hotkey,
            netuid,
            initial_stake.into()
        ));

        // Check initial delegated stake
        assert_abs_diff_eq!(
            SubtensorModule::get_total_stake_for_coldkey(&delegator),
            (initial_stake - u64::from(existential_deposit) - fee).into(),
            epsilon = TaoBalance::from(initial_stake / 100),
        );
        assert_abs_diff_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&delegate_hotkey),
            (initial_stake - u64::from(existential_deposit) - fee).into(),
            epsilon = TaoBalance::from(initial_stake / 100),
        );
        let delegated_alpha = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &delegate_hotkey,
            &delegator,
            netuid,
        );
        // Unstake part of the delegation
        let unstake_amount_alpha = delegated_alpha / 2.into();
        assert_ok!(unstake_and_sell(
            RuntimeOrigin::signed(delegator),
            delegate_hotkey,
            netuid,
            unstake_amount_alpha.into()
        ));
        let current_price = U96F32::from_num(current_alpha_price(netuid));

        // Calculate the expected delegated stake
        let unstake_amount =
            (current_price * U96F32::from_num(unstake_amount_alpha)).to_num::<u64>();
        let expected_delegated_stake: u64 =
            initial_stake - unstake_amount - u64::from(existential_deposit) - fee;

        // Debug prints
        log::debug!("Initial stake: {initial_stake}");
        log::debug!("Unstake amount: {unstake_amount}");
        log::debug!("Existential deposit: {existential_deposit}");
        log::debug!("Expected delegated stake: {expected_delegated_stake}");
        log::debug!(
            "Actual delegated stake: {}",
            SubtensorModule::get_total_stake_for_coldkey(&delegate_coldkey)
        );

        // Check the total delegated stake after unstaking
        assert_abs_diff_eq!(
            SubtensorModule::get_total_stake_for_coldkey(&delegator),
            expected_delegated_stake.into(),
            epsilon = TaoBalance::from(expected_delegated_stake / 1000),
        );
        assert_abs_diff_eq!(
            SubtensorModule::get_total_stake_for_hotkey(&delegate_hotkey),
            expected_delegated_stake.into(),
            epsilon = TaoBalance::from(expected_delegated_stake / 1000),
        );
    });
}

#[test]
fn test_get_total_delegated_stake_no_delegations() {
    new_test_ext(1).execute_with(|| {
        let delegate = U256::from(1);
        let coldkey = U256::from(2);
        let netuid = NetUid::from(1u16);

        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, delegate, coldkey, 0);

        // Check that there's no delegated stake
        assert_eq!(
            SubtensorModule::get_total_stake_for_coldkey(&delegate),
            TaoBalance::ZERO
        );
    });
}

#[test]
fn test_get_total_delegated_stake_single_delegator() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1001);
        let subnet_owner_hotkey = U256::from(1002);
        let delegate_coldkey = U256::from(1);
        let delegate_hotkey = U256::from(2);
        let delegator = U256::from(3);
        let stake_amount = DefaultMinStake::<Test>::get().to_u64() * 10 - 1;
        let existential_deposit = ExistentialDeposit::get();
        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);

        register_ok_neuron(netuid, delegate_hotkey, delegate_coldkey, 0);

        // Add stake from delegator
        add_balance_to_coldkey_account(&delegator, stake_amount.into());

        let (_, fee) = mock::swap_tao_to_alpha(netuid, stake_amount.into());

        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(delegator),
            delegate_hotkey,
            netuid,
            stake_amount.into()
        ));

        // Debug prints
        log::debug!("Delegate coldkey: {delegate_coldkey:?}");
        log::debug!("Delegate hotkey: {delegate_hotkey:?}");
        log::debug!("Delegator: {delegator:?}");
        log::debug!("Stake amount: {stake_amount}");
        log::debug!("Existential deposit: {existential_deposit}");
        log::debug!(
            "Total stake for hotkey: {}",
            SubtensorModule::get_total_stake_for_hotkey(&delegate_hotkey)
        );
        log::debug!(
            "Delegated stake for coldkey: {}",
            SubtensorModule::get_total_stake_for_coldkey(&delegate_coldkey)
        );

        // Calculate expected delegated stake
        let expected_delegated_stake = stake_amount - u64::from(existential_deposit) - fee;
        let actual_delegated_stake = SubtensorModule::get_total_stake_for_hotkey(&delegate_hotkey);
        let actual_delegator_stake = SubtensorModule::get_total_stake_for_coldkey(&delegator);

        assert_abs_diff_eq!(
            actual_delegated_stake,
            expected_delegated_stake.into(),
            epsilon = TaoBalance::from(expected_delegated_stake / 100),
        );
        assert_abs_diff_eq!(
            actual_delegator_stake,
            expected_delegated_stake.into(),
            epsilon = TaoBalance::from(expected_delegated_stake / 100),
        );
    });
}

#[test]
fn test_get_alpha_share_stake_multiple_delegators() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1001);
        let subnet_owner_hotkey = U256::from(1002);
        let hotkey1 = U256::from(2);
        let hotkey2 = U256::from(20);
        let coldkey1 = U256::from(3);
        let coldkey2 = U256::from(4);
        let existential_deposit = TaoBalance::from(2);
        let stake1 = DefaultMinStake::<Test>::get() * 10.into();
        let stake2 = DefaultMinStake::<Test>::get() * 10.into() - 1.into();

        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        register_ok_neuron(netuid, hotkey1, coldkey1, 0);
        register_ok_neuron(netuid, hotkey2, coldkey2, 0);

        // Add stake from delegator1
        add_balance_to_coldkey_account(&coldkey1, stake1 + existential_deposit);
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey1),
            hotkey1,
            netuid,
            stake1
        ));

        // Add stake from delegator2
        add_balance_to_coldkey_account(&coldkey2, stake2 + existential_deposit);
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey2),
            hotkey2,
            netuid,
            stake2
        ));

        // Calculate expected total delegated stake
        let alpha1 = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey1, &coldkey1, netuid,
        );
        let alpha2 = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey2, &coldkey2, netuid,
        );
        let expected_total_stake = alpha1 + alpha2;
        let actual_total_stake = SubtensorModule::get_alpha_share_pool(hotkey1, netuid)
            .get_value(&coldkey1)
            + SubtensorModule::get_alpha_share_pool(hotkey2, netuid).get_value(&coldkey2);

        // Total subnet stake should match the sum of delegators' stakes minus existential deposits.
        assert_abs_diff_eq!(
            AlphaBalance::from(actual_total_stake),
            expected_total_stake,
            epsilon = expected_total_stake / 1000.into()
        );
    });
}

#[test]
fn test_get_total_delegated_stake_exclude_owner_stake() {
    new_test_ext(1).execute_with(|| {
        let delegate_coldkey = U256::from(1);
        let delegate_hotkey = U256::from(2);
        let delegator = U256::from(3);
        let owner_stake = DefaultMinStake::<Test>::get().to_u64() * 10;
        let delegator_stake = DefaultMinStake::<Test>::get().to_u64() * 10 - 1;

        let netuid = add_dynamic_network(&delegate_hotkey, &delegate_coldkey);
        remove_owner_registration_stake(netuid);

        // Add owner stake
        add_balance_to_coldkey_account(&delegate_coldkey, owner_stake.into());
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(delegate_coldkey),
            delegate_hotkey,
            netuid,
            owner_stake.into()
        ));

        // Add delegator stake
        add_balance_to_coldkey_account(&delegator, delegator_stake.into());
        let (_, fee) = mock::swap_tao_to_alpha(netuid, delegator_stake.into());
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(delegator),
            delegate_hotkey,
            netuid,
            delegator_stake.into()
        ));

        // Check the total delegated stake (should exclude owner's stake)
        let expected_delegated_stake = delegator_stake - fee;
        let actual_delegated_stake =
            SubtensorModule::get_total_stake_for_coldkey(&delegate_coldkey);

        assert_abs_diff_eq!(
            actual_delegated_stake,
            expected_delegated_stake.into(),
            epsilon = TaoBalance::from(expected_delegated_stake / 100)
        );
    });
}

/// Test that emission is distributed correctly between one validator, one
/// vali-miner, and one miner
#[test]
fn test_mining_emission_distribution_validator_valiminer_miner() {
    new_test_ext(1).execute_with(|| {
        let validator_coldkey = U256::from(1);
        let validator_hotkey = U256::from(2);
        let validator_miner_coldkey = U256::from(3);
        let validator_miner_hotkey = U256::from(4);
        let miner_coldkey = U256::from(5);
        let miner_hotkey = U256::from(6);
        let netuid = NetUid::from(1);
        let subnet_tempo = 10;
        let stake = TaoBalance::from(100_000_000_000_u64);

        // Add network, register hotkeys, and setup network parameters
        add_network(netuid, subnet_tempo, 0);
        register_ok_neuron(netuid, validator_hotkey, validator_coldkey, 0);
        register_ok_neuron(netuid, validator_miner_hotkey, validator_miner_coldkey, 1);
        register_ok_neuron(netuid, miner_hotkey, miner_coldkey, 2);
        add_balance_to_coldkey_account(&validator_coldkey, stake + ExistentialDeposit::get());
        add_balance_to_coldkey_account(&validator_miner_coldkey, stake + ExistentialDeposit::get());
        add_balance_to_coldkey_account(&miner_coldkey, stake + ExistentialDeposit::get());
        SubtensorModule::set_weights_set_rate_limit(netuid, 0);
        step_block(subnet_tempo);
        set_subnet_owner_cut_for_test(netuid, 0);
        // There are two validators and three neurons
        MaxAllowedUids::<Test>::set(netuid, 3);
        SubtensorModule::set_max_allowed_validators(netuid, 2);

        // Setup stakes:
        //   Stake from validator
        //   Stake from valiminer
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(validator_coldkey),
            validator_hotkey,
            netuid,
            stake.into()
        ));
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(validator_miner_coldkey),
            validator_miner_hotkey,
            netuid,
            stake.into()
        ));

        // Setup YUMA so that it creates emissions
        Weights::<Test>::insert(NetUidStorageIndex::from(netuid), 0, vec![(1, 0xFFFF)]);
        Weights::<Test>::insert(NetUidStorageIndex::from(netuid), 1, vec![(2, 0xFFFF)]);
        BlockAtRegistration::<Test>::set(netuid, 0, 1);
        BlockAtRegistration::<Test>::set(netuid, 1, 1);
        BlockAtRegistration::<Test>::set(netuid, 2, 1);
        LastUpdate::<Test>::set(NetUidStorageIndex::from(netuid), vec![2, 2, 2]);
        Kappa::<Test>::set(netuid, u16::MAX / 5);
        ActivityCutoff::<Test>::set(netuid, u16::MAX); // makes all stake active
        ValidatorPermit::<Test>::insert(netuid, vec![true, true, false]);

        // Run run_coinbase until emissions are drained
        let validator_stake_before =
            SubtensorModule::get_total_stake_for_coldkey(&validator_coldkey);
        let valiminer_stake_before =
            SubtensorModule::get_total_stake_for_coldkey(&validator_miner_coldkey);
        let miner_stake_before = SubtensorModule::get_total_stake_for_coldkey(&miner_coldkey);

        step_block(subnet_tempo);

        // Verify how emission is split between keys
        //   - Owner cut is zero => 50% goes to miners and 50% goes to validators
        //   - Validator gets 25% because there are two validators
        //   - Valiminer gets 25% as a validator and 25% as miner
        //   - Miner gets 25% as miner
        let validator_emission = SubtensorModule::get_total_stake_for_coldkey(&validator_coldkey)
            - validator_stake_before;
        let valiminer_emission =
            SubtensorModule::get_total_stake_for_coldkey(&validator_miner_coldkey)
                - valiminer_stake_before;
        let miner_emission =
            SubtensorModule::get_total_stake_for_coldkey(&miner_coldkey) - miner_stake_before;
        let total_emission = validator_emission + valiminer_emission + miner_emission;

        assert_abs_diff_eq!(
            validator_emission,
            total_emission / 4.into(),
            epsilon = 10.into()
        );
        assert_abs_diff_eq!(
            valiminer_emission,
            total_emission / 2.into(),
            epsilon = 10.into()
        );
        assert_abs_diff_eq!(
            miner_emission,
            total_emission / 4.into(),
            epsilon = 10.into()
        );
    });
}

// Verify staking too low amount is impossible
#[test]
fn test_staking_too_little_fails() {
    new_test_ext(1).execute_with(|| {
        let hotkey_account_id = U256::from(533453);
        let coldkey_account_id = U256::from(55453);
        let amount = 10_000;

        //add network
        let netuid = add_dynamic_network(&hotkey_account_id, &coldkey_account_id);

        // Give it some $$$ in his coldkey balance
        add_balance_to_coldkey_account(&coldkey_account_id, amount.into());

        // Coldkey / hotkey 0 decreases take to 5%. This should fail as the minimum take is 9%
        assert_err!(
            buy_and_stake(
                RuntimeOrigin::signed(coldkey_account_id),
                hotkey_account_id,
                netuid,
                1.into()
            ),
            Error::<Test>::AmountTooLow
        );
    });
}

#[test]
fn test_stake_overflow() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1001);
        let subnet_owner_hotkey = U256::from(1002);
        let coldkey_account_id = U256::from(435445);
        let hotkey_account_id = U256::from(54544);
        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);

        register_ok_neuron(netuid, hotkey_account_id, coldkey_account_id, 192213123);

        // Maximum possible: Max TAO supply less already-issued balance.
        let amount = 21_000_000_000_000_000_u64 - u64::from(Balances::total_issuance());

        // Give it some $$$ in his coldkey balance
        add_balance_to_coldkey_account(&coldkey_account_id, amount.into());

        // Setup liquidity with 21M TAO values

        // Stake and check if the result is ok
        let (expected_alpha, _fee) = mock::swap_tao_to_alpha(netuid, amount.into());
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey_account_id),
            hotkey_account_id,
            netuid,
            amount.into()
        ));

        // Check if stake has increased properly
        assert_abs_diff_eq!(
            SubtensorModule::get_stake_for_hotkey_on_subnet(&hotkey_account_id, netuid),
            expected_alpha,
            epsilon = 1.into()
        );

        // Check if total stake has increased accordingly (net of the swap fee).
    });
}

// Every unstake-side call walks the signer's `StakingHotkeys` (lock and collateral
// availability). The list is capped, the declared weight covers a list at the cap, and the
// post-dispatch weight is refunded to the signer's real list length.
// SKIP_WASM_BUILD=1 cargo test --package pallet-subtensor --lib -- tests::staking::test_staking_hotkeys_cap_and_unstake_alpha_weight --exact
#[test]
fn test_staking_hotkeys_cap_and_unstake_alpha_weight() {
    new_test_ext(1).execute_with(|| {
        let subnet_owner_coldkey = U256::from(1001);
        let subnet_owner_hotkey = U256::from(1002);
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);
        let stake_amount = TaoBalance::from(10_000_000_000_u64);

        let netuid = add_dynamic_network(&subnet_owner_hotkey, &subnet_owner_coldkey);
        register_ok_neuron(netuid, hotkey, coldkey, 192213123);
        add_balance_to_coldkey_account(&coldkey, stake_amount * 4.into());
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey),
            hotkey,
            netuid,
            stake_amount
        ));

        // Fill the list to the cap with phantom entries; staking to a listed hotkey still
        // works, staking to a new one is refused before any transfer.
        let mut filled = StakingHotkeys::<Test>::get(coldkey);
        let mut next = 10_000_u64;
        while filled.len() < MAX_STAKING_HOTKEYS as usize {
            filled.push(U256::from(next));
            next += 1;
        }
        StakingHotkeys::<Test>::insert(coldkey, filled.clone());
        // Nominating another coldkey's hotkey would append a new entry: refused at the cap.
        let balance_before = SubtensorModule::get_coldkey_balance(&coldkey);
        assert_err!(
            buy_and_stake(
                RuntimeOrigin::signed(coldkey),
                subnet_owner_hotkey,
                netuid,
                stake_amount
            ),
            Error::<Test>::TooManyStakingHotkeys
        );
        assert_eq!(
            SubtensorModule::get_coldkey_balance(&coldkey),
            balance_before
        );
        assert_ok!(buy_and_stake(
            RuntimeOrigin::signed(coldkey),
            hotkey,
            netuid,
            stake_amount
        ));

        // Declared weight covers a list at the cap; actual is refunded to the real length.
        let unit = <Test as crate::Config>::WeightInfo::unstake_alpha();
        let call = RuntimeCall::SubtensorModule(crate::Call::unstake_alpha {
            hotkey,
            netuid,
            amount: 100_000_000_u64.into(),
        });
        let declared = call.get_dispatch_info().call_weight;
        assert!(
            declared.all_gte(unit.saturating_add(SubtensorModule::staking_hotkeys_walk_bound()))
        );

        let post_info = SubtensorModule::unstake_alpha(
            RuntimeOrigin::signed(coldkey),
            hotkey,
            netuid,
            100_000_000_u64.into(),
        )
        .unwrap();
        let actual_full = post_info.actual_weight.unwrap();
        assert!(declared.all_gte(actual_full));
        assert!(
            actual_full.all_gte(
                unit.saturating_add(SubtensorModule::staking_hotkeys_walk_actual(&coldkey))
            )
        );

        // A shorter list refunds more.
        StakingHotkeys::<Test>::insert(coldkey, vec![hotkey]);
        let post_info = SubtensorModule::unstake_alpha(
            RuntimeOrigin::signed(coldkey),
            hotkey,
            netuid,
            100_000_000_u64.into(),
        )
        .unwrap();
        let actual_short = post_info.actual_weight.unwrap();
        assert!(
            actual_full.ref_time() > actual_short.ref_time(),
            "weight must scale with the list length: {actual_full:?} vs {actual_short:?}"
        );
    });
}

#[test]
fn test_increase_stake_for_hotkey_and_coldkey_on_subnet_adds_to_staking_hotkeys_map() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let coldkey1 = U256::from(2);
        let hotkey = U256::from(3);

        let netuid = NetUid::from(1);
        let stake_amount = 100_000_000_000_u64;

        // Check no entry in the staking hotkeys map
        assert!(!StakingHotkeys::<Test>::contains_key(coldkey));
        // insert manually
        StakingHotkeys::<Test>::insert(coldkey, Vec::<U256>::new());
        // check entry has no hotkey
        assert!(!StakingHotkeys::<Test>::get(coldkey).contains(&hotkey));

        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            netuid,
            stake_amount.into(),
        );

        // Check entry exists in the staking hotkeys map
        assert!(StakingHotkeys::<Test>::contains_key(coldkey));
        // check entry has hotkey
        assert!(StakingHotkeys::<Test>::get(coldkey).contains(&hotkey));

        // Check no entry in the staking hotkeys map for coldkey1
        assert!(!StakingHotkeys::<Test>::contains_key(coldkey1));

        // Run increase stake for hotkey and coldkey1 on subnet
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey1,
            netuid,
            stake_amount.into(),
        );

        // Check entry exists in the staking hotkeys map for coldkey1
        assert!(StakingHotkeys::<Test>::contains_key(coldkey1));
        // check entry has hotkey
        assert!(StakingHotkeys::<Test>::get(coldkey1).contains(&hotkey));
    });
}

#[test]
fn test_maybe_remove_staking_hotkey_only_removes_empty_relationships() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);
        let other_hotkey = U256::from(3);
        let first_netuid = NetUid::from(1);
        let second_netuid = NetUid::from(2);
        let stake = AlphaBalance::from(100_000_u64);

        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            first_netuid,
            stake,
        );
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            second_netuid,
            stake,
        );
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &other_hotkey,
            &coldkey,
            first_netuid,
            stake,
        );

        SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            first_netuid,
            stake,
        );
        SubtensorModule::maybe_remove_staking_hotkey(&hotkey, &coldkey);
        assert!(StakingHotkeys::<Test>::get(coldkey).contains(&hotkey));

        SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &coldkey,
            second_netuid,
            stake,
        );
        SubtensorModule::maybe_remove_staking_hotkey(&hotkey, &coldkey);
        assert_eq!(StakingHotkeys::<Test>::get(coldkey), vec![other_hotkey]);

        SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
            &other_hotkey,
            &coldkey,
            first_netuid,
            stake,
        );
        SubtensorModule::maybe_remove_staking_hotkey(&other_hotkey, &coldkey);
        assert!(!StakingHotkeys::<Test>::contains_key(coldkey));
    });
}

// cargo test --package pallet-subtensor --lib -- tests::staking::test_lazy_sharepool_migration_get_stake_reads_from_deprecated_alpha_map --exact --nocapture
#[test]
fn test_lazy_sharepool_migration_get_stake_reads_from_deprecated_alpha_map() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to deprecated Alpha map
        Alpha::<Test>::insert((hotkey, coldkey, netuid), U64F64::from(1_u64));
        TotalHotkeyShares::<Test>::insert(hotkey, netuid, U64F64::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid),
            AlphaBalance::from(stake)
        );
    });
}

#[test]
fn test_lazy_sharepool_migration_get_stake_reads_from_alpha_v2_map() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to AlphaV2 map
        AlphaV2::<Test>::insert((hotkey, coldkey, netuid), SafeFloat::from(1_u64));
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, SafeFloat::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));

        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid),
            AlphaBalance::from(stake)
        );
    });
}

#[test]
fn test_lazy_sharepool_migration_get_stake_reads_from_cross_alpha_maps() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to Alpha map
        Alpha::<Test>::insert((hotkey, coldkey, netuid), U64F64::from(1_u64));
        // but total shares are in TotalHotkeySharesV2 map (already migrated)
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, SafeFloat::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid),
            AlphaBalance::from(stake)
        );
    });
}

#[test]
fn test_lazy_sharepool_migration_staking_causes_migration() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to deprecated Alpha map
        Alpha::<Test>::insert((hotkey, coldkey, netuid), U64F64::from(1_u64));
        TotalHotkeyShares::<Test>::insert(hotkey, netuid, U64F64::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        // Stake more via stake_into_subnet
        increase_stake_on_coldkey_hotkey_account(&coldkey, &hotkey, stake.into(), netuid);

        // Verify that deprecated v1 map values are gone
        assert!(Alpha::<Test>::try_get((&hotkey, &coldkey, netuid)).is_err());
        assert!(TotalHotkeyShares::<Test>::try_get(hotkey, netuid).is_err());

        // Verify that v2 map values are present
        let migrated_share = AlphaV2::<Test>::get((&hotkey, &coldkey, netuid));
        let migrated_denominator = TotalHotkeySharesV2::<Test>::get(hotkey, netuid);

        assert_abs_diff_eq!(
            f64::from((migrated_share.div(&migrated_denominator)).unwrap()),
            1.0,
            epsilon = 0.000000000000001
        );
    });
}

#[test]
fn test_sharepool_dataops_get_value_v1() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to deprecated Alpha map
        Alpha::<Test>::insert((hotkey, coldkey, netuid), U64F64::from(1_u64));
        TotalHotkeyShares::<Test>::insert(hotkey, netuid, U64F64::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        // Get real share pool and read get_value
        let share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        let actual_value = share_pool.get_value(&coldkey);

        assert_eq!(actual_value, stake);
    });
}

#[test]
fn test_sharepool_dataops_get_value_v2() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to AlphaV2 map
        let share = sf_from_u64(1_u64);
        AlphaV2::<Test>::insert((hotkey, coldkey, netuid), share.clone());
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, share);
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));

        // Get real share pool and read get_value
        let share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        let actual_value = share_pool.get_value(&coldkey);

        assert_eq!(actual_value, stake);
    });
}

#[test]
fn test_sharepool_dataops_get_value_mixed_v1_v2() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to deprecated Alpha map and new THS v2 map
        let share = sf_from_u64(1_u64);
        Alpha::<Test>::insert((hotkey, coldkey, netuid), U64F64::from(1_u64));
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, share);
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        // Get real share pool and read get_value
        let share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        let actual_value = share_pool.get_value(&coldkey);

        assert_eq!(actual_value, stake);
    });
}

#[test]
fn test_sharepool_dataops_get_value_mixed_v2_v1() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to new AlphaV2 map and deprecated THS map
        let share = sf_from_u64(1_u64);
        AlphaV2::<Test>::insert((hotkey, coldkey, netuid), share);
        TotalHotkeyShares::<Test>::insert(hotkey, netuid, U64F64::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        // Get real share pool and read get_value
        let share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        let actual_value = share_pool.get_value(&coldkey);

        assert_eq!(actual_value, stake);
    });
}

#[test]
fn test_sharepool_dataops_get_value_from_shares_v1() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to deprecated THS map
        TotalHotkeyShares::<Test>::insert(hotkey, netuid, U64F64::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        // Get real share pool and read get_value_from_shares
        let share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        let current_share = SafeFloat::from(U64F64::from(1_u64));
        let actual_value = share_pool.get_value_from_shares(current_share);

        assert_eq!(actual_value, stake);
    });
}

#[test]
fn test_sharepool_dataops_get_value_from_shares_v2() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to new THS v2 map
        let share = sf_from_u64(1_u64);
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, share);
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));

        // Get real share pool and read get_value_from_shares
        let share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        let current_share = SafeFloat::from(U64F64::from(1_u64));
        let actual_value = share_pool.get_value_from_shares(current_share);

        assert_eq!(actual_value, stake);
    });
}

#[test]
fn test_sharepool_dataops_update_value_for_all() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to new AlphaV2 map
        let share = sf_from_u64(1_u64);
        AlphaV2::<Test>::insert((hotkey, coldkey, netuid), share.clone());
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, share);
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));

        // Get real share pool and call update_value_for_all
        let mut share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        share_pool.update_value_for_all(stake as i64);
        let actual_value = share_pool.get_value(&coldkey);
        assert_eq!(actual_value, stake * 2);

        share_pool.update_value_for_all(-(stake as i64));
        let actual_value = share_pool.get_value(&coldkey);
        assert_eq!(actual_value, stake);
    });
}

#[test]
fn test_sharepool_dataops_update_value_for_one_v1_with_migration() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to deprecated Alpha and THS maps
        Alpha::<Test>::insert((hotkey, coldkey, netuid), U64F64::from(1_u64));
        TotalHotkeyShares::<Test>::insert(hotkey, netuid, U64F64::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        // Get real share pool and call update_value_for_one
        let mut share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        share_pool.update_value_for_one(&coldkey, stake as i64);
        let actual_value = share_pool.get_value(&coldkey);
        assert_eq!(actual_value, stake * 2);

        // Verify deletion from deprecated
        assert!(!Alpha::<Test>::contains_key((hotkey, coldkey, netuid)));
        assert!(!TotalHotkeyShares::<Test>::contains_key(hotkey, netuid));
    });
}

#[test]
fn test_sharepool_dataops_update_value_for_one_v2() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to new AlphaV2 and THS maps
        let share = sf_from_u64(1_u64);
        AlphaV2::<Test>::insert((hotkey, coldkey, netuid), share.clone());
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, share);
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));

        // Get real share pool and call update_value_for_one
        let mut share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        share_pool.update_value_for_one(&coldkey, stake as i64);
        let actual_value = share_pool.get_value(&coldkey);
        assert_eq!(actual_value, stake * 2);
    });
}

#[test]
fn test_sharepool_dataops_update_value_for_one_mixed_v1_v2() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to deprecated Alpha and new THS v2 maps
        let share = sf_from_u64(1_u64);
        Alpha::<Test>::insert((hotkey, coldkey, netuid), U64F64::from(1_u64));
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, share);
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        // Get real share pool and call update_value_for_one
        let mut share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        share_pool.update_value_for_one(&coldkey, stake as i64);
        let actual_value = share_pool.get_value(&coldkey);
        assert_eq!(actual_value, stake * 2);

        // Verify deletion from deprecated
        assert!(!Alpha::<Test>::contains_key((hotkey, coldkey, netuid)));
    });
}

#[test]
fn test_sharepool_dataops_update_value_for_one_mixed_v2_v1() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        let stake = 200_000_u64;

        // add stake to new AlphaV2 and deprecated THS maps
        let share = sf_from_u64(1_u64);
        AlphaV2::<Test>::insert((hotkey, coldkey, netuid), share);
        TotalHotkeyShares::<Test>::insert(hotkey, netuid, U64F64::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        // Get real share pool and call update_value_for_one
        let mut share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        share_pool.update_value_for_one(&coldkey, stake as i64);
        let actual_value = share_pool.get_value(&coldkey);
        assert_eq!(actual_value, stake * 2);

        // Verify deletion from deprecated
        assert!(!TotalHotkeyShares::<Test>::contains_key(hotkey, netuid));
    });
}

#[test]
fn test_sharepool_dataops_get_value_returns_zero_on_non_existing_v1() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        remove_owner_registration_stake(netuid);
        let stake = 200_000_u64;

        // add to deprecated THS map, but no value in Alpha map
        TotalHotkeyShares::<Test>::insert(hotkey, netuid, U64F64::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        // Get real share pool and read get_value
        let share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        let actual_value = share_pool.get_value(&coldkey);
        assert_eq!(actual_value, 0_u64);
    });
}

#[test]
fn test_sharepool_dataops_get_value_returns_zero_on_non_existing_v2() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        remove_owner_registration_stake(netuid);
        let stake = 200_000_u64;

        // add to THSV2 map, but no value in AlphaV2 map
        let share = sf_from_u64(1_u64);
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, share);
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));

        // Get real share pool and read get_value
        let share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        let actual_value = share_pool.get_value(&coldkey);
        assert_eq!(actual_value, 0_u64);
    });
}

#[test]
fn test_sharepool_dataops_try_get_value_returns_err_on_non_existing_v1() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        remove_owner_registration_stake(netuid);
        let stake = 200_000_u64;

        // add to deprecated THS map, but no value in Alpha map
        TotalHotkeyShares::<Test>::insert(hotkey, netuid, U64F64::from(1_u64));
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));
        crate::migrations::migrate_alpha_v2::convert_for_test::<Test>();

        // Get real share pool and read get_value
        let share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        let maybe_actual_value = share_pool.try_get_value(&coldkey);
        assert!(maybe_actual_value.is_err());
    });
}

#[test]
fn test_sharepool_dataops_try_get_value_returns_err_on_non_existing_v2() {
    new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(1);
        let hotkey = U256::from(2);

        let netuid = add_dynamic_network(&hotkey, &coldkey);
        remove_owner_registration_stake(netuid);
        let stake = 200_000_u64;

        // add to THSV2 map, but no value in AlphaV2 map
        let share = sf_from_u64(1_u64);
        TotalHotkeySharesV2::<Test>::insert(hotkey, netuid, share);
        TotalHotkeyAlpha::<Test>::insert(hotkey, netuid, AlphaBalance::from(stake));

        // Get real share pool and read get_value
        let share_pool = SubtensorModule::get_alpha_share_pool(hotkey, netuid);
        let maybe_actual_value = share_pool.try_get_value(&coldkey);
        assert!(maybe_actual_value.is_err());
    });
}

#[test]
fn null_miner_credit_keeps_sole_owner_shares_and_total_stake_in_sync() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, u16::MAX - 1, 0);
        SubtensorModule::set_epoch_consensus(netuid, EpochConsensus::Null);
        let hotkey = U256::from(80_001);
        let owner = U256::from(80_002);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &owner,
            netuid,
            1_000_000u64.into(),
        );
        let shares = AlphaV2::<Test>::get((hotkey, owner, netuid));
        let denominator = TotalHotkeySharesV2::<Test>::get(hotkey, netuid);
        let stamp = AlphaShareEpoch::<Test>::get((hotkey, owner, netuid));
        let subnet_total = TotalAlphaStaked::<Test>::get(netuid);
        SubtensorModule::credit_epoch_owner_emission(&hotkey, &owner, netuid, 137u64.into());
        assert_eq!(AlphaV2::<Test>::get((hotkey, owner, netuid)), shares);
        assert_eq!(
            TotalHotkeySharesV2::<Test>::get(hotkey, netuid),
            denominator
        );
        assert_eq!(AlphaShareEpoch::<Test>::get((hotkey, owner, netuid)), stamp);
        assert_eq!(
            TotalAlphaStaked::<Test>::get(netuid),
            subnet_total.saturating_add(137u64.into())
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &owner, netuid),
            1_000_137u64.into()
        );
        assert_eq!(
            SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &owner,
                netuid,
                1_000_137u64.into()
            ),
            1_000_137u64.into()
        );
        assert!(TotalHotkeySharesV2::<Test>::get(hotkey, netuid).is_zero());
        let newcomer = U256::from(80_003);
        SubtensorModule::credit_epoch_owner_emission(&hotkey, &newcomer, netuid, 17u64.into());
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &owner, netuid),
            0u64.into()
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &newcomer, netuid),
            17u64.into()
        );
        assert!(StakingHotkeys::<Test>::get(newcomer).contains(&hotkey));
    });
}

#[test]
fn null_miner_credit_shared_pool_does_not_pay_nominators() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, u16::MAX - 1, 0);
        SubtensorModule::set_epoch_consensus(netuid, EpochConsensus::Null);
        let hotkey = U256::from(81_001);
        let owner = U256::from(81_002);
        let nominator = U256::from(81_003);
        for coldkey in [owner, nominator] {
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &coldkey,
                netuid,
                1_000_000u64.into(),
            );
        }
        let previous_denominator = TotalHotkeySharesV2::<Test>::get(hotkey, netuid);
        SubtensorModule::credit_epoch_owner_emission(&hotkey, &owner, netuid, 137u64.into());
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &nominator, netuid
            ),
            1_000_000u64.into()
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &owner, netuid),
            1_000_137u64.into()
        );
        assert_ne!(
            TotalHotkeySharesV2::<Test>::get(hotkey, netuid),
            previous_denominator
        );
    });
}

#[test]
fn null_miner_credit_preserves_collateral_capture_and_release() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, u16::MAX - 1, 0);
        SubtensorModule::set_epoch_consensus(netuid, EpochConsensus::Null);
        let hotkey = U256::from(82_001);
        let owner = U256::from(82_002);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &owner,
            netuid,
            1_000_000u64.into(),
        );
        let denominator = TotalHotkeySharesV2::<Test>::get(hotkey, netuid);
        MinerCollateral::<Test>::insert(
            (netuid, hotkey, owner),
            MinerCollateralState {
                locked: 100u64.into(),
                min_locked: 200u64.into(),
                drain_ratio: U64F64::from_num(1),
                earned: 0u64.into(),
            },
        );
        ColdkeyMinerCollateral::<Test>::insert(netuid, owner, AlphaBalance::from(100u64));
        let captured = SubtensorModule::settle_miner_collateral(
            netuid,
            &hotkey,
            &owner,
            50u64.into(),
            50u64.into(),
        );
        assert_eq!(captured, 50u64.into());
        assert_eq!(
            TotalHotkeySharesV2::<Test>::get(hotkey, netuid),
            denominator
        );
        let state = MinerCollateral::<Test>::get((netuid, hotkey, owner)).unwrap();
        assert_eq!(state.locked, 150u64.into());
        assert_eq!(state.earned, 50u64.into());
        assert_eq!(
            ColdkeyMinerCollateral::<Test>::get(netuid, owner),
            150u64.into()
        );
        assert!(ColdkeyCollateralHotkeys::<Test>::get(netuid, owner).contains(&hotkey));
        MinerCollateral::<Test>::mutate((netuid, hotkey, owner), |state| {
            state.as_mut().unwrap().min_locked = 100u64.into()
        });
        assert_eq!(
            SubtensorModule::settle_miner_collateral(
                netuid,
                &hotkey,
                &owner,
                17u64.into(),
                17u64.into()
            ),
            0u64.into()
        );
        let state = MinerCollateral::<Test>::get((netuid, hotkey, owner)).unwrap();
        assert_eq!(state.locked, 133u64.into());
        assert_eq!(state.earned, 67u64.into());
        assert_eq!(
            ColdkeyMinerCollateral::<Test>::get(netuid, owner),
            133u64.into()
        );
    });
}

#[test]
fn null_miner_credit_legacy_positions_still_migrate_on_deposit() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, u16::MAX - 1, 0);
        SubtensorModule::set_epoch_consensus(netuid, EpochConsensus::Null);
        let hotkey = U256::from(83_001);
        let owner = U256::from(83_002);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &owner,
            netuid,
            1_000_000u64.into(),
        );
        AlphaV2::<Test>::remove((hotkey, owner, netuid));
        TotalHotkeySharesV2::<Test>::remove(hotkey, netuid);
        Alpha::<Test>::insert((hotkey, owner, netuid), U64F64::from_num(1_000_000));
        TotalHotkeyShares::<Test>::insert(hotkey, netuid, U64F64::from_num(1_000_000));
        SubtensorModule::credit_epoch_owner_emission(&hotkey, &owner, netuid, 137u64.into());
        assert!(!Alpha::<Test>::contains_key((hotkey, owner, netuid)));
        assert!(!TotalHotkeyShares::<Test>::contains_key(hotkey, netuid));
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &owner, netuid),
            1_000_137u64.into()
        );
        assert_eq!(
            TotalHotkeySharesV2::<Test>::get(hotkey, netuid),
            AlphaV2::<Test>::get((hotkey, owner, netuid))
        );
    });
}

#[test]
fn null_miner_credit_with_dividends_retains_shares_and_full_budget() {
    use std::collections::BTreeMap;
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, u16::MAX - 1, 0);
        SubtensorModule::set_epoch_consensus(netuid, EpochConsensus::Null);
        let hotkey = U256::from(84_001);
        let owner = U256::from(84_002);
        Owner::<Test>::insert(hotkey, owner);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &owner,
            netuid,
            1_000_000u64.into(),
        );
        let shares = AlphaV2::<Test>::get((hotkey, owner, netuid));
        let denominator = TotalHotkeySharesV2::<Test>::get(hotkey, netuid);
        let stamp = AlphaShareEpoch::<Test>::get((hotkey, owner, netuid));
        let subnet_total = TotalAlphaStaked::<Test>::get(netuid);
        // Both the owner take and the remaining pool-wide dividends belong to
        // this sole member, while their ordinary reporting remains intact.
        Delegates::<Test>::insert(hotkey, PerU16::from_parts(u16::MAX));
        SubtensorModule::distribute_dividends_and_incentives(
            netuid,
            0u64.into(),
            BTreeMap::from([(hotkey, 101u64.into())]),
            BTreeMap::from([(hotkey, U96F32::from_num(137u64))]),
        );
        assert_eq!(AlphaV2::<Test>::get((hotkey, owner, netuid)), shares);
        assert_eq!(
            TotalHotkeySharesV2::<Test>::get(hotkey, netuid),
            denominator
        );
        assert_eq!(AlphaShareEpoch::<Test>::get((hotkey, owner, netuid)), stamp);
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &owner, netuid),
            1_000_238u64.into()
        );
        assert_eq!(
            TotalAlphaStaked::<Test>::get(netuid),
            subnet_total.saturating_add(238u64.into())
        );
        assert_eq!(
            TotalHotkeyAlphaLastEpoch::<Test>::get(hotkey, netuid),
            1_000_238u64.into()
        );
    });
}

#[test]
fn null_miner_credit_without_collateral_repairs_only_stale_index_membership() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, u16::MAX - 1, 0);
        SubtensorModule::set_epoch_consensus(netuid, EpochConsensus::Null);
        let hotkey = U256::from(85_001);
        let other_hotkey = U256::from(85_003);
        let owner = U256::from(85_002);
        ColdkeyCollateralHotkeys::<Test>::mutate(netuid, owner, |hotkeys| {
            hotkeys.try_push(hotkey).unwrap();
            hotkeys.try_push(other_hotkey).unwrap();
        });
        assert_eq!(
            SubtensorModule::settle_miner_collateral(
                netuid,
                &hotkey,
                &owner,
                17u64.into(),
                17u64.into()
            ),
            0u64.into()
        );
        assert!(!MinerCollateral::<Test>::contains_key((
            netuid, hotkey, owner
        )));
        assert_eq!(
            ColdkeyCollateralHotkeys::<Test>::get(netuid, owner).as_slice(),
            &[other_hotkey]
        );
        assert_eq!(
            ColdkeyMinerCollateral::<Test>::get(netuid, owner),
            0u64.into()
        );
        assert_eq!(
            SubtensorModule::settle_miner_collateral(
                netuid,
                &other_hotkey,
                &owner,
                17u64.into(),
                17u64.into()
            ),
            0u64.into()
        );
        assert!(!ColdkeyCollateralHotkeys::<Test>::contains_key(
            netuid, owner
        ));
    });
}
