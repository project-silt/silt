use super::*;

fn member(uid: u16) -> Member {
    let mut account = [0; 32];
    account[..2].copy_from_slice(&uid.to_le_bytes());
    Member {
        account,
        registered: 11,
        updated: 12,
        permitted: true,
        weights: Default::default(),
        bonds: Default::default(),
    }
}

#[test]
fn adding_mechanisms_after_vacancies_preserves_live_uids_grades_and_payouts() {
    let observe = |fill_and_retire: bool| {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset = create(b"RESIZE", Mode::Yuma, 10);
            for tag in 1..=3 { enroll(&asset, tag, 11); }
            let split = |shares: Vec<u16>| EpochCall::ScheduleMechanisms {
                asset: asset.clone(),
                version: subnets::get(&asset).unwrap().version,
                split: shares.try_into().unwrap(),
            };
            dispatch(&account(99), 12, &split(vec![32768, 32767])).unwrap();
            run(&asset, 14).unwrap();
            run(&asset, 18).unwrap();
            let before = state(&asset).unwrap();
            for m in before.members.iter().flatten().filter(|m| m.permitted) {
                weights(&asset, m.account[0], 19, &[(1, 65535)]).unwrap();
                dispatch(&m.account, 19, &EpochCall::SetMechanismWeights {
                    asset: asset.clone(), mechanism: 1,
                    weights: vec![(2, 65535)].try_into().unwrap(), version_key: 0,
                }).unwrap();
            }
            let request = split(vec![20000, 20000, 20000, 5535]);
            if fill_and_retire {
                let mut s = state(&asset).unwrap();
                for uid in 3..128 { s.add_member(member(uid)).unwrap(); }
                save(&asset, &s);
                assert!(dispatch(&account(99), 20, &request).is_err());
                for uid in (3..128).rev() { crate::epochs::roster::retire(&asset, &mut s, uid, false).unwrap(); }
                assert_eq!(s.members.len(), 128);
                save(&asset, &s);
            }
            dispatch(&account(99), 21, &request).unwrap();
            assert_eq!(mechanisms::count(&asset), 2);
            run(&asset, 22).unwrap();
            assert_eq!(mechanisms::count(&asset), 4);
            let first = state(&asset).unwrap();
            assert_eq!(first.members.len(), if fill_and_retire { 64 } else { 3 });
            let mut survivors = Vec::new();
            for lane in 0..2 {
                let lane = mechanisms::view(&asset, lane).unwrap();
                assert!(lane.members.iter().flatten().all(|m| m.bonds.len() <= 64));
                survivors.push(lane.members.iter().take(3).map(|m| {
                    let m = m.as_ref().unwrap();
                    (m.account, m.updated, m.weights.clone(), m.bonds.iter().take(3).copied().collect::<Vec<_>>())
                }).collect::<Vec<_>>());
            }
            let last = first.last.unwrap();
            assert!(last.payouts[1].1 > 0 && last.payouts[2].1 > 0);
            run(&asset, 26).unwrap();
            (survivors, last, state(&asset).unwrap().last.unwrap(), subnets::get(&asset).unwrap().issued)
        })
    };
    assert_eq!(observe(true), observe(false));
}

#[test]
fn each_consensus_admits_its_full_roster_and_can_vote_every_uid_plus_burn() {
    for mode in [
        Mode::Yuma,
        Mode::YumaLiquid {
            low: 1639,
            high: 50000,
            steepness: 10,
            consensus: Consensus::Auto,
        },
        Mode::Null,
    ] {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset = create(b"VECTOR", mode, 10);
            let limit = mode.uid_limits().roster;
            let mut state = state(&asset).unwrap();
            for uid in 0..limit - 1 {
                state.add_member(member(uid)).unwrap();
            }
            save(&asset, &state);
            let last = member(limit - 1).account;
            dispatch(
                &last,
                12,
                &EpochCall::Enroll {
                    asset: asset.clone(),
                },
            )
            .unwrap();
            let overflow = dispatch(
                &member(limit).account,
                12,
                &EpochCall::Enroll {
                    asset: asset.clone(),
                },
            );
            assert_eq!(overflow.unwrap_err(), "epoch roster is full");
            let mut state = super::state(&asset).unwrap();
            // Use an already-funded subnet for Yuma's explicit burn gate.
            subnets::record_epoch_issuance(&asset, 1, 1).unwrap();
            let targets: Weights = (0..limit)
                .chain(core::iter::once(BURN_UID))
                .map(|uid| (uid, 1))
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            write_weights(&asset, &mut state, 0, 13, &targets).unwrap();
            save(&asset, &state);
            let load = load(&asset);
            // External Null rows carry their own directory / storage overhead.
            assert!(load.bytes as usize >= state.encode().len());
            assert_eq!(super::state(&asset).unwrap(), state);
            assert_eq!(load.slots, limit);
            dispatch(
                &last,
                13,
                &EpochCall::Resign {
                    asset: asset.clone(),
                },
            )
            .unwrap();
            dispatch(
                &member(limit).account,
                13,
                &EpochCall::Enroll {
                    asset: asset.clone(),
                },
            )
            .unwrap();
            let state = super::state(&asset).unwrap();
            assert_eq!(
                state.members[usize::from(limit) - 1]
                    .as_ref()
                    .unwrap()
                    .account,
                member(limit).account
            );
            assert!(!state.members[0]
                .as_ref()
                .unwrap()
                .weights
                .iter()
                .any(|&(uid, _)| uid == limit - 1));
        });
    }
}

