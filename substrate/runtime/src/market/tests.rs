use super::*;
use crate::subnets::{Admission, Assignment, Output, Policy, Rules, Split, SubnetCall, GRAIN_UNIT};
use crate::{Free, Runtime};

mod capacity;
mod signed;

const OWNER: Account = [250; 32];
const WORKER: Account = [1; 32];
const BIDDER: Account = [2; 32];
const SELLER: Account = [3; 32];
const OTHER: Account = [4; 32];

// Real registrations and accepted tasks seed each fixture's supply.
pub(super) fn earned_asset(name: &[u8], lot_size: u64, worker: Account) -> AssetId {
    let id = AssetId::try_from(name.to_vec()).unwrap();
    add_balance(&OWNER, 3 * GRAIN_UNIT).unwrap();
    let rules = Rules {
        policy: Policy::Dot,
        admission: Admission::Open,
        split: Split {
            miner: 10_000,
            reviewers: 0,
            owner: 0,
        },
    };
    subnets::dispatch(
        &OWNER,
        &[9; 32],
        1,
        &SubnetCall::Register {
            id: id.clone(),
            rules,
            fixed: true,
            lot_size,
            max_burn: 3 * GRAIN_UNIT,
            bootstrap_miner: None,
        },
    )
    .unwrap();
    let coordinate: BoundedVec<i32, ConstU32<64>> = vec![2].try_into().unwrap();
    subnets::dispatch(
        &OWNER,
        &[9; 32],
        2,
        &SubnetCall::Open {
            id: id.clone(),
            version: 1,
            worker,
            deadline: 10,
            bounty: 0,
            fee_per_vote: 0,
            assignment: Assignment::Dot {
                left: coordinate.clone(),
                right: coordinate,
            },
        },
    )
    .unwrap();
    subnets::dispatch(
        &worker,
        &[9; 32],
        3,
        &SubnetCall::Submit {
            id: id.clone(),
            task: 1,
            output: Output::Integer(4),
        },
    )
    .unwrap();
    id
}

fn place_order(who: &Account, id: &AssetId, side: Side, quantity: u64, price: u64) -> Result<()> {
    dispatch(
        who,
        4,
        &MarketCall::Place {
            asset: id.clone(),
            side,
            quantity,
            price,
        },
    )
}

fn cancel_order(who: &Account, id: &AssetId, order: u64) -> Result<()> {
    dispatch(
        who,
        4,
        &MarketCall::Cancel {
            asset: id.clone(),
            id: order,
        },
    )
}

fn audit_markets(assets: &[&AssetId]) {
    audit_native_escrow().unwrap();
    for &id in assets {
        subnets::audit(id, token_escrow(id)).unwrap();
    }
}

#[test]
fn three_makers_match_by_price_time_and_return_taker_price_improvement() {
    sp_io::TestExternalities::default().execute_with(|| {
        let vec = earned_asset(b"VEC", 10, WORKER);
        subnets::dispatch(
            &WORKER,
            &[9; 32],
            4,
            &SubnetCall::Transfer {
                id: vec.clone(),
                to: SELLER,
                amount: 30,
            },
        )
        .unwrap();
        place_order(&WORKER, &vec, Side::Sell, 40, 5).unwrap();
        place_order(&SELLER, &vec, Side::Sell, 20, 5).unwrap();
        place_order(&SELLER, &vec, Side::Sell, 10, 4).unwrap();
        add_balance(&BIDDER, 100).unwrap();
        place_order(&BIDDER, &vec, Side::Buy, 60, 9).unwrap();
        assert_eq!(Free::<Runtime>::get(BIDDER), 100 - 4 - 5 * 5);
        assert_eq!(Free::<Runtime>::get(WORKER), 20);
        assert_eq!(Free::<Runtime>::get(SELLER), 9);
        assert_eq!(subnets::balance(&vec, &BIDDER), 60);
        let last = &book(&vec).unwrap().asks[0];
        assert_eq!((last.id, last.remaining, last.owner), (2, 10, SELLER));
        assert!(cancel_order(&WORKER, &vec, 2).is_err());
        assert_eq!(token_escrow(&vec), 10);
        cancel_order(&SELLER, &vec, 2).unwrap();
        assert_eq!(subnets::balance(&vec, &SELLER), 10);
        assert!(place_order(&BIDDER, &vec, Side::Buy, 11, 1).is_err());
        assert!(place_order(&BIDDER, &vec, Side::Buy, 10, 0).is_err());
        audit_markets(&[&vec]);
    })
}

