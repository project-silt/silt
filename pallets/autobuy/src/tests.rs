use super::*;
use crate::mock::*;
use frame_support::{assert_noop, assert_ok};

fn sn(n: u16) -> NetUid {
    NetUid::from(n)
}

fn pct(p: u8) -> Percent {
    Percent::from_percent(p)
}

#[test]
fn plans_are_validated_and_default_to_nothing() {
    new_test_ext().execute_with(|| {
        assert_eq!(payout(1, 1_000_000), 0);
        assert_noop!(
            AutoBuy::set_plan(RuntimeOrigin::signed(1), vec![(sn(1), pct(60)), (sn(2), pct(41))]),
            Error::<Test>::PlanOver100
        );
        assert_noop!(
            AutoBuy::set_plan(RuntimeOrigin::signed(1), vec![(sn(1), pct(10)), (sn(1), pct(10))]),
            Error::<Test>::DuplicateSubnet
        );
        assert_noop!(
            AutoBuy::set_plan(RuntimeOrigin::signed(1), (1..=9).map(|i| (sn(i), pct(1))).collect()),
            Error::<Test>::PlanTooLong
        );
        assert_ok!(AutoBuy::set_plan(RuntimeOrigin::signed(1), vec![(sn(1), pct(30)), (sn(2), pct(20))]));
        assert_eq!(payout(1, 1_000_000), 500_000);
        assert_eq!(Pending::<Test>::get((sn(1), 0, 1)), 300_000);
        assert_eq!(PendingTotal::<Test>::get(sn(2), 0), 200_000);
        assert_ok!(AutoBuy::set_plan(RuntimeOrigin::signed(1), vec![]));
        assert_eq!(payout(1, 1_000_000), 0);
    });
}

#[test]
fn price_cap_is_twap_plus_five_percent_rounded_down() {
    let cap = AutoBuy::price_cap(U64F64::from_num(2)).unwrap();
    assert!(cap.to_fixed() <= U64F64::from_num(2.1));
    assert!(cap.to_fixed() > U64F64::from_num(2.0999));
    assert!(AutoBuy::price_cap(U64F64::from_num(0)).is_none());
    // A very high price still fits a u32 ratio.
    assert!(AutoBuy::price_cap(U64F64::from_num(1_000_000_000u64)).is_some());
}

#[test]
fn thick_book_buys_in_slices_and_splits_pro_rata() {
    new_test_ext().execute_with(|| {
        // Price 1 SILT rao per alpha rao, plenty of asks.
        set_book(1, 1.0, vec![(1.0, 10_000_000)]);
        assert_ok!(AutoBuy::set_plan(RuntimeOrigin::signed(1), vec![(sn(1), pct(100))]));
        assert_ok!(AutoBuy::set_plan(RuntimeOrigin::signed(2), vec![(sn(1), pct(100))]));
        payout(1, 100_000);
        payout(2, 300_000);
        run_to(100); // the period starts; the round opens
        let round = Rounds::<Test>::get(sn(1)).unwrap();
        assert_eq!(round.budget, 400_000);
        run_to(100 + 25);
        // Spread over the window: many slices, none above ~1/20 of the budget plus rounding.
        let calls = BUY_CALLS.with(|c| *c.borrow());
        assert!(calls >= 15, "slices: {calls}");
        assert!(Rounds::<Test>::get(sn(1)).is_none(), "settled");
        assert_eq!(staked(1, 1) + staked(2, 1), 400_000);
        assert_eq!(staked(2, 1), 3 * staked(1, 1));
        // New diversions during the round went to the other bucket.
        assert_eq!(Collecting::<Test>::get(sn(1)), 1);
    });
}

#[test]
fn thin_book_carries_unspent_silt_to_the_next_round() {
    new_test_ext().execute_with(|| {
        set_book(1, 1.0, vec![(1.0, 40_000), (1.5, 1_000_000)]); // only 40k under the cap
        assert_ok!(AutoBuy::set_plan(RuntimeOrigin::signed(1), vec![(sn(1), pct(100))]));
        assert_ok!(AutoBuy::set_plan(RuntimeOrigin::signed(2), vec![(sn(1), pct(100))]));
        payout(1, 100_000);
        payout(2, 100_000);
        run_to(130);
        assert_eq!(staked(1, 1), 20_000);
        assert_eq!(staked(2, 1), 20_000);
        // 160k unspent, carried pro rata into the collecting bucket.
        assert_eq!(Pending::<Test>::get((sn(1), 1, 1)), 80_000);
        assert_eq!(Pending::<Test>::get((sn(1), 1, 2)), 80_000);
        assert_eq!(PendingTotal::<Test>::get(sn(1), 1), 160_000);
        // The asks above the cap were never touched.
        assert_eq!(ASKS.with(|a| a.borrow()[&1][1].1), 1_000_000);
        // Next period: the carried SILT forms the next round.
        set_book(1, 1.0, vec![(1.0, 1_000_000)]);
        run_to(230);
        assert_eq!(staked(1, 1), 100_000);
        assert_eq!(staked(2, 1), 100_000);
    });
}

#[test]
fn no_twap_buys_nothing_and_keeps_the_silt() {
    new_test_ext().execute_with(|| {
        assert_ok!(AutoBuy::set_plan(RuntimeOrigin::signed(1), vec![(sn(3), pct(50))]));
        payout(1, 100_000);
        run_to(130);
        assert_eq!(BUY_CALLS.with(|c| *c.borrow()), 0);
        assert_eq!(staked(1, 3), 0);
        assert_eq!(Pending::<Test>::get((sn(3), 1, 1)), 50_000);
    });
}

#[test]
fn per_block_work_is_bounded() {
    new_test_ext().execute_with(|| {
        for s in 1..=12u16 {
            set_book(s, 1.0, vec![(1.0, 10_000_000)]);
        }
        for who in 1..=5u64 {
            let plan = (1..=8u16).map(|s| (sn(s), pct(10))).collect();
            assert_ok!(AutoBuy::set_plan(RuntimeOrigin::signed(who), plan));
            payout(who, 1_000_000);
        }
        let before = BUY_CALLS.with(|c| *c.borrow());
        run_to(100);
        run_to(101);
        let per_block = BUY_CALLS.with(|c| *c.borrow()) - before;
        assert!(per_block <= 4 * 2, "{per_block} slices in two blocks");
        let w = run_to(200);
        assert!(w.ref_time() <= 4 * 1_000_000 + 2 * 1_000_000_000, "{w:?}");
        for who in 1..=5u64 {
            for s in 1..=8u16 {
                assert_eq!(staked(who, s), 100_000, "who {who} subnet {s}");
            }
        }
    });
}
