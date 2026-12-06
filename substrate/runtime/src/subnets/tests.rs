#[cfg(feature = "subnet-start-v35")]
mod owner_registration;
use super::*;
use crate::{Free, NativeBurned, ERA, INITIAL_SUBSIDY};

const OWNER: Account = [1; 32];
const WORKER: Account = [2; 32];
const BUYER: Account = [3; 32];
const A: Account = [4; 32];
const B: Account = [5; 32];
const C: Account = [6; 32];
const GENESIS: [u8; 32] = [37; 32];

fn id(name: &str) -> AssetId {
    name.as_bytes().to_vec().try_into().unwrap()
}
fn objective() -> Rules {
    Rules {
        policy: Policy::Dot,
        split: Split {
            miner: 10_000,
            reviewers: 0,
            owner: 0,
        },
        admission: Admission::Open,
    }
}
fn research() -> Rules {
    Rules {
        policy: Policy::Review {
            rules: b"Verify the data independently and vote on the submitted artifact."
                .to_vec()
                .try_into()
                .unwrap(),
            reviewers: vec![A, B, C].try_into().unwrap(),
            threshold: 2,
        },
        split: Split {
            miner: 5_000,
            reviewers: 5_000,
            owner: 0,
        },
        admission: Admission::Open,
    }
}
fn register(
    name: &str,
    rules: Rules,
    fixed: bool,
    bootstrap_miner: Option<Account>,
    max_burn: u64,
) -> SubnetCall {
    SubnetCall::Register {
        id: id(name),
        rules,
        fixed,
        lot_size: 1,
        max_burn,
        bootstrap_miner,
    }
}
fn call(actor: Account, height: u32, action: SubnetCall) -> Result<(), String> {
    dispatch(&actor, &GENESIS, height, &action)
}
fn setup(test: impl FnOnce()) {
    sp_io::TestExternalities::default().execute_with(|| {
        Free::<Runtime>::insert(OWNER, 100 * GRAIN_UNIT);
        test()
    });
}
fn objective_job(id: &AssetId, version: u32, deadline: u32) -> SubnetCall {
    SubnetCall::Open {
        id: id.clone(),
        version,
        worker: WORKER,
        deadline,
        assignment: Assignment::Dot {
            left: vec![-2, 3].try_into().unwrap(),
            right: vec![7, 5].try_into().unwrap(),
        },
        bounty: 0,
        fee_per_vote: 0,
    }
}
fn integer(id: &AssetId, task: u64, value: i128) -> SubnetCall {
    SubnetCall::Submit {
        id: id.clone(),
        task,
        output: Output::Integer(value),
    }
}
fn digest(value: u8) -> Digest48 {
    vec![value; 48].try_into().unwrap()
}
fn research_job(
    id: &AssetId,
    version: u32,
    deadline: u32,
    bounty: u64,
    fee_per_vote: u64,
) -> SubnetCall {
    SubnetCall::Open {
        id: id.clone(),
        version,
        worker: WORKER,
        deadline,
        assignment: Assignment::Review { brief: digest(100) },
        bounty,
        fee_per_vote,
    }
}
fn submit_artifact(id: &AssetId, task: u64) -> SubnetCall {
    SubnetCall::Submit {
        id: id.clone(),
        task,
        output: Output::Artifact(digest(101)),
    }
}
fn vote(id: &AssetId, task: u64, approve: bool) -> SubnetCall {
    SubnetCall::Vote {
        id: id.clone(),
        task,
        artifact: digest(101),
        approve,
    }
}

#[test]
fn same_height_burn_competition_decay_quote_protection_and_rollback() {
    setup(|| {
        let height = 60;
        let grain = GRAIN_UNIT;
        assert_eq!(registration_price(height), Ok(grain));
        for (name, price) in [("VEC", grain), ("SCI", 2 * grain), ("EDIT", 4 * grain)] {
            let tx = register(name, objective(), false, None, price);
            if price > grain {
                let previous = Free::<Runtime>::get(OWNER);
                assert!(call(
                    OWNER,
                    height,
                    register(name, objective(), false, None, price - 1)
                )
                .is_err());
                assert!(call(BUYER, height, tx.clone()).is_err());
                assert_eq!(Free::<Runtime>::get(OWNER), previous);
                assert_eq!(registration_price(height), Ok(price));
                assert!(!exists(&id(name)));
            }
            call(OWNER, height, tx).unwrap();
            assert_eq!(get(&id(name)).unwrap().registration_burn, price);
        }
        for name in ["SILT", "aB", "X", "9X", "X?", "VEC"] {
            assert!(call(
                OWNER,
                height,
                register(name, objective(), false, None, u64::MAX)
            )
            .is_err());
        }
        assert_eq!(NativeBurned::<Runtime>::get(), 7 * grain);
        assert_eq!(Free::<Runtime>::get(OWNER), 93 * grain);
        assert_eq!(
            registration_price(height + 1),
            Ok(8 * grain - (4 * grain) / 9_600)
        );
        assert_eq!(registration_price(height + 9_600), Ok(4 * grain));
        assert_eq!(registration_price(height + 16_800), Ok(grain));
        assert_eq!(registration_price(height + 200_000), Ok(grain));
        assert!(registration_price(height - 1).is_err());
    });
}

