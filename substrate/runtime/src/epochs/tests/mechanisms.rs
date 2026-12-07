use super::*;

#[test]
fn simultaneous_mechanisms_split_one_budget_keep_scores_and_forget_replaced_uids() {
    for mode in [
        Mode::Yuma,
        Mode::YumaLiquid {
            low: 45875,
            high: 58982,
            steepness: 4,
            consensus: Consensus::Previous,
        },
        Mode::Null,
    ] {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset = create(b"LANES", mode, 10);
            for t in 1..=3 {
                enroll(&asset, t, 11);
            }
            let shares: mechanisms::Shares = vec![40000, 25535].try_into().unwrap();
            let version = subnets::get(&asset).unwrap().version;
            let change = EpochCall::ScheduleMechanisms {
                asset: asset.clone(),
                version,
                split: shares.clone(),
            };
            assert!(dispatch(&account(1), 12, &change).is_err());
            dispatch(&account(99), 12, &change).unwrap();
            assert_eq!(mechanisms::count(&asset), 1);
            run(&asset, 14).unwrap();
            assert_eq!(mechanisms::count(&asset), 2);
            run(&asset, 18).unwrap();
            enroll(&asset, 4, 18);
            enroll(&asset, 5, 18);
            let s = state(&asset).unwrap();
            // Give every permitted voter the same, different pair of grades.
            for m in s.members.iter().flatten().filter(|m| m.permitted) {
                weights(&asset, m.account[0], 19, &[(3, 65535)]).unwrap();
                dispatch(
                    &m.account,
                    19,
                    &EpochCall::SetMechanismWeights {
                        asset: asset.clone(),
                        mechanism: 1,
                        weights: vec![(4, 65535)].try_into().unwrap(),
                        version_key: 0,
                    },
                )
                .unwrap();
            }
            let before = subnets::get(&asset).unwrap().issued;
            run(&asset, 22).unwrap();
            let last = state(&asset).unwrap().last.unwrap();
            let t0 = mechanisms::terms(&asset, 0).unwrap();
            let t1 = mechanisms::terms(&asset, 1).unwrap();
            assert_eq!(last.scheduled, 4 * crate::INITIAL_SUBSIDY);
            assert_eq!(
                t0.miner_budget + t1.miner_budget + t0.dividend_budget + t1.dividend_budget,
                last.scheduled
            );
            assert_eq!(subnets::get(&asset).unwrap().issued - before, last.issued);
            assert_eq!(t0.payouts[4].1, 0);
            assert_eq!(t1.payouts[3].1, 0);
            assert!(t0.payouts[3].1 > 0 && t1.payouts[4].1 > 0);
            assert_eq!(
                last.payouts.iter().map(|(_, m, v)| m + v).sum::<u64>(),
                last.issued
            );
            let agg = discovery::LastMetrics::get(&asset).unwrap();
            for (uid, m) in agg.iter().enumerate() {
                let first = mechanisms::weighted(
                    u64::from(t0.metrics[uid].incentive),
                    t0.miner_budget + t0.dividend_budget,
                    last.scheduled,
                    true,
                );
                assert!(u64::from(m.incentive).abs_diff(first) <= 1);
                if mode == Mode::Null {
                    assert_eq!(
                        m.emission,
                        t0.metrics[uid].emission + t1.metrics[uid].emission
                    );
                }
            }
            assert!(run(&asset, 22).is_err());
            dispatch(
                &account(5),
                23,
                &EpochCall::Resign {
                    asset: asset.clone(),
                },
            )
            .unwrap();
            enroll(&asset, 6, 23);
            let lane = mechanisms::view(&asset, 1).unwrap();
            assert!(lane
                .members
                .iter()
                .flatten()
                .all(|m| m.weights.iter().all(|(uid, _)| *uid != 4)));
            assert!(lane.members[4].as_ref().unwrap().bonds.is_empty());
            let ordinary = scheduler::settlement(&asset);
            let version = subnets::get(&asset).unwrap().version;
            dispatch(
                &account(99),
                23,
                &EpochCall::ScheduleMechanisms {
                    asset: asset.clone(),
                    version,
                    split: vec![65535].try_into().unwrap(),
                },
            )
            .unwrap();
            let retiring = scheduler::settlement(&asset);
            assert!(retiring.ref_time() > ordinary.ref_time());
            // A mechanism change can remove a 4 KiB timed envelope per UID
            // even when the subnet's reveal-period policy stays in place.
            assert!(retiring.proof_size() >= ordinary.proof_size() + 4096 * lane.members.len() as u64);
            run(&asset, 26).unwrap();
            assert!(mechanisms::view(&asset, 1).is_none());
            assert!(mechanisms::terms(&asset, 1).is_none());
        });
    }
}

#[test]
fn custody_authorizes_childkeys_and_only_own_weight_can_move() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = create(b"FAMILY", Mode::Null, 10);
        for t in 1..=3 {
            enroll(&asset, t, 11);
        }
        let set = |parent, child, prop| EpochCall::SetChildren {
            asset: asset.clone(),
            operator: account(parent),
            children: vec![(prop, account(child))].try_into().unwrap(),
        };
        assert!(dispatch(&account(2), 11, &set(1, 2, u64::MAX)).is_err());
        assert!(dispatch(&account(1), 11, &set(1, 1, u64::MAX)).is_err());
        assert!(dispatch(&account(1), 11, &set(1, 2, 0)).is_err());
        dispatch(&account(1), 11, &set(1, 2, u64::MAX)).unwrap();
        assert!(dispatch(&account(2), 11, &set(2, 1, u64::MAX)).is_err());
        dispatch(&account(2), 11, &set(2, 3, u64::MAX)).unwrap();
        dispatch(
            &account(2),
            11,
            &EpochCall::SetChildTake {
                asset: asset.clone(),
                operator: account(2),
                take: 13107,
            },
        )
        .unwrap();
        assert!(children::family(&asset, &account(1)).0.children.is_empty());
        run(&asset, 14).unwrap();
        let s = state(&asset).unwrap();
        let snapshot = children::Allocation::new(&asset, &s, vec![100, 50, 0]);
        assert_eq!(snapshot.effective, [0, 100, 50]);
        assert_eq!(snapshot.distribute(&[0, 100, 50]), [80, 70, 0]);
        dispatch(
            &account(2),
            15,
            &EpochCall::Resign {
                asset: asset.clone(),
            },
        )
        .unwrap();
        assert_eq!(children::edge_count(&asset), 0);
    });
}

#[test]
fn commitment_hash_selects_subtensor_index_or_wide_subnet_domain() {
    let vals = [1, 2];
    let base = |id, mech| lane_grade::hash(&account(3), id, mech, &vals, &vals, &vals, 2);
    assert_eq!(
        base(15, 1),
        commit_reveal::commitment(&account(3), 4111, &vals, &vals, &vals, 2)
    );
    assert_ne!(base(4111, 1), base(15, 2));
    assert_ne!(base(u64::MAX, 1), base(u64::MAX, 2));
    assert_eq!(
        mechanisms::budgets(&vec![32767, 32768].try_into().unwrap(), 1),
        [1, 0]
    );
}
