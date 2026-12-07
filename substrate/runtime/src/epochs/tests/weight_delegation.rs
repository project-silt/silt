use super::*;

const OWNER: Account = [99; 32];
const DELEGATE: Account = [82; 32];
const SUCCESSOR: Account = [83; 32];

#[test]
fn a_grant_cannot_supply_a_missing_yuma_or_null_permit_or_lower_the_weights_version() {
    for mode in [Mode::Yuma, Mode::Null] {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset = create(b"FLOOR", mode, 10);
            let ordinary = account(30);
            enroll(&asset, 30, 11);
            grant(&asset, ordinary, 0, Some(DELEGATE), 11).unwrap();
            assert!(grade(&asset, DELEGATE, ordinary, 0, 0, 12).is_err());
            for call in [
                EpochCall::CommitMechanismWeightsFor {
                    asset: asset.clone(),
                    hotkey: ordinary,
                    mechanism: 0,
                    commit_hash: [1; 32],
                },
                EpochCall::CommitTimedMechanismWeightsFor {
                    asset: asset.clone(),
                    hotkey: ordinary,
                    mechanism: 0,
                    commit_hash: [2; 32],
                    round: 3,
                    ciphertext: vec![1].try_into().unwrap(),
                },
            ] {
                assert!(with_historical_envelope(&DELEGATE, 12, &call)
                    .unwrap_err()
                    .contains("permit"));
            }
            assert!(commit_reveal::commits(&asset, &ordinary).is_empty());
            dispatch(
                &OWNER,
                12,
                &EpochCall::ScheduleWeightsVersion {
                    asset: asset.clone(),
                    version: 1,
                    minimum: 5,
                },
            )
            .unwrap();
            run(&asset, 14).unwrap();
            let row = EpochCall::SetMechanismWeightsFor {
                asset: asset.clone(),
                mechanism: 0,
                hotkey: ordinary,
                weights: vec![(0, 1)].try_into().unwrap(),
                version_key: 4,
            };
            let reveal = EpochCall::RevealMechanismWeightsFor {
                asset: asset.clone(),
                mechanism: 0,
                hotkey: ordinary,
                uids: vec![0].try_into().unwrap(),
                values: vec![1].try_into().unwrap(),
                salt: vec![1].try_into().unwrap(),
                version_key: 4,
            };
            for call in [row, reveal] {
                assert_eq!(
                    weights_version::check(&call).unwrap_err(),
                    "weights version is below the subnet minimum"
                );
                assert_eq!(
                    dispatch(&DELEGATE, 15, &call).unwrap_err(),
                    "weights version is below the subnet minimum"
                );
            }
        });
    }
}

fn grant(
    asset: &AssetId,
    owner: Account,
    lane: u8,
    delegate: Option<Account>,
    at: u32,
) -> Result<()> {
    dispatch(
        &owner,
        at,
        &EpochCall::SetMechWeightDelegate {
            asset: asset.clone(),
            mechanism: lane,
            delegate,
        },
    )
}
fn splits(asset: &AssetId, values: &[u16], at: u32) {
    dispatch(
        &OWNER,
        at,
        &EpochCall::ScheduleMechanisms {
            asset: asset.clone(),
            version: subnets::get(asset).unwrap().version,
            split: values.to_vec().try_into().unwrap(),
        },
    )
    .unwrap();
}
fn grade(
    asset: &AssetId,
    signer: Account,
    hotkey: Account,
    lane: u8,
    target: u16,
    at: u32,
) -> Result<()> {
    dispatch(
        &signer,
        at,
        &EpochCall::SetMechanismWeightsFor {
            asset: asset.clone(),
            mechanism: lane,
            hotkey,
            weights: vec![(target, 1)].try_into().unwrap(),
            version_key: 1,
        },
    )
}

