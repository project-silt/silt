use super::*;
use crate::epochs::commit_reveal as cr;

#[test]
fn period_change_pays_the_old_round_then_clears_manual_and_timed_grades_on_every_mechanism() {
    use lane_grade::{Grade, Preimage};

    fn transition(next_period: Option<u16>) -> (Receipt, mechanisms::Terms, mechanisms::Terms) {
        sp_io::TestExternalities::default().execute_with(|| {
            let id = create(b"PERIOD", Mode::Yuma, 10);
            let owner = account(99);
            for participant in [99, 30, 31] {
                enroll(&id, participant, 11);
            }
            dispatch(
                &owner,
                12,
                &EpochCall::ScheduleMechanisms {
                    asset: id.clone(),
                    version: 1,
                    split: vec![32768, 32767].try_into().unwrap(),
                },
            )
            .unwrap();
            run(&id, 14).unwrap();
            schedule(&id, 15, 1).unwrap();
            run(&id, 18).unwrap();
            let version = subnets::get(&id).unwrap().version;
            let netuid = subnets::Netuids::get(&id).unwrap();
            let apply = |lane: u8, h, grade: Grade| {
                let call = if lane == 0 {
                    grade.expand(&id)
                } else {
                    EpochCall::MechanismGrade {
                        asset: id.clone(),
                        mechanism: lane,
                        grade,
                    }
                };
                with_historical_envelope(&owner, h, &call)
            };
            let preimage = |lane: u8, salt: u16| Preimage {
                hotkey: owner,
                uids: vec![u16::from(lane) + 1].try_into().unwrap(),
                values: vec![123].try_into().unwrap(),
                salt: vec![salt].try_into().unwrap(),
                version_key: 42,
            };
            let hash = |lane, salt| {
                let p = preimage(lane, salt);
                lane_grade::hash(
                    &owner,
                    netuid,
                    lane,
                    &p.uids,
                    &p.values,
                    &p.salt,
                    p.version_key,
                )
            };
            for lane in 0..=1 {
                apply(
                    lane,
                    19,
                    Grade::Commit {
                        commit_hash: hash(lane, 19),
                    },
                )
                .unwrap();
            }
            run(&id, 22).unwrap();
            // Another valid commitment is already outstanding on each mechanism before scheduling.
            for lane in 0..=1 {
                apply(
                    lane,
                    23,
                    Grade::Commit {
                        commit_hash: hash(lane, 23),
                    },
                )
                .unwrap();
            }
            if let Some(period) = next_period {
                schedule(&id, 23, period).unwrap();
                assert_eq!(cr::policy(&id).pending, Some((period, version)));
            }
            let round = 98u64;
            let envelope = [b"payloadAES_GCM_".as_slice(), &round.to_le_bytes()].concat();
            for lane in 0..=1 {
                // Mature pre-change hashes can still reveal. Later manual and timed
                // commits also enter the old queues until this epoch settles.
                apply(lane, 24, Grade::Reveal(preimage(lane, 19))).unwrap();
                apply(
                    lane,
                    25,
                    Grade::Commit {
                        commit_hash: hash(lane, 25),
                    },
                )
                .unwrap();
                apply(
                    lane,
                    25,
                    Grade::Timed {
                        commit_hash: hash(lane, 26),
                        round,
                        ciphertext: envelope.clone().try_into().unwrap(),
                    },
                )
                .unwrap();
                let key = lane_grade::queue_id(&owner, lane);
                assert_eq!(cr::commits(&id, &key).len(), 3);
                assert!(timed_grades::current(&id, &key).is_some());
            }
            assert_eq!(cr::policy(&id).period, 1);
            let previous_issuance = subnets::get(&id).unwrap().issued;
            run(&id, 26).unwrap();
            let receipt = state(&id).unwrap().last.unwrap();
            let main = mechanisms::terms(&id, 0).unwrap();
            let second = mechanisms::terms(&id, 1).unwrap();
            assert_eq!(receipt.through, 26);
            assert_eq!(
                receipt.issued,
                subnets::get(&id).unwrap().issued - previous_issuance
            );
            assert!(main.payouts[1].1 > 0 && second.payouts[2].1 > 0);
            assert_eq!(cr::policy(&id).period, next_period.unwrap_or(1));
            for lane in 0..=1 {
                let key = lane_grade::queue_id(&owner, lane);
                assert_eq!(cr::commits(&id, &key).is_empty(), next_period.is_some());
                assert_eq!(
                    timed_grades::current(&id, &key).is_none(),
                    next_period.is_some()
                );
                assert_eq!(
                    apply(lane, 27, Grade::Reveal(preimage(lane, 25))).is_err(),
                    next_period.is_some()
                );
            }
            (receipt, main, second)
        })
    }

    let unchanged = transition(None);
    for period in [0, 3] {
        assert_eq!(transition(Some(period)), unchanged);
    }
}

