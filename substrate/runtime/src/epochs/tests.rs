use super::*;
use crate::subnets::{Admission, Policy, Rules, Split, SubnetCall};
#[path="tests/mechanisms.rs"]
mod operator_mechanisms;
mod cutoff_withdrawals;
mod linked_keys;
mod grading;
#[cfg(feature = "serving-v36")]
mod weight_delegation;
#[cfg(feature = "sdk")]
mod grading_cost;
mod capacity;
mod roster;

/// Populate a legacy envelope for tests of its later relay, expiry, and settlement.
/// Earlier runtimes take the real timed call. On v37, first verify its rejection,
/// then reconstruct the old queue through a permitted manual commitment and its stored envelope.
pub(super) fn with_historical_envelope(actor: &Account, h: u32, call: &EpochCall) -> Result<()> {
    #[cfg(feature = "pq-grades-v37")]
    {
        use lane_grade::Grade;
        let asset = call.asset();
        let (lane, signer, hash, round, cipher, manual) = match call {
            EpochCall::CommitTimedWeights { commit_hash, round, ciphertext, .. } => {
                (0, actor, commit_hash, round, ciphertext, EpochCall::CommitWeights {
                    asset: asset.clone(), commit_hash: *commit_hash,
                })
            }
            EpochCall::MechanismGrade { mechanism, grade: Grade::Timed { commit_hash, round, ciphertext }, .. } => {
                (*mechanism, actor, commit_hash, round, ciphertext, EpochCall::MechanismGrade {
                    asset: asset.clone(), mechanism: *mechanism, grade: Grade::Commit { commit_hash: *commit_hash },
                })
            }
            EpochCall::CommitTimedMechanismWeightsFor { mechanism, hotkey, commit_hash, round, ciphertext, .. } => {
                (*mechanism, hotkey, commit_hash, round, ciphertext, EpochCall::CommitMechanismWeightsFor {
                    asset: asset.clone(), mechanism: *mechanism, hotkey: *hotkey, commit_hash: *commit_hash,
                })
            }
            _ => return dispatch(actor, h, call),
        };
        let reason = "new drand timed grades are disabled; use salted commit/reveal";
        assert_eq!(timed_grades::check_open(call).unwrap_err(), reason);
        assert_eq!(dispatch(actor, h, call).unwrap_err(), reason);
        let queue = lane_grade::queue_id(&signing_operator(asset, signer)?, lane);
        dispatch(actor, h, &manual)?;
        timed_grades::store(asset, &queue, signer, *hash, *round, cipher)
    }
    #[cfg(not(feature = "pq-grades-v37"))]
    dispatch(actor, h, call)
}

pub(super) fn config(mode: Mode) -> Config {
    Config {
        mode,
        tempo: 4,
        permits: 3,
        activity_cutoff: 20,
        bonds_moving_average: 975_000,
        kappa: 32767,
        bonds_penalty: 0,
    }
}
pub(super) fn account(n: u8) -> Account {
    [n; 32]
}
pub(super) fn create(ticker: &[u8], mode: Mode, height: u32) -> AssetId {
    create_with_split(
        ticker,
        mode,
        height,
        Split {
            miner: 5000,
            reviewers: 5000,
            owner: 0,
        },
    )
}

fn create_with_split(ticker: &[u8], mode: Mode, height: u32, split: Split) -> AssetId {
    let id = AssetId::try_from(ticker.to_vec()).unwrap();
    crate::add_balance(&account(99), 100 * subnets::GRAIN_UNIT).unwrap();
    let rules = Rules {
        policy: Policy::Epoch {
            config: config(mode),
        },
        split,
        admission: Admission::Open,
    };
    subnets::register_historical_fixture(
        &account(99),
        &[7; 32],
        height,
        &SubnetCall::Register {
            id: id.clone(),
            rules,
            fixed: false,
            lot_size: 1,
            max_burn: 100 * subnets::GRAIN_UNIT,
            bootstrap_miner: None,
        },
    )
    .unwrap();
    id
}
pub(super) fn enroll(asset: &AssetId, tag: u8, height: u32) {
    dispatch(
        &account(tag),
        height,
        &EpochCall::Enroll {
            asset: asset.clone(),
        },
    )
    .unwrap();
}
fn weights(asset: &AssetId, tag: u8, height: u32, w: &[(u16, u16)]) -> Result<()> {
    dispatch(
        &account(tag),
        height,
        &EpochCall::SetWeights {
            asset: asset.clone(),
            weights: w.to_vec().try_into().unwrap(),
        },
    )
}
pub(super) fn run(asset: &AssetId, height: u32) -> Result<()> {
    dispatch(
        &account(128),
        height,
        &EpochCall::Settle {
            asset: asset.clone(),
        },
    )
}