#[test]
fn the_registered_signer_grants_only_one_mechanism_and_shares_its_own_rate_limit() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = create(b"GRANT", Mode::Yuma, 10);
        enroll(&a, 99, 11);
        enroll(&a, 30, 11);
        assert!(grant(&a, DELEGATE, 0, Some(SUCCESSOR), 11).is_err());
        assert!(grant(&a, OWNER, 1, Some(DELEGATE), 11).is_err());
        grant(&a, OWNER, 0, Some(DELEGATE), 11).unwrap();
        grade(&a, DELEGATE, OWNER, 0, 1, 12).unwrap();
        assert!(grade(&a, SUCCESSOR, OWNER, 0, 1, 12).is_err());
        assert!(grade(&a, DELEGATE, account(30), 0, 1, 12).is_err());
        grant(&a, account(30), 0, Some(DELEGATE), 12).unwrap();
        assert!(grade(&a, DELEGATE, account(30), 0, 1, 12).is_err()); // No permit, even for self.
        splits(&a, &[32_768, 32_767], 12);
        run(&a, 14).unwrap();
        assert!(grade(&a, DELEGATE, OWNER, 1, 1, 15).is_err());
        grant(&a, OWNER, 1, Some(DELEGATE), 15).unwrap();
        dispatch(
            &OWNER,
            15,
            &EpochCall::ScheduleGradePolicy {
                asset: a.clone(),
                version: subnets::get(&a).unwrap().version,
                limits: grade_policy::Limits {
                    weights_rate_limit: 3,
                    ..Default::default()
                },
            },
        )
        .unwrap();
        run(&a, 18).unwrap();
        for lane in 0..=1 {
            grade(&a, DELEGATE, OWNER, lane, 1, 19).unwrap();
            grant(&a, OWNER, lane, Some(SUCCESSOR), 19).unwrap();
            assert!(grade(&a, DELEGATE, OWNER, lane, 1, 19).is_err());
            assert!(grade(&a, SUCCESSOR, OWNER, lane, 1, 20).is_err());
            let call = if lane == 0 {
                EpochCall::SetWeightsVersioned {
                    asset: a.clone(),
                    weights: vec![(1, 3)].try_into().unwrap(),
                    version_key: 1,
                }
            } else {
                EpochCall::SetMechanismWeights {
                    asset: a.clone(),
                    mechanism: lane,
                    weights: vec![(1, 3)].try_into().unwrap(),
                    version_key: 1,
                }
            };
            assert!(dispatch(&OWNER, 20, &call).is_err());
            assert_eq!(
                mechanisms::view(&a, lane).unwrap().members[0]
                    .as_ref()
                    .unwrap()
                    .updated,
                19
            );
        }
        run(&a, 22).unwrap();
        grade(&a, SUCCESSOR, OWNER, 1, 1, 22).unwrap();
        grant(&a, OWNER, 0, None, 22).unwrap();
        assert_eq!(weight_delegates::get(&a, 0, &OWNER), None);
        assert_eq!(weight_delegates::get(&a, 1, &OWNER), Some(SUCCESSOR));
    });
}

#[test]
fn replacing_or_revoking_a_delegate_keeps_the_validators_own_commitment_and_timed_relay() {
    use lane_grade::{Grade, Preimage};
    sp_io::TestExternalities::default().execute_with(|| {
        let a = create(b"HASH", Mode::Yuma, 10);
        for who in [99, 30] {
            enroll(&a, who, 11);
        }
        splits(&a, &[32_768, 32_767], 12);
        run(&a, 14).unwrap();
        dispatch(
            &OWNER,
            15,
            &EpochCall::ScheduleCommitReveal {
                asset: a.clone(),
                version: subnets::get(&a).unwrap().version,
                period: 1,
            },
        )
        .unwrap();
        run(&a, 18).unwrap();
        let netuid = subnets::Netuids::get(&a).unwrap();
        let round = 7_u64;
        let cipher = [b"dataAES_GCM_".as_slice(), &round.to_le_bytes()].concat();
        let preimage = |salt| Preimage {
            hotkey: OWNER,
            uids: vec![1].try_into().unwrap(),
            values: vec![13].try_into().unwrap(),
            salt: vec![salt].try_into().unwrap(),
            version_key: 1,
        };
        let digest = |lane, p: &Preimage| {
            lane_grade::hash(
                &OWNER,
                netuid,
                lane,
                &p.uids,
                &p.values,
                &p.salt,
                p.version_key,
            )
        };
        let manual = preimage(1);
        let timed = preimage(2);
        for lane in 0..=1 {
            grant(&a, OWNER, lane, Some(DELEGATE), 19).unwrap();
            assert!(grade(&a, DELEGATE, OWNER, lane, 1, 19).is_err());
            dispatch(
                &DELEGATE,
                19,
                &EpochCall::CommitMechanismWeightsFor {
                    asset: a.clone(),
                    mechanism: lane,
                    hotkey: OWNER,
                    commit_hash: digest(lane, &manual),
                },
            )
            .unwrap();
            with_historical_envelope(
                &DELEGATE,
                19,
                &EpochCall::CommitTimedMechanismWeightsFor {
                    asset: a.clone(),
                    mechanism: lane,
                    hotkey: OWNER,
                    commit_hash: digest(lane, &timed),
                    round,
                    ciphertext: cipher.clone().try_into().unwrap(),
                },
            )
            .unwrap();
            let queue = lane_grade::queue_id(&OWNER, lane);
            assert_eq!(commit_reveal::commits(&a, &queue).len(), 2);
            assert_eq!(timed_grades::current(&a, &queue).unwrap().signer, OWNER);
            assert!(commit_reveal::commits(&a, &lane_grade::queue_id(&DELEGATE, lane)).is_empty());
            grant(
                &a,
                OWNER,
                lane,
                if lane == 0 { Some(SUCCESSOR) } else { None },
                19,
            )
            .unwrap();
        }
        run(&a, 22).unwrap();
        for lane in 0..=1 {
            let delegated = EpochCall::RevealMechanismWeightsFor {
                asset: a.clone(),
                mechanism: lane,
                hotkey: OWNER,
                uids: manual.uids.clone(),
                values: manual.values.clone(),
                salt: manual.salt.clone(),
                version_key: 1,
            };
            assert!(dispatch(&DELEGATE, 23, &delegated).is_err());
            if lane == 0 {
                dispatch(&SUCCESSOR, 23, &delegated).unwrap();
            } else {
                assert!(dispatch(&SUCCESSOR, 23, &delegated).is_err());
                dispatch(
                    &OWNER,
                    23,
                    &EpochCall::MechanismGrade {
                        asset: a.clone(),
                        mechanism: lane,
                        grade: Grade::Reveal(manual.clone()),
                    },
                )
                .unwrap();
            }
            let relay = Grade::Relay {
                operator: OWNER,
                data: timed.clone(),
            };
            let call = if lane == 0 {
                relay.expand(&a)
            } else {
                EpochCall::MechanismGrade {
                    asset: a.clone(),
                    mechanism: lane,
                    grade: relay,
                }
            };
            dispatch(&[91; 32], 23, &call).unwrap();
            assert!(commit_reveal::commits(&a, &lane_grade::queue_id(&OWNER, lane)).is_empty());
        }
    });
}

