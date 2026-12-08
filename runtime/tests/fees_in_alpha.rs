//! Silt phase 2C (C3): a signer short of SILT pays its transaction fee by selling alpha
//! into the order book's funded bids. Real signed extrinsics through `Executive`.
//!
//! - Alpha source: the call's subnet (free alpha, then stake on the call's hotkey);
//!   otherwise free alpha, largest balance first.
//! - Only bids at or above `TWAP × 80%` fill, at most `MAX_FEE_CROSSINGS`, never the
//!   signer's own.
//! - If the fee cannot be covered the extrinsic is invalid (`Payment`) and nothing changes.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects
)]

use codec::Encode;
use frame_support::{assert_ok, traits::Get};
use node_subtensor_runtime::{
    Address, Balances, BuildStorage, Executive, OrderBook, Runtime, RuntimeCall, RuntimeEvent,
    RuntimeGenesisConfig, RuntimeOrigin, SignedPayload, SubtensorModule, System, TxExtension,
    UncheckedExtrinsic, check_mortality, check_nonce, check_nonzero_sender, sudo_wrapper,
    transaction_payment_wrapper,
};
use pallet_silt_orderbook::OnLimit;
use silt_market_interface::{AlphaPriceOracle, Price, Side};
use sp_core::{Pair, sr25519};
use sp_runtime::generic::Era;
use sp_runtime::traits::Dispatchable;
use sp_runtime::transaction_validity::{InvalidTransaction, TransactionValidityError};
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{AccountId, AlphaBalance, NetUid, Signature, TaoBalance, Token};
use subtensor_transaction_fee::{MAX_FEE_CROSSINGS, fee_price_floor};

const ALPHA: u64 = 1_000_000_000;

fn netuid() -> NetUid {
    NetUid::from(1)
}

fn other_netuid() -> NetUid {
    NetUid::from(2)
}

/// The signer under test: holds alpha, no SILT.
fn payer_pair() -> sr25519::Pair {
    sr25519::Pair::from_seed(&[7; 32])
}

fn payer() -> AccountId {
    AccountId::from(payer_pair().public())
}

fn bidder() -> AccountId {
    AccountId::from([1; 32])
}

fn trader() -> AccountId {
    AccountId::from([2; 32])
}

fn hotkey() -> AccountId {
    AccountId::from([3; 32])
}

fn new_test_ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig::default()
        .build_storage()
        .unwrap()
        .into();
    ext.execute_with(|| {
        System::set_block_number(1);
        for n in [netuid(), other_netuid()] {
            SubtensorModule::init_new_network(n, 360);
            pallet_subtensor::SubtokenEnabled::<Runtime>::insert(n, true);
        }
    });
    ext
}

fn fund(who: &AccountId, rao: u64) {
    let credit = SubtensorModule::mint_tao(TaoBalance::from(rao));
    let _ = SubtensorModule::spend_tao(who, credit, TaoBalance::from(rao));
}

fn place(who: &AccountId, side: Side, amount: u64, price: Price) -> u64 {
    let id = pallet_silt_orderbook::NextOfferId::<Runtime>::get();
    assert_ok!(
        RuntimeCall::OrderBook(pallet_silt_orderbook::Call::place_offer {
            netuid: netuid(),
            side,
            amount,
            price,
            stake_to: None,
            from_hotkey: None,
            on_limit: OnLimit::Rest,
        })
        .dispatch(RuntimeOrigin::signed(who.clone()))
    );
    id
}

/// One trade at 1 SILT per alpha, then the next block, so the TWAP is 1.
fn make_market() {
    fund(&bidder(), 1_000 * ALPHA);
    fund(&trader(), 10 * ALPHA);
    SubtensorModule::increase_free_alpha(&trader(), netuid(), AlphaBalance::from(ALPHA));
    place(&bidder(), Side::Buy, ALPHA, Price { n: 1, d: 1 });
    place(&trader(), Side::Sell, ALPHA, Price { n: 1, d: 1 });
    System::set_block_number(System::block_number() + 1);
    assert_eq!(
        <Runtime as pallet_subtensor::Config>::PriceOracle::alpha_price(netuid()),
        U64F64::from_num(1)
    );
}