#[test]
fn full_mixed_and_resumed_burn_votes_keep_dividends_and_consume_each_grain_once() {
    for mode in [
        Mode::Yuma,
        Mode::Null,
        Mode::YumaLiquid {
            low: 45875,
            high: 58982,
            steepness: 4,
            consensus: Consensus::Previous,
        },
    ] {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset = create(b"BURN", mode, 10);
            for tag in [1, 2] {
                enroll(&asset, tag, 11);
            }
            let epoch = 4 * crate::INITIAL_SUBSIDY;
            let miners = epoch / 2;
            run(&asset, 14).unwrap(); // No stake and no scores: only actual members bootstrap.
            run(&asset, 18).unwrap(); // First funded permits.
            let prior = subnets::get(&asset).unwrap().issued;
            let voters = state(&asset)
                .unwrap()
                .members
                .into_iter()
                .flatten()
                .filter(|m| m.permitted)
                .map(|m| m.account[0])
                .collect::<Vec<_>>();
            assert!(!voters.is_empty());
            let set = |height, row: &[(u16, u16)]| {
                for &tag in &voters {
                    weights(&asset, tag, height, row).unwrap();
                }
            };
            // Moving the virtual column past one extra real UID must preserve the original vote.
            set(19, &[(BURN_UID, 1)]);
            enroll(&asset, 3, 20);
            assert!(weights(&asset, 3, 20, &[(BURN_UID, 1)]).is_err());
            assert!(weights(&asset, voters[0], 20, &[(BURN_UID, 1), (BURN_UID, 2)]).is_err());
            assert!(weights(&asset, voters[0], 20, &[(BURN_UID - 1, 1)]).is_err());
            let verify = |height, total, current, miner_reward| {
                run(&asset, height).unwrap();
                let last = state(&asset).unwrap().last.unwrap();
                assert_eq!(last.scheduled, epoch);
                assert_eq!(last.issued, epoch);
                assert_eq!(
                    last.payouts.iter().map(|v| v.2).sum::<u64>(),
                    epoch - miners
                );
                assert_eq!(
                    last.payouts.iter().map(|v| v.1).sum::<u64>(),
                    miners - current
                );
                assert_eq!(
                    last.payouts.iter().find(|v| v.0 == account(3)).unwrap().1,
                    miner_reward
                );
                assert_eq!(subnets::Burned::get(&asset), total);
                assert_eq!(LastBurn::get(&asset), current);
                #[cfg(feature = "sdk")]
                let issued = subnets::get(&asset).unwrap().issued;
                #[cfg(feature = "sdk")]
                assert_eq!(
                    crate::holder::execute(crate::holder::Query::SubnetBurn {
                        asset: asset.clone()
                    }),
                    crate::holder::Answer::SubnetBurn {
                        issued,
                        burned: total,
                        circulating: issued - total,
                        last_burn: current
                    }
                );
                assert!(run(&asset, height).is_err());
                subnets::audit(&asset, 0).unwrap();
            };
            verify(22, miners, miners, 0);
            set(23, &[(2, 1), (BURN_UID, 1)]);
            verify(26, miners + miners / 2, miners / 2, miners / 2);
            set(27, &[(2, 1)]);
            verify(30, miners + miners / 2, 0, miners);
            assert_eq!(subnets::get(&asset).unwrap().issued - prior, 3 * epoch);
            deactivate(&asset, 30).unwrap();
            activate(&asset, 30, &config(mode)).unwrap();
            assert_eq!(subnets::Burned::get(&asset), miners + miners / 2);
            assert_eq!(LastBurn::get(&asset), 0);
            assert!(!BurnColumns::contains_key(&asset));
        });
    }
}

