#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]

use crate::{mock::*, *};
use frame_support::{
    assert_err, assert_ok,
    traits::{
        GetCallName, OnUnbalanced,
        fungible::{Balanced, Inspect, InspectHold},
    },
    unsigned::ValidateUnsigned,
};
use sp_runtime::{
    Digest,
    traits::{BlakeTwo256, Header as _},
    transaction_validity::TransactionSource,
};
use sp_silt_consensus::{
    BlockEquivocationProof, EmergencyRedraw, SiltPreDigest, Signer, VoteEquivocationProof,
    VoteMessage, context, threshold,
};

type Header = sp_runtime::generic::Header<u64, BlakeTwo256>;

const S0: u64 = 1_000;

fn genesis_hash() -> H256 {
    GenesisHash::<Test>::get()
}

/// Produce block #1 at slot `S0`.
fn start() {
    produce_at(S0);
}

fn new_signer(tag: &str) -> Signer {
    Signer::from_seed(sp_silt_consensus::dev_seed(tag))
}

fn pop(s: &Signer, who: AccountId) -> Box<Signature> {
    let kh = s.key_hash();
    Box::new(s.sign(context::SEAT_POP, &sp_silt_consensus::pop_payload(&genesis_hash(), &who, &kh)))
}

fn bond(who: AccountId, s: &Signer) -> SeatId {
    assert_ok!(SiltSeats::bond_seat(RuntimeOrigin::signed(who), s.public(), pop(s, who)));
    let seat = SeatOf::<Test>::get(who).unwrap();
    remember_seed(seat, 0, *seed_of(s));
    seat
}

thread_local! {
    static SIGNER_SEEDS: std::cell::RefCell<Vec<(H256, [u8; 32])>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn seed_of(s: &Signer) -> &'static [u8; 32] {
    let kh = s.key_hash();
    let seed = SIGNER_SEEDS.with(|v| v.borrow().iter().find(|(k, _)| *k == kh).map(|(_, s)| *s));
    Box::leak(Box::new(seed.expect("signer made with mk_signer")))
}

fn mk_signer(tag: &str) -> Signer {
    let seed = sp_silt_consensus::dev_seed(tag);
    let s = Signer::from_seed(seed);
    SIGNER_SEEDS.with(|v| v.borrow_mut().push((s.key_hash(), seed)));
    s
}

fn check_in_sig(seat: SeatId, window: u32, kg: u16) -> Box<Signature> {
    Box::new(signer(seat, kg).sign(
        context::CHECK_IN,
        &sp_silt_consensus::check_in_payload(&genesis_hash(), seat, window, kg),
    ))
}

fn do_check_in(seat: SeatId, window: u32) -> DispatchResult {
    let kg = Seats::<Test>::get(seat).unwrap().key_gen;
    SiltSeats::check_in(RuntimeOrigin::none(), seat, window, kg, check_in_sig(seat, window, kg))
}

fn now_window() -> u32 {
    SiltSeats::window_of(CurrentSlot::<Test>::get())
}

/// Produce blocks until the current window is `w` (every slot filled).
fn run_to_window(w: u32) {
    let window = Params::<Test>::get().check_in_window;
    let target = S0 + u64::from(w) * window;
    let mut s = last_slot() + 1;
    while s <= target {
        produce_at(s);
        s += 1;
    }
}

/// Produce blocks until the first block of epoch `e` has been produced.
fn run_to_epoch(e: u64) {
    let len = Params::<Test>::get().epoch_length;
    let target = S0 + e * len;
    let mut s = last_slot() + 1;
    while s <= target {
        produce_at(s);
        s += 1;
    }
}

/// Like [`run_to_epoch`], but `seats` check in at every new window on the way.
fn run_to_epoch_checking(e: u64, seats: &[SeatId]) {
    let len = Params::<Test>::get().epoch_length;
    let target = S0 + e * len;
    let mut s = last_slot() + 1;
    while s < target {
        produce_at(s);
        let w = now_window();
        for seat in seats {
            if LastCheckInWindow::<Test>::get(seat).is_none_or(|l| l < w) {
                assert_ok!(do_check_in(*seat, w));
            }
        }
        s += 1;
    }
    produce_at(target);
}

fn status(seat: SeatId) -> SeatStatus {
    Seats::<Test>::get(seat).unwrap().status
}

/// Bond a seat for `who` and run it through probation until it is `Ready`.
fn bond_and_probate(who: AccountId, tag: &str) -> SeatId {
    let s = mk_signer(tag);
    let seat = bond(who, &s);
    let w0 = now_window();
    for i in 0..4u32 {
        if i > 0 {
            run_to_window(w0 + i);
        }
        assert_ok!(do_check_in(seat, w0 + i));
    }
    assert!(matches!(status(seat), SeatStatus::Ready { .. }));
    seat
}

// ------------------------------------------------------------------ bond

#[test]
fn bond_holds_exactly_10_silt() {
    new_test_ext().execute_with(|| {
        start();
        let s = mk_signer("b1");
        let free_before = Balances::balance(&50);
        let seat = bond(50, &s);
        assert_eq!(Balances::balance_on_hold(&HoldReason::SeatBond.into(), &50), BOND);
        assert_eq!(Balances::balance(&50), free_before - BOND);
        assert_eq!(status(seat), SeatStatus::Probation { streak: 0, last_window: None });
        assert!(events().iter().any(|e| matches!(e, Event::SeatBonded { seat: s2, .. } if *s2 == seat)));
    });
}

#[test]
fn second_seat_same_account_fails() {
    new_test_ext().execute_with(|| {
        start();
        bond(50, &mk_signer("a"));
        let s2 = mk_signer("b");
        assert_err!(
            SiltSeats::bond_seat(RuntimeOrigin::signed(50), s2.public(), pop(&s2, 50)),
            Error::<Test>::AlreadyHasSeat
        );
    });
}

#[test]
fn key_reuse_fails() {
    new_test_ext().execute_with(|| {
        start();
        let s = mk_signer("a");
        bond(50, &s);
        assert_err!(
            SiltSeats::bond_seat(RuntimeOrigin::signed(51), s.public(), pop(&s, 51)),
            Error::<Test>::KeyInUse
        );
    });
}

#[test]
fn banned_key_fails() {
    new_test_ext().execute_with(|| {
        start();
        let s = mk_signer("a");
        let seat = bond(50, &s);
        SiltSeats::slash(seat, EquivocationKind::Block, H256::zero(), (0, 0));
        // The key is banned even though KeyOwner still knows it.
        assert!(BannedKeys::<Test>::contains_key(s.key_hash()));
        assert_err!(
            SiltSeats::bond_seat(RuntimeOrigin::signed(51), s.public(), pop(&s, 51)),
            Error::<Test>::KeyBanned
        );
    });
}

#[test]
fn bad_pop_fails() {
    new_test_ext().execute_with(|| {
        start();
        let s = mk_signer("a");
        // A proof made for another account.
        assert_err!(
            SiltSeats::bond_seat(RuntimeOrigin::signed(50), s.public(), pop(&s, 51)),
            Error::<Test>::BadProofOfPossession
        );
    });
}

#[test]
fn wrong_key_length_fails() {
    new_test_ext().execute_with(|| {
        start();
        let s = mk_signer("a");
        let mut k = s.public();
        k.public.truncate(100);
        assert_err!(
            SiltSeats::bond_seat(RuntimeOrigin::signed(50), k, pop(&s, 50)),
            Error::<Test>::BadKeyLength
        );
        let mut k = s.public();
        k.scheme = 7;
        assert_err!(
            SiltSeats::bond_seat(RuntimeOrigin::signed(50), k, pop(&s, 50)),
            Error::<Test>::BadKeyScheme
        );
    });
}

#[test]
fn insufficient_balance_fails() {
    new_test_ext().execute_with(|| {
        start();
        let s = mk_signer("poor");
        assert_err!(
            SiltSeats::bond_seat(RuntimeOrigin::signed(9_999), s.public(), pop(&s, 9_999)),
            Error::<Test>::InsufficientBalance
        );
    });
}

#[test]
fn no_unbond_call_exists() {
    let names = <Call<Test> as GetCallName>::get_call_names();
    // Silt v2: `set_validator_key` registers a validator's ML-DSA-65 key (session-driven mode
    // only); bonds are pallet-staking's.
    assert!(names.iter().all(|n| !n.contains("unbond")
        && (!n.contains("set_") || *n == "set_validator_key")
        && !n.contains("sudo")));
    // `end_guaranteed_seat`: the genesis validator ends its guaranteed seat (review P-1).
    assert_eq!(names.len(), 9);
}

// ------------------------------------------------------------------ probation

#[test]
fn four_consecutive_windows_make_ready() {
    new_test_ext().execute_with(|| {
        start();
        let seat = bond_and_probate(50, "p");
        assert!(events().iter().any(|e| matches!(e, Event::SeatReady { seat: s } if *s == seat)));
    });
}

#[test]
fn gap_resets_streak() {
    new_test_ext().execute_with(|| {
        start();
        let seat = bond(50, &mk_signer("g"));
        let w = now_window();
        assert_ok!(do_check_in(seat, w));
        run_to_window(w + 1);
        assert_ok!(do_check_in(seat, w + 1));
        run_to_window(w + 3); // skip w + 2
        assert_ok!(do_check_in(seat, w + 3));
        assert_eq!(status(seat), SeatStatus::Probation { streak: 1, last_window: Some(w + 3) });
    });
}

#[test]
fn one_check_in_per_window() {
    new_test_ext().execute_with(|| {
        start();
        let seat = bond(50, &mk_signer("o"));
        let w = now_window();
        assert_ok!(do_check_in(seat, w));
        assert_err!(do_check_in(seat, w), Error::<Test>::AlreadyCheckedIn);
        // The next window is allowed early, but only once.
        assert_ok!(do_check_in(seat, w + 1));
        assert_err!(do_check_in(seat, w + 1), Error::<Test>::AlreadyCheckedIn);
    });
}

#[test]
fn stale_window_rejected() {
    new_test_ext().execute_with(|| {
        start();
        let seat = bond(50, &mk_signer("s"));
        run_to_window(3);
        assert_err!(do_check_in(seat, 1), Error::<Test>::WrongWindow);
        assert_err!(do_check_in(seat, 5), Error::<Test>::WrongWindow);
        let kg = 0;
        let bad = check_in_sig(seat, 4, kg);
        assert_err!(
            SiltSeats::check_in(RuntimeOrigin::none(), seat, 3, kg, bad),
            Error::<Test>::BadSignature
        );
    });
}

#[test]
fn check_in_validate_unsigned_tags() {
    new_test_ext().execute_with(|| {
        start();
        let seat = bond(50, &mk_signer("t"));
        let w = now_window();
        let call = Call::check_in { seat, window: w, key_gen: 0, signature: check_in_sig(seat, w, 0) };
        let v = SiltSeats::validate_unsigned(TransactionSource::External, &call).unwrap();
        assert_eq!(v.priority, CHECK_IN_PRIORITY);
        assert_eq!(v.provides, vec![("silt/check-in", (seat, w)).encode()]);
        assert!(v.longevity >= 1 && v.longevity <= 6);
        let bad = Call::check_in { seat, window: w, key_gen: 0, signature: check_in_sig(seat, w + 1, 0) };
        assert!(SiltSeats::validate_unsigned(TransactionSource::External, &bad).is_err());
    });
}

// ------------------------------------------------------------------ admission

#[test]
fn cap_is_max_tenth_or_four() {
    for (e, cap) in [(0, 4), (1, 4), (39, 4), (40, 4), (41, 4), (50, 5), (1_000, 100)] {
        assert_eq!(SiltSeats::admission_cap(e), cap, "E = {e}");
    }
}

#[test]
fn fifo_order() {
    ExtBuilder { epoch: 40, ..Default::default() }.build().execute_with(|| {
        start();
        let seats: Vec<SeatId> = (0..6).map(|i| bond(50 + i, &mk_signer(&format!("f{i}")))).collect();
        let w0 = now_window();
        for k in 0..4u32 {
            if k > 0 {
                run_to_window(w0 + k);
            }
            // Check in in reverse order on the last window so queue order is reversed.
            let order: Vec<SeatId> = if k == 3 { seats.iter().rev().copied().collect() } else { seats.clone() };
            for s in order {
                assert_ok!(do_check_in(s, w0 + k));
            }
        }
        run_to_epoch_checking(1, &seats);
        let admitted: Vec<SeatId> = events()
            .iter()
            .filter_map(|e| match e { Event::SeatAdmitted { seat, .. } => Some(*seat), _ => None })
            .collect();
        // Cap = max(4/10, 4) = 4, in queue (FIFO) order.
        assert_eq!(admitted, vec![seats[5], seats[4], seats[3], seats[2]]);
        assert_eq!(EligibleCount::<Test>::get(), 8);
    });
}

#[test]
fn queued_offline_seat_returns_to_probation() {
    ExtBuilder { epoch: 60, ..Default::default() }.build().execute_with(|| {
        start();
        let seat = bond_and_probate(50, "q");
        // Stay silent for more than 2 windows before the epoch starts.
        run_to_epoch(1);
        assert_eq!(status(seat), SeatStatus::Probation { streak: 0, last_window: None });
        assert!(events().iter().any(|e| matches!(e, Event::SeatReturnedToProbation { .. })));
    });
}