#[test]
fn retiring_ids_invalidates_grants_and_only_the_grantors_rotation_moves_outgoing_authority() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = create(b"ROLE", Mode::Yuma, 10);
        let cold = account(51);
        let old = account(52);
        let new = account(53);
        let delegate_cold = account(84);
        enroll_for_coldkey(&a, &cold, &old, 11).unwrap();
        enroll_for_coldkey(&a, &delegate_cold, &DELEGATE, 11).unwrap();
        assert!(grant(&a, cold, 0, Some(DELEGATE), 11).is_err());
        splits(&a, &[32_768, 32_767], 12);
        run(&a, 14).unwrap();
        for lane in 0..=1 {
            grant(&a, old, lane, Some(DELEGATE), 15).unwrap();
        }
        let rotate = |cold, old, new| {
            dispatch(
                &cold,
                15,
                &EpochCall::PrepareHotkey {
                    asset: a.clone(),
                    hotkey: new,
                    operator: Some(operator_for(&a, &old)),
                },
            )
            .unwrap();
            dispatch(
                &new,
                15,
                &EpochCall::AcceptHotkey {
                    asset: a.clone(),
                    coldkey: cold,
                },
            )
            .unwrap();
        };
        rotate(delegate_cold, DELEGATE, SUCCESSOR);
        assert_eq!(weight_delegates::get(&a, 0, &old), Some(DELEGATE));
        rotate(cold, old, new);
        assert_eq!(weight_delegates::get(&a, 0, &old), None);
        assert_eq!(weight_delegates::get(&a, 0, &new), Some(DELEGATE));
        splits(&a, &[u16::MAX], 16);
        run(&a, 18).unwrap();
        assert_eq!(weight_delegates::get(&a, 1, &new), None);
        splits(&a, &[32_768, 32_767], 19);
        run(&a, 22).unwrap();
        assert_eq!(weight_delegates::get(&a, 1, &new), None);
        assert_eq!(weight_delegates::get(&a, 0, &new), Some(DELEGATE));
        grant(&a, new, 1, Some(new), 23).unwrap();
        assert_eq!(weight_delegates::get(&a, 1, &new), Some(new));
        dispatch(
            &cold,
            23,
            &EpochCall::RetireHotkey {
                asset: a.clone(),
                operator: operator_for(&a, &new),
            },
        )
        .unwrap();
        enroll_for_coldkey(&a, &cold, &new, 23).unwrap();
        for lane in 0..=1 {
            assert_eq!(weight_delegates::get(&a, lane, &new), None);
        }
    });
}