#[test]
fn burn_bond_is_not_inherited_by_a_reused_voter_uid_or_counted_as_a_bootstrap_miner() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = create(b"REUSE", Mode::Yuma, 10);
        for tag in [1, 99] {
            enroll(&id, tag, 11);
        }
        // The owner has a permit at registration, but cannot silently replace the
        // fair-launch window. The caller can retry once validator stake is funded.
        assert!(
            weights(&id, 99, 12, &[(BURN_UID, 1)])
                .unwrap_err()
                .contains("funded validator")
        );
        assert!(
            state(&id).unwrap().members[1]
                .as_ref()
                .unwrap()
                .weights
                .is_empty()
        );
        run(&id, 14).unwrap();
        assert_eq!(LastBurn::get(&id), 0);
        assert_eq!(state(&id).unwrap().last.unwrap().payouts.len(), 2);
        run(&id, 18).unwrap();
        weights(&id, 99, 19, &[(BURN_UID, 1)]).unwrap();
        weights(&id, 1, 19, &[(BURN_UID, 1)]).unwrap();
        run(&id, 22).unwrap();
        assert!(BurnColumns::get(&id).unwrap().bonds[0] > 0);
        dispatch(&account(1), 23, &EpochCall::Resign { asset: id.clone() }).unwrap();
        enroll(&id, 4, 23);
        assert_eq!(BurnColumns::get(&id).unwrap().bonds[0], 0);
        assert!(
            state(&id).unwrap().members[0]
                .as_ref()
                .unwrap()
                .weights
                .is_empty()
        );
        // Registration in the owner's name alone never marks the owner as a burn sink.
        weights(&id, 99, 24, &[(1, 1)]).unwrap();
        run(&id, 26).unwrap();
        assert_eq!(LastBurn::get(&id), 0);
        assert!(state(&id).unwrap().last.unwrap().payouts[1].1 > 0);
        subnets::audit(&id, 0).unwrap();
    });
}

#[test]
fn burned_issuance_stays_under_the_lifetime_cap_and_past_burn_weights_can_expire() {
    sp_io::TestExternalities::default().execute_with(|| {
        let limit = silt_election::MAX_ISSUED_GRAINS;
        let cap = create(b"CAP", Mode::Yuma, 2);
        subnets::record_epoch_issuance(&cap, limit - 1, limit - 1).unwrap();
        assert!(subnets::record_epoch_issuance(&cap, 1, 2).is_err());
        subnets::record_epoch_issuance(&cap, 1, 1).unwrap();
        assert!(subnets::record_epoch_issuance(&cap, 1, 0).is_err());
        assert_eq!(subnets::get(&cap).unwrap().issued, limit);
        assert_eq!(subnets::Burned::get(&cap), limit);
        subnets::audit(&cap, 0).unwrap();

        let asset = create(b"STALE", Mode::Yuma, 10);
        enroll(&asset, 1, 11);
        run(&asset, 14).unwrap();
        run(&asset, 18).unwrap();
        weights(&asset, 1, 19, &[(BURN_UID, 1)]).unwrap();
        for end in [22, 26, 30, 34, 38] {
            run(&asset, end).unwrap();
            assert_eq!(LastBurn::get(&asset), 2 * crate::INITIAL_SUBSIDY);
        }
        let previously_burned = subnets::Burned::get(&asset);
        run(&asset, 42).unwrap(); // age 23 exceeds cutoff 20
        assert_eq!(LastBurn::get(&asset), 0);
        assert_eq!(subnets::Burned::get(&asset), previously_burned);
        assert_eq!(
            state(&asset).unwrap().last.unwrap().issued,
            2 * crate::INITIAL_SUBSIDY
        );
        subnets::audit(&asset, 0).unwrap();
    });
}