#[test]
fn admissions_span_blocks_at_64() {
    new_test_ext().execute_with(|| {
        start();
        // 100 queued seats, cap 100: two blocks needed.
        for i in 0..100u32 {
            let owner = 1_000 + u64::from(i);
            let seat = NextSeatId::<Test>::get();
            NextSeatId::<Test>::put(seat + 1);
            Seats::<Test>::insert(seat, Seat {
                owner,
                key_gen: 0,
                pending_key_gen: None,
                status: SeatStatus::Ready { queued_at: i },
                bonded_at: 0,
                missed_led_slots: 0,
                missed_vote_sets: 0,
            });
            SeatKeys::<Test>::insert(seat, 0, key_of(seat_seed(1)));
            ReadyQueue::<Test>::insert(i, seat);
            LastCheckInWindow::<Test>::insert(seat, now_window());
        }
        ReadyTail::<Test>::put(100);
        AdmissionCap::<Test>::put(100);
        AdmittedThisEpoch::<Test>::put(0);
        AdmissionsOpen::<Test>::put(true);
        SiltSeats::process_admissions();
        assert_eq!(AdmittedThisEpoch::<Test>::get(), 64);
        SiltSeats::process_admissions();
        assert_eq!(AdmittedThisEpoch::<Test>::get(), 100);
        assert_eq!(EligibleCount::<Test>::get(), 104);
    });
}

// ------------------------------------------------------------------ leader

#[test]
fn leader_is_deterministic() {
    new_test_ext().execute_with(|| {
        start();
        let a: Vec<_> = (S0..S0 + 50).map(|s| SiltSeats::slot_leader(s).unwrap().0).collect();
        let b: Vec<_> = (S0..S0 + 50).map(|s| SiltSeats::slot_leader(s).unwrap().0).collect();
        assert_eq!(a, b);
        // All four seats lead something.
        for seat in 0..4 {
            assert!(a.contains(&seat));
        }
    });
}

#[test]
fn leader_uses_parent_state() {
    ExtBuilder { epoch: 40, ..Default::default() }.build().execute_with(|| {
        start();
        let seat = bond_and_probate(50, "lp");
        // The first block of epoch 1 admits `seat`, but its leader is computed before that.
        let first = S0 + 40;
        let mut s = last_slot() + 1;
        while s < first {
            produce_at(s);
            let w = now_window();
            if LastCheckInWindow::<Test>::get(seat).is_none_or(|l| l < w) {
                assert_ok!(do_check_in(seat, w));
            }
            s += 1;
        }
        let leader_before = SiltSeats::slot_leader(first).unwrap().0;
        assert_ne!(leader_before, seat);
        produce_at(first); // would panic if the runtime used post-admission state
        assert!(status(seat).is_active());
    });
}

#[test]
fn seed_from_last_noted() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 10);
        let c = cert_for(0, 5, &[0, 1, 2, 3]);
        open_block(S0 + 10);
        assert_ok!(SiltSeats::note_finality(RuntimeOrigin::none(), c));
        finish_block();
        run_to_epoch(1);
        let noted = LastNoted::<Test>::get().1;
        assert_eq!(EpochSeeds::<Test>::get(2).unwrap(), SiltSeats::epoch_seed(2, &noted));
        assert_eq!(EpochSeeds::<Test>::get(1).unwrap(), SiltSeats::epoch_seed(1, &genesis_hash()));
    });
}

#[test]
fn skipped_epoch_seed() {
    new_test_ext().execute_with(|| {
        start();
        produce_at(S0 + 1);
        // Jump to epoch 3 (epochs 1 and 2 had no blocks).
        let slot = S0 + 3 * 20 + 1;
        let derived = SiltSeats::seed_for(3);
        produce_at(slot);
        assert_eq!(EpochSeeds::<Test>::get(3), Some(derived));
        assert_eq!(CurrentEpoch::<Test>::get(), 3);
        // A later block of the same epoch sees the same leaders.
        assert!(EpochSeeds::<Test>::get(4).is_some());
        assert_eq!(SiltSeats::seed_for(3), derived);
    });
}

fn chi2(counts: &[u64], expected: f64) -> f64 {
    counts.iter().map(|c| (*c as f64 - expected).powi(2) / expected).sum()
}

#[test]
fn distribution_is_uniform() {
    ExtBuilder { seats: 150, committee: 150, ..Default::default() }.build().execute_with(|| {
        start();
        let mut counts = vec![0u64; 150];
        let slots = 120_000u64;
        for s in S0..S0 + slots {
            counts[SiltSeats::slot_leader(s).unwrap().0 as usize] += 1;
        }
        let x = chi2(&counts, slots as f64 / 150.0);
        // 149 degrees of freedom: p = 0.01 at about 191.
        assert!(x < 191.0, "chi2 = {x}");
    });
}

#[test]
#[should_panic(expected = "block author is not the slot leader")]
fn wrong_author_block_rejected() {
    new_test_ext().execute_with(|| {
        start();
        let leader = SiltSeats::slot_leader(S0 + 1).unwrap().0;
        produce_by(S0 + 1, (leader + 1) % 4, 0);
    });
}

#[test]
#[should_panic(expected = "slot must increase")]
fn same_slot_twice_rejected() {
    new_test_ext().execute_with(|| {
        start();
        produce_at(S0);
    });
}

// ------------------------------------------------------------------ inactivity

/// Produce blocks over `slots`, skipping the slots led by `skip`.
fn produce_skipping(slots: std::ops::Range<u64>, skip: SeatId) -> u32 {
    let mut skipped = 0;
    for s in slots {
        if SiltSeats::slot_leader(s).unwrap().0 == skip {
            skipped += 1;
            continue;
        }
        produce_at(s);
    }
    skipped
}

#[test]
fn three_missed_led_slots_inactive() {
    new_test_ext().execute_with(|| {
        start();
        let mut s = S0 + 1;
        let mut missed = 0;
        while missed < 3 {
            if SiltSeats::slot_leader(s).unwrap().0 == 2 {
                missed += 1;
            } else if missed > 0 || true {
                produce_at(s);
            }
            s += 1;
        }
        // The third miss is counted by the next block.
        while SiltSeats::slot_leader(s).unwrap().0 == 2 {
            s += 1;
        }
        produce_at(s);
        assert!(matches!(status(2), SeatStatus::Inactive { .. }));
        assert_eq!(EligibleCount::<Test>::get(), 3);
        assert!(events().iter().any(|e| matches!(e, Event::SeatInactive { seat: 2, reason: InactiveReason::MissedSlots })));
    });
}

#[test]
fn author_resets_counter() {
    new_test_ext().execute_with(|| {
        start();
        let mut s = S0 + 1;
        let mut missed = 0;
        while missed < 2 {
            if SiltSeats::slot_leader(s).unwrap().0 == 1 {
                missed += 1;
            } else {
                produce_at(s);
            }
            s += 1;
        }
        while SiltSeats::slot_leader(s).unwrap().0 != 1 {
            produce_at(s);
            s += 1;
        }
        assert_eq!(Seats::<Test>::get(1).unwrap().missed_led_slots, 2);
        produce_at(s); // seat 1 authors
        assert_eq!(Seats::<Test>::get(1).unwrap().missed_led_slots, 0);
    });
}

#[test]
fn skipped_slots_capped_at_64() {
    ExtBuilder { seats: 200, committee: 4, epoch: 100_000, ..Default::default() }.build().execute_with(|| {
        start();
        produce_at(S0 + 500);
        let total: u32 = (0..200u32).map(|s| u32::from(Seats::<Test>::get(s).unwrap().missed_led_slots)).sum();
        // Only the last 64 skipped slots count (minus any led by the author itself).
        assert!(total <= 64 && total >= 60, "total = {total}");
    });
}

/// Produce a block at the next slot that notes `cert`.
fn note(cert: FinalityCertificate) -> DispatchResult {
    let s = last_slot() + 1;
    open_block(s);
    let r = SiltSeats::note_finality(RuntimeOrigin::none(), cert);
    finish_block();
    r
}

/// Finalize the current pending change with all members of the current set except `skip`.
fn finalize_pending(skip: &[SeatId]) {
    let (_, at) = PendingChange::<Test>::get().expect("pending");
    let set = CurrentSetId::<Test>::get();
    let members: Vec<SeatId> = Committee::<Test>::get(set).unwrap().iter().map(|m| m.0).filter(|m| !skip.contains(m)).collect();
    let number = (at as u64).max(LastNoted::<Test>::get().0 as u64 + 1) as u32;
    assert_ok!(note(cert_for(set, number, &members)));
}

#[test]
fn missed_vote_sets_two_inactive() {
    new_test_ext().execute_with(|| {
        start();
        // Set 0 = all 4 seats. Seat 3 never signs.
        run_to_epoch(1);
        finalize_pending(&[3]); // set 0 noted without 3, enacts set 1
        assert_eq!(CurrentSetId::<Test>::get(), 1);
        assert_eq!(Seats::<Test>::get(3).unwrap().missed_vote_sets, 1);
        run_to_epoch(2);
        finalize_pending(&[3]);
        assert_eq!(CurrentSetId::<Test>::get(), 2);
        assert!(matches!(status(3), SeatStatus::Inactive { .. }));
        assert_eq!(Seats::<Test>::get(0).unwrap().missed_vote_sets, 0);
    });
}

#[test]
fn stalled_set_punishes_nobody() {
    new_test_ext().execute_with(|| {
        start();
        run_to_epoch(1);
        // Set 0 never noted a certificate; set 1 is pending. Enact set 1 by a cert of set 1.
        let (set1, at) = PendingChange::<Test>::get().unwrap();
        let members: Vec<SeatId> = Committee::<Test>::get(set1).unwrap().iter().map(|m| m.0).collect();
        assert_ok!(note(cert_for(set1, at, &members)));
        assert_eq!(CurrentSetId::<Test>::get(), set1);
        for s in 0..4 {
            assert_eq!(Seats::<Test>::get(s).unwrap().missed_vote_sets, 0);
        }
    });
}

#[test]
fn last_eligible_never_inactive() {
    ExtBuilder { seats: 2, committee: 2, ..Default::default() }.build().execute_with(|| {
        start();
        assert!(SiltSeats::deactivate(0, InactiveReason::MissedSlots));
        assert!(!SiltSeats::deactivate(1, InactiveReason::MissedSlots));
        assert!(status(1).is_active());
        assert_eq!(EligibleCount::<Test>::get(), 1);
    });
}

#[test]
fn inactive_check_in_requeues() {
    new_test_ext().execute_with(|| {
        start();
        assert!(SiltSeats::deactivate(2, InactiveReason::MissedVotes));
        assert_ok!(do_check_in(2, now_window()));
        assert!(matches!(status(2), SeatStatus::Ready { .. }));
        run_to_epoch_checking(1, &[2]);
        assert!(status(2).is_active());
    });
}

// ------------------------------------------------------------------ committee

#[test]
fn draw_size_min_committee_eligible() {
    ExtBuilder { seats: 3, committee: 4, ..Default::default() }.build().execute_with(|| {
        assert_eq!(Committee::<Test>::get(0).unwrap().len(), 3);
    });
    ExtBuilder { seats: 10, committee: 4, ..Default::default() }.build().execute_with(|| {
        let c = Committee::<Test>::get(0).unwrap();
        assert_eq!(c.len(), 4);
        let mut sorted = c.clone().into_inner();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 4);
        assert_eq!(sorted, c.into_inner());
    });
}

#[test]
fn draw_is_uniform() {
    ExtBuilder { seats: 150, committee: 16, ..Default::default() }.build().execute_with(|| {
        let mut counts = vec![0u64; 150];
        let draws = 2_000u64;
        for i in 0..draws {
            let seed = sp_io::hashing::blake2_256(&i.encode());
            for (s, _) in SiltSeats::draw_committee(150, &seed) {
                counts[s as usize] += 1;
            }
        }
        let x = chi2(&counts, (draws * 16) as f64 / 150.0);
        assert!(x < 191.0, "chi2 = {x}");
    });
}

#[test]
fn no_redraw_while_pending() {
    new_test_ext().execute_with(|| {
        start();
        run_to_epoch(1);
        assert_eq!(PendingChange::<Test>::get().unwrap().0, 1);
        run_to_epoch(2);
        assert_eq!(PendingChange::<Test>::get().unwrap().0, 1);
        assert!(Committee::<Test>::get(2).is_none());
    });
}

#[test]
fn threshold_values() {
    assert_eq!([1, 4, 16, 150].map(threshold), [1, 3, 11, 101]);
}

#[test]
fn committee_log_in_header() {
    new_test_ext().execute_with(|| {
        start();
        run_to_epoch(1);
        let digest = System::digest();
        let log = sp_silt_consensus::find_consensus_log(digest.logs()).unwrap();
        let members = SiltSeats::committee(1).unwrap();
        assert_eq!(log, sp_silt_consensus::ConsensusLog::ScheduledChange {
            set_id: 1,
            committee_root: sp_silt_consensus::committee_root(&members),
            size: 4
        });
    });
}

// ------------------------------------------------------------------ note_finality

#[test]
fn valid_cert_101_of_150() {
    ExtBuilder { seats: 150, committee: 150, ..Default::default() }.build().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 5);
        let signers: Vec<SeatId> = (0..101).collect();
        assert_ok!(note(cert_for(0, 3, &signers)));
        assert_eq!(LastNoted::<Test>::get().0, 3);
        let signers: Vec<SeatId> = (0..100).collect();
        assert_err!(note_open(cert_for(0, 4, &signers)), Error::<Test>::CertBelowThreshold);
    });
}

/// Dispatch in a fresh open block without finishing it (for `assert_err!`).
fn note_open(cert: FinalityCertificate) -> DispatchResult {
    SiltSeats::note_finality(RuntimeOrigin::none(), cert)
}

#[test]
fn duplicate_signer_rejected() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 5);
        let mut c = cert_for(0, 3, &[0, 1, 2]);
        c.precommits.push(c.precommits[0].clone());
        assert_err!(note_open(c), Error::<Test>::CertDuplicateSigner);
    });
}

