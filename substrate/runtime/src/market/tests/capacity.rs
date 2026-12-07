use super::*;
use crate::delegation::{self, DelegationCall};
use crate::reward_buy::{self, RewardBuyCall};

fn orders(asset: &AssetId, owner: &Account, side: Side, count: u64, price: u64) {
    for _ in 0..count {
        place_order(owner, asset, side, 1, price).unwrap();
    }
}

fn unchanged<T>(operation: impl FnOnce() -> Result<T>) {
    let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
    assert!(operation().is_err());
    assert_eq!(before, sp_io::storage::root(sp_runtime::StateVersion::V1));
}

#[test]
fn full_v20_book_reads_in_place_and_keeps_escrow_and_fifo_when_it_grows() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = earned_asset(b"OLD", 1, WORKER);
        type OldSide = BoundedVec<Order, ConstU32<256>>;
        let make = |start: u64, owner: Account, price| -> OldSide {
            (start..start + 256)
                .map(|id| Order {
                    id,
                    owner,
                    price,
                    remaining: 1,
                })
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        };
        let legacy = (512u64, make(1, BIDDER, 1), make(257, WORKER, 2)).encode();
        subnets::debit(&id, &WORKER, 256).unwrap();
        add_balance(&BIDDER, 256).unwrap();
        debit_free(&BIDDER, 256).unwrap();
        NativeEscrow::put(256u64);
        sp_io::storage::set(&Books::hashed_key_for(&id), &legacy);
        assert_eq!(book(&id).unwrap().encode(), legacy);
        add_balance(&OTHER, 5).unwrap();
        place_order(&OTHER, &id, Side::Buy, 1, 1).unwrap();
        place_order(&WORKER, &id, Side::Sell, 1, 2).unwrap();
        let expanded = book(&id).unwrap();
        assert_eq!((expanded.bids.len(), expanded.asks.len()), (257, 257));
        assert_eq!((expanded.bids[256].id, expanded.asks[256].id), (513, 514));
        place_order(&OTHER, &id, Side::Buy, 1, 2).unwrap();
        assert_eq!(book(&id).unwrap().asks[0].id, 258);
        cancel_order(&BIDDER, &id, 256).unwrap();
        assert_eq!((native_escrow(), Free::<Runtime>::get(BIDDER)), (256, 1));
        audit_markets(&[&id]);
    })
}

#[test]
fn crossing_replacement_and_exact_stake_rollback_while_immediate_returns_its_remainder() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = earned_asset(b"DEPTH", 1, WORKER);
        let limit = MAX_MAKERS_PER_LEG as u64;
        add_balance(&BIDDER, 2 * limit + 10).unwrap();
        place_order(&BIDDER, &id, Side::Buy, 1, 1).unwrap();
        orders(&id, &WORKER, Side::Sell, limit + 1, 2);
        delegation::dispatch(
            &OTHER,
            5,
            &DelegationCall::SetCommission {
                asset: id.clone(),
                take: 0,
            },
        )
        .unwrap();
        unchanged(|| {
            dispatch(
                &BIDDER,
                5,
                &MarketCall::Replace {
                    asset: id.clone(),
                    id: 1,
                    side: Side::Buy,
                    quantity: limit + 1,
                    price: 2,
                },
            )
        });
        unchanged(|| {
            delegation::dispatch(
                &BIDDER,
                5,
                &DelegationCall::BuyAndStake {
                    asset: id.clone(),
                    validator: OTHER,
                    amount: limit + 1,
                    max_price: 2,
                    max_spend: 2 * (limit + 1),
                },
            )
        });
        let immediate = |minimum| {
            dispatch(
                &BIDDER,
                5,
                &MarketCall::Immediate {
                    asset: id.clone(),
                    side: Side::Buy,
                    quantity: limit + 1,
                    price: 2,
                    min_fill: minimum,
                },
            )
        };
        unchanged(|| immediate(limit + 1));
        immediate(limit).unwrap();
        assert_eq!(subnets::balance(&id, &BIDDER), limit);
        assert_eq!(Free::<Runtime>::get(BIDDER), 9);
        let book = book(&id).unwrap();
        assert_eq!((book.asks[0].id, book.asks.len()), (limit + 2, 1));
        assert_eq!((book.bids[0].id, native_escrow()), (1, 1));
        audit_markets(&[&id]);
    })
}