#[test]
fn null_vectors_match_upstream_winner_inactive_tie_and_no_stake_cases() {
    // RaoFoundation/subtensor 24e1fc7, tests/null_consensus.rs:
    // null_consensus_winner_incentives_and_stake_dividends_ignore_activity,
    // null_consensus_selects_winner_before_normalized_stake_rounding,
    // null_consensus_no_stake_has_only_equal_miner_emissions.
    let eligible = vec![true; 4];
    let mut weights = vec![vec![0; 4]; 4];
    weights[0] = vec![0, 0, 3, 1];
    weights[1][3] = 65535;
    let empty = vec![vec![0; 4]; 4];
    let test = |stakes: &[u64]| {
        score(
            &config(Mode::Null),
            &eligible,
            stakes,
            &[false; 4],
            &weights,
            &empty,
            false,
        )
    };
    let values = test(&[300_000_000, 100_000_000, 0, 0]);
    assert_eq!(
        scoring::apportion(&values.miner, 500_000),
        vec![0, 0, 375_000, 125_000]
    );
    assert_eq!(
        scoring::apportion(&values.validator, 500_000),
        vec![375_000, 125_000, 0, 0]
    );
    assert_eq!(scoring::winner(&[100, 100, 0, 0], &[true; 4]), Some(0));
    assert_eq!(
        scoring::apportion(&test(&[1_000_000_000, 1_000_000_001, 0, 0]).miner, 500_000),
        vec![0, 0, 0, 500_000]
    );
    assert_eq!(
        scoring::apportion(&test(&[0; 4]).miner, 1_000_000),
        vec![0, 0, 750_000, 250_000]
    );
    let no_rows = vec![vec![0; 4]; 4];
    let empty_scores = score(
        &config(Mode::Null),
        &eligible,
        &[0; 4],
        &[false; 4],
        &no_rows,
        &empty,
        false,
    );
    assert_eq!(
        scoring::apportion(&empty_scores.miner, 1_000_000),
        vec![250_000; 4]
    );
    assert_eq!(
        scoring::winner(&[0, 0, 0, 0], &[false, true, false, true]),
        Some(1)
    );
    assert_eq!(scoring::winner(&[0, 0], &[false, false]), None);
    assert_eq!(scoring::apportion(&[1, 1, 1], 2), vec![0, 1, 1]);
}

#[test]
fn yuma3_matches_six_epoch_upstream_fixed_alpha_bonds_and_dividends() {
    // From Subtensor 24e1fc7, tests/epoch.rs::test_yuma_3_liquid_alpha_disabled.
    let mut previous = vec![vec![0; 5]; 5];
    let expected_divs = [
        [3300, 3300, 3400],
        [3300, 3300, 3400],
        [3734, 3734, 2532],
        [3611, 3611, 2779],
        [3541, 3541, 2919],
        [3495, 3495, 3009],
    ];
    let expected_bonds = [
        [250, 250, 0],
        [494, 494, 0],
        [731, 481, 250],
        [963, 719, 244],
        [1189, 951, 238],
        [1409, 1178, 232],
    ];
    for period in 0..6 {
        let mut rows = vec![vec![0; 5]; 5];
        for row in rows.iter_mut().take(3) {
            row[3] = u16::MAX;
        }
        if period == 2 {
            rows[2][3] = 0;
            rows[2][4] = u16::MAX;
        }
        let got = score(
            &config(Mode::Yuma),
            &[true; 5],
            &[33, 33, 34, 0, 0],
            &[true, true, true, false, false],
            &rows,
            &previous,
            false,
        );
        assert_eq!(
            scoring::apportion(&got.miner, 1_000_000),
            vec![0, 0, 0, 1_000_000, 0]
        );
        for (actual, expected) in scoring::apportion(&got.validator, 10_000)
            .iter()
            .zip(expected_divs[period])
        {
            assert!(
                actual.abs_diff(expected) <= 2,
                "epoch {period}, {actual} versus {expected}"
            );
        }
        for (actual, expected) in [got.bonds[0][3], got.bonds[2][3], got.bonds[2][4]]
            .iter()
            .zip(expected_bonds[period])
        {
            assert!((u64::from(*actual) * 10_000 / 65_535).abs_diff(expected) <= 2);
        }
        previous = got.bonds;
    }
}