#[test]
fn non_member_rejected() {
    ExtBuilder { seats: 6, committee: 4, ..Default::default() }.build().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 5);
        let members: Vec<SeatId> = Committee::<Test>::get(0).unwrap().iter().map(|m| m.0).collect();
        let outsider = (0..6).find(|s| !members.contains(s)).unwrap();
        let mut c = cert_for(0, 3, &members);
        c.precommits.push(precommit(outsider, 0, 0, 1, System::block_hash(3u64), 3));
        assert_err!(note_open(c), Error::<Test>::CertNonMember);
    });
}

#[test]
fn descendant_precommits_count() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 6);
        let mut c = cert_for(0, 3, &[0, 1]);
        c.precommits.push(precommit(2, 0, 0, 1, System::block_hash(4u64), 4));
        assert_ok!(note(c));
    });
}

#[test]
fn other_fork_precommits_ignored() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 6);
        let mut c = cert_for(0, 3, &[0, 1]);
        c.precommits.push(precommit(2, 0, 0, 1, H256::repeat_byte(9), 4));
        assert_err!(note_open(c.clone()), Error::<Test>::CertBelowThreshold);
        c.precommits.push(precommit(3, 0, 0, 1, System::block_hash(3u64), 3));
        assert_ok!(note(c));
    });
}

#[test]
fn wrong_set_rejected() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 6);
        let mut c = cert_for(0, 3, &[0, 1, 2]);
        c.set_id = 5;
        assert_err!(note_open(c), Error::<Test>::CertWrongSet);
    });
}

#[test]
fn new_set_cert_enacts_pending() {
    new_test_ext().execute_with(|| {
        start();
        run_to_epoch(1);
        let (set1, at) = PendingChange::<Test>::get().unwrap();
        let members: Vec<SeatId> = Committee::<Test>::get(set1).unwrap().iter().map(|m| m.0).collect();
        // A set-1 certificate below the change block is not accepted.
        let below = cert_for(set1, at - 1, &members);
        assert_err!(note_open(below), Error::<Test>::CertWrongSet);
        assert_ok!(note(cert_for(set1, at, &members)));
        assert_eq!(CurrentSetId::<Test>::get(), set1);
        assert!(PendingChange::<Test>::get().is_none());
    });
}

#[test]
fn too_old_rejected() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 6);
        assert_ok!(note(cert_for(0, 4, &[0, 1, 2])));
        assert_err!(note_open(cert_for(0, 3, &[0, 1, 2])), Error::<Test>::CertNotNewer);
        // Not an ancestor: the current block itself.
        let n = System::block_number() as u32;
        let mut c = cert_for(0, n - 1, &[0, 1, 2]);
        c.target_number = n + 1;
        assert_err!(note_open(c), Error::<Test>::CertNotAncestor);
    });
}

#[test]
fn participation_bits() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 6);
        assert_ok!(note(cert_for(0, 3, &[0, 1, 2])));
        assert_eq!(SetParticipation::<Test>::get(0).unwrap().into_inner(), vec![0b0111]);
        assert_ok!(note(cert_for(0, 4, &[1, 2, 3])));
        assert_eq!(SetParticipation::<Test>::get(0).unwrap().into_inner(), vec![0b1111]);
        assert_eq!(SetCertCount::<Test>::get(0), 2);
    });
}

#[test]
fn create_inherent_skips_invalid() {
    use frame_support::inherent::ProvideInherent;
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 6);
        let mut data = sp_inherents::InherentData::new();
        data.put_data(sp_silt_consensus::INHERENT_IDENTIFIER, &cert_for(0, 3, &[0])).unwrap();
        assert!(SiltSeats::create_inherent(&data).is_none());
        let mut data = sp_inherents::InherentData::new();
        data.put_data(sp_silt_consensus::INHERENT_IDENTIFIER, &cert_for(0, 3, &[0, 1, 2])).unwrap();
        assert!(SiltSeats::create_inherent(&data).is_some());
    });
}

// ------------------------------------------------------------------ equivocation

fn sealed(seat: SeatId, kg: u16, slot: u64, extra: u8) -> Header {
    let mut h = Header::new(
        7,
        H256::repeat_byte(extra),
        H256::zero(),
        parent_hash(),
        Digest::default(),
    );
    h.digest_mut().push(SiltPreDigest { slot, seat, key_gen: kg }.to_digest_item());
    let sig = signer(seat, kg).sign(
        context::SEAL,
        &sp_silt_consensus::seal_payload(&genesis_hash(), &h.hash()),
    );
    h.digest_mut().push(sp_silt_consensus::seal_item(&sig));
    h
}

fn block_proof(seat: SeatId, kg: u16) -> BlockEquivocationProof<Header> {
    BlockEquivocationProof { slot: 77, seat, key_gen: kg, first: sealed(seat, kg, 77, 1), second: sealed(seat, kg, 77, 2) }
}

fn total_issuance() -> u64 {
    Balances::total_issuance()
}

#[test]
fn block_equivocation_burns_bond() {
    new_test_ext().execute_with(|| {
        start();
        let before = total_issuance();
        let reporter_before = Balances::balance(&100);
        assert_ok!(SiltSeats::report_block_equivocation(RuntimeOrigin::none(), Box::new(block_proof(1, 0))));
        assert_eq!(total_issuance(), before - BOND);
        assert_eq!(BURNED.with(|b| *b.borrow()), BOND);
        assert!(matches!(status(1), SeatStatus::Slashed { .. }));
        assert_eq!(EligibleCount::<Test>::get(), 3);
        assert!(SeatOf::<Test>::get(2).is_none());
        assert_eq!(Balances::balance_on_hold(&HoldReason::SeatBond.into(), &2), 0);
        assert_eq!(Balances::balance(&100), reporter_before);
        // It never leads again.
        for s in S0..S0 + 200 {
            assert_ne!(SiltSeats::slot_leader(s).unwrap().0, 1);
        }
    });
}

fn vote_proof(seat: SeatId, set: u64, round: u64) -> VoteEquivocationProof {
    let sign = |m: VoteMessage, r: u64| {
        signer(seat, 0).sign(context::FINALITY_VOTE, &sp_silt_consensus::vote_payload(&genesis_hash(), set, r, &m))
    };
    let a = VoteMessage::Precommit(H256::repeat_byte(1), 5);
    let b = VoteMessage::Precommit(H256::repeat_byte(2), 5);
    VoteEquivocationProof { set_id: set, round, seat, first: (a, sign(a, round)), second: (b, sign(b, round)) }
}

#[test]
fn vote_equivocation_burns_bond() {
    new_test_ext().execute_with(|| {
        start();
        let before = total_issuance();
        assert_ok!(SiltSeats::report_vote_equivocation(RuntimeOrigin::none(), Box::new(vote_proof(2, 0, 4))));
        assert_eq!(total_issuance(), before - BOND);
        assert!(matches!(status(2), SeatStatus::Slashed { .. }));
        assert!(events().iter().any(|e| matches!(e, Event::SeatSlashed { seat: 2, kind: EquivocationKind::Vote, .. })));
    });
}

#[test]
fn same_header_twice_not_equivocation() {
    new_test_ext().execute_with(|| {
        start();
        let h = sealed(1, 0, 77, 1);
        let p = BlockEquivocationProof { slot: 77, seat: 1, key_gen: 0, first: h.clone(), second: h };
        assert_err!(SiltSeats::report_block_equivocation(RuntimeOrigin::none(), Box::new(p)), Error::<Test>::InvalidProof);
    });
}

#[test]
fn different_rounds_not_equivocation() {
    new_test_ext().execute_with(|| {
        start();
        let mut p = vote_proof(2, 0, 4);
        let other = vote_proof(2, 0, 5);
        p.second = other.second; // signed for round 5
        assert_err!(SiltSeats::report_vote_equivocation(RuntimeOrigin::none(), Box::new(p)), Error::<Test>::InvalidProof);
    });
}

#[test]
fn report_after_slash_rejected() {
    new_test_ext().execute_with(|| {
        start();
        assert_ok!(SiltSeats::report_block_equivocation(RuntimeOrigin::none(), Box::new(block_proof(1, 0))));
        assert_err!(
            SiltSeats::report_block_equivocation(RuntimeOrigin::none(), Box::new(block_proof(1, 0))),
            Error::<Test>::AlreadySlashed
        );
        assert!(SiltSeats::validate_unsigned(TransactionSource::External, &Call::report_vote_equivocation { proof: Box::new(vote_proof(1, 0, 1)) }).is_err());
    });
}

#[test]
fn equivocation_report_tags() {
    new_test_ext().execute_with(|| {
        start();
        let v = SiltSeats::validate_unsigned(TransactionSource::External, &Call::report_block_equivocation { proof: Box::new(block_proof(1, 0)) }).unwrap();
        // C-M1: the tag is the offence's canonical key, not the reporter or the proof bytes.
        assert_eq!(v.provides, vec![("silt/equivocation", SiltSeats::block_offence_key(1, 77)).encode()]);
        assert_eq!(v.longevity, 64);
    });
}

#[test]
fn old_key_gen_proof_works() {
    new_test_ext().execute_with(|| {
        start();
        // Seat 0 (owner 1) rotates; the old generation still proves equivocation.
        let s = mk_signer("rot0");
        assert_ok!(SiltSeats::rotate_seat_key(RuntimeOrigin::signed(1), s.public(), pop(&s, 1)));
        remember_seed(0, 1, *seed_of(&s));
        run_to_epoch(1);
        assert_eq!(Seats::<Test>::get(0).unwrap().key_gen, 1);
        assert_ok!(SiltSeats::report_block_equivocation(RuntimeOrigin::none(), Box::new(block_proof(0, 0))));
        assert!(BannedKeys::<Test>::contains_key(s.key_hash()));
    });
}

#[test]
fn no_reporter_reward() {
    new_test_ext().execute_with(|| {
        start();
        let issuance = total_issuance();
        let others: Vec<u64> = (1..=300).map(|a| Balances::balance(&a)).collect();
        assert_ok!(SiltSeats::report_block_equivocation(RuntimeOrigin::none(), Box::new(block_proof(3, 0))));
        let after: Vec<u64> = (1..=300).map(|a| Balances::balance(&a)).collect();
        assert_eq!(others, after); // free balances unchanged (the bond was held)
        assert_eq!(total_issuance(), issuance - BOND);
    });
}

#[test]
fn slashed_account_can_rebond_with_new_key() {
    new_test_ext().execute_with(|| {
        start();
        assert_ok!(SiltSeats::report_block_equivocation(RuntimeOrigin::none(), Box::new(block_proof(0, 0))));
        let old = signer(0, 0);
        assert_err!(
            SiltSeats::bond_seat(RuntimeOrigin::signed(1), old.public(), pop(&old, 1)),
            Error::<Test>::KeyBanned
        );
        let s = mk_signer("new-key");
        let seat = bond(1, &s);
        assert_eq!(seat, 4);
        assert_eq!(Balances::balance_on_hold(&HoldReason::SeatBond.into(), &1), BOND);
    });
}

// ------------------------------------------------------------------ emergency

fn redraw_msg() -> (EmergencyRedraw, Box<Signature>) {
    let (num, hash, _) = LastNoted::<Test>::get();
    let nonce = EmergencyNonce::<Test>::get();
    let msg = EmergencyRedraw { nonce, finalized_number: num, finalized_hash: hash };
    let sig = Box::new(emergency_signer().sign(
        context::EMERGENCY_REDRAW,
        &sp_silt_consensus::emergency_payload(&genesis_hash(), nonce, num, &hash),
    ));
    (msg, sig)
}

fn redraw() -> DispatchResult {
    let (msg, sig) = redraw_msg();
    SiltSeats::emergency_redraw(RuntimeOrigin::none(), msg, sig)
}

#[test]
fn rejected_before_stall() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 49);
        assert_err!(redraw(), Error::<Test>::NotStalled);
    });
}

#[test]
fn accepted_after_stall() {
    ExtBuilder { seats: 6, committee: 4, epoch: 1_000, ..Default::default() }.build().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 51);
        assert_ok!(redraw());
        let (set, enact_at, _) = PendingForced::<Test>::get().unwrap();
        assert_eq!(set, 1);
        assert_eq!(enact_at, System::block_number() as u32 + FORCED_CHANGE_DELAY);
        let log = sp_silt_consensus::find_consensus_log(System::digest().logs()).unwrap();
        assert!(matches!(log, sp_silt_consensus::ConsensusLog::ForcedChange { set_id: 1, .. }));
        produce_range(S0 + 51, S0 + 61);
        assert_eq!(CurrentSetId::<Test>::get(), 1);
        assert!(PendingForced::<Test>::get().is_none());
        assert_eq!(LastForced::<Test>::get().unwrap().0, 1);
    });
}

#[test]
fn bad_nonce_rejected() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 51);
        let (mut msg, sig) = redraw_msg();
        msg.nonce = 3;
        assert_err!(SiltSeats::emergency_redraw(RuntimeOrigin::none(), msg, sig), Error::<Test>::BadNonce);
        let (msg, _) = redraw_msg();
        let wrong = Box::new(new_signer("not-emergency").sign(context::EMERGENCY_REDRAW, b"x"));
        assert_err!(SiltSeats::emergency_redraw(RuntimeOrigin::none(), msg, wrong), Error::<Test>::BadEmergencySignature);
    });
}

#[test]
fn replay_rejected() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 51);
        let (msg, sig) = redraw_msg();
        assert_ok!(SiltSeats::emergency_redraw(RuntimeOrigin::none(), msg.clone(), sig.clone()));
        let r = SiltSeats::emergency_redraw(RuntimeOrigin::none(), msg, sig);
        assert!(r == Err(Error::<Test>::BadNonce.into()) || r == Err(Error::<Test>::NotStalled.into()));
    });
}