#[test]
fn self_cross_releases_the_resting_order_and_a_better_bid_preserves_all_resting_bids() {
    sp_io::TestExternalities::default().execute_with(|| {
        let vec = earned_asset(b"VEC", 1, WORKER);
        let capacity = u64::from(MAX_RESTING_ORDERS);
        add_balance(&WORKER, capacity + 44).unwrap();
        let tokens = subnets::balance(&vec, &WORKER);
        place_order(&WORKER, &vec, Side::Sell, 2, 1).unwrap();
        for _ in 0..capacity {
            place_order(&WORKER, &vec, Side::Buy, 1, 1).unwrap();
        }
        assert!(book(&vec).unwrap().asks.is_empty());
        assert_eq!(subnets::balance(&vec, &WORKER), tokens);
        assert_eq!(native_escrow(), capacity);
        place_order(&WORKER, &vec, Side::Buy, 1, 2).unwrap();
        let best = page(&vec, Side::Buy, None, 2).unwrap();
        assert_eq!(best.total, capacity + 1);
        assert_eq!((best.orders[0].price, best.orders[0].id), (2, capacity + 2));
        assert_eq!((best.orders[1].price, best.orders[1].id), (1, 2));
        assert!(book(&vec).is_err());
        let snapshot = crate::economy::snapshot().unwrap().subnets.remove(0);
        assert_eq!(snapshot.book.bids.len(), capacity as usize);
        let depth = snapshot.partial_book.unwrap();
        assert_eq!((depth.total_bids, depth.total_asks), (capacity+1, 0));
        cancel_order(&WORKER, &vec, 2).unwrap();
        assert_eq!((native_escrow(), Free::<Runtime>::get(WORKER)), (capacity + 1, 43));
        assert_eq!(book(&vec).unwrap().bids.len(), capacity as usize);
        audit_markets(&[&vec]);
    })
}

#[test]
fn fractional_fee_uses_funded_depth_and_enforces_every_signed_limit() {
    sp_io::TestExternalities::default().execute_with(|| {
        let vec = earned_asset(b"VEC", 1000, WORKER);
        let fee = 1_000_000;
        assert_eq!(Free::<Runtime>::get(WORKER), 0);
        assert!(quote_book_fee(&WORKER, &vec, 1, fee).is_err());
        add_balance(&BIDDER, fee).unwrap();
        place_order(&BIDDER, &vec, Side::Buy, 500_000, 2_000).unwrap();
        let quote = quote_book_fee(&WORKER, &vec, 1, fee).unwrap();
        assert_eq!((quote.tokens_sold, quote.native_change), (500_000, 0));
        assert!(quote_book_fee(&BIDDER, &vec, 1, fee).is_err());
        let limits = BookFee {
            asset: vec.clone(),
            min_price: 2_000,
            max_tokens: 500_000,
            max_change: Some(0),
            valid_until: 4,
        };
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(charge_book_fee(&WORKER, 5, &limits, fee).is_err());
        assert!(charge_book_fee(
            &WORKER,
            4,
            &BookFee {
                min_price: 2_001,
                ..limits.clone()
            },
            fee
        )
        .is_err());
        assert!(charge_book_fee(
            &WORKER,
            4,
            &BookFee {
                max_tokens: 499_999,
                ..limits.clone()
            },
            fee
        )
        .is_err());
        assert!(charge_book_fee(&OTHER, 4, &limits, fee).is_err());
        assert_eq!(before, sp_io::storage::root(sp_runtime::StateVersion::V1));
        assert_eq!(charge_book_fee(&WORKER, 4, &limits, fee).unwrap(), quote);
        assert_eq!(subnets::balance(&vec, &BIDDER), 500_000);
        assert_eq!(native_escrow(), 0);
        assert!(charge_book_fee(&WORKER, 4, &limits, fee).is_err());
        assert_eq!(Free::<Runtime>::get(WORKER), 0);
        audit_markets(&[&vec]);
    })
}

