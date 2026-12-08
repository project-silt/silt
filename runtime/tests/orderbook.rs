//! Silt phase 2: the order book wired into the runtime, trading against pallet-subtensor's
//! real alpha ledger and pallet-balances holds.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects
)]

use frame_support::{
    assert_noop, assert_ok, dispatch::GetDispatchInfo, traits::fungible::InspectHold,
};
use node_subtensor_runtime::{
    Balances, BuildStorage, OrderBook, OrderBookMaxCrossingsPerCall, OrderBookOfferDeposit,
    Runtime, RuntimeCall, RuntimeGenesisConfig, RuntimeHoldReason, RuntimeOrigin, SubtensorModule,
    System,
};
use pallet_silt_orderbook::{HoldReason, OnLimit, WeightInfo};
use silt_market_interface::{AlphaPriceOracle, Price, Side};
use sp_runtime::traits::Dispatchable;
use subtensor_runtime_common::{AccountId, AlphaBalance, NetUid, TaoBalance, Token};

const ALPHA: u64 = 1_000_000_000;

fn netuid() -> NetUid {
    NetUid::from(1)
}

fn account(seed: u8) -> AccountId {
    AccountId::from([seed; 32])
}

fn new_test_ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig::default()
        .build_storage()
        .unwrap()
        .into();
    ext.execute_with(|| {
        frame_system::Pallet::<Runtime>::set_block_number(1);
        SubtensorModule::init_new_network(netuid(), 360);
        pallet_subtensor::SubtokenEnabled::<Runtime>::insert(netuid(), true);
    });
    ext
}

fn fund(who: &AccountId, rao: u64) {
    let credit = SubtensorModule::mint_tao(TaoBalance::from(rao));
    let _ = SubtensorModule::spend_tao(who, credit, TaoBalance::from(rao));
}

fn escrow(who: &AccountId) -> u64 {
    Balances::balance_on_hold(&RuntimeHoldReason::OrderBook(HoldReason::OfferEscrow), who).to_u64()
}

fn deposit(who: &AccountId) -> u64 {
    Balances::balance_on_hold(&RuntimeHoldReason::OrderBook(HoldReason::OfferDeposit), who).to_u64()
}

fn place_call(
    side: Side,
    amount: u64,
    price: Price,
    stake_to: Option<AccountId>,
    from_hotkey: Option<AccountId>,
    on_limit: OnLimit,
) -> RuntimeCall {
    RuntimeCall::OrderBook(pallet_silt_orderbook::Call::place_offer {
        netuid: netuid(),
        side,
        amount,
        price,
        stake_to,
        from_hotkey,
        on_limit,
    })
}

#[test]
fn trade_settles_through_subtensor_and_balances() {
    new_test_ext().execute_with(|| {
        let seller = account(1);
        let buyer = account(2);
        let hotkey = account(3);
        fund(&seller, ALPHA);
        fund(&buyer, 20 * ALPHA);
        SubtensorModule::increase_free_alpha(&seller, netuid(), AlphaBalance::from(10 * ALPHA));
        let _ = SubtensorModule::create_account_if_non_existent(&buyer, &hotkey);
        let issuance = Balances::total_issuance();
        let alpha_out = pallet_subtensor::SubnetAlphaOut::<Runtime>::get(netuid());

        // 5 alpha offered at 2 SILT per alpha.
        assert_ok!(
            place_call(
                Side::Sell,
                5 * ALPHA,
                Price { n: 2, d: 1 },
                None,
                None,
                OnLimit::Rest
            )
            .dispatch(RuntimeOrigin::signed(seller.clone()))
        );
        assert_eq!(
            SubtensorModule::get_free_alpha(&seller, netuid()).to_u64(),
            5 * ALPHA
        );
        assert_eq!(deposit(&seller), OrderBookOfferDeposit::get().to_u64());

        // The buyer takes it all and stakes it to its hotkey (staked by default).
        assert_ok!(
            place_call(
                Side::Buy,
                10 * ALPHA,
                Price { n: 3, d: 1 },
                Some(hotkey.clone()),
                None,
                OnLimit::Rest
            )
            .dispatch(RuntimeOrigin::signed(buyer.clone()))
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &buyer, netuid())
                .to_u64(),
            5 * ALPHA
        );
        assert_eq!(Balances::free_balance(&seller).to_u64(), ALPHA + 10 * ALPHA);
        assert_eq!(Balances::free_balance(&buyer).to_u64(), 10 * ALPHA);
        for who in [&seller, &buyer] {
            assert_eq!(escrow(who), 0);
            assert_eq!(deposit(who), 0);
        }
        // Nothing minted or burned.
        assert_eq!(Balances::total_issuance(), issuance);
        assert_eq!(
            pallet_subtensor::SubnetAlphaOut::<Runtime>::get(netuid()),
            alpha_out
        );

        // pallet-subtensor prices alpha through the order book's TWAP: a trade counts
        // from the next block on.
        assert_eq!(
            <Runtime as pallet_subtensor::Config>::PriceOracle::last_trade_price(netuid()),
            Some(Price { n: 2, d: 1 })
        );
        assert_eq!(
            SubtensorModule::alpha_value_in_tao(netuid(), AlphaBalance::from(ALPHA)),
            0
        );
        System::set_block_number(System::block_number() + 1);
        assert_eq!(
            SubtensorModule::alpha_value_in_tao(netuid(), AlphaBalance::from(ALPHA)),
            2 * ALPHA
        );
        assert_eq!(
            OrderBook::alpha_price(netuid()),
            substrate_fixed::types::U64F64::from_num(2)
        );
    });
}