fn schedule(id: &AssetId, height: u32, period: u16) -> Result<()> {
    let version = subnets::get(id).unwrap().version;
    dispatch(
        &account(99),
        height,
        &EpochCall::ScheduleCommitReveal {
            asset: id.clone(),
            version,
            period,
        },
    )
}
fn commit(id: &AssetId, who: Account, height: u32, digest: [u8; 32]) -> Result<()> {
    dispatch(
        &who,
        height,
        &EpochCall::CommitWeights {
            asset: id.clone(),
            commit_hash: digest,
        },
    )
}
fn reveal(
    id: &AssetId,
    sender: Account,
    public: Account,
    height: u32,
    uid: u16,
    salt: u16,
) -> Result<()> {
    dispatch(
        &sender,
        height,
        &EpochCall::RevealWeights {
            asset: id.clone(),
            hotkey: public,
            uids: vec![uid].try_into().unwrap(),
            values: vec![123].try_into().unwrap(),
            salt: vec![salt].try_into().unwrap(),
            version_key: 42,
        },
    )
}
fn digest(id: &AssetId, public: Account, uid: u16, salt: u16) -> [u8; 32] {
    cr::commitment(
        &public,
        subnets::Netuids::get(id).unwrap(),
        &[uid],
        &[123],
        &[salt],
        42,
    )
}
fn enabled() -> AssetId {
    let id = create(b"VECTOR", Mode::Yuma, 10);
    enroll(&id, 99, 11);
    enroll(&id, 30, 11);
    schedule(&id, 12, 1).unwrap();
    let edit = SubnetCall::Freeze {
        id: id.clone(),
        version: 1,
    };
    assert!(subnets::dispatch(&account(99), &[9; 32], 13, &edit).is_err());
    assert_eq!(cr::policy(&id).period, 0);
    run(&id, 14).unwrap();
    assert_eq!(cr::policy(&id).period, 1);
    id
}

#[test]
fn unpermitted_ordinary_manual_commit_obeys_the_runtime_version() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = enabled();
        enroll(&asset, 51, 15);
        let outsider = account(51);
        let member = state(&asset)
            .unwrap()
            .members
            .into_iter()
            .flatten()
            .find(|m| m.account == outsider)
            .unwrap();
        assert!(!member.permitted);
        let result = commit(&asset, outsider, 15, [71; 32]);
        assert_eq!(result.is_err(), cfg!(feature = "serving-v36"));
        assert_eq!(
            cr::commits(&asset, &outsider).is_empty(),
            cfg!(feature = "serving-v36")
        );
    });
}
#[test]
fn manual_reveal_windows_deliver_once_and_preserve_frozen_policy() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = enabled();
        let owner = account(99);
        let hash = digest(&id, owner, 1, 11);
        assert!(weights(&id, 99, 15, &[(1, 123)]).is_err());
        commit(&id, owner, 15, [1; 32]).unwrap();
        commit(&id, owner, 15, hash).unwrap();
        assert_eq!(state(&id).unwrap().members[0].as_ref().unwrap().updated, 15);
        assert!(state(&id).unwrap().members[0]
            .as_ref()
            .unwrap()
            .weights
            .is_empty());
        assert!(reveal(&id, owner, owner, 16, 1, 11).is_err());
        run(&id, 18).unwrap();
        assert!(reveal(&id, account(30), owner, 19, 1, 11).is_err());
        assert!(reveal(&id, owner, owner, 19, 1, 12).is_err());
        assert_eq!(cr::commits(&id, &owner).len(), 2);
        reveal(&id, owner, owner, 19, 1, 11).unwrap();
        assert_eq!(state(&id).unwrap().members[0].as_ref().unwrap().updated, 15);
        assert_eq!(
            state(&id).unwrap().members[0]
                .as_ref()
                .unwrap()
                .weights
                .as_slice(),
            &[(1, 65535)]
        );
        assert!(cr::commits(&id, &owner).is_empty());
        assert!(reveal(&id, owner, owner, 19, 1, 11).is_err());
        commit(&id, owner, 20, hash).unwrap();
        run(&id, 22).unwrap();
        run(&id, 26).unwrap();
        assert!(reveal(&id, owner, owner, 27, 1, 11).is_err());
        for tag in 0..10 {
            commit(&id, owner, 27, [tag; 32]).unwrap();
        }
        assert!(commit(&id, owner, 27, [255; 32]).is_err());
        schedule(&id, 28, 0).unwrap();
        run(&id, 30).unwrap();
        assert!(cr::commits(&id, &owner).is_empty());
        weights(&id, 99, 31, &[(1, 7)]).unwrap();
        let version = subnets::get(&id).unwrap().version;
        subnets::dispatch(
            &owner,
            &[0; 32],
            31,
            &SubnetCall::Freeze {
                id: id.clone(),
                version,
            },
        )
        .unwrap();
        assert!(schedule(&id, 32, 1).is_err());
    });
}