#[test]
fn windows_bootstrap_stake_pay_once_guard_backlog_and_never_touch_silt() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = create(b"EARN", Mode::Null, 10);
        let owner_silt = crate::Free::<crate::Runtime>::get(account(99));
        for tag in [1, 2] {
            enroll(&asset, tag, 11);
        }
        assert!(run(&asset, 13).is_err());
        on_height(14).unwrap();
        assert!(run(&asset, 14).is_err());
        let expected = 4 * crate::INITIAL_SUBSIDY;
        assert_eq!(state(&asset).unwrap().last.unwrap().issued, expected);
        assert_eq!(
            delegation::validator(&asset, &account(1)).unwrap().stake,
            expected / 2
        );
        assert!(
            state(&asset).unwrap().members[0]
                .as_ref()
                .unwrap()
                .permitted
        ); // first UID wins an all-zero tie
        on_height(18).unwrap();
        weights(&asset, 1, 19, &[(1, 3)]).unwrap();
        assert!(weights(&asset, 2, 19, &[(0, 1)]).is_err());
        assert!(weights(&asset, 1, 22, &[(0, 1)]).is_err());
        assert!(
            dispatch(
                &account(3),
                22,
                &EpochCall::Enroll {
                    asset: asset.clone()
                }
            )
            .is_err()
        );
        assert!(ensure_current(&asset, 22).is_err());
        run(&asset, 30).unwrap();
        assert_eq!(state(&asset).unwrap().through, 22);
        assert!(ensure_current(&asset, 30).is_err());
        run(&asset, 30).unwrap();
        run(&asset, 30).unwrap();
        assert!(run(&asset, 30).is_err());
        ensure_current(&asset, 30).unwrap();
        assert_eq!(subnets::get(&asset).unwrap().issued, 5 * expected);
        assert_eq!(crate::Free::<crate::Runtime>::get(account(99)), owner_silt);
        subnets::audit(&asset, 0).unwrap();
        delegation::audit(&asset).unwrap();
    });
}

#[test]
fn empty_window_expires_and_budget_crosses_halving_exactly() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = create(b"ERA", Mode::Yuma, 1);
        run(&asset, 5).unwrap();
        assert_eq!(subnets::get(&asset).unwrap().issued, 0);
        // Prepare a cursor as if all previous windows were empty. Uses real
        // issued_through at the halving, independently of stake or other subnets.
        Epochs::mutate(&asset, |s| s.as_mut().unwrap().through = crate::ERA - 2);
        NextClose::insert(&asset, crate::ERA + 2);
        enroll(&asset, 3, crate::ERA - 1);
        run(&asset, crate::ERA + 2).unwrap();
        let receipt = state(&asset).unwrap().last.unwrap();
        assert_eq!(receipt.scheduled, 3 * crate::INITIAL_SUBSIDY);
        assert_eq!(receipt.issued, receipt.scheduled);
        assert!(closed_at(&asset, crate::ERA + 2));
    });
}

#[test]
fn scheduler_fairness_clean_mode_changes_and_uid_reuse() {
    sp_io::TestExternalities::default().execute_with(|| {
        let first = create(b"AAA", Mode::Null, 10);
        let second = create(b"BBB", Mode::Yuma, 10);
        for id in [&first, &second] {
            enroll(id, 1, 11);
            enroll(id, 2, 11);
        }
        assert!(reconfigure(&first, 11, &config(Mode::Yuma)).is_err());
        on_height(14).unwrap();
        on_height(15).unwrap();
        assert_eq!(
            (
                state(&first).unwrap().through,
                state(&second).unwrap().through
            ),
            (14, 14)
        );
        assert!(deactivate(&first, 15).is_err());
        run(&first, 18).unwrap();
        reconfigure(&first, 18, &config(Mode::Yuma)).unwrap();
        assert_eq!(state(&first).unwrap().members.len(), 2);
        weights(&first, 1, 19, &[(1, u16::MAX)]).unwrap();
        dispatch(
            &account(2),
            19,
            &EpochCall::Resign {
                asset: first.clone(),
            },
        )
        .unwrap();
        enroll(&first, 3, 19);
        let s = state(&first).unwrap();
        assert_eq!(s.members[1].as_ref().unwrap().account, account(3));
        assert!(s.members[0].as_ref().unwrap().weights.is_empty());
        run(&first, 22).unwrap();
        deactivate(&first, 22).unwrap();
        assert!(closed_at(&first, 22));
        on_height(23).unwrap();
        assert_eq!(scheduler::plan(26, scheduler::MAX_BUDGET).assets, vec![second]);
    });
}

fn score(
    config: &Config,
    eligible: &[bool],
    stakes: &[u64],
    active: &[bool],
    rows: &[Vec<u16>],
    previous: &[Vec<u16>],
    bootstrap: bool,
) -> scoring::Scores {
    let n = stakes.len();
    let present = vec![vec![true; n]; n];
    let input = scoring::Inputs {
        eligible,
        stakes,
        active,
        rows,
        previous,
        present: &present,
        consensus: &[],
    };
    scoring::evaluate(config, &input, bootstrap)
}