#[test]
fn independent_subnets_pay_accepted_work_at_their_own_age_with_no_trades() {
    setup(|| {
        let vec = id("VEC");
        let sci = id("SCI");
        let born = 10;
        call(
            OWNER,
            born,
            register("VEC", objective(), true, None, GRAIN_UNIT),
        )
        .unwrap();
        let boundary = born + ERA;
        call(OWNER, boundary - 1, objective_job(&vec, 1, boundary)).unwrap();
        assert!(call(BUYER, boundary - 1, integer(&vec, 1, 1)).is_err());
        assert!(call(WORKER, boundary - 1, integer(&vec, 1, 2)).is_err());
        call(WORKER, boundary - 1, integer(&vec, 1, 1)).unwrap();
        assert_eq!(balance(&vec, &WORKER), INITIAL_SUBSIDY);
        assert!(call(OWNER, boundary - 1, objective_job(&vec, 1, boundary)).is_err());
        call(OWNER, boundary, objective_job(&vec, 1, boundary + 1)).unwrap();
        call(WORKER, boundary, integer(&vec, 2, 1)).unwrap();
        assert_eq!(
            get(&vec).unwrap().issued,
            INITIAL_SUBSIDY + INITIAL_SUBSIDY / 2
        );
        let native = Free::<Runtime>::get(OWNER);
        call(
            OWNER,
            boundary,
            register("SCI", research(), true, None, GRAIN_UNIT),
        )
        .unwrap();
        call(OWNER, boundary, research_job(&sci, 1, boundary + 1, 0, 0)).unwrap();
        call(WORKER, boundary, submit_artifact(&sci, 1)).unwrap();
        call(A, boundary, vote(&sci, 1, true)).unwrap();
        call(B, boundary, vote(&sci, 1, true)).unwrap();
        assert_eq!(get(&sci).unwrap().issued, INITIAL_SUBSIDY);
        assert_eq!(balance(&sci, &WORKER), INITIAL_SUBSIDY / 2);
        assert_eq!(balance(&sci, &A), INITIAL_SUBSIDY / 4);
        assert_eq!(balance(&sci, &B), INITIAL_SUBSIDY / 4);
        assert_eq!(balance(&sci, &C), 0);
        assert_eq!(
            get(&vec).unwrap().issued,
            INITIAL_SUBSIDY + INITIAL_SUBSIDY / 2
        );
        assert_eq!(Free::<Runtime>::get(OWNER), native - GRAIN_UNIT);
        assert_eq!(balance(&vec, &OWNER), 0);
        assert_eq!(balance(&sci, &OWNER), 0);
        audit(&vec, 0).unwrap();
        audit(&sci, 0).unwrap();
        assert!(audit(&vec, 1).is_err());
        let end = born + 28 * ERA;
        call(OWNER, end, objective_job(&vec, 1, end + 1)).unwrap();
        call(WORKER, end, integer(&vec, 3, 1)).unwrap();
        assert_eq!(get(&vec).unwrap().last.unwrap().minted, 0);
        let full_schedule: u64 = (0..40)
            .map(|era| u64::from(ERA) * crate::subsidy(1 + era * ERA))
            .sum();
        assert!(full_schedule <= silt_election::MAX_ISSUED_GRAINS);
        assert_eq!(full_schedule, crate::issued_through(u32::MAX));
    });
}