#[test]
fn pool_tells_why_a_redraw_is_refused() {
    use sp_runtime::transaction_validity::InvalidTransaction as I;
    new_test_ext().execute_with(|| {
        start();
        let (msg, signature) = redraw_msg();
        let call = Call::emergency_redraw { msg: msg.clone(), signature: signature.clone() };
        assert_eq!(SiltSeats::validate_unsigned(TransactionSource::External, &call), Err(I::Custom(1).into()));
        produce_range(S0 + 1, S0 + 51);
        let (msg, signature) = redraw_msg();
        let stale = EmergencyRedraw { nonce: msg.nonce + 1, ..msg.clone() };
        let call = Call::emergency_redraw { msg: stale, signature: signature.clone() };
        assert_eq!(SiltSeats::validate_unsigned(TransactionSource::External, &call), Err(I::Custom(2).into()));
        let mut bad = (*signature).clone();
        bad.0[0] ^= 1;
        let call = Call::emergency_redraw { msg, signature: Box::new(bad) };
        assert_eq!(SiltSeats::validate_unsigned(TransactionSource::External, &call), Err(I::BadProof.into()));
    });
}

#[test]
fn second_redraw_needs_new_stall() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 51);
        assert_ok!(redraw());
        produce_range(S0 + 51, S0 + 90);
        assert_err!(redraw(), Error::<Test>::NotStalled);
        produce_range(S0 + 90, S0 + 102);
        assert_ok!(redraw());
        assert_eq!(EmergencyNonce::<Test>::get(), 2);
    });
}

#[test]
fn committee_only_recent_producers() {
    ExtBuilder { seats: 8, committee: 8, epoch: 1_000, recent: 20, ..Default::default() }.build().execute_with(|| {
        start();
        // Seats 5, 6 and 7 stop producing: their slots are empty from here on. Keep the
        // stall short of making them inactive by resetting their counters.
        let mut s = S0 + 1;
        while s < S0 + 60 {
            let l = SiltSeats::slot_leader(s).unwrap().0;
            if l < 5 {
                produce_at(s);
            }
            for x in 5..8 {
                Seats::<Test>::mutate(x, |seat| seat.as_mut().unwrap().missed_led_slots = 0);
            }
            s += 1;
        }
        assert_ok!(redraw());
        let (set, _, _) = PendingForced::<Test>::get().unwrap();
        let members: Vec<SeatId> = Committee::<Test>::get(set).unwrap().iter().map(|m| m.0).collect();
        assert!(!members.is_empty());
        for m in &members {
            assert!(*m < 5, "member {m} did not produce recently");
        }
    });
}

#[test]
fn no_other_effect() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 51);
        let before: std::collections::BTreeMap<Vec<u8>, Vec<u8>> = storage_snapshot();
        let issuance = total_issuance();
        open_block(S0 + 51);
        let before_call = storage_snapshot();
        assert_ok!(redraw());
        let after = storage_snapshot();
        finish_block();
        let _ = before;
        assert_eq!(total_issuance(), issuance + 0);
        let changed: Vec<Vec<u8>> = after
            .iter()
            .filter(|(k, v)| before_call.get(*k) != Some(*v))
            .map(|(k, _)| k.clone())
            .chain(before_call.keys().filter(|k| !after.contains_key(*k)).cloned())
            .collect();
        let allowed = [
            storage_prefix(b"Committee"),
            storage_prefix(b"PendingForced"),
            storage_prefix(b"PendingChange"),
            storage_prefix(b"EmergencyNonce"),
            storage_prefix(b"LastEmergencySlot"),
        ];
        let system = sp_io::hashing::twox_128(b"System");
        for k in changed {
            if k.starts_with(&system) {
                continue; // events, digest (the consensus log)
            }
            assert!(allowed.iter().any(|p| k.starts_with(p)), "unexpected change at {}", hex(&k));
        }
    });
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn storage_prefix(item: &[u8]) -> Vec<u8> {
    let mut p = sp_io::hashing::twox_128(b"SiltSeats").to_vec();
    p.extend_from_slice(&sp_io::hashing::twox_128(item));
    p
}

fn storage_snapshot() -> std::collections::BTreeMap<Vec<u8>, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut key = Vec::new();
    while let Some(next) = sp_io::storage::next_key(&key) {
        if let Some(v) = sp_io::storage::get(&next) {
            out.insert(next.clone(), v.to_vec());
        }
        key = next;
    }
    out
}

// ------------------------------------------------------------------ rewards

fn route(amount: u64) {
    RewardSink::<Test>::on_unbalanced(Balances::issue(amount));
}

fn pot() -> u64 {
    Balances::balance(&SiltSeats::pot_account())
}

fn conserved() -> bool {
    TotalRouted::<Test>::get() == TotalPaid::<Test>::get() + pot() - ED
}

#[test]
fn split_equal_among_seen() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 19);
        route(4_000);
        let before: Vec<u64> = (1..=4).map(|a| Balances::balance(&a)).collect();
        run_to_epoch(1);
        let after: Vec<u64> = (1..=4).map(|a| Balances::balance(&a)).collect();
        for i in 0..4 {
            assert_eq!(after[i] - before[i], 1_000, "seat {i}");
        }
        assert!(conserved());
    });
}

#[test]
fn fees_go_to_pot() {
    new_test_ext().execute_with(|| {
        start();
        let issuance = total_issuance();
        route(123);
        assert_eq!(EpochPot::<Test>::get(0), 123);
        assert_eq!(pot(), ED + 123);
        assert_eq!(total_issuance(), issuance + 123);
    });
}

#[test]
fn dust_carries_forward() {
    ExtBuilder { seats: 3, committee: 3, ..Default::default() }.build().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 19);
        route(1_001);
        run_to_epoch(1);
        // 1,001 / 3 = 333, dust 2.
        assert!(events().iter().any(|e| matches!(e, Event::EpochRewarded { epoch: 0, seats: 3, per_seat: 333, dust: 2 })));
        assert_eq!(EpochPot::<Test>::get(1), 2);
        assert!(conserved());
    });
}

#[test]
fn zero_active_rolls_pot() {
    new_test_ext().execute_with(|| {
        start();
        // Clear the active list of epoch 0 by hand (nobody seen).
        let _ = EpochActive::<Test>::clear_prefix(0, 100, None);
        EpochActiveCount::<Test>::remove(0);
        for s in 0..4 {
            LastSeenEpoch::<Test>::remove(s);
        }
        route(500);
        SiltSeats::queue_payout(0, 1);
        CurrentEpoch::<Test>::put(1);
        SiltSeats::process_payouts();
        assert_eq!(EpochPot::<Test>::get(1), 500);
        assert!(conserved());
    });
}

#[test]
fn slashed_skipped() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 19);
        route(4_000);
        SiltSeats::slash(1, EquivocationKind::Block, H256::zero(), (0, 0));
        let b2 = Balances::balance(&2);
        run_to_epoch(1);
        assert_eq!(Balances::balance(&2), b2);
        assert!(EpochPot::<Test>::get(2) >= 1_000 || EpochPot::<Test>::get(1) >= 1_000);
        assert!(conserved());
    });
}

#[test]
fn batched_payout_256() {
    ExtBuilder { seats: 300, committee: 4, epoch: 20, ..Default::default() }.build().execute_with(|| {
        start();
        for s in 0..300 {
            SiltSeats::mark_seen(s, 0);
        }
        route(300_000);
        run_to_epoch(1);
        // First block of epoch 1 pays 256; the next pays the rest.
        assert!(PayoutCursor::<Test>::get().is_some_and(|(e, idx, _)| e == 0 && idx == 256));
        produce_at(last_slot() + 1);
        assert!(PayoutCursor::<Test>::get().is_none());
        assert_eq!(TotalPaid::<Test>::get(), 300_000);
        assert!(conserved());
    });
}

#[test]
fn conservation_invariant() {
    use proptest::prelude::*;
    let mut runner = proptest::test_runner::TestRunner::new(proptest::test_runner::Config {
        cases: 12,
        ..Default::default()
    });
    runner
        .run(&proptest::collection::vec((0u8..4, 0u64..10_000, 1u64..4), 20..80), |ops| {
            new_test_ext().execute_with(|| {
                start();
                for (op, amount, gap) in ops {
                    match op {
                        0 | 1 => {
                            let s = last_slot() + gap;
                            produce_at(s);
                        }
                        2 => route(amount),
                        _ => {
                            let seat = (amount % 4) as u32;
                            if EligibleCount::<Test>::get() > 1 {
                                SiltSeats::slash(seat, EquivocationKind::Vote, H256::zero(), (0, 0));
                            }
                        }
                    }
                    prop_assert!(conserved());
                }
                Ok(())
            })
        })
        .unwrap();
}

// ------------------------------------------------------------------ keys

#[test]
fn rotation_next_epoch() {
    new_test_ext().execute_with(|| {
        start();
        let s = mk_signer("r1");
        assert_ok!(SiltSeats::rotate_seat_key(RuntimeOrigin::signed(1), s.public(), pop(&s, 1)));
        remember_seed(0, 1, *seed_of(&s));
        assert_eq!(Seats::<Test>::get(0).unwrap().key_gen, 0);
        assert_eq!(Seats::<Test>::get(0).unwrap().pending_key_gen, Some((1, 1)));
        run_to_epoch(1);
        assert_eq!(Seats::<Test>::get(0).unwrap().key_gen, 1);
        // Blocks keep flowing with the new key generation.
        produce_range(last_slot() + 1, last_slot() + 20);
    });
}

#[test]
fn rotation_cooldown() {
    new_test_ext().execute_with(|| {
        start();
        let s = mk_signer("c1");
        assert_ok!(SiltSeats::rotate_seat_key(RuntimeOrigin::signed(1), s.public(), pop(&s, 1)));
        let s2 = mk_signer("c2");
        assert_err!(
            SiltSeats::rotate_seat_key(RuntimeOrigin::signed(1), s2.public(), pop(&s2, 1)),
            Error::<Test>::RotationPending
        );
        remember_seed(0, 1, *seed_of(&s));
        run_to_epoch(1);
        assert_err!(
            SiltSeats::rotate_seat_key(RuntimeOrigin::signed(1), s2.public(), pop(&s2, 1)),
            Error::<Test>::RotationCooldown
        );
        run_to_epoch(2);
        assert_ok!(SiltSeats::rotate_seat_key(RuntimeOrigin::signed(1), s2.public(), pop(&s2, 1)));
    });
}

#[test]
fn committee_keeps_drawn_key_gen() {
    new_test_ext().execute_with(|| {
        start();
        let s = mk_signer("k1");
        assert_ok!(SiltSeats::rotate_seat_key(RuntimeOrigin::signed(1), s.public(), pop(&s, 1)));
        remember_seed(0, 1, *seed_of(&s));
        // Set 0 was drawn with generation 0.
        run_to_epoch(1);
        let c0 = Committee::<Test>::get(0).unwrap();
        assert!(c0.contains(&(0, 0)));
        let keyed = SiltSeats::committee(0).unwrap();
        assert_eq!(keyed.iter().find(|m| m.0 == 0).unwrap().2, signer(0, 0).public());
        // Set 1 (drawn at the start of epoch 1, after the rotation) uses generation 1.
        assert!(Committee::<Test>::get(1).unwrap().contains(&(0, 1)));
    });
}

#[test]
fn timestamp_must_match_slot() {
    use frame_support::traits::OnTimestampSet;
    new_test_ext().execute_with(|| {
        open_block(S0);
        SiltSeats::on_timestamp_set(S0 * SLOT_MS + 5);
        let r = std::panic::catch_unwind(|| SiltSeats::on_timestamp_set((S0 + 1) * SLOT_MS));
        assert!(r.is_err());
    });
}

#[test]
fn unconfigured_genesis_builds_no_seats() {
    use sp_runtime::BuildStorage;
    let cfg = crate::GenesisConfig::<Test>::default();
    assert!(cfg.is_unconfigured());
    let mut ext: sp_io::TestExternalities = cfg.build_storage().unwrap().into();
    ext.execute_with(|| {
        assert_eq!(EligibleCount::<Test>::get(), 0);
        assert!(Committee::<Test>::get(0).is_none());
    });
}

#[test]
#[should_panic(expected = "genesis needs at least one initial or founding seat")]
fn configured_genesis_without_seats_fails() {
    use sp_runtime::BuildStorage;
    let cfg = crate::GenesisConfig::<Test> { epoch_length: 1_200, ..Default::default() };
    assert!(!cfg.is_unconfigured());
    let _ = cfg.build_storage();
}

// ------------------------------------------------------------------ founding seats

fn bond_held(who: AccountId) -> u64 {
    Balances::balance_on_hold(&HoldReason::SeatBond.into(), &who)
}

#[test]
fn founding_seats_skip_probation_and_cap() {
    let founders: Vec<(AccountId, bool)> = (101..=120).map(|o| (o, true)).collect();
    ExtBuilder { seats: 4, founding: founders, ..Default::default() }.build().execute_with(|| {
        // Genesis: all 24 seats eligible at once, none admitted through the queue.
        assert_eq!(EligibleCount::<Test>::get(), 24);
        for o in 101..=120u64 {
            let seat = SeatOf::<Test>::get(o).unwrap();
            assert!(status(seat).is_active());
            assert_eq!(bond_held(o), BOND);
        }
        start();
        run_to_epoch(1);
        let cap = AdmissionCap::<Test>::get();
        let admitted_before = AdmittedThisEpoch::<Test>::get();
        // Mid-epoch import (the v2 migration path): Active at once, cap untouched.
        for o in 150..160u64 {
            let seat = SiltSeats::import_founding_seat(o, Some(signer_of_owner(o).public()), 7).unwrap();
            assert!(status(seat).is_active());
            assert_eq!(Seats::<Test>::get(seat).unwrap().bonded_at, 7);
            assert_eq!(bond_held(o), BOND);
        }
        assert_eq!(EligibleCount::<Test>::get(), 34);
        assert_eq!(AdmittedThisEpoch::<Test>::get(), admitted_before);
        assert_eq!(AdmissionCap::<Test>::get(), cap);
        // One seat per account still holds, both ways.
        assert_err!(SiltSeats::import_founding_seat(150, None, 7), Error::<Test>::AlreadyHasSeat);
        let s = mk_signer("founder-again");
        assert_err!(
            SiltSeats::bond_seat(RuntimeOrigin::signed(101), s.public(), pop(&s, 101)),
            Error::<Test>::AlreadyHasSeat
        );
        // A key already in use cannot be imported twice.
        assert_err!(
            SiltSeats::import_founding_seat(170, Some(signer_of_owner(150).public()), 7),
            Error::<Test>::KeyInUse
        );
        assert_eq!(bond_held(170), 0);
        // The new seats are drawn from the next epoch on.
        run_to_epoch(3);
        assert!(EligibleCount::<Test>::get() >= 34);
    });
}