#[test]
fn integer_fee_change_is_strictly_less_than_the_marginal_lot_price() {
    sp_io::TestExternalities::default().execute_with(|| {
        let vec = earned_asset(b"VEC", 100, WORKER);
        add_balance(&BIDDER, 7).unwrap();
        add_balance(&OTHER, 30).unwrap();
        place_order(&BIDDER, &vec, Side::Buy, 100, 7).unwrap();
        place_order(&OTHER, &vec, Side::Buy, 500, 6).unwrap();
        let limits = BookFee {
            asset: vec.clone(),
            min_price: 6,
            max_tokens: 200,
            max_change: Some(0),
            valid_until: 4,
        };
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(charge_book_fee(&WORKER, 4, &limits, 9).is_err());
        assert_eq!(before, sp_io::storage::root(sp_runtime::StateVersion::V1));
        let q = charge_book_fee(
            &WORKER,
            4,
            &BookFee {
                max_change: Some(4),
                ..limits
            },
            9,
        )
        .unwrap();
        assert_eq!(
            (q.tokens_sold, q.native_proceeds, q.native_change),
            (200, 13, 4)
        );
        assert_eq!(
            q.fills.iter().map(|f| f.maker_id).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(Free::<Runtime>::get(WORKER), 4);
        assert_eq!(native_escrow(), 24);
        audit_markets(&[&vec]);
    })
}

#[test]
fn atomic_two_book_transfer_delivers_exact_output_and_returns_both_kinds_of_change() {
    sp_io::TestExternalities::default().execute_with(|| {
        let vec = earned_asset(b"VEC", 100, WORKER);
        let edit = earned_asset(b"EDIT", 10, SELLER);
        add_balance(&BIDDER, 40).unwrap();
        place_order(&BIDDER, &vec, Side::Buy, 200, 20).unwrap();
        place_order(&SELLER, &edit, Side::Sell, 20, 3).unwrap();
        let payment = |max_input, valid_until| MarketCall::PathPay {
            sell: vec.clone(),
            buy: edit.clone(),
            recipient: OTHER,
            max_input,
            min_output: 25,
            valid_until,
        };
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(dispatch(&WORKER, 4, &payment(100, 4)).is_err()); // Incomplete output depth.
        assert_eq!(before, sp_io::storage::root(sp_runtime::StateVersion::V1));
        place_order(&SELLER, &edit, Side::Sell, 20, 5).unwrap();
        let quote = quote_path(&WORKER, &vec, &edit, 25).unwrap();
        assert_eq!(
            (
                quote.input,
                quote.output,
                quote.output_change,
                quote.native_change
            ),
            (100, 25, 5, 9)
        );
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(dispatch(&WORKER, 4, &payment(99, 4)).is_err()); // Both books must roll back.
        assert!(dispatch(&WORKER, 5, &payment(100, 4)).is_err());
        assert_eq!(before, sp_io::storage::root(sp_runtime::StateVersion::V1));
        dispatch(&WORKER, 4, &payment(100, 4)).unwrap();
        assert_eq!(subnets::balance(&vec, &BIDDER), 100);
        assert_eq!(subnets::balance(&edit, &OTHER), 25);
        assert_eq!(subnets::balance(&edit, &WORKER), 5);
        assert_eq!(Free::<Runtime>::get(WORKER), 9);
        assert_eq!(Free::<Runtime>::get(SELLER), 11);
        assert_eq!((native_escrow(), token_escrow(&edit)), (20, 10));
        audit_markets(&[&vec, &edit]);
    })
}

#[test]
fn successful_fee_and_payment_match_reference_vectors() {
    let mut lines = include_str!("../../../../test/fixtures/market-payments.csv").lines();
    let columns: Vec<_> = lines.next().unwrap().split(',').skip(1).collect();
    for row in lines {
        let values: alloc::collections::BTreeMap<&str, u64> = columns
            .iter()
            .copied()
            .zip(row.split(',').skip(1).map(|x| x.parse().unwrap()))
            .collect();
        sp_io::TestExternalities::default().execute_with(|| {
            let id = earned_asset(b"VEC", values["input_lot"], WORKER);
            let edit = earned_asset(b"EDIT", values["output_lot"], SELLER);
            let initial = subnets::balance(&id, &WORKER);
            add_balance(
                &BIDDER,
                values["fee_lots"] * values["fee_price"] + 4 * values["bid_price"],
            )
            .unwrap();
            place_order(
                &BIDDER,
                &id,
                Side::Buy,
                values["fee_lots"] * values["input_lot"],
                values["fee_price"],
            )
            .unwrap();
            place_order(
                &BIDDER,
                &id,
                Side::Buy,
                4 * values["input_lot"],
                values["bid_price"],
            )
            .unwrap();
            place_order(
                &SELLER,
                &edit,
                Side::Sell,
                values["first_lots"] * values["output_lot"],
                values["first_price"],
            )
            .unwrap();
            place_order(
                &SELLER,
                &edit,
                Side::Sell,
                values["next_lots"] * values["output_lot"],
                values["next_price"],
            )
            .unwrap();
            let fee = BookFee {
                asset: id.clone(),
                min_price: 1,
                max_tokens: values["fee_input"],
                max_change: Some(values["fee_change"]),
                valid_until: 4,
            };
            // These shared wire vectors specify the historical one-million-grain invoice.
            let invoice_fee = values["fee_lots"] * values["fee_price"] - values["fee_change"];
            let charge = charge_book_fee(&WORKER, 4, &fee, invoice_fee).unwrap();
            assert_eq!(
                (charge.tokens_sold, charge.native_change),
                (values["fee_input"], values["fee_change"])
            );
            dispatch(
                &WORKER,
                4,
                &MarketCall::PathPay {
                    sell: id.clone(),
                    buy: edit.clone(),
                    recipient: OTHER,
                    max_input: values["path_input"],
                    min_output: values["invoice"],
                    valid_until: 4,
                },
            )
            .unwrap();
            assert_eq!(
                Free::<Runtime>::get(WORKER),
                values["fee_change"] + values["path_change"]
            );
            assert_eq!(
                subnets::balance(&id, &BIDDER),
                values["fee_input"] + values["path_input"]
            );
            assert_eq!(
                subnets::balance(&id, &WORKER),
                initial - values["fee_input"] - values["path_input"]
            );
            assert_eq!(subnets::balance(&edit, &WORKER), values["output_change"]);
            assert_eq!(subnets::balance(&edit, &OTHER), values["invoice"]);
            audit_markets(&[&id, &edit]);
        })
    }
}

#[test]
fn passive_replacement_and_immediate_orders_preserve_price_time_and_custody() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset(b"OFF", 1, SELLER);
        add_balance(&BIDDER, 120).unwrap();
        place_order(&BIDDER, &asset, Side::Buy, 10, 3).unwrap();
        dispatch(
            &SELLER,
            5,
            &MarketCall::PassiveSell {
                asset: asset.clone(),
                quantity: 10,
                price: 3,
            },
        )
        .unwrap();
        let resting = book(&asset).unwrap();
        assert_eq!((resting.bids.len(), resting.asks.len()), (1, 1));
        audit_markets(&[&asset]);
        let ask = resting.asks[0].id;
        assert!(dispatch(
            &SELLER,
            6,
            &MarketCall::Replace {
                asset: asset.clone(),
                id: ask,
                side: Side::Sell,
                quantity: u64::MAX,
                price: 3
            }
        )
        .is_err());
        assert_eq!(book(&asset).unwrap(), resting);
        dispatch(
            &SELLER,
            6,
            &MarketCall::Replace {
                asset: asset.clone(),
                id: ask,
                side: Side::Sell,
                quantity: 9,
                price: 4,
            },
        )
        .unwrap();
        assert!(book(&asset).unwrap().asks[0].id > ask);
        let before = book(&asset).unwrap();
        let ioc = |min_fill| MarketCall::Immediate {
            asset: asset.clone(),
            side: Side::Buy,
            quantity: 12,
            price: 5,
            min_fill,
        };
        assert!(dispatch(&BIDDER, 7, &ioc(10)).is_err());
        assert_eq!(book(&asset).unwrap(), before);
        dispatch(&BIDDER, 7, &ioc(9)).unwrap();
        assert_eq!(subnets::balance(&asset, &BIDDER), 9);
        assert_eq!(Free::<Runtime>::get(BIDDER), 120 - 30 - 36);
        let end = book(&asset).unwrap();
        assert!(end.asks.is_empty());
        assert_eq!(end.bids, before.bids);
        audit_markets(&[&asset]);
    });
}