#[test]
fn liquid_yuma3_matches_six_epoch_upstream_first_mover_scenario() {
    // Subtensor 24e1fc7 ::test_yuma_3_kappa_moves_first. The largest validator
    // changes miner, then the second and third follow one epoch apart.
    let mut cfg = config(Mode::YumaLiquid {
        low: 6553,
        high: 19660,
        steepness: 1000,
        consensus: Consensus::Current,
    });
    cfg.bonds_penalty = 0;
    let expected_divs = [
        [8000, 1000, 1000],
        [10000, 0, 0],
        [9382, 618, 0],
        [8819, 773, 407],
        [8564, 844, 592],
        [8418, 884, 697],
    ];
    let expected_bonds = [
        [1013, 0, 1013, 0, 1013, 0],
        [908, 1013, 3697, 0, 3697, 0],
        [815, 1924, 3170, 1013, 5580, 0],
        [731, 2742, 2765, 1924, 4306, 1013],
        [656, 3478, 2435, 2742, 3589, 1924],
        [588, 4139, 2157, 3478, 3089, 2742],
    ];
    let mut previous = vec![vec![0; 5]; 5];
    let mut present = vec![vec![false; 5]; 5];
    for row in &mut present[..3] {
        row[3] = true;
        row[4] = true;
    }
    let mut rows = vec![vec![0; 5]; 5];
    for row in &mut rows[..3] {
        row[3] = u16::MAX;
    }
    for period in 0..6 {
        if (1..=3).contains(&period) {
            rows[period - 1][3] = 0;
            rows[period - 1][4] = u16::MAX;
        }
        let input = scoring::Inputs {
            eligible: &[true; 5],
            stakes: &[8, 1, 1, 0, 0],
            active: &[true, true, true, false, false],
            rows: &rows,
            previous: &previous,
            present: &present,
            consensus: &[],
        };
        let got = scoring::evaluate(&cfg, &input, false);
        for (actual, expected) in scoring::apportion(&got.validator, 10_000)
            .iter()
            .zip(expected_divs[period])
        {
            assert!(
                actual.abs_diff(expected) <= 2,
                "epoch {period} dividend {actual} vs {expected}"
            );
        }
        let bonds = got.bonds.iter().take(3).flat_map(|row| &row[3..5]);
        for (&actual, expected) in bonds.zip(expected_bonds[period]) {
            assert!(
                (u64::from(actual) * 10_000 / 65_535).abs_diff(expected) <= 2,
                "epoch {period} bond {actual} vs {expected}"
            );
        }
        previous = got.bonds;
    }
}

#[test]
fn configuration_waits_for_the_previous_window_and_survives_an_empty_boundary() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = create(b"SWITCH", Mode::Null, 10);
        let mut next = config(Mode::Yuma);
        next.tempo = 6;
        let change = EpochCall::ScheduleConfig {
            asset: id.clone(),
            version: 1,
            config: next,
        };
        assert!(dispatch(&account(1), 11, &change).is_err());
        dispatch(&account(99), 11, &change).unwrap();
        assert_eq!(pending(&id).unwrap().effective_after, 14);
        assert!(
            subnets::dispatch(
                &account(99),
                &[7; 32],
                12,
                &SubnetCall::Freeze {
                    id: id.clone(),
                    version: 1
                }
            )
            .is_err()
        );
        dispatch(
            &account(99),
            12,
            &EpochCall::CancelConfig {
                asset: id.clone(),
                version: 1,
            },
        )
        .unwrap();
        dispatch(&account(99), 13, &change).unwrap();
        assert_eq!(state(&id).unwrap().config.mode, Mode::Null);
        on_height(14).unwrap();
        assert_eq!(state(&id).unwrap().config, next);
        assert_eq!(subnets::get(&id).unwrap().version, 2);
        assert_eq!(NextClose::get(&id), Some(20));
        assert_eq!(subnets::get(&id).unwrap().issued, 0);
        assert!(pending(&id).is_none());
        assert!(dispatch(&account(99), 15, &change).is_err());
    });
}

