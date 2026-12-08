//! Silt phase 2: free alpha, the `stake_alpha` / `unstake_alpha` / `transfer_alpha` calls
//! and the `AlphaLedger` interface the order book uses.
#![allow(clippy::unwrap_used)]

use frame_support::{assert_noop, assert_ok};
use silt_market_interface::AlphaLedger;
use sp_core::U256;
use subtensor_runtime_common::{AlphaBalance, NetUid, Token};

use super::mock::*;
use crate::*;

const OWNER_COLDKEY: u64 = 1001;
const OWNER_HOTKEY: u64 = 1002;
const COLDKEY: u64 = 1;
const HOTKEY: u64 = 2;

fn amount() -> AlphaBalance {
    AlphaBalance::from(DefaultMinStake::<Test>::get().to_u64() * 10)
}

/// A subnet and a hotkey owned by `COLDKEY`, with `amount()` free alpha for `COLDKEY`.
fn setup() -> (NetUid, U256, U256) {
    let netuid = add_dynamic_network(&U256::from(OWNER_HOTKEY), &U256::from(OWNER_COLDKEY));
    let (coldkey, hotkey) = (U256::from(COLDKEY), U256::from(HOTKEY));
    assert_ok!(SubtensorModule::create_account_if_non_existent(
        &coldkey, &hotkey
    ));
    assert_ok!(<SubtensorModule as AlphaLedger<U256>>::deposit_free(
        &coldkey,
        netuid,
        amount()
    ));
    (netuid, coldkey, hotkey)
}

fn stake(hotkey: &U256, coldkey: &U256, netuid: NetUid) -> AlphaBalance {
    SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(hotkey, coldkey, netuid)
}

#[test]
fn stake_alpha_moves_free_alpha_into_stake_without_changing_supply() {
    new_test_ext(1).execute_with(|| {
        let (netuid, coldkey, hotkey) = setup();
        let out = SubnetAlphaOut::<Test>::get(netuid);
        assert_ok!(SubtensorModule::stake_alpha(
            RuntimeOrigin::signed(coldkey),
            hotkey,
            netuid,
            amount()
        ));
        assert_eq!(SubtensorModule::get_free_alpha(&coldkey, netuid), 0.into());
        assert!(!FreeAlpha::<Test>::contains_key(coldkey, netuid));
        assert_eq!(stake(&hotkey, &coldkey, netuid), amount());
        assert!(StakingHotkeys::<Test>::get(coldkey).contains(&hotkey));
        assert_eq!(SubnetAlphaOut::<Test>::get(netuid), out);
        System::assert_last_event(
            Event::AlphaStaked {
                coldkey,
                hotkey,
                netuid,
                amount: amount(),
            }
            .into(),
        );
    });
}

#[test]
fn stake_alpha_refuses_bad_amounts_and_targets() {
    new_test_ext(1).execute_with(|| {
        let (netuid, coldkey, hotkey) = setup();
        let signed = || RuntimeOrigin::signed(coldkey);
        assert_noop!(
            SubtensorModule::stake_alpha(signed(), hotkey, netuid, amount() + 1.into()),
            Error::<Test>::NotEnoughFreeAlpha
        );
        assert_noop!(
            SubtensorModule::stake_alpha(signed(), hotkey, netuid, 1.into()),
            Error::<Test>::AmountTooLow
        );
        assert_noop!(
            SubtensorModule::stake_alpha(signed(), U256::from(999), netuid, amount()),
            Error::<Test>::HotKeyAccountNotExists
        );
        assert_noop!(
            SubtensorModule::stake_alpha(signed(), hotkey, NetUid::from(99), amount()),
            Error::<Test>::SubnetNotExists
        );
        SubtokenEnabled::<Test>::insert(netuid, false);
        assert_noop!(
            SubtensorModule::stake_alpha(signed(), hotkey, netuid, amount()),
            Error::<Test>::SubtokenDisabled
        );
    });
}