#[test]
fn crossing_limit_keeps_fills_and_refunds_unused_weight() {
    new_test_ext().execute_with(|| {
        let max = OrderBookMaxCrossingsPerCall::get();
        for i in 0..=max {
            let maker = account(10 + u8::try_from(i).unwrap());
            fund(&maker, ALPHA);
            SubtensorModule::increase_free_alpha(&maker, netuid(), AlphaBalance::from(ALPHA));
            assert_ok!(
                place_call(
                    Side::Sell,
                    ALPHA,
                    Price { n: 1, d: 1 },
                    None,
                    None,
                    OnLimit::Rest
                )
                .dispatch(RuntimeOrigin::signed(maker))
            );
        }
        let taker = account(1);
        fund(&taker, 100 * ALPHA);
        let call = place_call(
            Side::Buy,
            50 * ALPHA,
            Price { n: 2, d: 1 },
            None,
            None,
            OnLimit::Rest,
        );
        let declared = call.get_dispatch_info().call_weight;
        let post = call
            .dispatch(RuntimeOrigin::signed(taker.clone()))
            .expect("a partial fill is not an error");
        let used = pallet_silt_orderbook::weights::SubstrateWeight::<Runtime>::place_offer(max);
        // Declared: the worst case (all crossings) plus the runtime's dispatch-extension
        // weight, which the runtime adds to every call. The pallet reports what it used.
        assert!(declared.all_gte(used));
        assert_eq!(post.actual_weight, Some(used));

        // The fills stand; the remainder still crossed the last maker, so it was refunded.
        assert_eq!(
            SubtensorModule::get_free_alpha(&taker, netuid()).to_u64(),
            u64::from(max) * ALPHA
        );
        assert_eq!(escrow(&taker), 0);
        assert_eq!(deposit(&taker), 0);
        assert_eq!(
            Balances::free_balance(&taker).to_u64(),
            100 * ALPHA - u64::from(max) * ALPHA
        );
        assert_eq!(
            OrderBook::best_offer(netuid(), Side::Sell).map(|o| o.amount),
            Some(ALPHA)
        );

        // A small order uses (and pays for) far less than the declared worst case.
        let small = place_call(
            Side::Buy,
            ALPHA / 2,
            Price { n: 1, d: 1 },
            None,
            None,
            OnLimit::Rest,
        )
        .dispatch(RuntimeOrigin::signed(taker))
        .unwrap();
        let one = pallet_silt_orderbook::weights::SubstrateWeight::<Runtime>::place_offer(1);
        assert_eq!(small.actual_weight, Some(one));
        assert!(one.all_lt(used));
    });
}

#[test]
fn sell_from_hotkey_unstakes_through_subtensor() {
    new_test_ext().execute_with(|| {
        let seller = account(1);
        let hotkey = account(2);
        fund(&seller, ALPHA);
        let _ = SubtensorModule::create_account_if_non_existent(&seller, &hotkey);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey,
            &seller,
            netuid(),
            AlphaBalance::from(10 * ALPHA),
        );
        assert_ok!(
            place_call(
                Side::Sell,
                4 * ALPHA,
                Price { n: 1, d: 1 },
                None,
                Some(hotkey.clone()),
                OnLimit::Rest
            )
            .dispatch(RuntimeOrigin::signed(seller.clone()))
        );
        assert_eq!(
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &seller, netuid())
                .to_u64(),
            6 * ALPHA
        );
        assert!(
            SubtensorModule::get_free_alpha(&seller, netuid()).to_u64() == 0,
            "the unstaked alpha is in the offer's escrow"
        );
        let offer = OrderBook::offers_of(&seller).pop().unwrap();
        assert_eq!(offer.amount, 4 * ALPHA);
    });
}

#[test]
fn untradable_subnets_are_rejected() {
    new_test_ext().execute_with(|| {
        let who = account(1);
        fund(&who, 10 * ALPHA);
        pallet_subtensor::SubtokenEnabled::<Runtime>::insert(netuid(), false);
        assert_noop!(
            OrderBook::place_offer(
                RuntimeOrigin::signed(who.clone()),
                netuid(),
                Side::Buy,
                ALPHA,
                Price { n: 1, d: 1 },
                None,
                None,
                OnLimit::Rest,
            ),
            pallet_silt_orderbook::Error::<Runtime>::SubnetNotTradable
        );
        assert_noop!(
            OrderBook::place_offer(
                RuntimeOrigin::signed(who),
                NetUid::ROOT,
                Side::Buy,
                ALPHA,
                Price { n: 1, d: 1 },
                None,
                None,
                OnLimit::Rest,
            ),
            pallet_silt_orderbook::Error::<Runtime>::SubnetNotTradable
        );
    });
}

#[test]
fn runtime_api_views() {
    new_test_ext().execute_with(|| {
        let who = account(1);
        fund(&who, 10 * ALPHA);
        assert_ok!(OrderBook::place_offer(
            RuntimeOrigin::signed(who.clone()),
            netuid(),
            Side::Buy,
            ALPHA,
            Price { n: 1, d: 2 },
            None,
            None,
            OnLimit::Rest,
        ));
        let depth = OrderBook::book_depth(netuid(), 5);
        assert_eq!(depth.bids.len(), 1);
        assert!(depth.asks.is_empty());
        assert_eq!(depth.bids[0].amount, ALPHA);
        assert_eq!(OrderBook::offers_of(&who).len(), 1);
        assert_eq!(OrderBook::last_price(netuid()), None);
    });
}