#[test]
fn passive_buy_skips_equal_ask_and_immediate_order_can_expire_unfilled() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset(b"PB", 2, SELLER);
        add_balance(&BIDDER, 100).unwrap();
        place_order(&SELLER, &asset, Side::Sell, 4, 2).unwrap();
        place_order(&SELLER, &asset, Side::Sell, 6, 3).unwrap();
        dispatch(
            &BIDDER,
            7,
            &MarketCall::PassiveBuy {
                asset: asset.clone(),
                quantity: 8,
                price: 3,
            },
        )
        .unwrap();
        let before = book(&asset).unwrap();
        assert_eq!((before.asks[0].remaining, before.bids[0].remaining), (6, 4));
        assert_eq!(subnets::balance(&asset, &BIDDER), 4);
        assert_eq!(Free::<Runtime>::get(BIDDER), 90);
        assert_eq!(Free::<Runtime>::get(SELLER), 4);
        let unfilled = MarketCall::Immediate {
            asset: asset.clone(),
            side: Side::Buy,
            quantity: 4,
            price: 1,
            min_fill: 0,
        };
        dispatch(&BIDDER, 8, &unfilled).unwrap();
        assert_eq!(book(&asset).unwrap(), before);
        assert_eq!(Free::<Runtime>::get(BIDDER), 90);
        audit_markets(&[&asset]);
    });
}