#[test]
fn yuma_permits_use_normalized_q32_while_null_elects_by_raw_stake() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = create(b"SCALE", Mode::Yuma, 1);
        for a in [1, 2, 3] {
            enroll(&id, a, 2);
        }
        let mut s = state(&id).unwrap();
        s.config.permits = 3;
        set_permits(&id, &mut s, &[1, (1 << 40) + 1, 1 << 40], &account(99));
        assert!(!s.members[0].as_ref().unwrap().permitted);
        s.config.permits = 1;
        set_permits(&id, &mut s, &[(1 << 39) + 1, 1 << 39, 1 << 40], &account(99));
        assert!(s.members[2].as_ref().unwrap().permitted);
        s.config.mode = Mode::Null;
        set_permits(&id, &mut s, &[1, (1 << 40) + 1, 1 << 40], &account(99));
        assert!(s.members[1].as_ref().unwrap().permitted);
    });
}

#[test]
fn null_masks_replaced_and_same_block_scores_and_ignores_the_old_winners_row() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = create(b"ROW", Mode::Null, 1);
        enroll(&id, 1, 2);
        enroll(&id, 2, 2);
        run(&id, 5).unwrap();
        run(&id, 9).unwrap();
        // Give UID 0 a material lead before the first 3-way, grain-rounded payout.
        delegation::dispatch(
            &account(2),
            10,
            &delegation::DelegationCall::Switch {
                asset: id.clone(),
                from: account(2),
                to: account(1),
                amount: Some(100_000_000),
            },
        )
        .unwrap();
        enroll(&id, 3, 10);
        weights(&id, 1, 10, &[(0, 100), (2, 65535)]).unwrap();
        run(&id, 13).unwrap();
        let miners = |id: &AssetId| {
            state(id)
                .unwrap()
                .last
                .unwrap()
                .payouts
                .iter()
                .map(|p| p.1)
                .collect::<Vec<_>>()
        };
        assert_eq!(miners(&id), vec![166_666_666, 166_666_667, 166_666_667]); // self and same-block UID masked
        weights(&id, 1, 14, &[(2, 65535)]).unwrap();
        run(&id, 17).unwrap();
        assert_eq!(miners(&id), vec![0, 0, 500_000_000]);
        // Stake moving to UID 1 before the next epoch changes who wins. UID 0
        // can sign until the election, but its row cannot distribute that budget.
        delegation::dispatch(
            &account(1),
            18,
            &delegation::DelegationCall::Switch {
                asset: id.clone(),
                from: account(1),
                to: account(2),
                amount: None,
            },
        )
        .unwrap();
        assert!(weights(&id, 2, 18, &[(2, 1)]).is_err());
        run(&id, 21).unwrap();
        assert_eq!(miners(&id), vec![166_666_666, 166_666_667, 166_666_667]);
        assert!(weights(&id, 1, 22, &[(2, 1)]).is_err());
        weights(&id, 2, 22, &[(2, 1)]).unwrap();
        dispatch(&account(3), 22, &EpochCall::Resign { asset: id.clone() }).unwrap();
        enroll(&id, 4, 23);
        run(&id, 25).unwrap();
        assert_eq!(miners(&id), vec![166_666_666, 166_666_667, 166_666_667]); // prior UID 2's row was purged
    });
}

#[test]
fn metagraph_discovery_has_stable_netuid_and_clears_resigned_endpoints() {
    use discovery::{Endpoint, neurons};
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = create(b"VEC", Mode::Yuma, 10);
        let id = subnets::Netuids::get(&asset).unwrap();
        assert_eq!(subnets::Symbols::get(id), Some(asset.clone()));
        let other = create(b"SCI", Mode::Null, 12_000);
        assert_ne!(subnets::Netuids::get(other), Some(id));
        let mut ep = Endpoint {
            version: 7,
            ip_type: 4,
            ip: [0; 16],
            port: 8091,
            protocol: 4,
        };
        ep.ip[12..].copy_from_slice(&[192, 0, 2, 12]);
        let serve = |ep: Endpoint| EpochCall::ServeAxon {
            asset: asset.clone(),
            endpoint: ep,
        };
        assert!(dispatch(&account(1), 11, &serve(ep.clone())).is_err());
        enroll(&asset, 1, 11);
        assert!(
            dispatch(
                &account(1),
                12,
                &serve(Endpoint {
                    port: 0,
                    ..ep.clone()
                })
            )
            .is_err()
        );
        dispatch(&account(1), 12, &serve(ep.clone())).unwrap();
        let row = neurons(&asset).unwrap().pop().unwrap();
        assert_eq!((row.uid, row.axon), (0, Some((12, ep))));
        dispatch(
            &account(1),
            13,
            &EpochCall::Resign {
                asset: asset.clone(),
            },
        )
        .unwrap();
        enroll(&asset, 2, 13);
        let row = neurons(&asset).unwrap().pop().unwrap();
        assert_eq!((row.uid, row.axon, row.scores), (0, None, None));
    });
}