fn extra(nonce: u32) -> TxExtension {
    (
        (
            check_nonzero_sender::CheckNonZeroSender::new(),
            frame_system::CheckSpecVersion::new(),
            frame_system::CheckTxVersion::new(),
            frame_system::CheckGenesis::new(),
            check_mortality::CheckMortality::from(Era::Immortal),
            check_nonce::CheckNonce::from(nonce),
            frame_system::CheckWeight::new(),
        ),
        (
            transaction_payment_wrapper::ChargeTransactionPaymentWrapper::new(TaoBalance::new(0)),
            sudo_wrapper::SudoTransactionExtension::new(),
            pallet_shield::CheckShieldedTxValidity::new(),
            pallet_subtensor::SubtensorTransactionExtension::new(),
            pallet_drand::drand_priority::DrandPriority::new(),
        ),
        frame_metadata_hash_extension::CheckMetadataHash::new(false),
    )
}

fn signed(call: RuntimeCall) -> UncheckedExtrinsic {
    let pair = payer_pair();
    let extra = extra(System::account_nonce(payer()));
    let signature = SignedPayload::new(call.clone(), extra.clone())
        .unwrap()
        .using_encoded(|payload| pair.sign(payload));
    UncheckedExtrinsic::new_signed(
        call,
        Address::Id(payer()),
        Signature::Sr25519(signature),
        extra,
    )
}

fn apply(call: RuntimeCall) -> Result<(), TransactionValidityError> {
    System::reset_events();
    let outcome = Executive::apply_extrinsic(signed(call))?;
    assert_ok!(outcome);
    Ok(())
}

fn remark() -> RuntimeCall {
    RuntimeCall::System(frame_system::Call::remark { remark: vec![1; 8] })
}

fn free_alpha(who: &AccountId, netuid: NetUid) -> u64 {
    SubtensorModule::get_free_alpha(who, netuid).to_u64()
}

fn stake(who: &AccountId, netuid: NetUid) -> u64 {
    SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey(), who, netuid).to_u64()
}

/// `(alpha_sold, silt_received)` of the fee sale, and the fee actually charged.
fn fee_sale() -> Option<(NetUid, u64, u64, u64)> {
    let events: Vec<RuntimeEvent> = System::events().into_iter().map(|r| r.event).collect();
    let sale = events.iter().find_map(|e| match e {
        RuntimeEvent::OrderBook(pallet_silt_orderbook::Event::FeePaidWithAlpha {
            who,
            netuid,
            alpha_sold,
            silt_received,
        }) if *who == payer() => Some((*netuid, alpha_sold.to_u64(), silt_received.to_u64())),
        _ => None,
    })?;
    let fee = events
        .iter()
        .find_map(|e| match e {
            RuntimeEvent::TransactionPayment(
                pallet_transaction_payment::Event::TransactionFeePaid {
                    who, actual_fee, ..
                },
            ) if *who == payer() => Some(actual_fee.to_u64()),
            _ => None,
        })
        .expect("fee paid");
    Some((sale.0, sale.1, sale.2, fee))
}

/// Everything a failed fee payment must leave untouched.
fn snapshot() -> (bool, u32, u64, u64, u64, u64, Vec<Option<u64>>) {
    let offers = (0..pallet_silt_orderbook::NextOfferId::<Runtime>::get())
        .map(|id| OrderBook::offer(id).map(|o| o.amount))
        .collect();
    (
        frame_system::Account::<Runtime>::contains_key(payer()),
        System::account_nonce(payer()),
        Balances::free_balance(payer()).to_u64(),
        free_alpha(&payer(), netuid()),
        stake(&payer(), netuid()),
        Balances::total_issuance().to_u64(),
        offers,
    )
}

