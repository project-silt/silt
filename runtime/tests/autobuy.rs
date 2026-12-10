//! Silt v2 staker auto-buy in the real runtime (Dec 19 test bar item 5): staking payouts
//! diverted by a plan, bought on the real order book as a taker under the TWAP cap, and
//! credited, against a thick and a thin book.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects, unused_imports, dead_code)]

use frame_support::genesis_builder_helper::build_state;
use frame_support::traits::{Contains, fungible::Inspect};
use node_subtensor_runtime::{
    Balances, Executive, Header, Runtime, RuntimeCall, RuntimeGenesisConfig, RuntimeOrigin, Seats,
    Session, Staking, System, npos,
};
use pallet_staking::{ActiveEra, CurrentEra, RewardDestination, UnappliedSlashes};
use sp_core::{H256, Pair, sr25519};
use sp_runtime::traits::{Dispatchable, Header as _};
use sp_silt_consensus::SiltPreDigest;
use subtensor_runtime_common::{AccountId, TaoBalance, time::SLOT_DURATION};

const S0: u64 = 600_000_000;
const SILT: u64 = 1_000_000_000;
/// Short sessions for tests: 10 slots, so an era is 60 blocks.
const EPOCH: u64 = 10;

fn account(seed: &str) -> AccountId {
    AccountId::from(sr25519::Pair::from_string(seed, None).unwrap().public())
}

fn alice() -> AccountId {
    account("//Alice")
}

fn bob() -> AccountId {
    account("//Bob")
}

fn merge(base: &mut serde_json::Value, patch: serde_json::Value) {
    match (base, patch) {
        (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
            for (k, v) in p {
                merge(b.entry(k).or_insert(serde_json::Value::Null), v);
            }
        }
        (b, p) => *b = p,
    }
}

fn ext() -> sp_io::TestExternalities {
    let mut ext = sp_io::TestExternalities::new_empty();
    let mut full = serde_json::to_value(RuntimeGenesisConfig::default()).unwrap();
    let patch: serde_json::Value =
        serde_json::from_slice(&node_subtensor_runtime::generate_genesis_json()).unwrap();
    merge(&mut full, patch);
    merge(&mut full, serde_json::json!({ "seats": { "epochLength": EPOCH } }));
    ext.execute_with(|| {
        build_state::<RuntimeGenesisConfig>(serde_json::to_vec(&full).unwrap()).expect("genesis builds");
    });
    ext
}

/// Produce block `n` (slot `S0 + n`, led by Alice's seat 0) through `Executive`.
fn produce(n: u32) {
    let parent = if n == 1 { H256::repeat_byte(0x11) } else { System::parent_hash() };
    let slot = S0 + u64::from(n);
    let digest = sp_runtime::Digest { logs: vec![SiltPreDigest { slot, seat: 0, key_gen: 0 }.to_digest_item()] };
    Executive::initialize_block(&Header::new(n, Default::default(), Default::default(), parent, digest));
    RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: slot * SLOT_DURATION })
        .dispatch(RuntimeOrigin::none())
        .unwrap();
    Executive::finalize_block();
}

fn run_to(n: u32) {
    let from = System::block_number() + 1;
    for b in from..=n {
        produce(b);
    }
}

/// Run until era `era` is active.
fn run_to_era(era: u32) {
    while ActiveEra::<Runtime>::get().map(|e| e.index).unwrap_or(0) < era {
        run_to(System::block_number() + 1);
        assert!(System::block_number() < 100_000, "era {era} never started");
    }
}

fn signed(who: &AccountId, call: RuntimeCall) -> sp_runtime::DispatchResultWithInfo<frame_support::dispatch::PostDispatchInfo> {
    call.dispatch(RuntimeOrigin::signed(who.clone()))
}

fn free(who: &AccountId) -> u64 {
    u64::from(Balances::balance(who))
}

fn staking(call: pallet_staking::Call<Runtime>) -> RuntimeCall {
    RuntimeCall::Staking(call)
}


use frame_support::traits::Hooks;
use node_subtensor_runtime::{AutoBuy, OrderBook, SubtensorModule};
use pallet_silt_orderbook::OnLimit;
use silt_market_interface::{Price, Side};
use subtensor_runtime_common::{AlphaBalance, NetUid};

fn sn() -> NetUid {
    NetUid::from(1u16)
}

fn alpha_of(who: &AccountId, hotkey: &AccountId) -> u64 {
    u64::from(SubtensorModule::get_free_alpha(who, sn()))
        + u64::from(SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(hotkey, who, sn()))
}

fn place(who: &AccountId, side: Side, amount: u64, price: Price) {
    assert!(signed(who, RuntimeCall::OrderBook(pallet_silt_orderbook::Call::place_offer {
        netuid: sn(),
        side,
        amount,
        price,
        stake_to: None,
        from_hotkey: None,
        on_limit: OnLimit::Rest,
    })).is_ok());
}