#[test]
fn exact_send_funds_both_legs_returns_only_lot_dust_and_rolls_back_bounds() {
    sp_io::TestExternalities::default().execute_with(|| {
        let src = earned_asset(b"SRC", 2, WORKER);
        let dst = earned_asset(b"DST", 10, SELLER);
        add_balance(&BIDDER, 100).unwrap();
        place_order(&BIDDER, &src, Side::Buy, 20, 7).unwrap();
        place_order(&SELLER, &dst, Side::Sell, 20, 6).unwrap();
        place_order(&SELLER, &dst, Side::Sell, 30, 8).unwrap();
        let route = |min_output| MarketCall::PathSend {
            sell: src.clone(),
            buy: dst.clone(),
            recipient: OTHER,
            input: 8,
            min_output,
            valid_until: 10,
        };
        let before = book(&src).unwrap();
        let q = quote_send(&WORKER, &src, &dst, 8).unwrap();
        assert_eq!((q.input, q.output, q.native_change), (8, 40, 0));
        assert!(dispatch(&WORKER, 11, &route(1)).is_err());
        assert!(dispatch(&WORKER, 8, &route(41)).is_err());
        assert_eq!(book(&src).unwrap(), before);
        dispatch(&WORKER, 8, &route(40)).unwrap();
        assert_eq!(subnets::balance(&dst, &OTHER), 40);
        // The remaining six SILT grains cannot purchase the next lot.
        place_order(&SELLER, &dst, Side::Sell, 20, 11).unwrap();
        assert_eq!(quote_send(&WORKER, &src, &dst, 4).unwrap().native_change, 6);
        assert!(quote_send(&WORKER, &src, &dst, 9).is_err());
        audit_markets(&[&src, &dst]);
    });
}