#[test]
fn price_floor_is_eighty_percent_of_the_twap() {
    assert_eq!(MAX_FEE_CROSSINGS, 8);
    let eighty = U64F64::from_num(4) / U64F64::from_num(5);
    let floor = fee_price_floor(U64F64::from_num(1));
    assert!(
        (if floor > eighty {
            floor - eighty
        } else {
            eighty - floor
        }) < U64F64::from_num(1) / U64F64::from_num(1_000_000_000_000u64)
    );
    assert_eq!(fee_price_floor(U64F64::from_num(10)), U64F64::from_num(8));
    assert_eq!(fee_price_floor(U64F64::from_num(0)), U64F64::from_num(0));
}

#[test]
fn zero_silt_with_free_alpha_pays_and_keeps_the_leftover_as_silt() {
    new_test_ext().execute_with(|| {
        make_market();
        place(&bidder(), Side::Buy, 10 * ALPHA, Price { n: 1, d: 1 });
        // More free alpha on a subnet with no fee market (no trade, no TWAP): tried first
        // (largest balance), skipped, then netuid 1 pays.
        SubtensorModule::increase_free_alpha(
            &payer(),
            other_netuid(),
            AlphaBalance::from(5 * ALPHA),
        );
        SubtensorModule::increase_free_alpha(&payer(), netuid(), AlphaBalance::from(ALPHA));
        assert_eq!(Balances::free_balance(payer()).to_u64(), 0);
        let issuance = Balances::total_issuance();

        assert_ok!(apply(remark()));

        let (sold_on, alpha_sold, silt_received, fee) = fee_sale().expect("fee sale");
        assert_eq!(sold_on, netuid());
        assert!(alpha_sold > 0);
        assert_eq!(free_alpha(&payer(), netuid()), ALPHA - alpha_sold);
        assert_eq!(free_alpha(&payer(), other_netuid()), 5 * ALPHA);
        // The sale raised the fee plus the existential deposit; whatever the fee did not
        // use (including the post-dispatch refund) stays with the payer as SILT.
        assert!(silt_received >= fee + 500);
        assert_eq!(
            Balances::free_balance(payer()).to_u64(),
            silt_received - fee
        );
        assert_eq!(System::account_nonce(payer()), 1);
        // The sale moves SILT; only the fee leaves circulation (recycled), nothing minted.
        assert!(Balances::total_issuance() <= issuance);
    });
}

#[test]
fn only_staked_alpha_on_the_calls_subnet_pays() {
    new_test_ext().execute_with(|| {
        make_market();
        place(&bidder(), Side::Buy, 10 * ALPHA, Price { n: 1, d: 1 });
        let _ = SubtensorModule::create_account_if_non_existent(&trader(), &hotkey());
        // Stake through the real path (free alpha staked to the hotkey).
        SubtensorModule::increase_free_alpha(&payer(), netuid(), AlphaBalance::from(ALPHA));
        assert_ok!(SubtensorModule::do_stake_alpha(
            &payer(),
            &hotkey(),
            netuid(),
            AlphaBalance::from(ALPHA)
        ));
        assert_eq!(free_alpha(&payer(), netuid()), 0);
        let unstaked = ALPHA / 10;

        assert_ok!(apply(RuntimeCall::SubtensorModule(
            pallet_subtensor::Call::unstake_alpha {
                hotkey: hotkey(),
                netuid: netuid(),
                amount: AlphaBalance::from(unstaked),
            }
        )));

        let (sold_on, alpha_sold, silt_received, fee) = fee_sale().expect("fee sale");
        assert_eq!(sold_on, netuid());
        // The fee sale unstakes at least the minimum stake amount; what it did not sell
        // stays as free alpha.
        let fee_unstaked = ALPHA - unstaked - stake(&payer(), netuid());
        assert!(fee_unstaked >= alpha_sold);
        assert!(fee_unstaked >= pallet_subtensor::DefaultMinStake::<Runtime>::get().to_u64());
        assert_eq!(
            free_alpha(&payer(), netuid()),
            unstaked + fee_unstaked - alpha_sold
        );
        assert_eq!(
            Balances::free_balance(payer()).to_u64(),
            silt_received - fee
        );
    });
}

