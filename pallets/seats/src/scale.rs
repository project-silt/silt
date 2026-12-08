//! Runtime-scale simulation (PHASE3.md 12.2): 10,000 seats over 48 epochs with random churn.
//!
//! 150 genesis seats; 9,850 more are bonded (real ML-DSA-65 keys and proofs of possession)
//! and check in every window, while a random 2% of the eligible seats go quiet for an epoch
//! each epoch. Checks: admissions per epoch never exceed `max(E/10, 4)`; the leader and
//! committee draws are uniform (χ²); `on_initialize` at epoch boundaries stays under 10% of
//! the 2.5 s block (by its declared weight, and by native wall time as a sanity bound).
//!
//! Check-ins are applied with `apply_check_in` (their signatures are covered by the unit
//! tests; verifying 2 million of them here would only measure ML-DSA).
//!
//! Run: `cargo test -p pallet-silt-seats --lib scale -- --ignored --nocapture`.

use crate::{mock::*, *};
use frame_support::traits::Hooks;
use sp_silt_consensus::{SiltPreDigest, context, pop_payload};
use std::time::{Duration, Instant};

const TOTAL: u32 = 10_000;
const GENESIS: u64 = 150;
const EPOCHS: u64 = 48;
const EPOCH: u64 = 40;
const WINDOW: u64 = 10;
/// 10% of the 2.5 s block, in ref time.
const BUDGET_REF_TIME: u64 = 250 * frame_support::weights::constants::WEIGHT_REF_TIME_PER_MILLIS;

fn produce_timed(slot: u64) -> (Weight, Duration) {
    let (seat, kg, _) = SiltSeats::slot_leader(slot).expect("a leader exists");
    let n = System::block_number() + 1;
    let mut digest = sp_runtime::Digest::default();
    digest.push(SiltPreDigest { slot, seat, key_gen: kg }.to_digest_item());
    System::reset_events();
    System::initialize(&n, &parent_hash(), &digest);
    let t = Instant::now();
    let w = SiltSeats::on_initialize(n);
    let d = t.elapsed();
    finish_block();
    (w, d)
}

fn chi2(counts: &[u64], expected: f64) -> f64 {
    counts.iter().map(|c| (*c as f64 - expected).powi(2) / expected).sum()
}

