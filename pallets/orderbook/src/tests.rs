#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used
)]

use crate::mock::*;
use crate::*;
use frame_support::{
    assert_noop, assert_ok,
    dispatch::{GetDispatchInfo, PostDispatchInfo},
    traits::{
        UnfilteredDispatchable,
        fungible::{InspectHold, Mutate},
    },
};
use sp_runtime::DispatchError;
use subtensor_runtime_common::Token;

// ----- helpers -----

fn p(n: u32, d: u32) -> Price {
    Price { n, d }
}

fn fund(who: AccountId, silt: u64) {
    Balances::set_balance(&who, TaoBalance::from(silt));
}

fn give_alpha(who: AccountId, amount: u64) {
    MockLedger::set_free(who, netuid(), amount);
}

fn free_alpha(who: AccountId) -> u64 {
    MockLedger::free(who, netuid())
}

fn silt(who: AccountId) -> u64 {
    Balances::free_balance(who).to_u64()
}

fn escrow_held(who: AccountId) -> u64 {
    Balances::balance_on_hold(&HoldReason::OfferEscrow.into(), &who).to_u64()
}

fn deposit_held(who: AccountId) -> u64 {
    Balances::balance_on_hold(&HoldReason::OfferDeposit.into(), &who).to_u64()
}

fn dispatch(who: AccountId, call: Call<Test>) -> Result<PostDispatchInfo, DispatchError> {
    call.dispatch_bypass_filter(RuntimeOrigin::signed(who))
        .map_err(|e| e.error)
}

fn place_with(
    who: AccountId,
    side: Side,
    amount: u64,
    price: Price,
    stake_to: Option<AccountId>,
    from_hotkey: Option<AccountId>,
    on_limit: OnLimit,
) -> Result<PostDispatchInfo, DispatchError> {
    dispatch(
        who,
        Call::place_offer {
            netuid: netuid(),
            side,
            amount,
            price,
            stake_to,
            from_hotkey,
            on_limit,
        },
    )
}

fn place(
    who: AccountId,
    side: Side,
    amount: u64,
    price: Price,
) -> Result<PostDispatchInfo, DispatchError> {
    place_with(who, side, amount, price, None, None, OnLimit::Rest)
}

/// Fund `who` and place a resting sell of `amount` alpha at `price`; returns its id.
fn ask(who: AccountId, amount: u64, price: Price) -> u64 {
    fund(who, 10_000);
    give_alpha(who, free_alpha(who) + amount);
    assert_ok!(place(who, Side::Sell, amount, price));
    NextOfferId::<Test>::get() - 1
}

/// Fund `who` and place a resting buy spending `amount` SILT at `price`; returns its id.
fn bid(who: AccountId, amount: u64, price: Price) -> u64 {
    fund(who, 10_000 + amount);
    assert_ok!(place(who, Side::Buy, amount, price));
    NextOfferId::<Test>::get() - 1
}

fn events() -> Vec<Event<Test>> {
    System::events()
        .into_iter()
        .filter_map(|r| match r.event {
            RuntimeEvent::OrderBook(e) => Some(e),
            _ => None,
        })
        .collect()
}

fn trades() -> Vec<(u64, u64, u64, u64)> {
    // (maker_offer_id, taker_offer_id, alpha, silt)
    events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Trade {
                maker_offer_id,
                taker_offer_id,
                alpha,
                silt,
                ..
            } => Some((
                maker_offer_id,
                taker_offer_id,
                alpha.to_u64(),
                silt.to_u64(),
            )),
            _ => None,
        })
        .collect()
}

fn closed(offer_id: u64) -> Option<(CloseReason, u64)> {
    events().into_iter().find_map(|e| match e {
        Event::OfferClosed {
            offer_id: id,
            reason,
            refunded,
            ..
        } if id == offer_id => Some((reason, refunded)),
        _ => None,
    })
}

fn partial(offer_id: u64) -> Option<(u64, u64, Remainder, bool)> {
    events().into_iter().find_map(|e| match e {
        Event::OfferPartiallyFilled {
            offer_id: id,
            filled,
            remaining,
            remainder,
            crossing_limit_reached,
            ..
        } if id == offer_id => Some((filled, remaining, remainder, crossing_limit_reached)),
        _ => None,
    })
}

// ----- pure functions -----

#[test]
fn book_key_orders_by_price_then_time() {
    // Asks: lower price first, then lower sequence.
    assert!(book_key(Side::Sell, &p(1, 2), 9) < book_key(Side::Sell, &p(1, 1), 0));
    assert!(book_key(Side::Sell, &p(1, 1), 1) < book_key(Side::Sell, &p(1, 1), 2));
    // Bids: higher price first, then lower sequence.
    assert!(book_key(Side::Buy, &p(1, 1), 9) < book_key(Side::Buy, &p(1, 2), 0));
    assert!(book_key(Side::Buy, &p(1, 1), 1) < book_key(Side::Buy, &p(1, 1), 2));
    // Equal values with different representations share a level.
    assert_eq!(sort_price(&p(2, 4)), sort_price(&p(1, 2)));
    // Neighbouring 32-bit prices stay distinct.
    assert!(sort_price(&p(u32::MAX - 2, u32::MAX - 1)) < sort_price(&p(u32::MAX - 1, u32::MAX)));
}

#[test]
fn crossing_uses_exact_cross_multiplication() {
    assert!(crosses(Side::Buy, &p(2, 1), &p(2, 1)));
    assert!(crosses(Side::Buy, &p(3, 1), &p(2, 1)));
    assert!(!crosses(Side::Buy, &p(1, 1), &p(2, 1)));
    assert!(crosses(Side::Sell, &p(1, 1), &p(2, 1)));
    assert!(!crosses(Side::Sell, &p(3, 1), &p(2, 1)));
    assert!(crosses(Side::Sell, &p(2, 4), &p(1, 2)));
}