#[test]
fn metagraph_reports_upstream_emission_separately_from_alpha_custody() {
    use discovery::{Metrics, metrics};
    for mode in [Mode::Null, Mode::Yuma] {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset = create_with_split(
                b"DISPLAY",
                mode,
                10,
                Split {
                    miner: 7300,
                    reviewers: 1600,
                    owner: 1100,
                },
            );
            enroll(&asset, 1, 11);
            enroll(&asset, 2, 11);
            assert_eq!(metrics(&asset).unwrap()[0].1, Some(Metrics::default()));
            run(&asset, 14).unwrap(); // The fair-launch bootstrap uses Null's allocation.
            let initial = metrics(&asset).unwrap()[0].1.clone().unwrap();
            assert_eq!((initial.emission, initial.incentive), (445_000_000, 32_767));
            run(&asset, 18).unwrap();
            let last = state(&asset).unwrap().last.unwrap();
            let display = metrics(&asset).unwrap();
            for (uid, value) in display {
                let metric = value.unwrap();
                let (_, miner, validator) = last.payouts[usize::from(uid)];
                assert_eq!((metric.emission, metric.validator_trust), (445_000_000, 0));
                assert_eq!(validator, 80_000_000);
                if mode == Mode::Null {
                    assert_eq!(metric.emission, miner + validator);
                    assert_eq!((metric.incentive, metric.dividends), (32_767, 32_767));
                } else {
                    assert_eq!(miner, 0); // Yuma displayed the full participant budget, paid only funded dividends.
                    assert_eq!((metric.incentive, metric.dividends), (0, 0));
                }
            }
            assert_eq!(last.owner_reward, 110_000_000);
            subnets::audit(&asset, 0).unwrap();
            discovery::LastMetrics::remove(&asset); // Rehearse an already settled v15 storage image.
            assert!(
                metrics(&asset)
                    .unwrap()
                    .iter()
                    .all(|(_, value)| value.is_none())
            );
            dispatch(
                &account(1),
                18,
                &EpochCall::Resign {
                    asset: asset.clone(),
                },
            )
            .unwrap();
            enroll(&asset, 3, 18);
            assert_eq!(metrics(&asset).unwrap()[0], (0, Some(Metrics::default())));
        });
    }
}

mod manual_commit;

#[cfg(feature = "key-migration-v31")]
#[test]
fn ownership_handover_moves_only_the_owner_derived_permit() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = create(b"HOLDER", Mode::Yuma, 1);
        for who in [99, 1, 2] { enroll(&id, who, 2); }
        let mut s = state(&id).unwrap();
        s.config.permits = 1;
        set_permits(&id, &mut s, &[0, 0, 100], &account(99));
        save(&id, &s);
        let permissions = || state(&id).unwrap().members.iter().flatten().map(|m| m.permitted).collect::<Vec<_>>();
        assert_eq!(permissions(), [true, false, true]);
        OwnerSeat::remove(&id); // Pre-upgrade ambiguity must not create a new permit.
        assert!(transfer_owner_permit(&id, &account(99), &account(1)).is_err());
        assert_eq!(permissions(), [true, false, true]);
        set_permits(&id, &mut s, &[0, 0, 100], &account(99));
        transfer_owner_permit(&id, &account(99), &account(1)).unwrap();
        assert_eq!(permissions(), [false, true, true]);
        // The third member already earned a permit. It retains it after two transfers.
        transfer_owner_permit(&id, &account(1), &account(2)).unwrap();
        assert_eq!(permissions(), [false, false, true]);
        transfer_owner_permit(&id, &account(2), &account(99)).unwrap();
        assert_eq!(permissions(), [true, false, true]);
    });
}