#[test]
fn versioned_edits_freeze_and_review_escrow_pay_dissent_reject_and_expire() {
    setup(|| {
        let id = id("REV");
        call(
            OWNER,
            10,
            register("REV", objective(), false, None, GRAIN_UNIT),
        )
        .unwrap();
        call(OWNER, 10, objective_job(&id, 1, 12)).unwrap();
        let edit = SubnetCall::Edit {
            id: id.clone(),
            version: 1,
            rules: research(),
        };
        assert!(call(OWNER, 10, edit.clone()).is_err());
        call(WORKER, 10, integer(&id, 1, 1)).unwrap();
        call(
            WORKER,
            10,
            SubnetCall::Transfer {
                id: id.clone(),
                to: OWNER,
                amount: 1000,
            },
        )
        .unwrap();
        assert!(call(BUYER, 10, edit.clone()).is_err());
        call(OWNER, 10, edit.clone()).unwrap();
        assert!(call(OWNER, 10, edit).is_err());
        let freeze = SubnetCall::Freeze {
            id: id.clone(),
            version: 2,
        };
        call(OWNER, 11, freeze.clone()).unwrap();
        assert!(call(OWNER, 11, freeze).is_err());
        assert!(call(
            OWNER,
            11,
            SubnetCall::Edit {
                id: id.clone(),
                version: 3,
                rules: objective()
            }
        )
        .is_err());
        assert!(call(OWNER, 11, research_job(&id, 2, 15, 10, 4)).is_err());
        call(OWNER, 11, research_job(&id, 3, 15, 10, 4)).unwrap();
        call(WORKER, 11, submit_artifact(&id, 2)).unwrap();
        assert!(call(OWNER, 11, vote(&id, 2, true)).is_err());
        assert!(call(
            C,
            11,
            SubnetCall::Vote {
                id: id.clone(),
                task: 2,
                artifact: digest(77),
                approve: true
            }
        )
        .is_err());
        call(A, 11, vote(&id, 2, false)).unwrap();
        assert!(call(A, 11, vote(&id, 2, true)).is_err());
        call(B, 11, vote(&id, 2, true)).unwrap();
        call(C, 11, vote(&id, 2, true)).unwrap();
        let receipt = get(&id).unwrap().last.unwrap();
        assert_eq!(receipt.verdict, Verdict::Accepted);
        assert_eq!(receipt.ballot_fees, 12);
        assert!(balance(&id, &A) > 4); // a dissenting reviewer also earns the role reward
        assert_eq!(balance(&id, &OWNER), 978);
        audit(&id, 0).unwrap();
        call(OWNER, 12, research_job(&id, 3, 14, 10, 4)).unwrap();
        call(WORKER, 12, submit_artifact(&id, 3)).unwrap();
        call(A, 12, vote(&id, 3, false)).unwrap();
        call(B, 12, vote(&id, 3, false)).unwrap();
        let receipt = get(&id).unwrap().last.unwrap();
        assert_eq!(
            (receipt.verdict, receipt.minted, receipt.ballot_fees),
            (Verdict::Rejected, 0, 8)
        );
        assert_eq!(balance(&id, &OWNER), 970);
        call(OWNER, 13, research_job(&id, 3, 14, 10, 4)).unwrap();
        call(WORKER, 13, submit_artifact(&id, 4)).unwrap();
        call(C, 14, vote(&id, 4, true)).unwrap();
        audit(&id, 0).unwrap();
        let expire = SubnetCall::Expire {
            id: id.clone(),
            task: 4,
        };
        assert!(call(BUYER, 14, expire.clone()).is_err());
        assert!(call(A, 15, vote(&id, 4, true)).is_err());
        call(BUYER, 15, expire.clone()).unwrap();
        assert!(call(BUYER, 15, expire).is_err());
        let receipt = get(&id).unwrap().last.unwrap();
        assert_eq!(
            (receipt.verdict, receipt.minted, receipt.ballot_fees),
            (Verdict::Expired, 0, 4)
        );
        assert_eq!(balance(&id, &OWNER), 966);
        audit(&id, 0).unwrap();
    });
}

#[test]
fn own_token_seed_and_capacity_work_before_and_after_first_issuance() {
    setup(|| {
        let id = id("SLOT");
        let mut rules = objective();
        rules.admission = Admission::Fee {
            asset: FeeAsset::Subnet,
            amount: 7,
            capacity: Some(2),
        };
        assert!(call(
            OWNER,
            1,
            register("SLOT", rules.clone(), true, None, GRAIN_UNIT)
        )
        .is_err());
        assert_eq!(NativeBurned::<Runtime>::get(), 0);
        call(
            OWNER,
            1,
            register("SLOT", rules, true, Some(WORKER), GRAIN_UNIT),
        )
        .unwrap();
        assert!(admitted(&id, &WORKER));
        let join = SubnetCall::Join {
            id: id.clone(),
            version: 1,
            proof_nonce: None,
        };
        assert!(call(BUYER, 1, join.clone()).is_err());
        assert!(!admitted(&id, &BUYER));
        let leave = SubnetCall::Leave {
            id: id.clone(),
            version: 1,
        };
        assert!(call(WORKER, 1, leave.clone()).is_err());
        assert!(admitted(&id, &WORKER));
        call(OWNER, 2, objective_job(&id, 1, 3)).unwrap();
        assert!(call(WORKER, 2, leave.clone()).is_err());
        call(WORKER, 2, integer(&id, 1, 1)).unwrap();
        call(
            WORKER,
            2,
            SubnetCall::Transfer {
                id: id.clone(),
                to: BUYER,
                amount: 7,
            },
        )
        .unwrap();
        call(BUYER, 2, join.clone()).unwrap();
        assert_eq!(balance(&id, &OWNER), 7);
        assert_eq!(balance(&id, &BUYER), 0);
        assert!(call(BUYER, 2, join.clone()).is_err());
        assert!(call(OWNER, 2, join).is_err());
        call(BUYER, 2, leave).unwrap();
        assert!(!admitted(&id, &BUYER));
        assert_eq!(get(&id).unwrap().occupied, 1);
        audit(&id, 0).unwrap();
    });
}