#[test]
fn keyless_founding_seat_is_skipped_until_it_registers_a_key() {
    ExtBuilder { seats: 4, founding: vec![(101, false)], ..Default::default() }.build().execute_with(|| {
        let seat = SeatOf::<Test>::get(101).unwrap();
        assert!(matches!(status(seat), SeatStatus::Inactive { .. }));
        assert_eq!(EligibleCount::<Test>::get(), 4);
        assert_eq!(bond_held(101), BOND);
        assert!(SeatKeys::<Test>::get(seat, 0).is_none());
        start();
        // Never a leader, never drawn.
        for slot in S0 + 1..S0 + 200 {
            assert_ne!(SiltSeats::slot_leader(slot).unwrap().0, seat);
        }
        run_to_epoch(2);
        for set in 0..=CurrentSetId::<Test>::get() {
            if let Some(c) = Committee::<Test>::get(set) {
                assert!(c.iter().all(|(s, _)| *s != seat));
            }
        }
        // It cannot check in without a key.
        assert_err!(
            SiltSeats::check_in(RuntimeOrigin::none(), seat, now_window(), 0, Box::new(signer_of_owner(101).sign(context::CHECK_IN, b"x"))),
            Error::<Test>::StaleKey
        );
        // Register a key (proof of possession required), effective at once as generation 0.
        let key = signer_of_owner(101);
        let bad = mk_signer("not-101");
        assert_err!(
            SiltSeats::rotate_seat_key(RuntimeOrigin::signed(101), key.public(), pop(&bad, 101)),
            Error::<Test>::BadProofOfPossession
        );
        assert_ok!(SiltSeats::rotate_seat_key(RuntimeOrigin::signed(101), key.public(), pop(&key, 101)));
        assert!(events().iter().any(|e| matches!(e, Event::SeatKeyRegistered { seat: s, .. } if *s == seat)));
        let st = Seats::<Test>::get(seat).unwrap();
        assert_eq!((st.key_gen, st.pending_key_gen), (0, None));
        remember_seed(seat, 0, seat_seed(101));
        // First check-in within the founding window: queued for the next epoch start, outside
        // the normal queue (DESIGN.md "Founding seats").
        let eligible = EligibleCount::<Test>::get();
        let epoch = CurrentEpoch::<Test>::get();
        assert_ok!(do_check_in(seat, now_window()));
        assert_eq!(status(seat), SeatStatus::Ready { queued_at: FOUNDING_QUEUED });
        assert!(FoundingDeadline::<Test>::get(seat).is_none());
        // Not eligible for the rest of this epoch, whatever happens in it.
        run_to_window(now_window() + 1);
        assert_eq!(CurrentEpoch::<Test>::get(), epoch);
        assert_eq!(EligibleCount::<Test>::get(), eligible);
        assert!(!status(seat).is_active());
        // Joins at the next epoch start, without counting against the cap.
        run_to_epoch(epoch + 1);
        assert!(status(seat).is_active());
        assert_eq!(EligibleCount::<Test>::get(), eligible + 1);
        assert_eq!(AdmittedThisEpoch::<Test>::get(), 0);
        assert!(events().iter().any(|e| matches!(e, Event::FoundingSeatActivated { seat: s, epoch: ep } if *s == seat && *ep == epoch + 1)));
        // Drawn and leading like any active seat from then on.
        run_to_epoch_checking(epoch + 3, &[seat]);
        assert!(status(seat).is_active());
        assert_eq!(bond_held(101), BOND);
    });
}

fn register_founding_key(owner: AccountId) -> SeatId {
    let seat = SeatOf::<Test>::get(owner).unwrap();
    let key = signer_of_owner(owner);
    assert_ok!(SiltSeats::rotate_seat_key(RuntimeOrigin::signed(owner), key.public(), pop(&key, owner)));
    remember_seed(seat, 0, seat_seed(owner));
    seat
}

#[test]
fn founding_fast_path_is_used_exactly_once() {
    ExtBuilder { seats: 4, founding: vec![(101, false)], ..Default::default() }.build().execute_with(|| {
        let seat = SeatOf::<Test>::get(101).unwrap();
        assert_eq!(FoundingDeadline::<Test>::get(seat), Some(FOUNDING_KEY_WINDOW));
        start();
        register_founding_key(101);
        assert_ok!(do_check_in(seat, now_window()));
        run_to_epoch(1);
        assert!(status(seat).is_active());
        // Deactivated later: the fast path is gone; it queues under the normal rules.
        assert!(SiltSeats::deactivate(seat, InactiveReason::MissedSlots));
        run_to_window(now_window() + 1);
        assert_ok!(do_check_in(seat, now_window()));
        assert!(matches!(status(seat), SeatStatus::Ready { queued_at } if queued_at != FOUNDING_QUEUED));
        assert_eq!(FoundingTail::<Test>::get(), 1);
    });
}

#[test]
fn founding_seats_above_the_cap_all_join_at_one_boundary() {
    let founders: Vec<(AccountId, bool)> = (101..=112).map(|o| (o, false)).collect();
    ExtBuilder { seats: 4, founding: founders, ..Default::default() }.build().execute_with(|| {
        start();
        let seats: Vec<SeatId> = (101..=112).map(register_founding_key).collect();
        for seat in &seats {
            assert_ok!(do_check_in(*seat, now_window()));
        }
        assert!(AdmissionCap::<Test>::get() < seats.len() as u32);
        run_to_epoch(1);
        for seat in &seats {
            assert!(status(*seat).is_active());
        }
        assert_eq!(EligibleCount::<Test>::get(), 4 + seats.len() as u32);
        assert_eq!(AdmittedThisEpoch::<Test>::get(), 0);
        // The cap of the epoch they joined is computed after them, as for genesis seats.
        assert_eq!(AdmissionCap::<Test>::get(), SiltSeats::admission_cap(16));
    });
}

#[test]
fn a_slashed_queued_founding_seat_is_skipped() {
    ExtBuilder { seats: 4, founding: vec![(101, false)], ..Default::default() }.build().execute_with(|| {
        start();
        let seat = register_founding_key(101);
        assert_ok!(do_check_in(seat, now_window()));
        Seats::<Test>::mutate(seat, |s| s.as_mut().unwrap().status = SeatStatus::Slashed { at: 1 });
        run_to_epoch(1);
        assert!(status(seat).is_slashed());
        assert_eq!(EligibleCount::<Test>::get(), 4);
        assert_eq!(FoundingHead::<Test>::get(), 1);
    });
}

#[test]
fn founding_fast_path_closes_at_the_window_edge() {
    // The deadline is checked at check-in time. Key registered inside the window but first
    // check-in only after it: normal rules.
    ExtBuilder { seats: 4, founding: vec![(101, false), (102, false)], ..Default::default() }.build().execute_with(|| {
        start();
        let late = register_founding_key(101);
        let edge = register_founding_key(102);
        // Last epoch of the window: still the founding path (joins at the next boundary).
        run_to_epoch(FOUNDING_KEY_WINDOW - 1);
        assert_eq!(CurrentEpoch::<Test>::get(), FOUNDING_KEY_WINDOW - 1);
        assert_ok!(do_check_in(edge, now_window()));
        assert_eq!(status(edge), SeatStatus::Ready { queued_at: FOUNDING_QUEUED });
        // First epoch after the window: queued under the cap like any inactive seat.
        run_to_epoch(FOUNDING_KEY_WINDOW);
        assert!(status(edge).is_active());
        assert_ok!(do_check_in(late, now_window()));
        assert!(matches!(status(late), SeatStatus::Ready { queued_at } if queued_at != FOUNDING_QUEUED));
        assert!(FoundingDeadline::<Test>::get(late).is_none());
        assert!(!events().iter().any(|e| matches!(e, Event::FoundingSeatActivated { seat: s, .. } if *s == late)));
    });
}

#[test]
fn keyed_founding_and_bonded_seats_have_no_fast_path() {
    ExtBuilder { seats: 4, founding: vec![(101, true)], ..Default::default() }.build().execute_with(|| {
        let founder = SeatOf::<Test>::get(101).unwrap();
        assert!(FoundingDeadline::<Test>::get(founder).is_none());
        start();
        let s = mk_signer("bonder-200");
        let seat = bond(200, &s);
        assert!(FoundingDeadline::<Test>::get(seat).is_none());
        // A bonded seat still goes through probation.
        assert_ok!(do_check_in(seat, now_window()));
        assert!(matches!(status(seat), SeatStatus::Probation { .. }));
    });
}

#[test]
fn many_founding_seats_draw_a_full_committee_in_epoch_0() {
    let founders: Vec<(AccountId, bool)> = (2..=181).map(|o| (o, true)).collect();
    ExtBuilder { seats: 1, committee: 150, founding: founders, ..Default::default() }.build().execute_with(|| {
        assert_eq!(EligibleCount::<Test>::get(), 181);
        assert_eq!(Committee::<Test>::get(0).unwrap().len(), 150);
        start();
        assert_eq!(AdmittedThisEpoch::<Test>::get(), 0);
    });
}

#[test]
#[should_panic(expected = "at least one initial or founding seat with a key")]
fn genesis_with_only_keyless_founders_panics() {
    ExtBuilder { seats: 0, founding: vec![(5, false)], ..Default::default() }.build();
}

// ------------------------------------------------------------------ inherent dispatch path

#[test]
fn note_finality_passes_pre_dispatch_but_not_the_pool() {
    new_test_ext().execute_with(|| {
        start();
        produce_range(S0 + 1, S0 + 4);
        let call = Call::<Test>::note_finality { cert: cert_for(0, 2, &[0, 1, 2]) };
        // In a block (the inherent path) it is accepted ...
        assert_ok!(<SiltSeats as ValidateUnsigned>::pre_dispatch(&call));
        // ... but never from the pool.
        assert!(SiltSeats::validate_unsigned(TransactionSource::External, &call).is_err());
        // Other unsigned calls are still fully checked at pre-dispatch.
        let bad = Call::<Test>::check_in { seat: 0, window: 999, key_gen: 0, signature: check_in_sig(0, 999, 0) };
        assert!(<SiltSeats as ValidateUnsigned>::pre_dispatch(&bad).is_err());
    });
}

#[test]
fn no_seat_rotates_to_a_public_dev_key_on_a_real_chain() {
    // R-M3: anyone can recompute a dev key's seed. On a chain migrated from v1 (genesis holds
    // the predecessor record) such a key is refused; a dev chain still accepts it.
    new_test_ext().execute_with(|| {
        start();
        let dev = Signer::from_seed(sp_silt_consensus::dev_seed("//Two"));
        frame_support::storage::unhashed::put_raw(crate::PREDECESSOR_KEY, &[1]);
        assert_err!(SiltSeats::rotate_seat_key(RuntimeOrigin::signed(1), dev.public(), pop(&dev, 1)), Error::<Test>::DevKey);
        frame_support::storage::unhashed::kill(crate::PREDECESSOR_KEY);
        assert_ok!(SiltSeats::rotate_seat_key(RuntimeOrigin::signed(1), dev.public(), pop(&dev, 1)));
    });
}

#[test]
fn a_banned_key_leaves_its_slots_empty_unless_every_key_is_banned() {
    // C-L2 and R-H1 (W7 second re-check and review): a seat whose current key is banned leads
    // none of its slots, and they are NOT handed to another seat (that would let a deliberate
    // double-signer steer leadership). Only if every eligible key is banned does the drawn
    // seat lead anyway, so the chain never halts for good.
    new_test_ext().execute_with(|| {
        start();
        let count = EligibleCount::<Test>::get();
        assert!(count >= 2);
        let ban = |seat: SeatId| {
            let kg = Seats::<Test>::get(seat).unwrap().key_gen;
            BannedKeys::<Test>::insert(SeatKeys::<Test>::get(seat, kg).unwrap().key_hash(), ());
        };
        let before: Vec<_> = (S0..S0 + 500).map(|s| SiltSeats::slot_leader(s).unwrap().0).collect();
        assert!(before.contains(&1));
        ban(1);
        assert!(SiltSeats::current_key_banned(1));
        for (i, slot) in (S0..S0 + 500).enumerate() {
            let now = SiltSeats::slot_leader(slot).map(|l| l.0);
            if before[i] == 1 {
                assert_eq!(now, None, "seat 1's slots stay empty");
            } else {
                assert_eq!(now, Some(before[i]), "no other seat's schedule changes");
            }
        }
        for position in 0..count {
            ban(Eligible::<Test>::get(position).unwrap());
        }
        for (i, slot) in (S0..S0 + 500).enumerate() {
            assert_eq!(SiltSeats::slot_leader(slot).map(|l| l.0), Some(before[i]), "all banned: the drawn seat leads");
        }
        // R-M5: within its set the banned key still counts, so certificates that carry its
        // precommit keep verifying; the ban applies from the next set.
        let kg = Seats::<Test>::get(1).unwrap().key_gen;
        let keyed = SiltSeats::committee_with_keys(&[(1, kg)]);
        assert_eq!(keyed[0].2, SeatKeys::<Test>::get(1, kg).unwrap());
    });
}

