use super::super::{grade_policy, timed_grades};
use super::*;

fn schedule(asset: &AssetId, limits: grade_policy::Limits) -> EpochCall {
    EpochCall::ScheduleGradePolicy {
        asset: asset.clone(),
        version: subnets::get(asset).unwrap().version,
        limits,
    }
}

#[test]
fn limits_activate_at_a_boundary_and_use_live_uids_and_canonical_shares() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = create(b"GRADES", Mode::Yuma, 10);
        enroll(&asset, 99, 11);
        enroll(&asset, 22, 11);
        enroll(&asset, 44, 11);
        let limits = grade_policy::Limits {
            min_allowed_weights: 12,
            max_weights_limit: 32768,
            weights_rate_limit: 3,
        };
        let change = schedule(&asset, limits);
        assert!(dispatch(&account(44), 12, &change).is_err());
        dispatch(&account(99), 12, &change).unwrap();
        weights(&asset, 99, 13, &[(1, 1)]).unwrap();
        run(&asset, 14).unwrap();
        assert_eq!(grade_policy::get(&asset).active, limits);
        assert!(weights(&asset, 99, 15, &[(1, 1)])
            .unwrap_err()
            .contains("cooldown"));
        assert!(weights(&asset, 99, 16, &[(1, 1), (BURN_UID, 1)])
            .unwrap_err()
            .contains("fewer"));
        assert!(weights(&asset, 99, 16, &[(0, 0), (1, 1), (2, 4)])
            .unwrap_err()
            .contains("maximum"));
        // A failed grade must leave both the stored row and the cooldown intact.
        weights(&asset, 99, 16, &[(0, 0), (1, 1), (2, 1)]).unwrap();
        assert!(weights(&asset, 99, 17, &[(0, 10)])
            .unwrap_err()
            .contains("cooldown"));
        run(&asset, 18).unwrap();
        weights(&asset, 99, 19, &[(0, 10)]).unwrap(); // permitted self-only exception
        dispatch(
            &account(44),
            20,
            &EpochCall::Resign {
                asset: asset.clone(),
            },
        )
        .unwrap();
        run(&asset, 22).unwrap();
        weights(&asset, 99, 23, &[(0, 1), (1, 1)]).unwrap(); // current population is two
        let v = subnets::get(&asset).unwrap().version;
        subnets::dispatch(
            &account(99),
            &[0; 32],
            23,
            &SubnetCall::Freeze {
                id: asset.clone(),
                version: v,
            },
        )
        .unwrap();
        assert!(dispatch(
            &account(99),
            24,
            &schedule(&asset, grade_policy::Limits::default())
        )
        .is_err());
    });
}

#[test]
fn timely_permissionless_relay_cannot_modify_signer_targets_grade_or_nonce_twice() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = create(b"SEALED", Mode::Yuma, 10);
        enroll(&asset, 99, 11);
        enroll(&asset, 44, 11);
        dispatch(
            &account(99),
            12,
            &EpochCall::ScheduleCommitReveal {
                asset: asset.clone(),
                version: 1,
                period: 1,
            },
        )
        .unwrap();
        run(&asset, 14).unwrap();
        let netuid = subnets::Netuids::get(&asset).unwrap();
        let hash = commit_reveal::commitment(&account(99), netuid, &[1], &[37], &[124], 2);
        let round = 1000u64;
        let cipher: timed_grades::Ciphertext = [
            b"bounded fixture".as_slice(),
            b"AES_GCM_",
            &round.to_le_bytes(),
        ]
        .concat()
        .try_into()
        .unwrap();
        let commit = EpochCall::CommitTimedWeights {
            asset: asset.clone(),
            commit_hash: hash,
            round,
            ciphertext: cipher,
        };
        with_historical_envelope(&account(99), 15, &commit).unwrap();
        assert!(dispatch(&account(99), 16, &commit).is_err()); // one bounded envelope per validator
        let make_relay = |value| EpochCall::RelayTimedWeights {
            asset: asset.clone(),
            operator: account(99),
            hotkey: account(99),
            uids: vec![1].try_into().unwrap(),
            values: vec![value].try_into().unwrap(),
            salt: vec![124].try_into().unwrap(),
            version_key: 2,
        };
        let relay = make_relay(37);
        assert!(timed_grades::check_open(&relay).is_err());
        assert!(dispatch(&account(55), 16, &relay).is_err());
        run(&asset, 18).unwrap();
        assert!(timed_grades::check_open(&make_relay(38)).is_err());
        assert!(dispatch(&account(55), 19, &make_relay(38)).is_err());
        let mut swapped = relay.clone();
        if let EpochCall::RelayTimedWeights { operator, .. } = &mut swapped {
            *operator = account(44);
        }
        assert!(dispatch(&account(55), 19, &swapped).is_err());
        timed_grades::check_open(&relay).unwrap();
        dispatch(&account(55), 19, &relay).unwrap();
        let state = state(&asset).unwrap();
        let grader = state.members[0].as_ref().unwrap();
        assert_eq!(grader.updated, 15); // reveal did not extend participation
        assert_eq!(grader.weights.as_slice(), &[(1, 65535)]);
        assert!(timed_grades::current(&asset, &account(99)).is_none());
        assert!(timed_grades::check_open(&relay).is_err());
        assert!(dispatch(&account(55), 20, &relay).is_err());
    });
}

#[test]
fn retired_mechanism_cooldown_does_not_follow_its_replacement() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = create(b"DELAYS", Mode::Yuma, 10);
        let operator = account(99);
        enroll(&asset, 99, 11);
        let limits = grade_policy::Limits {
            weights_rate_limit: 100,
            ..Default::default()
        };
        dispatch(&operator, 12, &schedule(&asset, limits)).unwrap();
        run(&asset, 14).unwrap();
        let set = |split: Vec<u16>| EpochCall::ScheduleMechanisms {
            asset: asset.clone(),
            version: subnets::get(&asset).unwrap().version,
            split: split.try_into().unwrap(),
        };
        dispatch(&operator, 15, &set(vec![32768, 32767])).unwrap();
        run(&asset, 18).unwrap();
        let submit = EpochCall::SetMechanismWeights {
            asset: asset.clone(),
            mechanism: 1,
            version_key: 0,
            weights: vec![(0, 1)].try_into().unwrap(),
        };
        weights(&asset, 99, 19, &[(0, 1)]).unwrap();
        dispatch(&operator, 19, &submit).unwrap();
        dispatch(&operator, 20, &set(vec![65535])).unwrap();
        run(&asset, 22).unwrap();
        dispatch(&operator, 23, &set(vec![32768, 32767])).unwrap();
        run(&asset, 26).unwrap();
        assert!(weights(&asset, 99, 27, &[(0, 1)])
            .unwrap_err()
            .contains("cooldown"));
        dispatch(&operator, 27, &submit).unwrap();
    });
}