#[test]
fn native_fee_and_nonce_bound_pow_admission() {
    setup(|| {
        let id = id("CPU");
        let mut rules = objective();
        rules.admission = Admission::Fee {
            asset: FeeAsset::Silt,
            amount: 7,
            capacity: Some(1),
        };
        call(
            OWNER,
            1,
            register("CPU", rules.clone(), false, None, GRAIN_UNIT),
        )
        .unwrap();
        let join = SubnetCall::Join {
            id: id.clone(),
            version: 1,
            proof_nonce: None,
        };
        assert!(call(BUYER, 1, join.clone()).is_err());
        assert!(call(OWNER, 1, objective_job(&id, 1, 2)).is_err());
        Free::<Runtime>::insert(BUYER, 7);
        let owner_free = Free::<Runtime>::get(OWNER);
        call(BUYER, 1, join).unwrap();
        assert_eq!(Free::<Runtime>::get(OWNER), owner_free + 7);
        assert_eq!(NativeBurned::<Runtime>::get(), GRAIN_UNIT);
        rules.admission = Admission::Pow {
            bits: 8,
            capacity: Some(2),
        };
        call(
            OWNER,
            2,
            SubnetCall::Edit {
                id: id.clone(),
                version: 1,
                rules,
            },
        )
        .unwrap();
        let nonce = 12;
        let proof = (0..100_000)
            .find(|p| {
                admission_hash(&GENESIS, &id, &WORKER, 2, nonce, *p)[0] == 0
                    && admission_hash(&GENESIS, &id, &WORKER, 2, nonce + 1, *p)[0] != 0
                    && admission_hash(&[6; 32], &id, &WORKER, 2, nonce, *p)[0] != 0
            })
            .unwrap();
        let claim = SubnetCall::Join {
            id: id.clone(),
            version: 2,
            proof_nonce: Some(proof),
        };
        crate::NextNonce::<Runtime>::insert(WORKER, nonce + 1);
        assert!(call(WORKER, 2, claim.clone()).is_err());
        crate::NextNonce::<Runtime>::insert(WORKER, nonce);
        assert!(dispatch(&WORKER, &[6; 32], 2, &claim).is_err());
        call(WORKER, 2, claim).unwrap();
        assert_eq!(get(&id).unwrap().occupied, 2);
    });
}

#[test]
fn bounded_program_checked_arithmetic_and_monotone_rounding() {
    use Instruction::*;
    let split = Split {
        miner: 4100,
        owner: 1800,
        reviewers: 4100,
    };
    let mut last = [0; 3];
    for total in 1..21_000 {
        let allocation = policy::entitlements(split, total);
        assert_eq!(allocation.iter().sum::<u64>(), total);
        assert!(allocation.iter().zip(last).all(|(new, old)| *new >= old));
        last = allocation;
    }
    assert_eq!(
        policy::entitlements(
            Split {
                miner: 0,
                owner: 0,
                reviewers: 10_000
            },
            u64::MAX
        ),
        [0, 0, u64::MAX]
    );
    let program = |code: Vec<Instruction>| Policy::Program {
        arity: 1,
        code: code.try_into().unwrap(),
    };
    let split = objective().split;
    assert!(program(vec![Input(1)]).validate(split).is_err());
    assert!(program(vec![Add]).validate(split).is_err());
    assert!(program(vec![Input(0), Input(0)]).validate(split).is_err());
    let code = program(vec![Input(0), Input(0), Multiply, Input(0), Multiply]);
    code.validate(split).unwrap();
    assert!(code
        .expected(&Assignment::Program {
            inputs: vec![i64::MAX].try_into().unwrap()
        })
        .is_err());
    assert_eq!(
        code.expected(&Assignment::Program {
            inputs: vec![7].try_into().unwrap()
        }),
        Ok(Some(343))
    );
    let invalid_review = Policy::Review {
        rules: b"vote".to_vec().try_into().unwrap(),
        reviewers: vec![A, A].try_into().unwrap(),
        threshold: 2,
    };
    assert!(invalid_review.validate(research().split).is_err());
}