#[test]
fn own_quotes_can_be_skipped_for_a_purchase_and_self_cancellations_stay_bounded() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = earned_asset(b"OWN", 1, WORKER);
        let limit = MAX_MAKERS_PER_LEG as u64;
        subnets::debit(&id, &WORKER, limit + 1).unwrap();
        subnets::credit(&id, &SELLER, limit + 1).unwrap();
        orders(&id, &WORKER, Side::Sell, limit + 1, 1);
        orders(&id, &SELLER, Side::Sell, limit + 1, 1);
        add_balance(&WORKER, limit + 1).unwrap();
        unchanged(|| place_order(&WORKER, &id, Side::Buy, 1, 1));
        unchanged(|| buy_exact(&WORKER, &id, limit + 1, 1, limit + 1));
        reward_buy::dispatch(
            &WORKER,
            5,
            &RewardBuyCall::Configure {
                asset: id.clone(),
                bps: 10_000,
                max_spend: limit + 1,
                max_price: 1,
            },
        )
        .unwrap();
        reward_buy::credit_staking_reward(&WORKER, limit + 1, 6).unwrap();
        let due = reward_buy::plan(&WORKER).unwrap().next_execution.unwrap();
        reward_buy::on_block(due).unwrap();
        let execution = reward_buy::plan(&WORKER).unwrap().last.unwrap();
        assert_eq!(
            (execution.spent, execution.bought, execution.refunded),
            (limit, limit, 1)
        );
        assert_eq!(reward_buy::native_escrow(), 0);
        assert_eq!(Free::<Runtime>::get(WORKER), limit + 2);
        assert_eq!(Free::<Runtime>::get(SELLER), limit);
        assert_eq!(book(&id).unwrap().asks.len(), limit as usize + 2);
        assert_eq!(buy_exact(&WORKER, &id, 1, 1, 1).unwrap(), 1);
        audit_markets(&[&id]);
    })
}

#[test]
fn fee_and_staked_exit_needing_one_more_bid_preserve_balances_and_principal() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = earned_asset(b"FEE", 1, WORKER);
        let limit = MAX_MAKERS_PER_LEG as u64;
        add_balance(&BIDDER, limit + 1).unwrap();
        orders(&id, &BIDDER, Side::Buy, limit + 1, 1);
        let limits = BookFee {
            asset: id.clone(),
            min_price: 1,
            max_tokens: limit + 1,
            max_change: Some(0),
            valid_until: 5,
        };
        delegation::dispatch(
            &OTHER,
            5,
            &DelegationCall::SetCommission {
                asset: id.clone(),
                take: 0,
            },
        )
        .unwrap();
        delegation::dispatch(
            &WORKER,
            5,
            &DelegationCall::Stake {
                asset: id.clone(),
                validator: OTHER,
                amount: limit + 1,
            },
        )
        .unwrap();
        unchanged(|| {
            delegation::dispatch(
                &WORKER,
                5,
                &DelegationCall::WithdrawAndSell {
                    asset: id.clone(),
                    validator: OTHER,
                    amount: limit + 1,
                    min_price: 1,
                },
            )
        });
        unchanged(|| charge_book_fee(&WORKER, 5, &limits, limit + 1));
        assert_eq!(
            quote_book_fee(&WORKER, &id, 1, limit + 1).unwrap_err(),
            MATCH_LIMIT
        );
        assert_eq!(
            charge_book_fee(&WORKER, 5, &limits, limit)
                .unwrap()
                .fills
                .len(),
            limit as usize
        );
        assert_eq!(native_escrow(), 1);
        assert_eq!(subnets::balance(&id, &BIDDER), limit);
        audit_markets(&[&id]);
    })
}

#[test]
fn two_leg_routes_bound_each_leg_independently_and_settle_256_plus_256() {
    for (source_count, target_count) in [(257, 1), (1, 257), (257, 257)] {
        sp_io::TestExternalities::default().execute_with(|| {
            let sell = earned_asset(b"SRC", 1, WORKER);
            let buy = earned_asset(b"DST", 1, SELLER);
            add_balance(&BIDDER, 257).unwrap();
            if source_count == 1 {
                place_order(&BIDDER, &sell, Side::Buy, 257, 1).unwrap();
            } else {
                orders(&sell, &BIDDER, Side::Buy, source_count, 1);
            }
            if target_count == 1 {
                place_order(&SELLER, &buy, Side::Sell, 257, 1).unwrap();
            } else {
                orders(&buy, &SELLER, Side::Sell, target_count, 1);
            }
            for pay in [true, false] {
                let call = if pay {
                    MarketCall::PathPay {
                        sell: sell.clone(),
                        buy: buy.clone(),
                        recipient: OTHER,
                        max_input: 257,
                        min_output: 257,
                        valid_until: 5,
                    }
                } else {
                    MarketCall::PathSend {
                        sell: sell.clone(),
                        buy: buy.clone(),
                        recipient: OTHER,
                        input: 257,
                        min_output: 1,
                        valid_until: 5,
                    }
                };
                unchanged(|| dispatch(&WORKER, 5, &call));
            }
            let pay = quote_path(&WORKER, &sell, &buy, 256).unwrap();
            let send = quote_send(&WORKER, &sell, &buy, 256).unwrap();
            assert_eq!(pay, send);
            assert_eq!(pay.bids.len(), source_count.min(256) as usize);
            assert_eq!(pay.asks.len(), target_count.min(256) as usize);
            dispatch(
                &WORKER,
                5,
                &MarketCall::PathSend {
                    sell: sell.clone(),
                    buy: buy.clone(),
                    recipient: OTHER,
                    input: 256,
                    min_output: 256,
                    valid_until: 5,
                },
            )
            .unwrap();
            assert_eq!(subnets::balance(&buy, &OTHER), 256);
            assert_eq!(subnets::balance(&sell, &BIDDER), 256);
            assert_eq!(Free::<Runtime>::get(SELLER), 256);
            assert_eq!(native_escrow(), 1);
            audit_markets(&[&sell, &buy]);
        })
    }
}