// ------------------------------------------------------------------ automatic stall recovery
// silt/NPOS.md deviation 14, W7 SR-1 to SR-5 (rc12).

const STALL: u64 = 60;
const WINDOW: u64 = 40;
const LONG: u64 = 300;
const GAP: u64 = 100;

fn rules() -> crate::StallRules {
    crate::StallRules {
        stall_slots: STALL,
        long_stall_slots: LONG,
        window_slots: WINDOW,
        min_blocks_since_noted: 30,
        min_blocks_in_window: 10,
        repeat_gap_slots: GAP,
    }
}

/// `seats` validators in session-driven mode (as `on_new_session` sets them), stall recovery
/// on with `r`, starting at block `from` (2,592,000 = day 90).
fn stall_chain_with(seats: u64, from: u64, r: crate::StallRules) -> sp_io::TestExternalities {
    let mut ext = ExtBuilder { seats, committee: seats as u32, epoch: 10_000, emergency: false, ..Default::default() }.build();
    ext.execute_with(|| {
        AutoStall::set(Some(r));
        RecentSessions::set(None);
        System::set_block_number(from);
        start();
        SessionMode::set(true);
        let owners: Vec<AccountId> = (1..=seats).collect();
        SiltSeats::set_session_validators(&owners);
    });
    ext
}

fn stall_chain(seats: u64, from: u64) -> sp_io::TestExternalities {
    stall_chain_with(seats, from, rules())
}

/// A new session of `owners`, with seats `sit_out` sitting it out (C-M2: as if they kept
/// missing slots). The session's validators are still all of `owners`.
fn new_session(owners: &[AccountId], sit_out: &[SeatId]) {
    let _ = SitOutNextSession::<Test>::clear(u32::MAX, None);
    for s in sit_out {
        SitOutNextSession::<Test>::insert(s, ());
    }
    SiltSeats::set_session_validators(owners);
}

fn stall_events() -> Vec<Event<Test>> {
    System::events()
        .into_iter()
        .filter_map(|r| match r.event {
            RuntimeEvent::SiltSeats(
                e @ (Event::StallRecovered { .. }
                | Event::StallRecoveryRefused { .. }
                | Event::StallRecoveryCancelled { .. }
                | Event::RedrawDeferred { .. }),
            ) => Some(e),
            _ => None,
        })
        .collect()
}

/// Produce every slot from the next one up to (not including) `to` whose leader is not
/// offline, collecting the stall events of every block.
fn run_until(to: u64, offline: &[SeatId]) -> Vec<(u64, Event<Test>)> {
    let mut seen = Vec::new();
    for s in last_slot() + 1..to {
        if offline.contains(&SiltSeats::slot_leader(s).unwrap().0) {
            continue;
        }
        produce_at(s);
        seen.extend(stall_events().into_iter().map(|e| (s, e)));
    }
    seen
}

/// Produce blocks until block `n`, skipping offline leaders' slots.
fn run_to_block(n: u64, offline: &[SeatId]) {
    let mut s = last_slot() + 1;
    while System::block_number() < n {
        if !offline.contains(&SiltSeats::slot_leader(s).unwrap().0) {
            produce_at(s);
        }
        s += 1;
    }
}

fn recoveries(seen: &[(u64, Event<Test>)]) -> Vec<(u64, Event<Test>)> {
    seen.iter().filter(|(_, e)| matches!(e, Event::StallRecovered { .. })).cloned().collect()
}

fn refusals(seen: &[(u64, Event<Test>)]) -> Vec<(u64, Event<Test>)> {
    seen.iter().filter(|(_, e)| matches!(e, Event::StallRecoveryRefused { .. })).cloned().collect()
}

fn members(set: SetId) -> Vec<SeatId> {
    let mut m: Vec<SeatId> = Committee::<Test>::get(set).unwrap().iter().map(|m| m.0).collect();
    m.sort_unstable();
    m
}

#[test]
fn stall_recovery_is_off_without_the_setting() {
    ExtBuilder { seats: 5, committee: 5, epoch: 10_000, emergency: false, ..Default::default() }.build().execute_with(|| {
        AutoStall::set(None);
        start();
        SessionMode::set(true);
        SiltSeats::set_session_validators(&[1, 2, 3, 4, 5]);
        let seen = run_until(S0 + 3 * STALL, &[3, 4]);
        assert!(seen.is_empty());
        assert!(PendingForced::<Test>::get().is_none());
    });
}

#[test]
fn stall_recovery_is_off_outside_session_mode() {
    ExtBuilder { seats: 5, committee: 5, epoch: 10_000, emergency: false, ..Default::default() }.build().execute_with(|| {
        AutoStall::set(Some(rules()));
        start();
        let seen = run_until(S0 + 3 * STALL, &[3, 4]);
        assert!(seen.is_empty(), "{seen:?}");
    });
}

#[test]
fn stall_recovery_forces_the_recent_producers_after_the_stall_at_day_90() {
    stall_chain(5, 2_592_000).execute_with(|| {
        let set_before = CurrentSetId::<Test>::get();
        let (num, hash, noted_slot) = LastNoted::<Test>::get();
        assert_eq!(noted_slot, S0);
        // Seats 3 and 4 are offline: 3 of 5 can't reach the 2/3 finality threshold.
        let seen = run_until(S0 + STALL + 1, &[3, 4]);
        let rec = recoveries(&seen);
        assert_eq!(rec.len(), 1, "exactly one recovery: {seen:?}");
        let (at, event) = rec[0].clone();
        assert!(at >= S0 + STALL && at < S0 + STALL + 5, "at the stall, slot {at}");
        let Event::StallRecovered { set_id, size, recent, of, committee_recent, committee_size } = event else { panic!() };
        assert_eq!((size, recent, of, committee_recent, committee_size), (3, 3, 5, 3, 5));
        assert_eq!(set_id, set_before + 1);
        assert_eq!(members(set_id), vec![0, 1, 2]);
        let (pending, enact_at, base) = PendingForced::<Test>::get().unwrap();
        assert_eq!((pending, base), (set_id, (num, hash)));
        assert!(PendingChange::<Test>::get().is_none());
        let log = sp_silt_consensus::find_consensus_log(System::digest().logs()).unwrap();
        assert!(matches!(log, sp_silt_consensus::ConsensusLog::ForcedChange { set_id: s, base: b, .. } if s == set_id && b == (num, hash)));
        assert!(System::block_number() >= 2_592_000);
        // Enacted FORCED_CHANGE_DELAY blocks later.
        run_to_block(enact_at as u64, &[3, 4]);
        assert_eq!(CurrentSetId::<Test>::get(), set_id);
        assert!(PendingForced::<Test>::get().is_none());
        assert_eq!(LastForced::<Test>::get().unwrap().0, set_id);
    });
}

#[test]
fn stall_recovery_waits_for_the_full_stall() {
    stall_chain(5, 0).execute_with(|| {
        let seen = run_until(S0 + STALL, &[3, 4]);
        assert!(seen.is_empty(), "{seen:?}");
        assert!(PendingForced::<Test>::get().is_none());
    });
}

/// SR-3: slots alone don't make a stall.
#[test]
fn stall_recovery_needs_blocks_since_the_last_checkpoint() {
    stall_chain_with(5, 0, crate::StallRules { min_blocks_since_noted: 1_000, ..rules() }).execute_with(|| {
        let seen = run_until(S0 + 3 * STALL, &[3, 4]);
        assert!(seen.is_empty(), "{seen:?}");
        assert!(PendingForced::<Test>::get().is_none());
    });
}

/// SR-3: and enough blocks in the window.
#[test]
fn stall_recovery_needs_blocks_in_the_window() {
    // 3 of 5 leaders produce: fewer than 40 blocks in 40 slots.
    stall_chain_with(5, 0, crate::StallRules { min_blocks_in_window: 40, ..rules() }).execute_with(|| {
        let seen = run_until(S0 + 3 * STALL, &[3, 4]);
        assert!(recoveries(&seen).is_empty(), "{seen:?}");
        let refused = refusals(&seen);
        assert!(!refused.is_empty());
        for (_, e) in refused {
            let Event::StallRecoveryRefused { recent, of, blocks, .. } = e else { unreachable!() };
            assert_eq!((recent, of), (3, 5));
            assert!(blocks < 40 && blocks > 10, "{blocks}");
        }
    });
}

#[test]
fn stall_recovery_refuses_half_or_fewer_and_checks_again_a_window_later() {
    for (seats, offline) in [(4u64, vec![2u32, 3]), (5, vec![2, 3, 4])] {
        stall_chain(seats, 0).execute_with(|| {
            let seen = run_until(S0 + STALL + 2 * WINDOW + 5, &offline);
            assert!(recoveries(&seen).is_empty(), "{seen:?}");
            let refused = refusals(&seen);
            assert!(refused.len() >= 2, "{seen:?}");
            assert!(refused[1].0 - refused[0].0 >= WINDOW);
            let Event::StallRecoveryRefused { recent, of, .. } = refused[0].1.clone() else { unreachable!() };
            assert_eq!((recent, of), (seats as u32 - offline.len() as u32, seats as u32));
            assert!(PendingForced::<Test>::get().is_none());
        });
    }
}

/// SR-1: "more than half" counts all of the session's validators, not just the eligible
/// seats. In a split, the side whose list dropped the other side's seats (they missed their
/// slots) produces every slot of its own list, yet is not a majority; the other side is.
#[test]
fn in_a_split_only_the_side_with_more_than_half_of_the_session_forces() {
    // Side A: seats 0 and 1; seats 2, 3, 4 sit out (unreachable).
    stall_chain(5, 0).execute_with(|| {
        new_session(&[1, 2, 3, 4, 5], &[2, 3, 4]);
        assert_eq!(EligibleCount::<Test>::get(), 2);
        let seen = run_until(S0 + 3 * STALL, &[]);
        assert!(recoveries(&seen).is_empty(), "{seen:?}");
        let Event::StallRecoveryRefused { recent, of, .. } = refusals(&seen)[0].1.clone() else { unreachable!() };
        assert_eq!((recent, of), (2, 5));
    });
    // Side B: seats 2, 3, 4; seats 0 and 1 sit out.
    stall_chain(5, 0).execute_with(|| {
        new_session(&[1, 2, 3, 4, 5], &[0, 1]);
        let seen = run_until(S0 + STALL + 5, &[]);
        let rec = recoveries(&seen);
        assert_eq!(rec.len(), 1, "{seen:?}");
        let Event::StallRecovered { set_id, recent, of, .. } = rec[0].1.clone() else { unreachable!() };
        assert_eq!((recent, of), (3, 5));
        assert_eq!(members(set_id), vec![2, 3, 4]);
    });
}

/// SR-7: producers are a majority, but those that can be drawn are not. Seats 0-2 produced
/// last session but sit this one out, so the force could only draw seats 3 and 4: refused.
#[test]
fn the_forced_committee_must_itself_be_more_than_half() {
    stall_chain(5, 0).execute_with(|| {
        run_until(S0 + STALL - 5, &[]);
        new_session(&[1, 2, 3, 4, 5], &[0, 1, 2]);
        assert_eq!(EligibleCount::<Test>::get(), 2);
        let seen = run_until(S0 + STALL + 10, &[]);
        assert!(recoveries(&seen).is_empty(), "{seen:?}");
        let refused = refusals(&seen);
        let Event::StallRecoveryRefused { recent, of, drawn, drawn_in_committee, .. } = refused[0].1.clone() else { unreachable!() };
        assert_eq!((recent, of, drawn, drawn_in_committee), (5, 5, 2, 2));
        assert!(PendingForced::<Test>::get().is_none());
    });
}

/// SR-2: a new election during the stall. The producers are all of the new session's
/// validators but only half of the stalled committee: no force at the stall, only after the
/// long stall.
#[test]
fn stall_recovery_needs_the_stalled_committee_too_until_the_long_stall() {
    stall_chain(6, 0).execute_with(|| {
        assert_eq!(members(CurrentSetId::<Test>::get()).len(), 6);
        new_session(&[3, 4, 5], &[]);
        let seen = run_until(S0 + LONG + 5, &[]);
        let rec = recoveries(&seen);
        assert_eq!(rec.len(), 1, "{seen:?}");
        assert!(rec[0].0 >= S0 + LONG, "forced at slot {}, before the long stall", rec[0].0);
        let refused = refusals(&seen);
        assert!(!refused.is_empty());
        let Event::StallRecoveryRefused { recent, of, committee_recent, committee_size, .. } = refused[0].1.clone() else { unreachable!() };
        assert_eq!((recent, of, committee_recent, committee_size), (3, 3, 3, 6));
        assert!(refused.iter().all(|(s, _)| *s < S0 + LONG));
        let Event::StallRecovered { set_id, .. } = rec[0].1.clone() else { unreachable!() };
        assert_eq!(members(set_id), vec![2, 3, 4]);
    });
}

/// SR-3: no second force within `repeat_gap_slots`; a second stall after a force is
/// recovered after the gap.
#[test]
fn a_second_stall_after_a_force_waits_for_the_repeat_gap() {
    stall_chain(5, 0).execute_with(|| {
        let seen = run_until(S0 + STALL + 2 * GAP, &[3, 4]);
        let rec = recoveries(&seen);
        assert_eq!(rec.len(), 2, "{seen:?}");
        assert!(rec[1].0 - rec[0].0 >= GAP, "{rec:?}");
        assert!(rec[1].0 - rec[0].0 < GAP + 5, "{rec:?}");
        let (Event::StallRecovered { set_id: a, .. }, Event::StallRecovered { set_id: b, .. }) = (rec[0].1.clone(), rec[1].1.clone()) else { unreachable!() };
        assert!(b > a);
        assert_eq!(LastStallForce::<Test>::get(), Some(rec[1].0));
    });
}