#[test]
fn compute_fill_rounds_for_the_maker_and_conserves() {
    for n in 1..=12u32 {
        for d in 1..=12u32 {
            let price = p(n, d);
            for taker in 1..=40u64 {
                for maker in 1..=40u64 {
                    for side in [Side::Buy, Side::Sell] {
                        let Some(fill) = compute_fill(side, taker, maker, price) else {
                            // No fill only when the taker cannot get one rao at this price.
                            assert!(
                                is_dust(side, taker, &price),
                                "{side:?} {taker} {maker} {n}/{d}"
                            );
                            continue;
                        };
                        let (n, d) = (u128::from(n), u128::from(d));
                        let (a, s) = (u128::from(fill.alpha), u128::from(fill.silt));
                        assert!(fill.alpha > 0 && fill.silt > 0);
                        match side {
                            Side::Buy => {
                                // Within both budgets.
                                assert!(fill.silt <= taker && fill.alpha <= maker);
                                // The seller (maker) gets at least the value: s >= a*n/d.
                                assert!(s * d >= a * n);
                                // The taker loses under one SILT rao.
                                assert!(s * d < a * n + d);
                                // And gets the most alpha that SILT buys.
                                assert!(fill.alpha == maker || (a + 1) * n > s * d);
                            }
                            Side::Sell => {
                                assert!(fill.alpha <= taker && fill.silt <= maker);
                                // The buyer (maker) pays at most the value: s <= a*n/d.
                                assert!(s * d <= a * n);
                                // The taker loses under one alpha rao.
                                assert!(a * n < s * d + n);
                                assert!(fill.silt == maker || (s + 1) * d > a * n);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn dust_is_under_one_rao_of_the_other_side() {
    assert!(is_dust(Side::Buy, 1, &p(2, 1)));
    assert!(!is_dust(Side::Buy, 2, &p(2, 1)));
    assert!(is_dust(Side::Sell, 1, &p(1, 2)));
    assert!(!is_dust(Side::Sell, 2, &p(1, 2)));
}

// ----- placing and matching -----

#[test]
fn resting_offer_escrows_and_holds_deposit() {
    new_test_ext().execute_with(|| {
        let id = bid(1, 500, p(1, 1));
        assert_eq!(escrow_held(1), 500);
        assert_eq!(deposit_held(1), DEPOSIT);
        assert_eq!(silt(1), 10_000 - DEPOSIT);
        let offer = Offers::<Test>::get(id).unwrap();
        assert_eq!((offer.amount, offer.side, offer.seq), (500, Side::Buy, id));
        assert_eq!(AccountOffers::<Test>::get(1).into_inner(), vec![id]);

        let id = ask(2, 300, p(2, 1));
        assert_eq!(free_alpha(2), 0);
        assert_eq!(escrow_held(2), 0);
        assert_eq!(deposit_held(2), DEPOSIT);
        assert_eq!(Offers::<Test>::get(id).unwrap().amount, 300);
    });
}

#[test]
fn price_time_priority_and_maker_price_execution() {
    new_test_ext().execute_with(|| {
        let a = ask(10, 100, p(3, 1));
        let b = ask(11, 100, p(2, 1));
        let c = ask(12, 100, p(2, 1));

        // The best price (2) first, and at that price the oldest (b).
        fund(1, 10_000);
        assert_ok!(place(1, Side::Buy, 200, p(3, 1)));
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(trades(), vec![(b, taker, 100, 200)]);
        // Executed at the maker's price 2, not the taker's limit 3.
        assert_eq!(silt(11), 10_000 - DEPOSIT + 200 + DEPOSIT);
        assert_eq!(free_alpha(1), 100);
        assert_eq!(closed(b), Some((CloseReason::Filled, 0)));
        assert_eq!(closed(taker), Some((CloseReason::Filled, 0)));

        System::reset_events();
        assert_ok!(place(1, Side::Buy, 500, p(3, 1)));
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(trades(), vec![(c, taker, 100, 200), (a, taker, 100, 300)]);
        assert_eq!(free_alpha(1), 300);
        assert!(
            Book::<Test>::iter_prefix((netuid(), Side::Sell))
                .next()
                .is_none()
        );
    });
}

#[test]
fn sell_taker_executes_at_the_bid_price() {
    new_test_ext().execute_with(|| {
        let maker = bid(1, 500, p(5, 1));
        fund(2, 1_000);
        give_alpha(2, 100);
        assert_ok!(place(2, Side::Sell, 100, p(1, 1)));
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(trades(), vec![(maker, taker, 100, 500)]);
        assert_eq!(silt(2), 1_000 + 500);
        assert_eq!(free_alpha(1), 100);
        assert_eq!(escrow_held(1), 0);
        assert_eq!(OrderBook::last_price(netuid()), Some(p(5, 1)));
    });
}

#[test]
fn rounding_favours_the_resting_offer() {
    new_test_ext().execute_with(|| {
        // Taker buys at 2/3 SILT per alpha: 11 SILT buys floor(16.5) = 16 alpha and pays
        // ceil(16 * 2/3) = 11 SILT (value 10.67): the maker keeps the rounding.
        let maker = ask(10, 30, p(2, 3));
        fund(1, 1_000);
        assert_ok!(place(1, Side::Buy, 11, p(2, 3)));
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(trades(), vec![(maker, taker, 16, 11)]);
        assert_eq!(Offers::<Test>::get(maker).unwrap().amount, 14);

        // Taker sells 11 alpha into a bid at 3/2: floor(16.5) = 16 SILT for 11 alpha.
        assert_ok!(dispatch(10, Call::cancel_offer { offer_id: maker }));
        System::reset_events();
        let maker = bid(20, 100, p(3, 2));
        fund(2, 1_000);
        give_alpha(2, 11);
        assert_ok!(place(2, Side::Sell, 11, p(1, 1)));
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(trades(), vec![(maker, taker, 11, 16)]);
        assert_eq!(Offers::<Test>::get(maker).unwrap().amount, 84);
    });
}

#[test]
fn taker_dust_remainder_is_refunded() {
    new_test_ext().execute_with(|| {
        // 16 SILT at 3/2 buys 10 alpha for 15; the last SILT rao cannot buy an alpha rao.
        let maker = ask(10, 10, p(3, 2));
        fund(1, 1_000);
        assert_ok!(place(1, Side::Buy, 16, p(3, 2)));
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(trades(), vec![(maker, taker, 10, 15)]);
        assert_eq!(closed(taker), Some((CloseReason::Dust, 1)));
        assert_eq!(partial(taker), Some((15, 1, Remainder::Refunded, false)));
        assert_eq!(escrow_held(1), 0);
        assert_eq!(deposit_held(1), 0);
        assert_eq!(silt(1), 1_000 - 15);
    });
}

#[test]
fn maker_left_as_dust_is_removed_and_refunded() {
    new_test_ext().execute_with(|| {
        // A bid of 32 SILT at 3 per alpha; a taker sells 10 alpha for 30, leaving 2 SILT,
        // which cannot buy one alpha rao at 3.
        let maker = bid(1, 32, p(3, 1));
        fund(2, 1_000);
        give_alpha(2, 10);
        assert_ok!(place(2, Side::Sell, 10, p(1, 1)));
        assert_eq!(closed(maker), Some((CloseReason::Dust, 2)));
        assert!(!Offers::<Test>::contains_key(maker));
        assert!(AccountOffers::<Test>::get(1).is_empty());
        assert_eq!(escrow_held(1), 0);
        assert_eq!(deposit_held(1), 0);
        assert_eq!(silt(1), 10_000 + 32 - 30);
        assert_eq!(free_alpha(1), 10);
    });
}

#[test]
fn incoming_remainder_rests_after_partial_fill() {
    new_test_ext().execute_with(|| {
        let maker = ask(10, 20, p(1, 1));
        fund(1, 1_000);
        assert_ok!(place(1, Side::Buy, 100, p(1, 1)));
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(trades(), vec![(maker, taker, 20, 20)]);
        assert_eq!(partial(taker), Some((20, 80, Remainder::Rested, false)));
        assert_eq!(Offers::<Test>::get(taker).unwrap().amount, 80);
        assert_eq!(escrow_held(1), 80);
        assert_eq!(
            OrderBook::best_offer(netuid(), Side::Buy).map(|o| o.id),
            Some(taker)
        );
    });
}

// ----- partial fills at the crossing limit -----

#[test]
fn crossing_limit_rest_places_remainder_that_no_longer_crosses() {
    new_test_ext().execute_with(|| {
        for i in 0..MAX_CROSSINGS {
            ask(10 + u64::from(i), 10, p(1, 1));
        }
        let far = ask(50, 10, p(3, 1));
        fund(1, 1_000);
        let info = place(1, Side::Buy, 100, p(2, 1)).expect("partial fills never fail");
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(trades().len(), MAX_CROSSINGS as usize);
        assert_eq!(partial(taker), Some((40, 60, Remainder::Rested, true)));
        assert_eq!(Offers::<Test>::get(taker).unwrap().amount, 60);
        assert!(Offers::<Test>::contains_key(far));
        assert_eq!(escrow_held(1), 60);
        // Charged for the crossings made, not the declared worst case.
        assert_eq!(
            info.actual_weight,
            Some(<() as WeightInfo>::place_offer(MAX_CROSSINGS))
        );
    });
}

#[test]
fn crossing_limit_rest_refunds_remainder_that_still_crosses() {
    new_test_ext().execute_with(|| {
        let mut makers = Vec::new();
        for i in 0..=MAX_CROSSINGS {
            makers.push(ask(10 + u64::from(i), 10, p(1, 1)));
        }
        fund(1, 1_000);
        assert_ok!(place(1, Side::Buy, 100, p(2, 1)));
        let taker = NextOfferId::<Test>::get() - 1;
        // The fills stand.
        assert_eq!(trades().len(), MAX_CROSSINGS as usize);
        for maker in makers.iter().take(MAX_CROSSINGS as usize) {
            assert!(!Offers::<Test>::contains_key(maker));
        }
        // The last maker is untouched, and the remainder (which would cross it) is refunded.
        assert_eq!(
            Offers::<Test>::get(makers[MAX_CROSSINGS as usize])
                .unwrap()
                .amount,
            10
        );
        assert_eq!(partial(taker), Some((40, 60, Remainder::Refunded, true)));
        assert_eq!(closed(taker), Some((CloseReason::CrossingLimit, 60)));
        assert!(!Offers::<Test>::contains_key(taker));
        assert_eq!(escrow_held(1), 0);
        assert_eq!(deposit_held(1), 0);
        assert_eq!(silt(1), 1_000 - 40);
        assert_eq!(free_alpha(1), 40);
    });
}

#[test]
fn crossing_limit_cancel_refunds_remainder() {
    new_test_ext().execute_with(|| {
        for i in 0..MAX_CROSSINGS {
            ask(10 + u64::from(i), 10, p(1, 1));
        }
        ask(50, 10, p(3, 1));
        fund(1, 1_000);
        assert_ok!(place_with(
            1,
            Side::Buy,
            100,
            p(2, 1),
            None,
            None,
            OnLimit::Cancel
        ));
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(partial(taker), Some((40, 60, Remainder::Refunded, true)));
        assert_eq!(closed(taker), Some((CloseReason::CrossingLimit, 60)));
        assert_eq!(escrow_held(1), 0);
        assert_eq!(silt(1), 1_000 - 40);
    });
}

#[test]
fn cancel_on_limit_does_not_apply_below_the_limit() {
    new_test_ext().execute_with(|| {
        ask(10, 10, p(1, 1));
        ask(11, 10, p(1, 1));
        fund(1, 1_000);
        assert_ok!(place_with(
            1,
            Side::Buy,
            100,
            p(2, 1),
            None,
            None,
            OnLimit::Cancel
        ));
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(partial(taker), Some((20, 80, Remainder::Rested, false)));
        assert_eq!(Offers::<Test>::get(taker).unwrap().amount, 80);
    });
}

#[test]
fn crossing_limit_applies_to_sell_takers() {
    new_test_ext().execute_with(|| {
        for i in 0..=MAX_CROSSINGS {
            bid(10 + u64::from(i), 10, p(1, 1));
        }
        fund(1, 1_000);
        give_alpha(1, 100);
        assert_ok!(place(1, Side::Sell, 100, p(1, 2)));
        let taker = NextOfferId::<Test>::get() - 1;
        assert_eq!(partial(taker), Some((40, 60, Remainder::Refunded, true)));
        assert_eq!(free_alpha(1), 60);
        assert_eq!(silt(1), 1_000 + 40);
    });
}

#[test]
fn update_offer_partial_fill_at_the_limit() {
    new_test_ext().execute_with(|| {
        for i in 0..=MAX_CROSSINGS {
            ask(10 + u64::from(i), 10, p(1, 1));
        }
        let id = bid(1, 100, p(1, 2));
        let info = dispatch(
            1,
            Call::update_offer {
                offer_id: id,
                new_amount: 100,
                new_price: p(1, 1),
            },
        )
        .expect("partial fills never fail");
        assert_eq!(
            info.actual_weight,
            Some(<() as WeightInfo>::update_offer(MAX_CROSSINGS))
        );
        assert_eq!(partial(id), Some((40, 60, Remainder::Refunded, true)));
        assert_eq!(closed(id), Some((CloseReason::CrossingLimit, 60)));
        assert!(!Offers::<Test>::contains_key(id));
        assert!(AccountOffers::<Test>::get(1).is_empty());
        assert_eq!(escrow_held(1), 0);
        assert_eq!(deposit_held(1), 0);
    });
}

#[test]
fn declared_weight_is_the_worst_case() {
    let call = Call::<Test>::place_offer {
        netuid: netuid(),
        side: Side::Buy,
        amount: 1,
        price: p(1, 1),
        stake_to: None,
        from_hotkey: None,
        on_limit: OnLimit::Rest,
    };
    assert_eq!(
        call.get_dispatch_info().call_weight,
        <() as WeightInfo>::place_offer(MAX_CROSSINGS)
    );
    assert!(<() as WeightInfo>::place_offer(1).all_gt(<() as WeightInfo>::place_offer(0)));
}

// ----- update and cancel -----

#[test]
fn update_offer_changes_escrow_and_priority() {
    new_test_ext().execute_with(|| {
        let first = bid(1, 100, p(1, 2));
        let second = bid(2, 100, p(1, 2));
        let seq = Offers::<Test>::get(first).unwrap().seq;

        // Lower amount, same price: keeps priority and refunds the difference.
        assert_ok!(dispatch(
            1,
            Call::update_offer {
                offer_id: first,
                new_amount: 60,
                new_price: p(1, 2)
            }
        ));
        assert_eq!(escrow_held(1), 60);
        assert_eq!(Offers::<Test>::get(first).unwrap().seq, seq);
        assert_eq!(
            OrderBook::best_offer(netuid(), Side::Buy).map(|o| o.id),
            Some(first)
        );

        // Higher amount: more escrow, and it goes behind `second`.
        assert_ok!(dispatch(
            1,
            Call::update_offer {
                offer_id: first,
                new_amount: 150,
                new_price: p(1, 2)
            }
        ));
        assert_eq!(escrow_held(1), 150);
        assert!(Offers::<Test>::get(first).unwrap().seq > seq);
        assert_eq!(
            OrderBook::best_offer(netuid(), Side::Buy).map(|o| o.id),
            Some(second)
        );
        assert_eq!(Book::<Test>::iter_prefix((netuid(), Side::Buy)).count(), 2);

        // Not the owner.
        assert_noop!(
            dispatch(
                2,
                Call::update_offer {
                    offer_id: first,
                    new_amount: 10,
                    new_price: p(1, 2)
                }
            ),
            Error::<Test>::NotOfferOwner
        );
        // Unknown offer.
        assert_noop!(
            dispatch(
                1,
                Call::update_offer {
                    offer_id: 999,
                    new_amount: 10,
                    new_price: p(1, 2)
                }
            ),
            Error::<Test>::OfferNotFound
        );
    });
}

#[test]
fn update_offer_rematches_when_the_new_price_crosses() {
    new_test_ext().execute_with(|| {
        let maker = ask(10, 50, p(1, 1));
        let id = bid(1, 100, p(1, 2));
        assert!(trades().is_empty());
        assert_ok!(dispatch(
            1,
            Call::update_offer {
                offer_id: id,
                new_amount: 100,
                new_price: p(1, 1)
            }
        ));
        assert_eq!(trades(), vec![(maker, id, 50, 50)]);
        assert_eq!(partial(id), Some((50, 50, Remainder::Rested, false)));
        assert_eq!(Offers::<Test>::get(id).unwrap().amount, 50);
        assert_eq!(escrow_held(1), 50);
    });
}

#[test]
fn update_offer_to_zero_deletes() {
    new_test_ext().execute_with(|| {
        let id = ask(1, 100, p(1, 1));
        assert_ok!(dispatch(
            1,
            Call::update_offer {
                offer_id: id,
                new_amount: 0,
                new_price: p(1, 1)
            }
        ));
        assert_eq!(closed(id), Some((CloseReason::Cancelled, 100)));
        assert!(!Offers::<Test>::contains_key(id));
        assert_eq!(free_alpha(1), 100);
        assert_eq!(deposit_held(1), 0);
    });
}

#[test]
fn cancel_refunds_escrow_and_deposit() {
    new_test_ext().execute_with(|| {
        let buy = bid(1, 500, p(1, 1));
        let sell = ask(2, 300, p(2, 1));
        assert_noop!(
            dispatch(2, Call::cancel_offer { offer_id: buy }),
            Error::<Test>::NotOfferOwner
        );
        assert_ok!(dispatch(1, Call::cancel_offer { offer_id: buy }));
        assert_eq!(silt(1), 10_500);
        assert_eq!(escrow_held(1), 0);
        assert_eq!(deposit_held(1), 0);
        assert_ok!(dispatch(2, Call::cancel_offer { offer_id: sell }));
        assert_eq!(free_alpha(2), 300);
        assert_eq!(silt(2), 10_000);
        assert_eq!(deposit_held(2), 0);
        assert!(Offers::<Test>::iter().next().is_none());
        assert!(Book::<Test>::iter().next().is_none());
        assert!(AccountOffers::<Test>::iter().next().is_none());
        assert_noop!(
            dispatch(1, Call::cancel_offer { offer_id: buy }),
            Error::<Test>::OfferNotFound
        );
    });
}

// ----- limits and validation -----

#[test]
fn max_offers_per_account() {
    new_test_ext().execute_with(|| {
        fund(1, 100_000);
        for _ in 0..MAX_OFFERS {
            assert_ok!(place(1, Side::Buy, 100, p(1, 1)));
        }
        assert_noop!(
            place(1, Side::Buy, 100, p(1, 1)),
            Error::<Test>::TooManyOffers
        );
        let first = AccountOffers::<Test>::get(1)[0];
        assert_ok!(dispatch(1, Call::cancel_offer { offer_id: first }));
        assert_ok!(place(1, Side::Buy, 100, p(1, 1)));
    });
}

#[test]
fn invalid_offers_are_rejected() {
    new_test_ext().execute_with(|| {
        fund(1, 10_000);
        give_alpha(1, 1_000);
        assert_noop!(
            place(1, Side::Buy, 100, p(0, 1)),
            Error::<Test>::InvalidPrice
        );
        assert_noop!(
            place(1, Side::Buy, MIN_OFFER - 1, p(1, 1)),
            Error::<Test>::AmountTooLow
        );
        // 50 SILT cannot buy one alpha rao at 100 SILT per alpha.
        assert_noop!(
            place(1, Side::Buy, 50, p(100, 1)),
            Error::<Test>::AmountTooLow
        );
        assert_noop!(
            place_with(1, Side::Sell, 100, p(1, 1), Some(7), None, OnLimit::Rest),
            Error::<Test>::ArgumentNotForSide
        );
        assert_noop!(
            place_with(1, Side::Buy, 100, p(1, 1), None, Some(7), OnLimit::Rest),
            Error::<Test>::ArgumentNotForSide
        );
        // Not enough SILT or alpha: nothing changes.
        assert!(place(1, Side::Buy, 1_000_000, p(1, 1)).is_err());
        assert!(place(1, Side::Sell, 1_001, p(1, 1)).is_err());
        assert_eq!(deposit_held(1), 0);
        assert_eq!(free_alpha(1), 1_000);
    });
}

#[test]
fn non_tradable_subnet_is_rejected() {
    new_test_ext().execute_with(|| {
        let id = bid(1, 100, p(1, 1));
        MockLedger::set_tradable(netuid(), false);
        assert_noop!(
            place(1, Side::Buy, 100, p(1, 1)),
            Error::<Test>::SubnetNotTradable
        );
        assert_noop!(
            dispatch(
                1,
                Call::update_offer {
                    offer_id: id,
                    new_amount: 50,
                    new_price: p(1, 1)
                }
            ),
            Error::<Test>::SubnetNotTradable
        );
        // An offer can always be withdrawn.
        assert_ok!(dispatch(1, Call::cancel_offer { offer_id: id }));
        // A subnet that does not exist.
        assert_noop!(
            dispatch(
                1,
                Call::place_offer {
                    netuid: NetUid::from(9),
                    side: Side::Buy,
                    amount: 100,
                    price: p(1, 1),
                    stake_to: None,
                    from_hotkey: None,
                    on_limit: OnLimit::Rest
                }
            ),
            Error::<Test>::SubnetNotTradable
        );
    });
}

// ----- staked by default -----

#[test]
fn bought_alpha_is_staked_by_default() {
    new_test_ext().execute_with(|| {
        let hotkey = 100;
        let auto = 101;
        MockLedger::add_hotkey(hotkey);
        MockLedger::add_hotkey(auto);
        ask(10, 300, p(1, 1));
        fund(1, 10_000);

        // stake_to wins.
        assert_ok!(place_with(
            1,
            Side::Buy,
            100,
            p(1, 1),
            Some(hotkey),
            None,
            OnLimit::Rest
        ));
        assert_eq!(MockLedger::stake(hotkey, 1, netuid()), 100);

        // An unusable stake_to falls through to the auto-stake destination.
        MockLedger::set_auto_stake(1, netuid(), auto);
        assert_ok!(place_with(
            1,
            Side::Buy,
            100,
            p(1, 1),
            Some(999),
            None,
            OnLimit::Rest
        ));
        assert_eq!(MockLedger::stake(auto, 1, netuid()), 100);

        // No usable hotkey at all: free alpha.
        fund(2, 10_000);
        assert_ok!(place(2, Side::Buy, 100, p(1, 1)));
        assert_eq!(free_alpha(2), 100);

        let staked: Vec<_> = events()
            .into_iter()
            .filter_map(|e| match e {
                Event::Trade { staked_to, .. } => Some(staked_to),
                _ => None,
            })
            .collect();
        assert_eq!(staked, vec![Some(hotkey), Some(auto), None]);
    });
}

#[test]
fn resting_bid_stakes_to_its_hotkey_when_filled() {
    new_test_ext().execute_with(|| {
        let hotkey = 100;
        MockLedger::add_hotkey(hotkey);
        fund(1, 10_000);
        assert_ok!(place_with(
            1,
            Side::Buy,
            100,
            p(1, 1),
            Some(hotkey),
            None,
            OnLimit::Rest
        ));
        fund(2, 1_000);
        give_alpha(2, 100);
        assert_ok!(place(2, Side::Sell, 100, p(1, 1)));
        assert_eq!(MockLedger::stake(hotkey, 1, netuid()), 100);
        assert_eq!(free_alpha(1), 0);
    });
}

#[test]
fn sell_from_hotkey_unstakes_into_the_offer() {
    new_test_ext().execute_with(|| {
        let hotkey = 100;
        fund(1, 10_000);
        MockLedger::set_stake(hotkey, 1, netuid(), 100);
        assert_ok!(place_with(
            1,
            Side::Sell,
            60,
            p(1, 1),
            None,
            Some(hotkey),
            OnLimit::Rest
        ));
        let id = NextOfferId::<Test>::get() - 1;
        assert_eq!(MockLedger::stake(hotkey, 1, netuid()), 40);
        assert_eq!(free_alpha(1), 0);
        assert_eq!(Offers::<Test>::get(id).unwrap().amount, 60);
        // Not enough stake: nothing changes.
        assert!(
            place_with(
                1,
                Side::Sell,
                60,
                p(1, 1),
                None,
                Some(hotkey),
                OnLimit::Rest
            )
            .is_err()
        );
        assert_eq!(MockLedger::stake(hotkey, 1, netuid()), 40);
        // Cancelling returns free alpha (the unstake is not undone).
        assert_ok!(dispatch(1, Call::cancel_offer { offer_id: id }));
        assert_eq!(free_alpha(1), 60);
    });
}

// ----- price oracle and views -----

/// A trade of 10 alpha at `price` between two fresh accounts (`seller`, `buyer`).
fn trade_at(seller: AccountId, buyer: AccountId, price: Price) {
    ask(seller, 10, price);
    let silt_needed = 10 * u64::from(price.n) / u64::from(price.d);
    fund(buyer, 10_000 + silt_needed);
    assert_ok!(place(buyer, Side::Buy, silt_needed, price));
    assert_eq!(OrderBook::last_price(netuid()), Some(price));
}

fn at_block(block: u64) {
    System::set_block_number(block);
}

fn fixed(num: u128, den: u128) -> U64F64 {
    U64F64::from_bits((num << 64) / den)
}

#[test]
fn oracle_is_zero_without_trades_and_ignores_the_book() {
    new_test_ext().execute_with(|| {
        let zero = U64F64::from_num(0);
        assert_eq!(OrderBook::alpha_price(netuid()), zero);
        bid(1, 100, p(1, 1));
        ask(2, 100, p(3, 1));
        // Book quotes are free to place: no mid-price fallback.
        assert_eq!(OrderBook::alpha_price(netuid()), zero);
        assert_eq!(OrderBook::last_trade_price(netuid()), None);
        assert_eq!(OrderBook::last_price(netuid()), None);
        assert!(PriceCumulative::<Test>::get(netuid()).is_none());
    });
}

#[test]
fn oracle_is_the_twap_not_the_last_trade() {
    new_test_ext().execute_with(|| {
        let zero = U64F64::from_num(0);
        // A trade at the ask's price that fills it.
        ask(2, 100, p(3, 1));
        fund(3, 10_000);
        assert_ok!(place(3, Side::Buy, 300, p(3, 1)));
        assert_eq!(OrderBook::last_trade_price(netuid()), Some(p(3, 1)));
        assert_eq!(OrderBook::last_price(netuid()), Some(p(3, 1)));
        // The first trade's block is an empty window.
        assert_eq!(OrderBook::alpha_price(netuid()), zero);
        at_block(2);
        assert_eq!(OrderBook::alpha_price(netuid()), U64F64::from_num(3));
        // A new last trade does not become the price at once.
        trade_at(4, 5, p(6, 1));
        assert_eq!(OrderBook::last_trade_price(netuid()), Some(p(6, 1)));
        assert_eq!(OrderBook::alpha_price(netuid()), U64F64::from_num(3));
        at_block(3);
        // (3 + 6) / 2 blocks.
        assert_eq!(OrderBook::alpha_price(netuid()), fixed(9, 2));
    });
}

#[test]
fn twap_over_a_window_with_trades_at_known_blocks() {
    new_test_ext().execute_with(|| {
        // Window: TWAP_INTERVAL * TWAP_COUNT = 40 blocks.
        at_block(1);
        trade_at(1, 2, p(2, 1));
        at_block(11);
        trade_at(3, 4, p(4, 1));
        // Price 2 for blocks 1..11, 4 for 11..21: (20 + 40) / 20.
        at_block(21);
        assert_eq!(OrderBook::twap(netuid()), U64F64::from_num(3));
        // (20 + 4 * 30) / 40.
        at_block(41);
        assert_eq!(OrderBook::twap(netuid()), fixed(140, 40));
        // Window [5, 45): the oldest checkpoint in it is block 10. From there: 2 for one
        // block, 4 for 34.
        at_block(45);
        assert_eq!(OrderBook::twap(netuid()), fixed(2 + 136, 35));
        // No trade in the whole window: the last price held throughout.
        at_block(1_000);
        assert_eq!(OrderBook::twap(netuid()), U64F64::from_num(4));
    });
}

#[test]
fn a_last_block_wash_trade_barely_moves_the_twap() {
    new_test_ext().execute_with(|| {
        at_block(1);
        trade_at(1, 2, p(1, 1));
        at_block(40);
        assert_eq!(OrderBook::twap(netuid()), U64F64::from_num(1));
        // Two colluding accounts trade at twice the price in the last block.
        trade_at(3, 4, p(2, 1));
        // It does not count in its own block...
        assert_eq!(OrderBook::twap(netuid()), U64F64::from_num(1));
        // ...and one block in the next. The trade wrote checkpoints at 10..=40, so the
        // window starts at block 10: (30 * 1 + 1 * 2) / 31.
        at_block(41);
        let twap = OrderBook::twap(netuid());
        assert_eq!(twap, fixed(32, 31));
        assert!(twap < U64F64::from_num(1.04));
    });
}

#[test]
fn twap_checkpoint_ring_wraps_around() {
    new_test_ext().execute_with(|| {
        // Trades at prices 1..=10 at blocks 1, 11, ..., 91.
        for i in 0..10u32 {
            at_block(1 + 10 * u64::from(i));
            trade_at(10 + 2 * u64::from(i), 11 + 2 * u64::from(i), p(i + 1, 1));
        }
        let ring = TwapCheckpoints::<Test>::get(netuid());
        assert_eq!(ring.len(), TWAP_COUNT as usize);
        assert_eq!(
            ring.iter().map(|c| c.block).collect::<Vec<_>>(),
            vec![60, 70, 80, 90]
        );
        let acc = PriceCumulative::<Test>::get(netuid()).unwrap();
        assert_eq!(acc.last_block, 91);
        assert_eq!(acc.last_price, p(10, 1));
        // Window [55, 95): the oldest checkpoint in it is block 60. From 60: 6 for one
        // block, 7, 8, 9 for ten each, 10 for four.
        at_block(95);
        assert_eq!(OrderBook::twap(netuid()), fixed(6 + 70 + 80 + 90 + 40, 35));
    });
}

#[test]
fn self_trade_cancels_the_resting_offer_and_matching_goes_on() {
    new_test_ext().execute_with(|| {
        let own_ask = ask(1, 100, p(2, 1));
        let other_ask = ask(2, 100, p(3, 1));
        fund(1, 10_000);
        assert_ok!(place(1, Side::Buy, 150, p(3, 1)));
        let taker = NextOfferId::<Test>::get() - 1;
        // The own ask was cancelled and refunded; the other ask filled the bid.
        assert_eq!(closed(own_ask), Some((CloseReason::SelfTrade, 100)));
        assert!(events().contains(&Event::SelfTradePrevented {
            taker_offer: taker,
            cancelled_offer: own_ask,
        }));
        assert_eq!(trades(), vec![(other_ask, taker, 50, 150)]);
        assert!(OrderBook::offer(own_ask).is_none());
        assert_eq!(free_alpha(1), 100 + 50);
        assert_eq!(OrderBook::last_price(netuid()), Some(p(3, 1)));
        for e in events() {
            if let Event::Trade { maker, taker, .. } = e {
                assert_ne!(maker, taker);
            }
        }
    });
}

#[test]
fn self_trade_prevention_counts_as_a_crossing_and_applies_to_updates() {
    new_test_ext().execute_with(|| {
        // MAX_CROSSINGS own asks at the best price, then another account's ask.
        let own: Vec<u64> = (0..MAX_CROSSINGS).map(|_| ask(1, 10, p(1, 1))).collect();
        fund(1, 100_000);
        give_alpha(1, 1_000);
        let other = ask(2, 10, p(1, 1));
        // An own bid that rests below the book, then is updated to cross it.
        assert_ok!(place(1, Side::Buy, 10, p(1, 2)));
        let bid_id = NextOfferId::<Test>::get() - 1;
        assert_ok!(dispatch(
            1,
            Call::update_offer {
                offer_id: bid_id,
                new_amount: 10,
                new_price: p(1, 1),
            }
        ));
        for id in own {
            assert_eq!(closed(id), Some((CloseReason::SelfTrade, 10)));
        }
        // The crossing limit was reached on the own asks: no trade, the bid still crosses
        // the other ask, so it is refunded.
        assert!(trades().is_empty());
        assert!(OrderBook::offer(other).is_some());
        assert_eq!(closed(bid_id), Some((CloseReason::CrossingLimit, 10)));
    });
}

#[test]
fn book_depth_aggregates_levels() {
    new_test_ext().execute_with(|| {
        ask(1, 10, p(2, 1));
        ask(2, 20, p(4, 2));
        ask(3, 30, p(5, 1));
        bid(4, 100, p(1, 1));
        bid(5, 50, p(1, 2));
        bid(6, 70, p(1, 1));
        let depth = OrderBook::book_depth(netuid(), 10);
        assert_eq!(
            depth.asks,
            vec![
                PriceLevel {
                    price: p(2, 1),
                    amount: 30,
                    offers: 2
                },
                PriceLevel {
                    price: p(5, 1),
                    amount: 30,
                    offers: 1
                },
            ]
        );
        assert_eq!(
            depth.bids,
            vec![
                PriceLevel {
                    price: p(1, 1),
                    amount: 170,
                    offers: 2
                },
                PriceLevel {
                    price: p(1, 2),
                    amount: 50,
                    offers: 1
                },
            ]
        );
        let top = OrderBook::book_depth(netuid(), 1);
        assert_eq!((top.asks.len(), top.bids.len()), (1, 1));
        assert_eq!(top.asks[0].offers, 2);
        assert_eq!(OrderBook::offers_of(&4).len(), 1);
        assert_eq!(OrderBook::offer(0).map(|o| o.owner), Some(1));
    });
}

// ----- fee sales (FeeMarket) -----

fn fee_sale(
    seller: AccountId,
    source: silt_market_interface::AlphaSource<AccountId>,
    silt_needed: u64,
    max_crossings: u32,
    floor: U64F64,
) -> Result<(u64, u64), DispatchError> {
    <OrderBook as silt_market_interface::FeeMarket<AccountId>>::sell_alpha_for_silt(
        &seller,
        netuid(),
        source,
        TaoBalance::from(silt_needed),
        max_crossings,
        floor,
    )
    .map(|(a, s)| (a.to_u64(), s.to_u64()))
}

#[test]
fn fee_sale_fills_the_best_bids_for_exactly_the_silt_needed() {
    new_test_ext().execute_with(|| {
        let best = bid(1, 300, p(3, 1));
        let next = bid(2, 1_000, p(2, 1));
        give_alpha(9, 1_000);
        // Seller 9 holds no SILT at all.
        assert_eq!(silt(9), 0);
        let offers_before = NextOfferId::<Test>::get();
        // 300 SILT from the best bid (100 alpha at 3), 200 from the next (100 alpha at 2).
        assert_eq!(
            fee_sale(
                9,
                silt_market_interface::AlphaSource::Free,
                500,
                8,
                U64F64::from_num(1)
            ),
            Ok((200, 500))
        );
        assert_eq!(silt(9), 500);
        assert_eq!(free_alpha(9), 800);
        assert_eq!(free_alpha(1), 100);
        assert_eq!(free_alpha(2), 100);
        assert!(OrderBook::offer(best).is_none());
        assert_eq!(OrderBook::offer(next).unwrap().amount, 800);
        // No offer was created and no deposit taken.
        assert_eq!(NextOfferId::<Test>::get(), offers_before);
        assert_eq!(deposit_held(9), 0);
        assert!(events().contains(&Event::FeePaidWithAlpha {
            who: 9,
            netuid: netuid(),
            alpha_sold: AlphaBalance::from(200),
            silt_received: TaoBalance::from(500),
        }));
        assert_eq!(OrderBook::last_price(netuid()), Some(p(2, 1)));
        assert!(
            trades()
                .iter()
                .all(|(_, taker, _, _)| *taker == FEE_SALE_OFFER_ID)
        );
    });
}

#[test]
fn fee_sale_never_uses_own_bids_or_bids_below_the_floor() {
    new_test_ext().execute_with(|| {
        let own = bid(9, 1_000, p(5, 1));
        let low = bid(1, 1_000, p(1, 2));
        give_alpha(9, 1_000);
        let silt_before = silt(9);
        // Only the own bid is above the floor of 1: nothing can be raised.
        assert_eq!(
            fee_sale(
                9,
                silt_market_interface::AlphaSource::Free,
                10,
                8,
                U64F64::from_num(1)
            ),
            Err(Error::<Test>::FeeNotCovered.into())
        );
        assert_eq!(silt(9), silt_before);
        assert_eq!(free_alpha(9), 1_000);
        assert_eq!(OrderBook::offer(own).unwrap().amount, 1_000);
        assert_eq!(OrderBook::offer(low).unwrap().amount, 1_000);
        // With a floor of 0.5 the other account's bid fills; the own bid stays untouched.
        assert_eq!(
            fee_sale(
                9,
                silt_market_interface::AlphaSource::Free,
                10,
                8,
                U64F64::from_num(0.5)
            ),
            Ok((20, 10))
        );
        assert_eq!(OrderBook::offer(own).unwrap().amount, 1_000);
        assert_eq!(OrderBook::offer(low).unwrap().amount, 990);
    });
}

#[test]
fn fee_sale_is_all_or_nothing_within_its_crossing_limit() {
    new_test_ext().execute_with(|| {
        for who in 1..=3 {
            bid(who, 10, p(1, 1));
        }
        give_alpha(9, 1_000);
        // Two bids of 10 cannot raise 25.
        assert_eq!(
            fee_sale(
                9,
                silt_market_interface::AlphaSource::Free,
                25,
                2,
                U64F64::from_num(1)
            ),
            Err(Error::<Test>::FeeNotCovered.into())
        );
        assert_eq!(free_alpha(9), 1_000);
        assert!(trades().is_empty());
        // Three can.
        assert_eq!(
            fee_sale(
                9,
                silt_market_interface::AlphaSource::Free,
                25,
                3,
                U64F64::from_num(1)
            ),
            Ok((25, 25))
        );
        // Not enough alpha: fails and changes nothing.
        give_alpha(8, 1);
        bid(4, 100, p(1, 1));
        assert!(
            fee_sale(
                8,
                silt_market_interface::AlphaSource::Free,
                50,
                8,
                U64F64::from_num(1)
            )
            .is_err()
        );
        assert_eq!(free_alpha(8), 1);
    });
}

#[test]
fn fee_sale_can_sell_stake() {
    new_test_ext().execute_with(|| {
        bid(1, 100, p(1, 1));
        MockLedger::set_stake(100, 9, netuid(), 500);
        assert_eq!(
            fee_sale(
                9,
                silt_market_interface::AlphaSource::Stake(100),
                40,
                8,
                U64F64::from_num(1)
            ),
            Ok((40, 40))
        );
        assert_eq!(MockLedger::stake(100, 9, netuid()), 460);
        assert_eq!(free_alpha(9), 0);
        assert_eq!(silt(9), 40);
    });
}

// ----- conservation -----

/// A small deterministic generator (xorshift64*), so the test needs no extra crates.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const TRADERS: [AccountId; 6] = [1, 2, 3, 4, 5, 6];
const HOTKEYS: [AccountId; 2] = [100, 101];

fn total_alpha() -> u64 {
    let mut total = 0;
    for who in TRADERS {
        total += free_alpha(who);
        for hotkey in HOTKEYS {
            total += MockLedger::stake(hotkey, who, netuid());
        }
    }
    total
        + Offers::<Test>::iter_values()
            .filter(|o| o.side == Side::Sell)
            .map(|o| o.amount)
            .sum::<u64>()
}

fn total_silt() -> u64 {
    TRADERS
        .iter()
        .map(|who| Balances::total_balance(who).to_u64())
        .sum()
}

fn check_invariants(issuance: u64, silt_total: u64, alpha_total: u64) {
    assert_eq!(Balances::total_issuance().to_u64(), issuance);
    assert_eq!(total_silt(), silt_total);
    assert_eq!(total_alpha(), alpha_total);
    // Holds match the open offers exactly: nothing dangles.
    for who in TRADERS {
        let open = OrderBook::offers_of(&who);
        let escrow: u64 = open
            .iter()
            .filter(|o| o.side == Side::Buy)
            .map(|o| o.amount)
            .sum();
        assert_eq!(escrow_held(who), escrow);
        assert_eq!(deposit_held(who), DEPOSIT * open.len() as u64);
        assert_eq!(open.len(), AccountOffers::<Test>::get(who).len());
    }
    // Every offer is on the book exactly once, and the book is never crossed.
    let offers = Offers::<Test>::iter().count();
    assert_eq!(Book::<Test>::iter().count(), offers);
    for (_, id) in Book::<Test>::iter_prefix((netuid(), Side::Buy))
        .chain(Book::<Test>::iter_prefix((netuid(), Side::Sell)))
    {
        let offer = Offers::<Test>::get(id).expect("book key has an offer");
        assert!(!is_dust(offer.side, offer.amount, &offer.price));
    }
    if let (Some(bid), Some(ask)) = (
        OrderBook::best_offer(netuid(), Side::Buy),
        OrderBook::best_offer(netuid(), Side::Sell),
    ) {
        assert!(!crosses(Side::Buy, &bid.price, &ask.price));
    }
}

#[test]
fn randomized_trading_conserves_silt_and_alpha() {
    for seed in 1..=8u64 {
        new_test_ext().execute_with(|| {
            let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed);
            for hotkey in HOTKEYS {
                MockLedger::add_hotkey(hotkey);
            }
            for who in TRADERS {
                fund(who, 1_000_000);
                give_alpha(who, 200_000);
                if who % 2 == 0 {
                    MockLedger::set_auto_stake(who, netuid(), HOTKEYS[0]);
                }
            }
            let issuance = Balances::total_issuance().to_u64();
            let silt_total = total_silt();
            let alpha_total = total_alpha();
            let mut fills = 0usize;

            for _ in 0..400 {
                let who = TRADERS[rng.below(TRADERS.len() as u64) as usize];
                let price = p(1 + rng.below(20) as u32, 1 + rng.below(20) as u32);
                let amount = MIN_OFFER + rng.below(3_000);
                let roll = rng.below(10);
                let open = AccountOffers::<Test>::get(who);
                let _ = if roll < 6 || open.is_empty() {
                    let side = if rng.below(2) == 0 {
                        Side::Buy
                    } else {
                        Side::Sell
                    };
                    let stake_to = (side == Side::Buy && rng.below(3) == 0)
                        .then(|| HOTKEYS[rng.below(2) as usize]);
                    let from_hotkey = (side == Side::Sell && rng.below(4) == 0)
                        .then(|| HOTKEYS[rng.below(2) as usize]);
                    let on_limit = if rng.below(2) == 0 {
                        OnLimit::Rest
                    } else {
                        OnLimit::Cancel
                    };
                    place_with(who, side, amount, price, stake_to, from_hotkey, on_limit)
                } else if roll < 8 {
                    let offer_id = open[rng.below(open.len() as u64) as usize];
                    let new_amount = if rng.below(5) == 0 { 0 } else { amount };
                    dispatch(
                        who,
                        Call::update_offer {
                            offer_id,
                            new_amount,
                            new_price: price,
                        },
                    )
                } else {
                    let offer_id = open[rng.below(open.len() as u64) as usize];
                    dispatch(who, Call::cancel_offer { offer_id })
                };
                check_invariants(issuance, silt_total, alpha_total);
                fills = trades().len();
                for e in events() {
                    if let Event::Trade { maker, taker, .. } = e {
                        assert_ne!(maker, taker, "a self-trade happened");
                    }
                }
            }
            assert!(fills > 50, "the run should trade ({fills} fills)");

            // Cancel everything: no hold is left anywhere.
            for who in TRADERS {
                for offer_id in AccountOffers::<Test>::get(who) {
                    assert_ok!(dispatch(who, Call::cancel_offer { offer_id }));
                }
                assert_eq!(escrow_held(who), 0);
                assert_eq!(deposit_held(who), 0);
            }
            assert!(Book::<Test>::iter().next().is_none());
            check_invariants(issuance, silt_total, alpha_total);
        });
    }
}