#[test]
fn unstake_alpha_is_instant_and_repeatable_in_one_block() {
    new_test_ext(1).execute_with(|| {
        let (netuid, coldkey, hotkey) = setup();
        let signed = || RuntimeOrigin::signed(coldkey);
        assert_ok!(SubtensorModule::stake_alpha(
            signed(),
            hotkey,
            netuid,
            amount()
        ));
        let out = SubnetAlphaOut::<Test>::get(netuid);
        let half = AlphaBalance::from(amount().to_u64() / 2);

        // Back-to-back in the same block: no cooldown, no rate limit.
        assert_ok!(SubtensorModule::unstake_alpha(
            signed(),
            hotkey,
            netuid,
            half
        ));
        System::assert_last_event(
            Event::AlphaUnstaked {
                coldkey,
                hotkey,
                netuid,
                amount: half,
            }
            .into(),
        );
        assert_ok!(SubtensorModule::unstake_alpha(
            signed(),
            hotkey,
            netuid,
            amount() - half
        ));
        assert_eq!(SubtensorModule::get_free_alpha(&coldkey, netuid), amount());
        assert_eq!(stake(&hotkey, &coldkey, netuid), 0.into());
        assert_eq!(SubnetAlphaOut::<Test>::get(netuid), out);

        // And straight back in, still in the same block.
        assert_ok!(SubtensorModule::stake_alpha(
            signed(),
            hotkey,
            netuid,
            amount()
        ));
        assert_ok!(SubtensorModule::unstake_alpha(
            signed(),
            hotkey,
            netuid,
            amount()
        ));
        assert_eq!(SubtensorModule::get_free_alpha(&coldkey, netuid), amount());
    });
}

#[test]
fn unstake_alpha_refuses_more_than_the_stake() {
    new_test_ext(1).execute_with(|| {
        let (netuid, coldkey, hotkey) = setup();
        assert_ok!(SubtensorModule::stake_alpha(
            RuntimeOrigin::signed(coldkey),
            hotkey,
            netuid,
            amount()
        ));
        // The failure refunds weight to the signer's real `StakingHotkeys` length.
        frame_support::assert_err_ignore_postinfo!(
            SubtensorModule::unstake_alpha(
                RuntimeOrigin::signed(coldkey),
                hotkey,
                netuid,
                amount() + 1.into()
            ),
            Error::<Test>::NotEnoughStakeToWithdraw
        );
        assert_eq!(stake(&hotkey, &coldkey, netuid), amount());
    });
}

#[test]
fn transfer_alpha_moves_free_alpha_between_coldkeys() {
    new_test_ext(1).execute_with(|| {
        let (netuid, coldkey, _) = setup();
        let dest = U256::from(77);
        let part = AlphaBalance::from(1_000u64);
        assert_ok!(SubtensorModule::transfer_alpha(
            RuntimeOrigin::signed(coldkey),
            dest,
            netuid,
            part
        ));
        assert_eq!(SubtensorModule::get_free_alpha(&dest, netuid), part);
        assert_eq!(
            SubtensorModule::get_free_alpha(&coldkey, netuid),
            amount() - part
        );
        System::assert_last_event(
            Event::AlphaTransferred {
                from: coldkey,
                to: dest,
                netuid,
                amount: part,
            }
            .into(),
        );

        // Staked alpha is not free alpha.
        assert_noop!(
            SubtensorModule::transfer_alpha(
                RuntimeOrigin::signed(dest),
                coldkey,
                netuid,
                part + 1.into()
            ),
            Error::<Test>::NotEnoughFreeAlpha
        );
        assert_noop!(
            SubtensorModule::transfer_alpha(RuntimeOrigin::signed(dest), dest, netuid, part),
            Error::<Test>::SameNetuid
        );
        TransferToggle::<Test>::insert(netuid, false);
        assert_noop!(
            SubtensorModule::transfer_alpha(RuntimeOrigin::signed(dest), coldkey, netuid, part),
            Error::<Test>::TransferDisallowed
        );
    });
}

#[test]
fn ledger_withdraw_and_deposit_free() {
    new_test_ext(1).execute_with(|| {
        let (netuid, coldkey, _) = setup();
        type Ledger = SubtensorModule;
        assert_eq!(
            <Ledger as AlphaLedger<U256>>::free_alpha(&coldkey, netuid),
            amount()
        );
        assert_noop!(
            <Ledger as AlphaLedger<U256>>::withdraw_free(&coldkey, netuid, amount() + 1.into()),
            Error::<Test>::NotEnoughFreeAlpha
        );
        assert_ok!(<Ledger as AlphaLedger<U256>>::withdraw_free(
            &coldkey,
            netuid,
            amount()
        ));
        assert!(!FreeAlpha::<Test>::contains_key(coldkey, netuid));
        assert_noop!(
            <Ledger as AlphaLedger<U256>>::deposit_free(&coldkey, NetUid::from(99), 1.into()),
            Error::<Test>::SubnetNotExists
        );
    });
}

