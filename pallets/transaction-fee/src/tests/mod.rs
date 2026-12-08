#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::unwrap_used)]
use crate::TransactionSource;
use frame_support::assert_ok;
use frame_support::dispatch::GetDispatchInfo;
use frame_support::pallet_prelude::Zero;
use sp_runtime::{
    traits::{DispatchTransaction, TransactionExtension, TxBaseImplication},
    transaction_validity::{InvalidTransaction, TransactionValidityError},
};
use subtensor_runtime_common::AlphaBalance;

use mock::*;
mod mock;
mod recycling;

// Silt: fees are paid in SILT only. The alpha-fee tests (paying a staking call's fee by
// selling alpha through the pool) were removed with the pools.

fn unstake_call(hotkey: U256, netuid: NetUid, amount: AlphaBalance) -> RuntimeCall {
    RuntimeCall::SubtensorModule(pallet_subtensor::Call::unstake_alpha {
        hotkey,
        netuid,
        amount,
    })
}

fn fee_paid_events() -> usize {
    System::events()
        .iter()
        .filter(|event_record| {
            matches!(
                &event_record.event,
                RuntimeEvent::TransactionPayment(
                    pallet_transaction_payment::Event::TransactionFeePaid { .. }
                )
            )
        })
        .count()
}

// cargo test --package subtensor-transaction-fee --lib -- tests::test_unstake_alpha_fees_silt --exact --show-output
#[test]
fn test_unstake_alpha_fees_silt() {
    new_test_ext().execute_with(|| {
        let stake_amount = TAO;
        let unstake_amount = AlphaBalance::from(TAO / 50);
        let sn = setup_subnets(1, 1);
        let netuid = sn.subnets[0].netuid;
        setup_stake(netuid, &sn.coldkey, &sn.hotkeys[0], stake_amount);
        add_balance_to_coldkey_account(&sn.coldkey, TaoBalance::from(TAO));

        let balance_before = Balances::free_balance(sn.coldkey);
        let alpha_before = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &sn.hotkeys[0],
            &sn.coldkey,
            netuid,
        );
        let call = unstake_call(sn.hotkeys[0], netuid, unstake_amount);
        let info = call.get_dispatch_info();
        let ext = pallet_transaction_payment::ChargeTransactionPayment::<Test>::from(0.into());
        let inner = ext
            .dispatch_transaction(RuntimeOrigin::signed(sn.coldkey).into(), call, &info, 0, 0)
            .expect("Expected Ok(_) from dispatch_transaction (validation)");
        assert_ok!(inner);

        // The fee is SILT; exactly the unstaked alpha left the stake and became free.
        assert!(Balances::free_balance(sn.coldkey) < balance_before);
        let alpha_after = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &sn.hotkeys[0],
            &sn.coldkey,
            netuid,
        );
        assert_eq!(alpha_before - alpha_after, unstake_amount);
        assert_eq!(
            SubtensorModule::get_free_alpha(&sn.coldkey, netuid),
            unstake_amount
        );
        assert_eq!(fee_paid_events(), 1);
    });
}

// A coldkey that holds stake but no SILT cannot pay: alpha is never sold for fees.
#[test]
fn test_stake_does_not_pay_fees() {
    new_test_ext().execute_with(|| {
        let sn = setup_subnets(1, 1);
        let netuid = sn.subnets[0].netuid;
        setup_stake(netuid, &sn.coldkey, &sn.hotkeys[0], TAO);

        let current_balance = Balances::free_balance(sn.coldkey);
        remove_balance_from_coldkey_account(
            &sn.coldkey,
            current_balance - ExistentialDeposit::get(),
        );

        let call = unstake_call(sn.hotkeys[0], netuid, AlphaBalance::from(TAO / 50));
        let info = call.get_dispatch_info();
        let ext = pallet_transaction_payment::ChargeTransactionPayment::<Test>::from(0.into());
        let result = ext.validate(
            RuntimeOrigin::signed(sn.coldkey).into(),
            &call.clone(),
            &info,
            10,
            (),
            &TxBaseImplication(()),
            TransactionSource::External,
        );
        assert_eq!(
            result.unwrap_err(),
            TransactionValidityError::Invalid(InvalidTransaction::Payment)
        );
        assert!(
            !SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &sn.hotkeys[0],
                &sn.coldkey,
                netuid
            )
            .is_zero()
        );
    });
}

// Validation passes but the call fails: the SILT fee is still paid and no alpha moves.
#[test]
fn test_failing_unstake_alpha_pays_silt_fee() {
    new_test_ext().execute_with(|| {
        let sn = setup_subnets(1, 1);
        let netuid = sn.subnets[0].netuid;
        setup_stake(netuid, &sn.coldkey, &sn.hotkeys[0], TAO);
        add_balance_to_coldkey_account(&sn.coldkey, TaoBalance::from(TAO));

        let balance_before = Balances::free_balance(sn.coldkey);
        let alpha_before = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &sn.hotkeys[0],
            &sn.coldkey,
            netuid,
        );
        // More than the stake: the call fails.
        let call = unstake_call(sn.hotkeys[0], netuid, alpha_before + 1.into());
        let info = call.get_dispatch_info();
        let ext = pallet_transaction_payment::ChargeTransactionPayment::<Test>::from(0.into());
        let inner = ext
            .dispatch_transaction(RuntimeOrigin::signed(sn.coldkey).into(), call, &info, 0, 0)
            .expect("validation passes");
        assert!(inner.is_err());

        assert!(Balances::free_balance(sn.coldkey) < balance_before);
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                &sn.hotkeys[0],
                &sn.coldkey,
                netuid
            ),
            alpha_before
        );
        assert_eq!(fee_paid_events(), 1);
    });
}