#[test]
fn bounded_registry_pages_have_no_duplicates_omissions_or_historical_cursor_guessing() {
    setup(|| {
        for (n, name) in ["AA", "CC", "BB", "XD", "FF"].iter().enumerate() {
            call(
                OWNER,
                1 + n as u32 * 19_200,
                register(name, objective(), true, None, GRAIN_UNIT),
            )
            .unwrap();
        }
        let expected: alloc::collections::BTreeSet<_> = Networks::iter_keys().collect();
        let mut collected = alloc::collections::BTreeSet::new();
        let mut cursor = None;
        let mut page_sizes = Vec::new();
        loop {
            let p = page(cursor.as_ref(), 2).unwrap();
            page_sizes.push(p.ids.len());
            for id in p.ids {
                assert!(collected.insert(id));
            }
            cursor = p.next_after;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(page_sizes, vec![2, 2, 1]);
        assert_eq!(collected, expected);
        assert!(page(Some(&id("BAD")), 10).is_err());
        assert!(page(None, 0).is_err());
        assert!(page(None, 65).is_err());
        assert!(page(None, 5).unwrap().next_after.is_none());
    });
}

fn open_round(id: &AssetId, review: bool, submit_until: u32, review_until: u32) -> SubnetCall {
    let jobs = [WORKER, BUYER]
        .into_iter()
        .enumerate()
        .map(|(i, account)| {
            let assignment = if review {
                Assignment::Review {
                    brief: digest(i as u8),
                }
            } else {
                Assignment::Dot {
                    left: vec![3].try_into().unwrap(),
                    right: vec![i as i32 + 1].try_into().unwrap(),
                }
            };
            (account, assignment)
        })
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    SubnetCall::OpenRound {
        id: id.clone(),
        version: 1,
        submit_until,
        review_until,
        jobs,
    }
}
fn send_result(id: &AssetId, output: Output) -> SubnetCall {
    let work = round(id).unwrap();
    SubnetCall::SubmitRound {
        id: id.clone(),
        round: work.id,
        version: work.version,
        terms: work.terms,
        output,
    }
}
fn ballot(id: &AssetId, scores: &[(Option<u8>, u16)]) -> SubnetCall {
    let work = round(id).unwrap();
    SubnetCall::VoteRound {
        id: id.clone(),
        round: work.id,
        version: work.version,
        terms: work.terms,
        scores: scores
            .iter()
            .map(|(byte, weight)| (byte.map(digest), *weight))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap(),
    }
}
fn close(id: &AssetId) -> SubnetCall {
    let work = round(id).unwrap();
    SubnetCall::CloseRound {
        id: id.clone(),
        round: work.id,
        version: work.version,
        terms: work.terms,
    }
}

#[test]
fn parallel_objective_work_shares_a_single_allowance_with_legacy_tasks() {
    setup(|| {
        let id = id("VEC");
        call(
            OWNER,
            1,
            register("VEC", objective(), true, None, GRAIN_UNIT),
        )
        .unwrap();
        let open = open_round(&id, false, 5, 5);
        assert_eq!(open.encode()[0], 10);
        assert_eq!(integer(&id, 9, 1).encode()[0], 7);
        assert!(call(OWNER, 1, open.clone()).is_err());
        assert_eq!(get(&id).unwrap().sequence, 0);
        enable_parallel_work();
        call(OWNER, 1, open.clone()).unwrap();
        assert!(call(OWNER, 1, objective_job(&id, 1, 5)).is_err());
        assert!(call(OWNER, 1, open.clone()).is_err());
        assert!(call(A, 2, send_result(&id, Output::Integer(3))).is_err());
        assert!(call(WORKER, 2, send_result(&id, Output::Integer(6))).is_err());
        let mut wrong_terms = send_result(&id, Output::Integer(3));
        if let SubnetCall::SubmitRound { terms, .. } = &mut wrong_terms {
            *terms = digest(0);
        }
        assert!(call(WORKER, 2, wrong_terms).is_err());
        call(WORKER, 2, send_result(&id, Output::Integer(3))).unwrap();
        assert!(call(WORKER, 2, send_result(&id, Output::Integer(3))).is_err());
        assert!(call(OWNER, 2, close(&id)).is_err());
        call(BUYER, 3, send_result(&id, Output::Integer(6))).unwrap();
        let finalizer = close(&id);
        call(C, 3, finalizer.clone()).unwrap();
        assert!(call(C, 3, finalizer).is_err());
        assert_eq!(
            (balance(&id, &WORKER), balance(&id, &BUYER)),
            (INITIAL_SUBSIDY / 2, INITIAL_SUBSIDY / 2)
        );
        assert_eq!(last_round(&id).unwrap().minted, INITIAL_SUBSIDY);
        assert!(call(OWNER, 3, objective_job(&id, 1, 5)).is_err());
        assert!(call(OWNER, 3, open.clone()).is_err());
        call(OWNER, 4, objective_job(&id, 1, 5)).unwrap();
        call(WORKER, 4, integer(&id, 2, 1)).unwrap();
        assert!(call(OWNER, 4, open).is_err());
        assert_eq!(get(&id).unwrap().issued, 2 * INITIAL_SUBSIDY);
        audit(&id, 0).unwrap();
    });
}

#[test]
fn reviewed_parallel_work_normalizes_independent_scores_and_pays_dissenters_deterministically() {
    let run = |order: [Account; 3]| {
        let mut result = None;
        setup(|| {
            enable_parallel_work();
            let id = id("SCI");
            call(
                OWNER,
                1,
                register("SCI", research(), false, None, GRAIN_UNIT),
            )
            .unwrap();
            call(OWNER, 1, open_round(&id, true, 4, 6)).unwrap();
            assert!(call(
                OWNER,
                1,
                SubnetCall::Edit {
                    id: id.clone(),
                    version: 1,
                    rules: objective()
                }
            )
            .is_err());
            call(WORKER, 2, send_result(&id, Output::Artifact(digest(12)))).unwrap();
            assert!(call(A, 2, ballot(&id, &[(Some(12), 5), (None, 0)])).is_err());
            call(BUYER, 3, send_result(&id, Output::Artifact(digest(13)))).unwrap();
            assert!(call(A, 3, ballot(&id, &[(Some(13), 1), (Some(12), 1)])).is_err());
            assert!(call(WORKER, 3, ballot(&id, &[(Some(12), 1), (Some(13), 1)])).is_err());
            for (i, reviewer) in order.into_iter().enumerate() {
                let weights = if reviewer == A {
                    [65_535, 0]
                } else if reviewer == B {
                    [0, 1]
                } else {
                    [0, 0]
                };
                let vote = ballot(&id, &[(Some(12), weights[0]), (Some(13), weights[1])]);
                call(reviewer, 3, vote.clone()).unwrap();
                assert!(call(reviewer, 3, vote).is_err());
                if i < 2 {
                    assert_eq!(get(&id).unwrap().issued, 0);
                }
            }
            assert!(round(&id).is_none());
            let receipt = last_round(&id).unwrap();
            assert_eq!(receipt.verdict, Verdict::Accepted);
            assert_eq!(
                receipt.miners.as_slice(),
                &[(WORKER, 62_500_000), (BUYER, 62_500_000)]
            );
            assert_eq!(
                receipt.reviewers.as_slice(),
                &[(A, 41_666_667), (B, 41_666_667), (C, 41_666_666)]
            );
            assert_eq!(get(&id).unwrap().issued, INITIAL_SUBSIDY);
            audit(&id, 0).unwrap();
            result = Some(receipt);
        });
        result.unwrap()
    };
    assert_eq!(run([A, B, C]), run([C, B, A]));
}

#[test]
fn partial_rounds_bind_missing_outputs_and_fail_closed_at_quorum_and_policy_boundaries() {
    setup(|| {
        enable_parallel_work();
        let id = id("SCI");
        call(
            OWNER,
            1,
            register("SCI", research(), false, None, GRAIN_UNIT),
        )
        .unwrap();
        call(OWNER, 1, open_round(&id, true, 3, 5)).unwrap();
        call(WORKER, 3, send_result(&id, Output::Artifact(digest(1)))).unwrap();
        let replay = ballot(&id, &[(Some(1), 5), (None, 0)]);
        assert!(call(A, 3, replay.clone()).is_err());
        assert!(call(BUYER, 4, send_result(&id, Output::Artifact(digest(2)))).is_err());
        assert!(call(A, 4, ballot(&id, &[(Some(1), 5), (None, 1)])).is_err());
        call(A, 4, replay.clone()).unwrap();
        assert!(call(OWNER, 5, close(&id)).is_err());
        assert!(call(B, 6, ballot(&id, &[(Some(1), 5), (None, 0)])).is_err());
        call(BUYER, 6, close(&id)).unwrap();
        assert_eq!(last_round(&id).unwrap().verdict, Verdict::Expired);
        assert_eq!(get(&id).unwrap().issued, 0);

        call(OWNER, 6, open_round(&id, true, 7, 9)).unwrap();
        call(WORKER, 7, send_result(&id, Output::Artifact(digest(1)))).unwrap();
        assert!(call(B, 8, replay).is_err());
        let reject = ballot(&id, &[(Some(1), 0), (None, 0)]);
        call(A, 8, reject.clone()).unwrap();
        call(B, 8, reject).unwrap();
        call(C, 10, close(&id)).unwrap();
        assert_eq!(last_round(&id).unwrap().verdict, Verdict::Rejected);
        assert_eq!(get(&id).unwrap().issued, 0);

        call(OWNER, 10, open_round(&id, true, 11, 13)).unwrap();
        call(WORKER, 11, send_result(&id, Output::Artifact(digest(1)))).unwrap();
        let approve = ballot(&id, &[(Some(1), 5), (None, 0)]);
        call(A, 12, approve.clone()).unwrap();
        call(B, 13, approve).unwrap();
        call(C, 14, close(&id)).unwrap();
        assert_eq!(last_round(&id).unwrap().verdict, Verdict::Accepted);
        assert_eq!(balance(&id, &WORKER), INITIAL_SUBSIDY / 2);
        assert_eq!(balance(&id, &BUYER), 0);
        audit(&id, 0).unwrap();
    });
}

#[test]
fn weighted_round_rounding_conserves_the_last_grain_and_enforces_admission() {
    setup(|| {
        enable_parallel_work();
        let id = id("VEC");
        let mut rules = objective();
        rules.admission = Admission::Fee {
            asset: FeeAsset::Silt,
            amount: 1,
            capacity: Some(2),
        };
        call(OWNER, 1, register("VEC", rules, false, None, GRAIN_UNIT)).unwrap();
        let height = ERA * 27 + 1;
        assert_eq!(crate::subsidy(height), 1);
        let open = open_round(&id, false, height + 1, height + 1);
        assert!(call(OWNER, height, open.clone()).is_err());
        for who in [WORKER, BUYER] {
            Free::<Runtime>::insert(who, 1);
            call(
                who,
                height,
                SubnetCall::Join {
                    id: id.clone(),
                    version: 1,
                    proof_nonce: None,
                },
            )
            .unwrap();
        }
        call(OWNER, height, open).unwrap();
        assert!(call(
            WORKER,
            height,
            SubnetCall::Leave {
                id: id.clone(),
                version: 1
            }
        )
        .is_err());
        call(BUYER, height, send_result(&id, Output::Integer(6))).unwrap();
        call(WORKER, height, send_result(&id, Output::Integer(3))).unwrap();
        call(C, height, close(&id)).unwrap();
        assert_eq!(
            last_round(&id).unwrap().miners.as_slice(),
            &[(WORKER, 1), (BUYER, 0)]
        );
        assert_eq!(get(&id).unwrap().issued, 1);
        call(
            OWNER,
            height + 1,
            open_round(&id, false, height + 2, height + 2),
        )
        .unwrap();
        call(WORKER, height + 1, send_result(&id, Output::Integer(3))).unwrap();
        call(BUYER, height + 1, send_result(&id, Output::Integer(6))).unwrap();
        call(C, height + 1, close(&id)).unwrap();
        assert_eq!(
            last_round(&id).unwrap().miners.as_slice(),
            &[(WORKER, 0), (BUYER, 1)]
        );
        assert_eq!(get(&id).unwrap().issued, 2);
        audit(&id, 0).unwrap();
    });
}

#[test]
fn signed_fee_grants_cover_only_the_bound_parallel_job_and_nonce() {
    use crate::{Action, EconomicCall, FeePayment, Genesis, SignedTx, BASE_FEE};
    use silt_consensus::Signer;
    let owner = Signer::from_seed(&[31; 32]);
    let workers = [Signer::from_seed(&[32; 32]), Signer::from_seed(&[33; 32])];
    let mut roster = workers.iter().collect::<Vec<_>>();
    roster.sort_by_key(|w| w.account());
    let asset = id("LAB");
    let apply = |signer: &Signer, height, fee, call: EconomicCall| {
        let who = signer.account();
        let nonce = crate::NextNonce::<Runtime>::get(who);
        let action = Action::Paid { fee, call };
        let auth = signer.sign_action(&GENESIS, &(nonce, &action).encode());
        let tx = SignedTx {
            nonce,
            action,
            auth,
        };
        crate::apply_tx(&GENESIS, &Genesis::default(), height, &tx)
    };
    sp_io::TestExternalities::default().execute_with(|| {
        crate::EconomyEnabled::<Runtime>::put(true);
        crate::TerminalPow::<Runtime>::put([3; 32]);
        Free::<Runtime>::insert(owner.account(), 2 * GRAIN_UNIT);
        let as_owner = |h, call| apply(&owner, h, FeePayment::Native, call);
        as_owner(
            1,
            EconomicCall::Subnet(register("LAB", objective(), true, None, GRAIN_UNIT)),
        )
        .unwrap();
        let jobs = roster
            .iter()
            .map(|who| {
                (
                    who.account(),
                    Assignment::Dot {
                        left: vec![2].try_into().unwrap(),
                        right: vec![3].try_into().unwrap(),
                    },
                )
            })
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let open = EconomicCall::Subnet(SubnetCall::OpenRound {
            id: asset.clone(),
            version: 1,
            submit_until: 20,
            review_until: 20,
            jobs,
        });
        // A historical chain rejects this new wire shape before charging a fee.
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(as_owner(2, open.clone()).is_err());
        assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
        enable_parallel_work();
        as_owner(2, open).unwrap();
        let submit = EconomicCall::Subnet(send_result(&asset, Output::Integer(6)));
        let spoof = EconomicCall::Subnet(send_result(&asset, Output::Integer(5)));
        for who in &roster {
            let worker = who.account();
            assert_eq!(Free::<Runtime>::get(worker), 0);
            as_owner(
                3,
                EconomicCall::Grant {
                    worker,
                    nonce: 0,
                    expires: 20,
                    call_hash: crate::economy::call_hash(&submit),
                },
            )
            .unwrap();
            let grant = FeePayment::Grant {
                sponsor: owner.account(),
            };
            assert!(apply(who, 4, grant.clone(), spoof.clone()).is_err());
            assert_eq!(crate::NextNonce::<Runtime>::get(worker), 0);
            apply(who, 4, grant, submit.clone()).unwrap();
            assert_eq!(crate::NextNonce::<Runtime>::get(worker), 1);
            assert_eq!(Free::<Runtime>::get(worker), 0);
            assert!(crate::economy::grant_terms(owner.account(), worker, 0).is_none());
        }
        as_owner(5, EconomicCall::Subnet(close(&asset))).unwrap();
        let receipts = crate::economy::receipts();
        assert!(receipts
            .iter()
            .all(|r| r.error.is_none() && r.fee == BASE_FEE));
        assert_eq!(crate::economy::sponsor_escrow(), 0);
        for signer in roster {
            assert_eq!(balance(&asset, &signer.account()), INITIAL_SUBSIDY / 2);
        }
        audit(&asset, 0).unwrap();
    });
}

#[test]
fn indexes_preexisting_subnets_incrementally_without_changing_the_asset() {
    sp_io::TestExternalities::default().execute_with(|| {
        let mut symbols = Vec::new();
        crate::add_balance(&OWNER, 100*GRAIN_UNIT).unwrap();
        for name in ["VEC", "SCI", "LAB"] {
            call(OWNER, 1, register(name, objective(), false, None, 100*GRAIN_UNIT)).unwrap();
            symbols.push(AssetId::try_from(name.as_bytes().to_vec()).unwrap());
        }
        // Old state has intact network records, no numeric indices.
        for id in &symbols {
            Symbols::remove(Netuids::take(id).unwrap());
        }
        LastNetuid::kill();
        let before: Vec<_> = symbols.iter().map(get).collect();
        index_existing();
        assert_eq!(Netuids::iter().count(), 1);
        call(OWNER, 2, register("NEW", objective(), false, None, 100*GRAIN_UNIT)).unwrap();
        let new: AssetId = b"NEW".to_vec().try_into().unwrap();
        let assigned = Netuids::get(&new);
        for _ in 0..6 { index_existing(); }
        assert!(Indexed::exists());
        assert_eq!(Netuids::get(new), assigned);
        assert_eq!(Netuids::iter().count(), 4);
        assert_eq!(before, symbols.iter().map(get).collect::<Vec<_>>());
        for id in &symbols { assert_eq!(Symbols::get(Netuids::get(id).unwrap()).as_ref(), Some(id)); }
    });
}

#[cfg(all(feature = "subnet-start-wire", not(feature = "subnet-start-v35")))]
#[test]
fn v34_cannot_execute_v35_owner_calls_decoded_by_the_wallet() {
    setup(|| {
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        for encoded in [
            SubnetCall::RegisterNetwork { hotkey: WORKER, max_burn: GRAIN_UNIT }.encode(),
            SubnetCall::StartCall { netuid: 1 }.encode(),
            SubnetCall::RegisterNamedNetwork {
                id: id("FIX"), hotkey: WORKER, rules: objective(), fixed: false,
                lot_size: 1, max_burn: GRAIN_UNIT,
            }.encode(),
            SubnetCall::BurnedRegister { netuid: 1, hotkey: WORKER, version: 1, max_burn: 0 }.encode(),
        ] {
            let call = SubnetCall::decode(&mut &encoded[..]).unwrap();
            assert!(dispatch(&OWNER, &GENESIS, 10, &call).is_err());
            assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
        }
    });
}