#[test]
fn no_bids_is_invalid_and_changes_nothing() {
    new_test_ext().execute_with(|| {
        make_market();
        SubtensorModule::increase_free_alpha(&payer(), netuid(), AlphaBalance::from(ALPHA));
        let before = snapshot();
        assert_eq!(
            apply(remark()),
            Err(TransactionValidityError::Invalid(
                InvalidTransaction::Payment
            ))
        );
        assert_eq!(snapshot(), before);
        // No nonce account was created: the failing signer never reached dispatch.
        assert!(!before.0);
    });
}

#[test]
fn no_twap_is_invalid() {
    new_test_ext().execute_with(|| {
        // A resting bid but no trade yet: no TWAP, so no fee market.
        fund(&bidder(), 100 * ALPHA);
        place(&bidder(), Side::Buy, 10 * ALPHA, Price { n: 1, d: 1 });
        SubtensorModule::increase_free_alpha(&payer(), netuid(), AlphaBalance::from(ALPHA));
        let before = snapshot();
        assert_eq!(
            apply(remark()),
            Err(TransactionValidityError::Invalid(
                InvalidTransaction::Payment
            ))
        );
        assert_eq!(snapshot(), before);
    });
}

#[test]
fn bids_below_the_floor_are_skipped() {
    new_test_ext().execute_with(|| {
        make_market();
        // TWAP 1, floor 0.8: a bid at 0.5 is not used.
        let low = place(&bidder(), Side::Buy, 10 * ALPHA, Price { n: 1, d: 2 });
        SubtensorModule::increase_free_alpha(&payer(), netuid(), AlphaBalance::from(ALPHA));
        let before = snapshot();
        assert_eq!(
            apply(remark()),
            Err(TransactionValidityError::Invalid(
                InvalidTransaction::Payment
            ))
        );
        assert_eq!(snapshot(), before);

        // A bid at 0.9 is above the floor and pays; the low bid is untouched.
        let ok = place(&bidder(), Side::Buy, 10 * ALPHA, Price { n: 9, d: 10 });
        assert_ok!(apply(remark()));
        let (_, alpha_sold, silt_received, _) = fee_sale().expect("fee sale");
        assert!(silt_received * 10 <= alpha_sold * 9 + 9);
        assert_eq!(OrderBook::offer(low).unwrap().amount, 10 * ALPHA);
        assert_eq!(
            OrderBook::offer(ok).unwrap().amount,
            10 * ALPHA - silt_received
        );
    });
}

#[test]
fn own_bids_are_not_used() {
    new_test_ext().execute_with(|| {
        make_market();
        // The payer's own bid, funded so that only the existential deposit stays free.
        let deposit = node_subtensor_runtime::OrderBookOfferDeposit::get().to_u64();
        let own_amount = 10 * ALPHA;
        fund(&payer(), own_amount + deposit + 500);
        let own = place(&payer(), Side::Buy, own_amount, Price { n: 2, d: 1 });
        SubtensorModule::increase_free_alpha(&payer(), netuid(), AlphaBalance::from(ALPHA));
        let before = snapshot();
        assert_eq!(
            apply(remark()),
            Err(TransactionValidityError::Invalid(
                InvalidTransaction::Payment
            ))
        );
        assert_eq!(snapshot(), before);

        // Another account's bid pays; the own (better-priced) bid is untouched.
        place(&bidder(), Side::Buy, 10 * ALPHA, Price { n: 1, d: 1 });
        assert_ok!(apply(remark()));
        assert!(fee_sale().is_some());
        assert_eq!(OrderBook::offer(own).unwrap().amount, own_amount);
    });
}

#[test]
fn silt_holders_pay_in_silt_and_sell_no_alpha() {
    new_test_ext().execute_with(|| {
        make_market();
        place(&bidder(), Side::Buy, 10 * ALPHA, Price { n: 1, d: 1 });
        fund(&payer(), ALPHA);
        SubtensorModule::increase_free_alpha(&payer(), netuid(), AlphaBalance::from(ALPHA));
        assert_ok!(apply(remark()));
        assert!(fee_sale().is_none());
        assert_eq!(free_alpha(&payer(), netuid()), ALPHA);
    });
}