/// A subnet with a TWAP of 1 SILT per alpha, and `asks` resting (alpha, price).
fn market(asks: &[(u64, Price)]) {
    SubtensorModule::init_new_network(sn(), 360);
    pallet_subtensor::SubtokenEnabled::<Runtime>::insert(sn(), true);
    let seller = account("//Seller");
    let taker = account("//Taker");
    for who in [&seller, &taker] {
        let credit = SubtensorModule::mint_tao(TaoBalance::from(1_000 * SILT));
        let _ = SubtensorModule::spend_tao(who, credit, TaoBalance::from(1_000 * SILT));
    }
    SubtensorModule::increase_free_alpha(&seller, sn(), AlphaBalance::from(200_000 * SILT));
    // One trade at 1 sets the price; the TWAP counts it from the next block.
    place(&seller, Side::Sell, SILT, Price { n: 1, d: 1 });
    place(&taker, Side::Buy, SILT, Price { n: 1, d: 1 });
    for (amount, price) in asks {
        place(&seller, Side::Sell, *amount, *price);
    }
}

/// Alice (the validator) plans `percent` of her rewards for subnet 1, stakes bought alpha
/// to her own hotkey by default, and is paid for era 2. Returns (diverted SILT, hotkey).
fn divert_alice_rewards(percent: u8) -> (u64, AccountId) {
    let hotkey = account("//AliceHot");
    let _ = SubtensorModule::create_account_if_non_existent(&alice(), &hotkey);
    pallet_subtensor::AutoStakeDestination::<Runtime>::insert(alice(), sn(), hotkey.clone());
    assert!(signed(&alice(), RuntimeCall::AutoBuy(pallet_silt_autobuy::Call::set_plan {
        plan: vec![(sn(), sp_runtime::Percent::from_percent(percent))],
    })).is_ok());
    run_to_era(3);
    let pot = AutoBuy::pot();
    let before = free(&pot);
    assert!(signed(&bob(), staking(pallet_staking::Call::payout_stakers { validator_stash: alice(), era: 2 })).is_ok());
    let diverted = free(&pot) - before;
    assert!(diverted > 0, "nothing diverted");
    assert_eq!(pallet_silt_autobuy::PendingTotal::<Runtime>::get(sn(), 0), diverted);
    (diverted, hotkey)
}

/// Run only the auto-buy hook through one round period and its buying window.
fn run_auto_buy() -> u32 {
    let start = System::block_number();
    let end = start + <Runtime as pallet_silt_autobuy::Config>::RoundPeriod::get()
        + <Runtime as pallet_silt_autobuy::Config>::BuyWindow::get()
        + 10;
    let mut slices = 0u32;
    for b in start + 1..=end {
        System::set_block_number(b);
        System::reset_events();
        AutoBuy::on_initialize(b);
        slices += System::events()
            .iter()
            .filter(|e| matches!(e.event, node_subtensor_runtime::RuntimeEvent::AutoBuy(pallet_silt_autobuy::Event::Bought { .. })))
            .count() as u32;
    }
    slices
}

#[test]
fn auto_buy_against_a_thick_book() {
    ext().execute_with(|| {
        run_to(1);
        market(&[(50_000 * SILT, Price { n: 1, d: 1 }), (50_000 * SILT, Price { n: 2, d: 1 })]);
        let (diverted, hotkey) = divert_alice_rewards(50);
        let slices = run_auto_buy();
        assert!(slices > 100, "spread over many blocks: {slices} slices");
        let bought = alpha_of(&alice(), &hotkey);
        // Price 1: one alpha rao per SILT rao. Each slice holds the order book's 0.01 SILT
        // offer deposit from the pot, so the round's last ~0.01 SILT carries over.
        let carried = pallet_silt_autobuy::Pending::<Runtime>::get((sn(), 1u8, alice()));
        assert_eq!(bought + carried, diverted, "bought {bought}, carried {carried}");
        assert!(carried <= u64::from(node_subtensor_runtime::OrderBookOfferDeposit::get()) + diverted / 7_000);
        // Staked by default to Alice's auto-stake hotkey.
        assert_eq!(u64::from(SubtensorModule::get_free_alpha(&alice(), sn())), 0);
        // The asks above the cap (TWAP x 1.05) were never touched; nothing rests for the pot.
        assert!(OrderBook::offers_of(&AutoBuy::pot()).is_empty());
        assert!(pallet_silt_autobuy::Rounds::<Runtime>::get(sn()).is_none());
    });
}

#[test]
fn auto_buy_against_a_thin_book_carries_the_rest() {
    ext().execute_with(|| {
        run_to(1);
        // Only 2 alpha under the cap; the rest is far above it.
        market(&[(2 * SILT, Price { n: 1, d: 1 }), (50_000 * SILT, Price { n: 3, d: 2 })]);
        let (diverted, hotkey) = divert_alice_rewards(100);
        assert!(diverted > 2 * SILT, "the test needs more SILT than the thin side holds");
        run_auto_buy();
        let bought = alpha_of(&alice(), &hotkey);
        assert!(bought <= 2 * SILT && bought >= 2 * SILT - 10, "bought {bought}");
        // The unspent SILT is pending for Alice's next round.
        let carried = pallet_silt_autobuy::Pending::<Runtime>::get((sn(), 1u8, alice()));
        assert!(carried + bought >= diverted - 10 && carried + bought <= diverted, "carried {carried} bought {bought} diverted {diverted}");
        assert!(OrderBook::offers_of(&AutoBuy::pot()).is_empty());
    });
}