#[test]
#[ignore = "long: run explicitly (see module docs)"]
fn scale_10k_seats_48_epochs() {
    let extra = u64::from(TOTAL) - GENESIS;
    ExtBuilder {
        seats: GENESIS,
        committee: 150,
        epoch: EPOCH,
        window: WINDOW,
        probation: 4,
        extra_accounts: extra,
        ..Default::default()
    }
    .build()
    .execute_with(|| {
        let mut rng = 0x9e37_79b9_7f4a_7c15u64;
        let mut quiet_draw = move || {
            // xorshift64*: 2% chance
            rng ^= rng >> 12;
            rng ^= rng << 25;
            rng ^= rng >> 27;
            rng.wrapping_mul(0x2545_f491_4f6c_dd1d) % 100 < 2
        };
        let genesis = GenesisHash::<Test>::get();
        let s0 = last_slot() + 1;
        produce_timed(s0);

        // Bond the other 9,850 seats (owners GENESIS+1 ..= TOTAL).
        let t = Instant::now();
        let mut seats: Vec<SeatId> = (0..GENESIS as u32).collect();
        for owner in GENESIS + 1..=u64::from(TOTAL) {
            let s = signer_of_owner(owner);
            let pop = s.sign(context::SEAT_POP, &pop_payload(&GenesisHash::<Test>::get(), &owner, &s.key_hash()));
            frame_support::assert_ok!(SiltSeats::bond_seat(RuntimeOrigin::signed(owner), s.public(), Box::new(pop)));
            seats.push(SeatOf::<Test>::get(owner).expect("bonded"));
        }
        let _ = genesis;
        println!("SCALE bonded {} seats in {:.1}s", seats.len(), t.elapsed().as_secs_f64());

        let mut slot = s0 + 1;
        let mut max_w = Weight::zero();
        let mut max_d = Duration::ZERO;
        let mut quiet: std::collections::HashSet<SeatId> = Default::default();
        // Epoch k covers slots s0 + k·EPOCH ..= s0 + (k+1)·EPOCH − 1; its first block sets
        // the admission cap from the eligible count.
        for epoch in 0..EPOCHS {
            let end = s0 + (epoch + 1) * EPOCH - 1;
            let mut admitted = 0u32;
            let mut cap = None;
            quiet.clear();
            for s in &seats {
                if quiet_draw() {
                    quiet.insert(*s);
                }
            }
            while slot <= end {
                let boundary = (slot - s0) % EPOCH == 0;
                // The cap comes from the eligible count before this epoch's admissions.
                let e_before = EligibleCount::<Test>::get();
                let (w, d) = produce_timed(slot);
                if boundary {
                    max_w = max_w.max(w);
                    max_d = max_d.max(d);
                    cap = Some((AdmissionCap::<Test>::get(), e_before));
                }
                admitted += System::events()
                    .iter()
                    .filter(|r| matches!(r.event, RuntimeEvent::SiltSeats(Event::SeatAdmitted { .. })))
                    .count() as u32;
                if (slot - s0) % WINDOW == 1 {
                    let w = SiltSeats::window_of(slot);
                    for s in &seats {
                        if !quiet.contains(s) && LastCheckInWindow::<Test>::get(s).is_none_or(|l| l < w) {
                            SiltSeats::apply_check_in(*s, w);
                        }
                    }
                }
                slot += 1;
            }
            if let Some((cap, e)) = cap {
                println!("SCALE epoch {epoch}: eligible {e}, cap {cap}, admitted {admitted}, quiet {}", quiet.len());
                assert_eq!(cap, SiltSeats::admission_cap(e));
                assert!(admitted <= cap, "epoch {epoch}: admitted {admitted} > cap {cap}");
            }
        }
        let final_e = EligibleCount::<Test>::get();
        println!("SCALE final eligible {final_e}; max on_initialize at epoch boundary: weight ref_time {} ({:.2}% of block), native {:?}",
            max_w.ref_time(), max_w.ref_time() as f64 * 100.0 / (BUDGET_REF_TIME as f64 * 10.0), max_d);
        assert!(max_w.ref_time() < BUDGET_REF_TIME, "boundary weight {} over 10% of the block", max_w.ref_time());
        assert!(max_d < Duration::from_millis(250), "boundary on_initialize took {max_d:?} natively");

        // Leader χ² over the final eligible set.
        let n = final_e as usize;
        let slots = (n as u64) * 20;
        let mut counts = vec![0u64; n];
        let index: std::collections::HashMap<SeatId, usize> =
            (0..final_e).map(|i| (Eligible::<Test>::get(i).expect("dense"), i as usize)).collect();
        for s in slot..slot + slots {
            counts[index[&SiltSeats::slot_leader(s).unwrap().0]] += 1;
        }
        let x = chi2(&counts, 20.0);
        // df = n − 1; the 1% critical value is about df + 2.33·sqrt(2·df).
        let df = (n - 1) as f64;
        let crit = df + 2.33 * (2.0 * df).sqrt();
        println!("SCALE leader chi2 = {x:.0} (critical {crit:.0}, df {df})");
        assert!(x < crit);

        // Committee χ² over many draws.
        let draws = 400u64;
        let mut ccounts = vec![0u64; n];
        for d in 0..draws {
            for (seat, _) in SiltSeats::draw_committee(final_e, &SiltSeats::committee_seed(1_000 + d, 0)) {
                ccounts[index[&seat]] += 1;
            }
        }
        let expected = draws as f64 * 150.0 / n as f64;
        let xc = chi2(&ccounts, expected);
        println!("SCALE committee chi2 = {xc:.0} (critical {crit:.0})");
        assert!(xc < crit);
    });
}