/// SR-5: the stalled set finalizes again before the force takes effect: the force is
/// cancelled, and its set id is never used for another committee.
#[test]
fn a_checkpoint_noted_while_the_force_is_pending_cancels_it() {
    stall_chain(5, 0).execute_with(|| {
        run_until(S0 + STALL + 1, &[3, 4]);
        let (forced, _, _) = PendingForced::<Test>::get().expect("forced");
        let number = System::block_number() as u32;
        assert_ok!(note(cert_for(0, number, &[0, 1, 2, 3])));
        assert!(stall_events().contains(&Event::StallRecoveryCancelled { set_id: forced }));
        assert!(PendingForced::<Test>::get().is_none());
        run_to_block(System::block_number() + 2 * FORCED_CHANGE_DELAY as u64, &[3, 4]);
        assert_eq!(CurrentSetId::<Test>::get(), 0);
        assert!(LastForced::<Test>::get().is_none());
        SiltSeats::redraw_committee();
        let (next, _) = PendingChange::<Test>::get().unwrap();
        assert_eq!(next, forced + 1);
    });
}

#[test]
fn a_noted_checkpoint_restarts_the_stall_clock() {
    stall_chain(5, 0).execute_with(|| {
        run_until(S0 + STALL - 10, &[3, 4]);
        let number = System::block_number() as u32;
        assert_ok!(note(cert_for(0, number, &[0, 1, 2, 3])));
        let restarted = last_slot();
        let seen = run_until(restarted + STALL - 1, &[3, 4]);
        assert!(seen.is_empty(), "{seen:?}");
        let seen = run_until(restarted + STALL + 5, &[3, 4]);
        assert_eq!(recoveries(&seen).len(), 1, "{seen:?}");
    });
}

// ------------------------------------------------------------------ recent-producer redraw
// W7 SR-4: each session's committee comes from validators producing in the last 2 sessions.

fn redraw_chain() -> sp_io::TestExternalities {
    let mut ext = ExtBuilder { seats: 5, committee: 5, epoch: 20, emergency: false, ..Default::default() }.build();
    ext.execute_with(|| {
        AutoStall::set(None);
        RecentSessions::set(Some(2));
        start();
        SessionMode::set(true);
        SiltSeats::set_session_validators(&[1, 2, 3, 4, 5]);
    });
    ext
}

#[test]
fn the_session_committee_takes_only_validators_producing_in_the_last_two_sessions() {
    redraw_chain().execute_with(|| {
        // Two sessions (40 slots) with seats 3 and 4 offline.
        run_until(S0 + 45, &[3, 4]);
        new_session(&[1, 2, 3, 4, 5], &[]);
        assert_eq!(EligibleCount::<Test>::get(), 5);
        SiltSeats::redraw_committee();
        let (next, _) = PendingChange::<Test>::get().unwrap();
        assert_eq!(members(next), vec![0, 1, 2]);
        // Seat 3 returns and produces (it still leads its slots): it joins at the next redraw.
        let slot = (last_slot() + 1..last_slot() + 200).find(|s| SiltSeats::slot_leader(*s).unwrap().0 == 3).unwrap();
        run_until(slot, &[3, 4]);
        produce_at(slot);
        // (Set `next` took effect meanwhile.)
        PendingChange::<Test>::kill();
        CurrentSetId::<Test>::put(next);
        SiltSeats::redraw_committee();
        let (later, _) = PendingChange::<Test>::get().unwrap();
        assert_eq!(later, next + 1);
        assert_eq!(members(later), vec![0, 1, 2, 3]);
    });
}

#[test]
fn the_redraw_renews_the_committee_when_half_or_fewer_are_producing() {
    redraw_chain().execute_with(|| {
        run_until(S0 + 45, &[2, 3, 4]);
        new_session(&[1, 2, 3, 4, 5], &[]);
        let before = CurrentSetId::<Test>::get();
        let kept = Committee::<Test>::get(before).unwrap();
        SiltSeats::redraw_committee();
        // W7 SR-8: the same committee, under a new set id (a scheduled change).
        let (next, _) = PendingChange::<Test>::get().expect("renewed");
        assert_eq!(next, before + 1);
        assert_eq!(Committee::<Test>::get(next).unwrap(), kept);
        assert!(stall_events().contains(&Event::RedrawDeferred { producing: 2, of: 5, set_id: next }));
    });
}

/// SR-8: a kept member that is no longer elected (not a session validator) leaves at the
/// renewal; one whose key is banned too.
#[test]
fn the_renewal_drops_members_no_longer_elected_or_banned() {
    redraw_chain().execute_with(|| {
        // Only seat 0 produces: 1 of the 3 counted (seats 0-2; 3 is banned, 4 not elected).
        run_until(S0 + 45, &[1, 2, 3, 4]);
        // Seat 4's owner (5) is no longer elected; seat 3's key is banned.
        let key = SeatKeys::<Test>::get(3, Seats::<Test>::get(3).unwrap().key_gen).unwrap();
        BannedKeys::<Test>::insert(key.key_hash(), ());
        new_session(&[1, 2, 3, 4], &[]);
        SiltSeats::redraw_committee();
        let (next, _) = PendingChange::<Test>::get().expect("renewed");
        assert_eq!(members(next), vec![0, 1, 2]);
    });
}

/// Rotate `seat` to a new key generation now (as the epoch boundary does), returning it.
fn rotate_now(seat: SeatId, name: &str) -> KeyGen {
    let kg = Seats::<Test>::get(seat).unwrap().key_gen + 1;
    SeatKeys::<Test>::insert(seat, kg, mk_signer(name).public());
    Seats::<Test>::mutate(seat, |s| s.as_mut().unwrap().key_gen = kg);
    kg
}

/// W7 SR-10: a key rotated during a deferral takes effect at the next renewal. The replaced
/// key loses its vote.
#[test]
fn a_key_rotated_during_a_deferral_is_used_by_the_next_renewal() {
    redraw_chain().execute_with(|| {
        run_until(S0 + 45, &[2, 3, 4]);
        new_session(&[1, 2, 3, 4, 5], &[]);
        let before = CurrentSetId::<Test>::get();
        let old = Committee::<Test>::get(before).unwrap();
        let old_kg = old.iter().find(|m| m.0 == 2).unwrap().1;
        let new_kg = rotate_now(2, "sr10-rotated");
        assert_ne!(old_kg, new_kg);
        SiltSeats::redraw_committee();
        let (next, _) = PendingChange::<Test>::get().expect("renewed");
        let renewed = Committee::<Test>::get(next).unwrap();
        assert_eq!(members(next), vec![0, 1, 2, 3, 4]);
        assert!(renewed.contains(&(2, new_kg)), "the renewal uses seat 2's current key");
        assert!(!renewed.contains(&(2, old_kg)), "the replaced key has no vote");
        // The other members keep their (unchanged) keys.
        for m in old.iter().filter(|m| m.0 != 2) {
            assert!(renewed.contains(m));
        }
    });
}

/// W7 SR-10: a member whose OLD key is banned but whose current key isn't stays in the
/// renewal, with its current key. Only a banned current key drops it.
#[test]
fn a_banned_old_key_does_not_drop_a_member_with_a_new_key() {
    redraw_chain().execute_with(|| {
        run_until(S0 + 45, &[2, 3, 4]);
        new_session(&[1, 2, 3, 4, 5], &[]);
        let old_kg = Seats::<Test>::get(3).unwrap().key_gen;
        let old_key = SeatKeys::<Test>::get(3, old_kg).unwrap();
        let new_kg = rotate_now(3, "sr10-replacement");
        BannedKeys::<Test>::insert(old_key.key_hash(), ());
        SiltSeats::redraw_committee();
        let (next, _) = PendingChange::<Test>::get().expect("renewed");
        assert_eq!(members(next), vec![0, 1, 2, 3, 4]);
        assert!(Committee::<Test>::get(next).unwrap().contains(&(3, new_kg)));
        // Banning the current key too drops it at the next renewal.
        PendingChange::<Test>::kill();
        CurrentSetId::<Test>::put(next);
        let new_key = SeatKeys::<Test>::get(3, new_kg).unwrap();
        BannedKeys::<Test>::insert(new_key.key_hash(), ());
        new_session(&[1, 2, 3, 4, 5], &[]);
        SiltSeats::redraw_committee();
        let (later, _) = PendingChange::<Test>::get().expect("renewed again");
        assert_eq!(members(later), vec![0, 1, 2, 4]);
    });
}

/// SR-8: a committee kept by deferral for more than 162 sessions (27 days) stays
/// slashable: each session renews it under a new set id, dated to that session.
#[test]
fn a_committee_kept_past_162_sessions_stays_reportable() {
    redraw_chain().execute_with(|| {
        run_until(S0 + 45, &[2, 3, 4]);
        let first = CurrentSetId::<Test>::get();
        let first_members = members(first);
        for _ in 0..(OFFENCE_MAX_AGE_SESSIONS + 10) {
            let owners = [1, 2, 3, 4, 5];
            SiltSeats::set_session_validators(&owners);
            SiltSeats::note_session(owners.len() as u32);
            SiltSeats::redraw_committee();
            // Seats 0 and 1 keep producing; the whole committee keeps voting.
            run_to_block(System::block_number() + 1, &[2, 3, 4]);
            let set = CurrentSetId::<Test>::get();
            let number = System::block_number() as u32;
            assert_ok!(note(cert_for(set, number, &members(set))));
        }
        let set = CurrentSetId::<Test>::get();
        assert!(set > first + OFFENCE_MAX_AGE_SESSIONS as u64);
        assert_eq!(members(set), first_members);
        let (session, _) = SiltSeats::offence_session(OffenceTime::Set(set)).expect("reportable");
        assert_eq!(session, SiltSeats::current_session());
        assert!(matches!(SiltSeats::offence_session(OffenceTime::Set(first)), Err(Error::<Test>::ProofTooOld)));
    });
}

#[test]
fn without_the_setting_the_redraw_takes_every_eligible_seat() {
    redraw_chain().execute_with(|| {
        RecentSessions::set(None);
        run_until(S0 + 45, &[3, 4]);
        new_session(&[1, 2, 3, 4, 5], &[]);
        SiltSeats::redraw_committee();
        let (next, _) = PendingChange::<Test>::get().unwrap();
        assert_eq!(members(next), vec![0, 1, 2, 3, 4]);
    });
}

/// R-M6 with SR-4: of two validators, one's key is banned. The other alone is more than half
/// of the session's unbanned validators, so it becomes the committee.
#[test]
fn the_redraw_does_not_count_a_validator_whose_key_is_banned() {
    let mut ext = ExtBuilder { seats: 2, committee: 2, epoch: 20, emergency: false, ..Default::default() }.build();
    ext.execute_with(|| {
        AutoStall::set(None);
        RecentSessions::set(Some(2));
        start();
        SessionMode::set(true);
        SiltSeats::set_session_validators(&[1, 2]);
        run_until(S0 + 45, &[0]);
        let key = SeatKeys::<Test>::get(0, Seats::<Test>::get(0).unwrap().key_gen).unwrap();
        BannedKeys::<Test>::insert(key.key_hash(), ());
        new_session(&[1, 2], &[]);
        assert_eq!(EligibleCount::<Test>::get(), 1);
        SiltSeats::redraw_committee();
        let (next, _) = PendingChange::<Test>::get().expect("a redraw, not deferred");
        assert_eq!(members(next), vec![1]);
    });
}

// ------------------------------------------------------------------ W7 SR-12
//
// A standard change pending when a force is drawn (stall recovery or emergency re-draw) is
// kept until the force takes effect. A checkpoint noted before then cancels the force: below
// the change block the change stays pending; at or past it the change is enacted. Only the
// force taking effect replaces the change.

type States = std::collections::BTreeMap<u32, sp_silt_consensus::FinalityState>;

fn record(rec: &mut States) {
    rec.insert(System::block_number() as u32, SiltSeats::finality_state());
}

/// Like [`run_until`], recording the finality state of every block.
fn run_until_recording(to: u64, offline: &[SeatId], rec: &mut States) {
    for s in last_slot() + 1..to {
        if offline.contains(&SiltSeats::slot_leader(s).unwrap().0) {
            continue;
        }
        produce_at(s);
        record(rec);
    }
}

/// Like [`run_to_block`], recording the finality state of every block.
fn run_to_block_recording(n: u64, offline: &[SeatId], rec: &mut States) {
    let mut s = last_slot() + 1;
    while System::block_number() < n {
        if !offline.contains(&SiltSeats::slot_leader(s).unwrap().0) {
            produce_at(s);
            record(rec);
        }
        s += 1;
    }
}

/// Note `cert` in a new block and record its state. The result is checked by the caller.
fn note_recording(cert: FinalityCertificate, rec: &mut States) -> DispatchResult {
    let r = note(cert);
    record(rec);
    r
}

/// The stall chain with a standard change `(p, at)` pending when stall recovery forces
/// `(f, enact_at)`. Returns `(p, at, f, enact_at)`.
fn stall_with_pending_change(rec: &mut States) -> (SetId, u32, SetId, u32) {
    let r = stall_with_pending_change_unchecked(rec);
    assert_eq!(PendingChange::<Test>::get(), Some((r.0, r.1)), "the pending change is kept");
    r
}