#[test]
fn a_pending_smaller_mechanism_preserves_its_uid_capacity_for_linked_and_single_key_enrollment() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = create(b"VECTOR", Mode::Null, 10);
        let mut s = state(&asset).unwrap();
        for uid in 0..=MAX_YUMA_UIDS {
            s.add_member(member(uid)).unwrap();
        }
        save(&asset, &s);
        let version = subnets::get(&asset).unwrap().version;
        let change = EpochCall::ScheduleConfig {
            asset: asset.clone(),
            version,
            config: config(Mode::Yuma),
        };
        assert!(dispatch(&account(99), 12, &change).is_err());
        dispatch(
            &member(MAX_YUMA_UIDS).account,
            12,
            &EpochCall::Resign {
                asset: asset.clone(),
            },
        )
        .unwrap();
        dispatch(&account(99), 12, &change).unwrap();
        let hot = account(221);
        dispatch(
            &account(220),
            12,
            &EpochCall::PrepareHotkey {
                asset: asset.clone(),
                hotkey: hot,
                operator: None,
            },
        )
        .unwrap();
        assert!(dispatch(
            &hot,
            13,
            &EpochCall::AcceptHotkey {
                asset: asset.clone(),
                coldkey: account(220)
            }
        )
        .is_err());
        assert!(dispatch(
            &hot,
            13,
            &EpochCall::Enroll {
                asset: asset.clone()
            }
        )
        .is_err());
        run(&asset, 14).unwrap();
        assert_eq!(state(&asset).unwrap().config.mode, Mode::Yuma);
        assert_eq!(
            state(&asset).unwrap().members.len(),
            usize::from(MAX_YUMA_UIDS)
        );
    });
}

#[cfg(feature = "sdk")]
#[test]
fn maximum_epoch_settlements_fit_a_normal_extrinsic_with_a_funded_book_fee() {
    use crate::{
        economy::{EconomicCall, FeePayment},
        market::BookFee,
        Action, Runtime, RuntimeCall, SignedTx,
    };
    use frame_support::dispatch::{DispatchClass, GetDispatchInfo};
    use silt_consensus::Signer;

    sp_io::TestExternalities::default().execute_with(|| {
        let signer = Signer::from_seed(&[7; 32]);
        for (ticker, mode) in [(b"YUMA" as &[u8], Mode::Yuma), (b"NULL", Mode::Null)] {
            let id = create(ticker, mode, 10);
            let n = mode.uid_limits().roster;
            let mut s = state(&id).unwrap();
            let dense: Weights = (0..n)
                .chain(core::iter::once(BURN_UID))
                .map(|uid| (uid, u16::MAX))
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            for uid in 0..n {
                let mut row = member(uid);
                row.weights = dense.clone();
                s.add_member(row).unwrap();
            }
            save(&id, &s);
            let action = Action::Paid {
                fee: FeePayment::Book(BookFee {
                    asset: id.clone(),
                    min_price: 1,
                    max_tokens: 10,
                    max_change: None,
                    valid_until: 100,
                }),
                call: EconomicCall::Epoch(EpochCall::Settle { asset: id.clone() }),
            };
            let tx = SignedTx {
                nonce: 0,
                auth: signer.sign_action(&[7; 32], &(0u64, &action).encode()),
                action,
            };
            let call = RuntimeCall::SiltTransactions(crate::sdk::transactions::Call::submit {
                transaction: tx,
            });
            let info = call.get_dispatch_info();
            let weights: frame_system::limits::BlockWeights =
                <Runtime as frame_system::Config>::BlockWeights::get();
            assert_eq!(info.class, DispatchClass::Normal);
            assert!(info.call_weight.proof_size() >= u64::from(load(&id).bytes));
            assert!(info
                .call_weight
                .all_lte(weights.get(DispatchClass::Normal).max_extrinsic.unwrap()));
            assert!(
                frame_system::CheckWeight::<Runtime>::do_validate(&info, call.encoded_size())
                    .is_ok()
            );
        }
    });
}
