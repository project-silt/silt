use super::mock::*;

use frame_support::{assert_ok, dispatch::GetDispatchInfo, pallet_prelude::Zero};
use sp_runtime::traits::DispatchTransaction;

#[test]
fn tao_transaction_fees_are_recycled() {
    new_test_ext().execute_with(|| {
        let payer = U256::from(42u64);
        let block_builder = U256::from(MOCK_BLOCK_BUILDER);
        add_balance_to_coldkey_account(&payer, TaoBalance::from(TAO));

        let payer_balance_before = Balances::free_balance(payer);
        let block_builder_balance_before = Balances::free_balance(block_builder);
        let balances_issuance_before = Balances::total_issuance();
        let subtensor_issuance_before = SubtensorModule::get_total_issuance();
        assert_eq!(balances_issuance_before, subtensor_issuance_before);

        let call = RuntimeCall::System(frame_system::Call::remark {
            remark: vec![0; 32],
        });
        let info = call.get_dispatch_info();
        let ext = pallet_transaction_payment::ChargeTransactionPayment::<Test>::from(
            TaoBalance::from(1_000u64),
        );
        assert_ok!(ext.dispatch_transaction(
            RuntimeOrigin::signed(payer).into(),
            call,
            &info,
            0,
            0,
        ));

        let charged = payer_balance_before.saturating_sub(Balances::free_balance(payer));
        assert!(!charged.is_zero());
        assert_eq!(
            Balances::free_balance(block_builder),
            block_builder_balance_before
        );
        assert_eq!(
            balances_issuance_before.saturating_sub(Balances::total_issuance()),
            charged
        );
        assert_eq!(
            subtensor_issuance_before.saturating_sub(SubtensorModule::get_total_issuance()),
            charged
        );
    });
}