#[test]
fn ledger_unstake_to_free_follows_unstake_alpha_rules() {
    new_test_ext(1).execute_with(|| {
        let (netuid, coldkey, hotkey) = setup();
        assert_ok!(SubtensorModule::stake_alpha(
            RuntimeOrigin::signed(coldkey),
            hotkey,
            netuid,
            amount()
        ));
        assert_noop!(
            <SubtensorModule as AlphaLedger<U256>>::unstake_to_free(
                &coldkey,
                &hotkey,
                netuid,
                amount() + 1.into()
            ),
            Error::<Test>::NotEnoughStakeToWithdraw
        );
        assert_ok!(<SubtensorModule as AlphaLedger<U256>>::unstake_to_free(
            &coldkey,
            &hotkey,
            netuid,
            amount()
        ));
        assert_eq!(SubtensorModule::get_free_alpha(&coldkey, netuid), amount());
    });
}

#[test]
fn bought_alpha_is_staked_by_default() {
    new_test_ext(1).execute_with(|| {
        let (netuid, coldkey, hotkey) = setup();
        type Ledger = SubtensorModule;
        let buyer = U256::from(55);
        let bought = amount();

        // 1. An explicit, usable `stake_to` wins.
        assert_eq!(
            <Ledger as AlphaLedger<U256>>::credit_bought(&buyer, Some(&hotkey), netuid, bought),
            Ok(Some(hotkey))
        );
        assert_eq!(stake(&hotkey, &buyer, netuid), bought);

        // 2. Otherwise the buyer's auto-stake destination.
        let auto = U256::from(OWNER_HOTKEY);
        AutoStakeDestination::<Test>::insert(buyer, netuid, auto);
        assert_eq!(
            <Ledger as AlphaLedger<U256>>::credit_bought(&buyer, None, netuid, bought),
            Ok(Some(auto))
        );
        assert_eq!(stake(&auto, &buyer, netuid), bought);

        // An unusable `stake_to` (no such hotkey) falls back to the auto-stake destination.
        assert_eq!(
            <Ledger as AlphaLedger<U256>>::credit_bought(
                &buyer,
                Some(&U256::from(999)),
                netuid,
                bought
            ),
            Ok(Some(auto))
        );

        // 3. With no usable hotkey at all, the alpha is free.
        AutoStakeDestination::<Test>::remove(buyer, netuid);
        assert_eq!(
            <Ledger as AlphaLedger<U256>>::credit_bought(&buyer, None, netuid, bought),
            Ok(None)
        );
        assert_eq!(SubtensorModule::get_free_alpha(&buyer, netuid), bought);

        // Zero is a no-op; an unknown subnet is refused.
        assert_eq!(
            <Ledger as AlphaLedger<U256>>::credit_bought(&buyer, None, netuid, 0.into()),
            Ok(None)
        );
        assert_noop!(
            <Ledger as AlphaLedger<U256>>::credit_bought(&buyer, None, NetUid::from(99), bought),
            Error::<Test>::SubnetNotExists
        );
        let _ = coldkey;
    });
}

#[test]
fn subnet_tradable_needs_an_enabled_non_root_subnet() {
    new_test_ext(1).execute_with(|| {
        let (netuid, _, _) = setup();
        type Ledger = SubtensorModule;
        assert!(<Ledger as AlphaLedger<U256>>::subnet_tradable(netuid));
        assert!(!<Ledger as AlphaLedger<U256>>::subnet_tradable(
            NetUid::ROOT
        ));
        assert!(!<Ledger as AlphaLedger<U256>>::subnet_tradable(
            NetUid::from(99)
        ));
        SubtokenEnabled::<Test>::insert(netuid, false);
        assert!(!<Ledger as AlphaLedger<U256>>::subnet_tradable(netuid));
    });
}