/// [`stall_with_pending_change`] without asserting that the pending change was kept, so the
/// client-rule test checks the derived sets themselves.
fn stall_with_pending_change_unchecked(rec: &mut States) -> (SetId, u32, SetId, u32) {
    record(rec);
    run_until_recording(S0 + 10, &[], rec);
    SiltSeats::redraw_committee();
    record(rec);
    let (p, at) = PendingChange::<Test>::get().expect("a standard change pending");
    assert!(at >= 2);
    assert_eq!(CurrentSetId::<Test>::get(), 0);
    run_until_recording(S0 + STALL + 1, &[3, 4], rec);
    let (f, enact_at, _) = PendingForced::<Test>::get().expect("forced");
    assert!(f > p);
    assert_eq!(CurrentSetId::<Test>::get(), 0);
    (p, at, f, enact_at)
}

/// Set 0 signers enough for a certificate (4 of the 5 in the stall chain, 4 of 4 otherwise).
fn set0_signers() -> Vec<SeatId> {
    members(0).into_iter().take(4).collect()
}

#[test]
fn sr12_stall_force_then_checkpoint_below_the_change_block_keeps_the_change() {
    stall_chain(5, 0).execute_with(|| {
        let mut rec = States::new();
        let (p, at, f, enact_at) = stall_with_pending_change(&mut rec);
        assert_ok!(note(cert_for(0, at - 1, &set0_signers())));
        assert!(stall_events().contains(&Event::StallRecoveryCancelled { set_id: f }));
        assert!(PendingForced::<Test>::get().is_none());
        assert_eq!(PendingChange::<Test>::get(), Some((p, at)));
        assert_eq!(CurrentSetId::<Test>::get(), 0);
        run_to_block(enact_at as u64 + FORCED_CHANGE_DELAY as u64, &[3, 4]);
        assert_eq!(CurrentSetId::<Test>::get(), 0);
        assert!(LastForced::<Test>::get().is_none());
        assert_eq!(PendingChange::<Test>::get(), Some((p, at)));
        // The change block noted later enacts the change as usual.
        assert_ok!(note(cert_for(0, at, &set0_signers())));
        assert_eq!(CurrentSetId::<Test>::get(), p);
        assert!(PendingChange::<Test>::get().is_none());
    });
}

#[test]
fn sr12_stall_force_then_checkpoint_at_the_change_block_enacts_the_change() {
    stall_chain(5, 0).execute_with(|| {
        let mut rec = States::new();
        let (p, at, f, enact_at) = stall_with_pending_change(&mut rec);
        assert_ok!(note(cert_for(0, at, &set0_signers())));
        assert!(stall_events().contains(&Event::StallRecoveryCancelled { set_id: f }));
        assert!(PendingForced::<Test>::get().is_none());
        assert!(PendingChange::<Test>::get().is_none());
        assert_eq!(CurrentSetId::<Test>::get(), p);
        run_to_block(enact_at as u64 + FORCED_CHANGE_DELAY as u64, &[3, 4]);
        assert_eq!(CurrentSetId::<Test>::get(), p);
        assert!(LastForced::<Test>::get().is_none());
    });
}

/// The SR-12 localnet order: the new set's voters finalized past the change block, and the
/// checkpoint noted is theirs (a certificate of set `p` past the change block).
// PROTECTED_REGRESSION: W7 SR-12, a cancelled force must not lose a pending set change (finality stops for good); changes require explicit human approval.
#[test]
fn sr12_stall_force_then_checkpoint_of_the_new_set_past_the_change_block_enacts_it() {
    stall_chain(5, 0).execute_with(|| {
        let mut rec = States::new();
        let (p, at, f, enact_at) = stall_with_pending_change(&mut rec);
        let target = System::block_number() as u32 - 1;
        assert!(target > at);
        assert_ok!(note(cert_for(p, target, &members(p))));
        assert!(stall_events().contains(&Event::StallRecoveryCancelled { set_id: f }));
        assert!(PendingForced::<Test>::get().is_none());
        assert!(PendingChange::<Test>::get().is_none());
        assert_eq!(CurrentSetId::<Test>::get(), p);
        run_to_block(enact_at as u64 + FORCED_CHANGE_DELAY as u64, &[3, 4]);
        assert_eq!(CurrentSetId::<Test>::get(), p);
        assert!(LastForced::<Test>::get().is_none());
    });
}

#[test]
fn sr12_stall_force_enacted_replaces_the_pending_change() {
    stall_chain(5, 0).execute_with(|| {
        let mut rec = States::new();
        let (p, _, f, enact_at) = stall_with_pending_change(&mut rec);
        run_to_block(enact_at as u64, &[3, 4]);
        assert_eq!(CurrentSetId::<Test>::get(), f);
        assert!(PendingForced::<Test>::get().is_none());
        assert!(PendingChange::<Test>::get().is_none());
        assert_eq!(LastForced::<Test>::get().unwrap().0, f);
        // The replaced change's set can no longer note a checkpoint.
        produce_at(last_slot() + 1);
        let target = System::block_number() as u32 - 1;
        assert_err!(note(cert_for(p, target, &members(p))), Error::<Test>::CertWrongSet);
        // A later redraw takes a new id.
        SiltSeats::redraw_committee();
        assert!(PendingChange::<Test>::get().unwrap().0 > f);
    });
}

/// Emergency chain: set 1 pending (epoch 1), then a re-draw after the stall forces set 2.
/// Returns `(p, at, f, enact_at)`.
fn emergency_with_pending_change() -> (SetId, u32, SetId, u32) {
    start();
    run_to_epoch(1);
    let (p, at) = PendingChange::<Test>::get().expect("a standard change pending");
    assert!(at >= 2);
    produce_range(last_slot() + 1, S0 + 51);
    assert_eq!(PendingChange::<Test>::get(), Some((p, at)));
    assert_ok!(redraw());
    let (f, enact_at, _) = PendingForced::<Test>::get().expect("forced");
    assert!(f > p);
    assert_eq!(PendingChange::<Test>::get(), Some((p, at)), "the pending change is kept");
    assert_eq!(CurrentSetId::<Test>::get(), 0);
    (p, at, f, enact_at)
}

fn emergency_ext() -> sp_io::TestExternalities {
    ExtBuilder { seats: 6, committee: 4, epoch: 40, ..Default::default() }.build()
}

#[test]
fn sr12_emergency_force_then_checkpoint_below_the_change_block_keeps_the_change() {
    emergency_ext().execute_with(|| {
        let (p, at, f, enact_at) = emergency_with_pending_change();
        assert_ok!(note(cert_for(0, at - 1, &set0_signers())));
        assert!(stall_events().contains(&Event::StallRecoveryCancelled { set_id: f }));
        assert!(PendingForced::<Test>::get().is_none());
        assert_eq!(PendingChange::<Test>::get(), Some((p, at)));
        produce_range(last_slot() + 1, last_slot() + 1 + 2 * FORCED_CHANGE_DELAY as u64);
        assert!(System::block_number() > enact_at as u64);
        assert_eq!(CurrentSetId::<Test>::get(), 0);
        assert!(LastForced::<Test>::get().is_none());
        assert_ok!(note(cert_for(0, at, &set0_signers())));
        assert_eq!(CurrentSetId::<Test>::get(), p);
        assert!(PendingChange::<Test>::get().is_none());
    });
}

// PROTECTED_REGRESSION: W7 SR-12, a cancelled force must not lose a pending set change (finality stops for good); changes require explicit human approval.
#[test]
fn sr12_emergency_force_then_checkpoint_at_the_change_block_enacts_the_change() {
    emergency_ext().execute_with(|| {
        let (p, at, f, _) = emergency_with_pending_change();
        assert_ok!(note(cert_for(0, at, &set0_signers())));
        assert!(stall_events().contains(&Event::StallRecoveryCancelled { set_id: f }));
        assert!(PendingForced::<Test>::get().is_none());
        assert!(PendingChange::<Test>::get().is_none());
        assert_eq!(CurrentSetId::<Test>::get(), p);
        produce_range(last_slot() + 1, last_slot() + 1 + 2 * FORCED_CHANGE_DELAY as u64);
        assert_eq!(CurrentSetId::<Test>::get(), p);
        assert!(LastForced::<Test>::get().is_none());
    });
}

#[test]
fn sr12_emergency_force_enacted_replaces_the_pending_change() {
    emergency_ext().execute_with(|| {
        let (p, _, f, enact_at) = emergency_with_pending_change();
        produce_range(last_slot() + 1, last_slot() + 1 + enact_at as u64 - System::block_number());
        assert_eq!(System::block_number(), enact_at as u64);
        assert_eq!(CurrentSetId::<Test>::get(), f);
        assert!(PendingForced::<Test>::get().is_none());
        assert!(PendingChange::<Test>::get().is_none());
        assert_eq!(LastForced::<Test>::get().unwrap().0, f);
        produce_at(last_slot() + 1);
        let target = System::block_number() as u32 - 1;
        assert_err!(note(cert_for(p, target, &members(p))), Error::<Test>::CertWrongSet);
    });
}

/// The set the node's voters derive (`FinalityState::derived_set`, as `ChainAccess::derived_set`
/// computes it) at every block of `rec`, given the finalized number `fin(b)` when block `b`
/// is best. Uses the state of the newest recorded block at or below the finalized one.
fn derived_along(rec: &States, fin: impl Fn(u32) -> u32) -> Vec<(u32, SetId)> {
    rec.iter()
        .map(|(b, best)| {
            let f = fin(*b).min(*b);
            let (_, at_f) = rec.range(..=f).next_back().expect("a recorded state");
            (*b, at_f.derived_set(f, best.last_forced))
        })
        .collect()
}

fn assert_never_down(d: &[(u32, SetId)]) {
    for w in d.windows(2) {
        assert!(w[1].1 >= w[0].1, "derived set went down at #{}: {d:?}", w[1].0);
    }
}

/// W7 SR-12 client rule: along one chain, the set the voters derive never goes down, in every
/// order of events. Up to the force the nodes have finalized only what was noted; from then on
/// (the split heals) they finalize up to the block before the best one, past the change block.
// PROTECTED_REGRESSION: W7 SR-12, a cancelled force must not lose a pending set change (finality stops for good); changes require explicit human approval.
#[test]
fn sr12_derived_set_never_goes_down_along_the_chain() {
    // 0: checkpoint of set p past the change block (the localnet order); 1: checkpoint below
    // the change block, then at it; 2: the force takes effect.
    for case in 0..3 {
        stall_chain(5, 0).execute_with(|| {
            let mut rec = States::new();
            let (p, at, f, enact_at) = stall_with_pending_change_unchecked(&mut rec);
            let heal = System::block_number() as u32;
            run_to_block_recording(System::block_number() + 2, &[], &mut rec);
            // Checked after the derived sets, so the derived-set check is what fails first.
            let mut noted_ok = Vec::new();
            match case {
                0 => {
                    let target = System::block_number() as u32 - 1;
                    noted_ok.push(note_recording(cert_for(p, target, &members(p)), &mut rec));
                }
                1 => {
                    noted_ok.push(note_recording(cert_for(0, at - 1, &set0_signers()), &mut rec));
                    run_to_block_recording(enact_at as u64 + 2, &[], &mut rec);
                    noted_ok.push(note_recording(cert_for(0, at, &set0_signers()), &mut rec));
                }
                _ => {}
            }
            run_to_block_recording(enact_at as u64 + FORCED_CHANGE_DELAY as u64, &[], &mut rec);
            let noted: std::collections::BTreeMap<u32, u32> =
                rec.iter().map(|(b, st)| (*b, st.last_noted.0)).collect();
            let d = derived_along(&rec, |b| if b < heal { noted[&b].max(1) } else { b - 1 });
            assert_never_down(&d);
            let last = d.last().unwrap().1;
            assert_eq!(last, if case == 2 { f } else { p }, "case {case}: {d:?}");
            // Once the nodes finalized past the change block they are in set p (or later).
            assert!(d.iter().filter(|(b, _)| *b > heal).all(|(_, s)| *s >= p), "case {case}: {d:?}");
            assert!(noted_ok.iter().all(|r| r.is_ok()), "case {case}: {noted_ok:?}");
        });
    }
}

// ------------------------------------------------------------------ certificate bound (rc14)

#[test]
fn rc14_a_certificate_at_the_signer_bound_is_accepted() {
    ExtBuilder { seats: 51, committee: 51, ..Default::default() }.build().execute_with(|| {
        MaxSigners::set(50);
        start();
        produce_range(S0 + 1, S0 + 5);
        let signers: Vec<SeatId> = (0..50).collect();
        assert_ok!(note(cert_for(0, 3, &signers)));
        assert_eq!(LastNoted::<Test>::get().0, 3);
    });
}

#[test]
fn rc14_a_certificate_over_the_signer_bound_is_refused_before_any_signature_check() {
    ExtBuilder { seats: 51, committee: 51, ..Default::default() }.build().execute_with(|| {
        MaxSigners::set(50);
        start();
        produce_range(S0 + 1, S0 + 5);
        // Valid signatures from 51 members: refused only for its length.
        let signers: Vec<SeatId> = (0..51).collect();
        assert_err!(note_open(cert_for(0, 3, &signers)), Error::<Test>::CertTooManyPrecommits);
        // 51 garbage signatures: the same error, so no signature was checked first.
        let mut c = cert_for(0, 3, &signers);
        for p in c.precommits.iter_mut() {
            p.signature = sp_silt_consensus::Signature([0; sp_silt_consensus::SIGNATURE_LEN]);
        }
        assert_err!(note_open(c), Error::<Test>::CertTooManyPrecommits);
    });
}

#[test]
#[should_panic(expected = "more initial seats than MaxFinalitySigners")]
fn rc14_genesis_refuses_more_initial_seats_than_the_signer_bound() {
    MaxSigners::set(3);
    let _ = ExtBuilder { seats: 4, committee: 4, ..Default::default() }.build();
}