#[test]
fn null_commit_reveal_requires_its_winning_permit_and_preserves_raw_scores() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = create(b"NUL", Mode::Null, 10);
        enroll(&id, 20, 11);
        enroll(&id, 30, 11);
        schedule(&id, 12, 1).unwrap();
        run(&id, 14).unwrap();
        let live = state(&id).unwrap();
        let (winner, loser) = if live.members[0].as_ref().unwrap().permitted {
            (20, 30)
        } else {
            (30, 20)
        };
        let target = if loser == 20 { 0 } else { 1 };
        let signer = account(winner);
        assert!(commit(&id, account(loser), 15, [7; 32]).is_err());
        commit(&id, signer, 15, digest(&id, signer, target, 61)).unwrap();
        run(&id, 18).unwrap();
        reveal(&id, signer, signer, 19, target, 61).unwrap();
        let live = state(&id).unwrap();
        let voter = live
            .members
            .iter()
            .flatten()
            .find(|m| m.account == signer)
            .unwrap();
        assert_eq!(voter.weights.as_slice(), &[(target, 123)]);
        assert_eq!(voter.updated, 15);
    });
}
#[test]
fn recycled_target_uid_cannot_claim_predecessors_committed_score() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = enabled();
        let owner = account(99);
        commit(&id, owner, 15, digest(&id, owner, 1, 58)).unwrap();
        dispatch(&account(30), 15, &EpochCall::Resign { asset: id.clone() }).unwrap();
        enroll(&id, 55, 15);
        run(&id, 18).unwrap();
        assert!(reveal(&id, owner, owner, 19, 1, 58).is_err());
        assert_eq!(cr::commits(&id, &owner).len(), 1);
        dispatch(&owner, 19, &EpochCall::Resign { asset: id.clone() }).unwrap();
        assert!(cr::commits(&id, &owner).is_empty());
    });
}

#[test]
fn weights_software_minimum_is_enforced_before_fee_and_nonce_across_both_paths() {
    sp_io::TestExternalities::default().execute_with(|| {
        use crate::{
            Action, EconomicCall, EconomyEnabled, FeePayment, Free, Genesis, NextNonce, Runtime,
            SignedTx,
        };
        let id = create(b"MINIMUM", Mode::Yuma, 10);
        let owner = account(99);
        enroll(&id, 99, 11);
        enroll(&id, 30, 11);
        let version = |minimum| EpochCall::ScheduleWeightsVersion {
            asset: id.clone(),
            minimum,
            version: subnets::get(&id).unwrap().version,
        };
        let grade = |version_key| EpochCall::SetWeightsVersioned {
            asset: id.clone(),
            version_key,
            weights: vec![(1, 123)].try_into().unwrap(),
        };
        assert!(dispatch(&account(30), 12, &version(40)).is_err());
        dispatch(&owner, 12, &version(40)).unwrap();
        assert!(schedule(&id, 12, 1).is_err());
        assert!(subnets::dispatch(
            &owner,
            &[0; 32],
            12,
            &SubnetCall::Freeze {
                id: id.clone(),
                version: 1
            }
        )
        .is_err());
        assert_eq!(weights_version::get(&id).minimum, 0);
        run(&id, 14).unwrap();
        assert_eq!(weights_version::get(&id).minimum, 40);
        assert!(weights(&id, 99, 15, &[(1, 123)]).is_err());
        assert!(dispatch(&owner, 15, &grade(39)).is_err());
        dispatch(&owner, 15, &grade(40)).unwrap();
        dispatch(&owner, 15, &grade(41)).unwrap();
        let before = Free::<Runtime>::get(owner);
        EconomyEnabled::<Runtime>::put(true);
        let stale = SignedTx {
            nonce: 0,
            action: Action::Paid {
                fee: FeePayment::Native,
                call: EconomicCall::Epoch(grade(39)),
            },
            auth: silt_consensus::Vote {
                public_key: vec![],
                signature: vec![],
            },
        };
        // This entry point receives the already-authenticated sender from the
        // trusted transaction verifier and enforces the fee and nonce rules.
        let error = crate::apply_authenticated_tx(&[7; 32], &Genesis::default(), 15, &stale, owner)
            .unwrap_err();
        assert!(error.contains("below the subnet minimum"));
        assert_eq!(Free::<Runtime>::get(owner), before);
        assert_eq!(NextNonce::<Runtime>::get(owner), 0);
        schedule(&id, 16, 1).unwrap();
        run(&id, 18).unwrap();
        let hash = digest(&id, owner, 1, 71); // declared version 42
        commit(&id, owner, 19, hash).unwrap();
        dispatch(&owner, 19, &version(43)).unwrap();
        run(&id, 22).unwrap();
        assert!(reveal(&id, owner, owner, 23, 1, 71)
            .unwrap_err()
            .contains("below the subnet minimum"));
        assert_eq!(cr::commits(&id, &owner).len(), 1);
        dispatch(&owner, 23, &version(0)).unwrap();
        run(&id, 26).unwrap();
        assert_eq!(weights_version::get(&id).minimum, 0);
        // Expiry still applies even when a previous minimum has been lowered.
        assert!(reveal(&id, owner, owner, 27, 1, 71).is_err());
        schedule(&id, 27, 0).unwrap();
        run(&id, 30).unwrap();
        weights(&id, 99, 31, &[(1, 123)]).unwrap();
    });
}