#[test]
fn deeply_ranked_ask_remains_owned_and_cancellable_after_a_better_offer_trades_first() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = earned_asset(b"ASKS", 1, WORKER);
        let depth = u64::from(MAX_RESTING_ORDERS);
        orders(&id, &WORKER, Side::Sell, depth, 4);
        subnets::debit(&id, &WORKER, 12).unwrap();
        subnets::credit(&id, &SELLER, 12).unwrap();
        place_order(&SELLER, &id, Side::Sell, 10, 10).unwrap();
        place_order(&SELLER, &id, Side::Sell, 2, 3).unwrap();
        let mine = owned(&id, &SELLER, None, 1).unwrap();
        assert_eq!(mine.orders[0].1.id, depth + 1);
        assert_eq!(mine.next, Some(depth + 1));
        assert_eq!(
            owned(&id, &SELLER, mine.next, 1).unwrap().orders[0].1.id,
            depth + 2
        );
        let start = page(&id, Side::Sell, None, 1).unwrap();
        assert_eq!(start.total, depth + 2);
        assert_eq!((start.orders[0].id, start.orders[0].price), (depth + 2, 3));
        assert_eq!(
            page(&id, Side::Sell, start.next, 1).unwrap().orders[0].id,
            1
        );
        add_balance(&BIDDER, 6).unwrap();
        buy_exact(&BIDDER, &id, 2, 3, 6).unwrap();
        assert_eq!(Free::<Runtime>::get(SELLER), 6);
        cancel_order(&SELLER, &id, depth + 1).unwrap();
        assert_eq!(subnets::balance(&id, &SELLER), 10);
        assert!(owned(&id, &SELLER, None, 64).unwrap().orders.is_empty());
        assert_eq!(token_escrow(&id), depth);
        audit_markets(&[&id]);
    });
}

#[test]
fn inspection_bound_preserves_own_deep_orders_and_returns_a_scheduled_budget() {
    use crate::holder::{self, Answer, Query};
    sp_io::TestExternalities::default().execute_with(|| {
        let id = earned_asset(b"SCAN", 1, WORKER);
        let depth = MAX_INSPECTED_PER_LEG as u64;
        subnets::debit(&id, &WORKER, 1).unwrap();
        subnets::credit(&id, &SELLER, 1).unwrap();
        orders(&id, &WORKER, Side::Sell, depth, 1);
        place_order(&SELLER, &id, Side::Sell, 1, 2).unwrap();
        add_balance(&WORKER, 2).unwrap();
        assert_eq!(buy_exact(&WORKER, &id, 1, 2, 2).unwrap_err(), SCAN_LIMIT);
        assert_eq!(buy_with_budget(&WORKER, &id, 2, 2).unwrap(), (0, 0));
        let immediate = |minimum| {
            dispatch(
                &WORKER,
                5,
                &MarketCall::Immediate {
                    asset: id.clone(),
                    side: Side::Buy,
                    quantity: 1,
                    price: 2,
                    min_fill: minimum,
                },
            )
        };
        unchanged(|| immediate(1));
        immediate(0).unwrap();
        assert_eq!(Free::<Runtime>::get(WORKER), 2);
        assert_eq!(token_escrow(&id), depth + 1);
        assert_eq!(
            answer_index(Query::BookPage {
                asset: id.clone(),
                side: Side::Sell,
                after: None,
                limit: 1
            }),
            (97, 97)
        );
        assert_eq!(
            answer_index(Query::OwnOrdersPage {
                asset: id.clone(),
                account: SELLER,
                after: None,
                limit: 1
            }),
            (98, 98)
        );
        assert!(matches!(
            holder::execute(Query::Book { asset: id.clone() }),
            Answer::Error(_)
        ));
        assert!(matches!(
            holder::execute(Query::BookPage {
                asset: id.clone(),
                side: Side::Buy,
                after: None,
                limit: 65
            }),
            Answer::Error(_)
        ));
        cancel_order(&WORKER, &id, 1).unwrap();
        buy_exact(&WORKER, &id, 1, 2, 2).unwrap();
        assert_eq!(Free::<Runtime>::get(SELLER), 2);
        assert_eq!(token_escrow(&id), depth - 1);
        audit_markets(&[&id]);
    });
    fn answer_index(query: Query) -> (u8, u8) {
        (query.encode()[0], holder::execute(query).encode()[0])
    }
}
