use super::*;
use crate::{Free, SessionsEnabled};
use alloc::{collections::BTreeMap, vec};
use silt_consensus::Signer;

const A: Account = [1; 32];
const B: Account = [2; 32];
const C: Account = [3; 32];
const N: Account = [4; 32];
const GENESIS: [u8; 32] = [44; 32];

fn spec(seats: u16) -> Genesis {
    Genesis {
        pow_blocks: 32,
        snapshot_height: 24,
        bootstrap_height: 20,
        pow_bootstrap_recovery: false,
        bootstrap_ratification: false,
        anchored_launch: true,
        economy: true,
        sessions: true,
        mining_start_ms: 0,
        session_upgrade_at: 0,
        difficulty: 1,
        seats,
        min_signers: seats.into(),
        min_signing_stake: 50 * u64::from(seats),
        min_self_bond: 10,
        maturity: 1,
    }
}
fn start(stakes: &[(Account, u64)]) {
    SessionsEnabled::<Runtime>::put(true);
    for &(owner, amount) in stakes {
        Bonds::<Runtime>::insert(owner, amount);
    }
    let next = crate::elect_funded_stake(stakes.len() as u16).unwrap();
    Elected::<Runtime>::put(next);
}
fn act(spec: &Genesis, who: &Account, height: u32, call: StakeCall) -> Result<()> {
    dispatch(&GENESIS, spec, height, who, &call)
}
fn heights(spec: &Genesis, first: u32, last: u32) {
    for h in first..=last {
        turnover(spec, h).unwrap();
    }
}

#[cfg(feature = "key-migration-v31")]
#[test]
fn founder_session_proof_binds_chain_stash_and_nonce_before_election() {
    sp_io::TestExternalities::default().execute_with(|| {
        SessionsEnabled::<Runtime>::put(true);
        crate::add_balance(&A, 50).unwrap();
        crate::add_balance(&B, 50).unwrap();
        let spec = spec(1);
        let signer = Signer::from_seed(&[17; 32]);
        let key = signer.account();
        let make = |stash, nonce| StakeCall::BondWithSigner {
            amount: 20,
            key,
            proof: signer.sign_action(&GENESIS, &rotation_payload(stash, &key, nonce)),
        };
        let initial = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(act(&spec, &A, 5, make(&B, 0)).is_err());
        assert!(act(&spec, &A, 5, make(&A, 1)).is_err());
        assert!(dispatch(&[7; 32], &spec, 5, &A, &make(&A, 0)).is_err());
        assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), initial);
        act(&spec, &A, 5, make(&A, 0)).unwrap();
        assert_eq!(signing_key(A), key);
        assert_eq!(Claims::get(key), Some(A));
        assert_eq!(Bonds::<Runtime>::get(A), 20);
        assert_eq!(Free::<Runtime>::get(A), 30);
        assert_eq!(Free::<Runtime>::get(key), 0);
        assert!(act(&spec, &A, 5, make(&A, 0)).is_err());
        assert!(act(&spec, &B, 5, make(&B, 0)).is_err());
        assert_eq!(Free::<Runtime>::get(B), 50);
        Elected::<Runtime>::put(crate::elect_funded_stake(1).unwrap());
        assert_eq!(crate::committee(), vec![(key, 20)]);
    });
}

#[test]
fn fallback_retains_active_principal_through_arbitrarily_many_unlock_heights() {
    sp_io::TestExternalities::default().execute_with(|| {
        let spec = spec(2);
        start(&[(A, 100), (B, 100)]);
        Nominees::<Runtime>::insert(N, (80, vec![A]));
        Elected::<Runtime>::put(crate::elect_funded_stake(2).unwrap());
        heights(&spec, 33, 34);
        act(&spec, &A, 35, StakeCall::UnbondSelf { amount: 100 }).unwrap();
        act(&spec, &N, 35, StakeCall::UnbondNomination { amount: 80 }).unwrap();
        heights(&spec, 35, 80);
        assert_eq!(session().unwrap().installed, 0);
        assert_eq!(unbonding_total(), 180);
        assert_eq!(active_exposure(&N), 80);
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        for stash in [A, N] {
            assert!(act(&spec, &stash, 81, StakeCall::Withdraw).is_err());
        }
        assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
        Bonds::<Runtime>::insert(C, 100);
        heights(&spec, 81, 95);
        assert!(crate::committee().iter().any(|(stash, _)| *stash == A));
        turnover(&spec, 96).unwrap();
        assert_eq!(session().unwrap().installed, 1);
        assert_eq!(crate::committee(), vec![(B, 100), (C, 100)]);
        for stash in [A, N] {
            act(&spec, &stash, 97, StakeCall::Withdraw).unwrap();
        }
        assert_eq!(unbonding_total(), 0);
        assert_eq!(
            (Free::<Runtime>::get(A), Free::<Runtime>::get(N)),
            (100, 80)
        );
        assert!(act(&spec, &A, 97, StakeCall::Withdraw).is_err());
    })
}

#[test]
fn retarget_changes_the_next_election_and_idle_unbonding_can_mature_in_fallback() {
    sp_io::TestExternalities::default().execute_with(|| {
        let spec = spec(2);
        start(&[(A, 100), (B, 100)]);
        Nominees::<Runtime>::insert(N, (50, vec![A]));
        Elected::<Runtime>::put(crate::elect_funded_stake(2).unwrap());
        heights(&spec, 33, 34);
        act(
            &spec,
            &N,
            35,
            StakeCall::Retarget {
                targets: vec![B].try_into().unwrap(),
            },
        )
        .unwrap();
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(act(
            &spec,
            &N,
            35,
            StakeCall::Retarget {
                targets: vec![A, A].try_into().unwrap()
            }
        )
        .is_err());
        assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
        assert_eq!(crate::committee(), vec![(A, 150), (B, 100)]);
        heights(&spec, 35, 48);
        assert_eq!(crate::committee(), vec![(A, 100), (B, 150)]);
        // An owner with 50 active grains has since bonded another 30.
        Nominees::<Runtime>::insert(N, (80, vec![B]));
        act(&spec, &N, 49, StakeCall::UnbondNomination { amount: 60 }).unwrap();
        act(&spec, &A, 49, StakeCall::UnbondSelf { amount: 100 }).unwrap();
        heights(&spec, 49, 80);
        assert!(act(&spec, &N, 80, StakeCall::Withdraw).is_err());
        act(&spec, &N, 81, StakeCall::Withdraw).unwrap();
        assert_eq!(Free::<Runtime>::get(N), 30);
        assert_eq!(position(&N).unlocking, vec![(81, 30)]);
        assert_eq!(unbonding_total(), 130);
        assert!(act(&spec, &N, 82, StakeCall::Withdraw).is_err());
    })
}

#[test]
fn rotation_requires_key_possession_reserves_the_pending_identity_and_switches_after_payout() {
    sp_io::TestExternalities::default().execute_with(|| {
        let spec = spec(2);
        start(&[(A, 100), (B, 100)]);
        let new = Signer::from_seed(&[17; 32]);
        let key = new.account();
        let proof = new.sign_action(&GENESIS, &rotation_payload(&A, &key, 0));
        heights(&spec, 33, 34);
        let call = StakeCall::Rotate {
            key,
            proof: proof.clone(),
        };
        assert!(act(&spec, &B, 35, call.clone()).is_err());
        assert!(dispatch(&[0; 32], &spec, 35, &A, &call).is_err());
        act(&spec, &A, 35, call.clone()).unwrap();
        assert!(!can_bond(&key));
        let rejected = StakeCall::Rotate {
            key,
            proof: new.sign_action(&GENESIS, &rotation_payload(&B, &key, 0)),
        };
        assert!(act(&spec, &B, 35, rejected).is_err());
        act(&spec, &A, 35, StakeCall::CancelRotation).unwrap();
        assert!(can_bond(&key));
        act(&spec, &A, 36, call).unwrap();
        heights(&spec, 35, 47);
        assert_eq!(signing_key(A), A);
        crate::pay_elected(10, 1).unwrap();
        turnover(&spec, 48).unwrap();
        assert_eq!(signing_key(A), key);
        assert_eq!(
            crate::committee().into_iter().collect::<BTreeMap<_, _>>(),
            BTreeMap::from([(key, 100), (B, 100)])
        );
        assert_eq!(Free::<Runtime>::get(key), 0);
        assert_eq!(Free::<Runtime>::get(A), 5);
        crate::pay_elected(10, 2).unwrap();
        assert_eq!(Free::<Runtime>::get(A), 10);
        assert_eq!(Free::<Runtime>::get(key), 0);
        assert_eq!(
            VotingHistory::get(48 % EVIDENCE_WINDOW).unwrap().2[0],
            (A, A)
        );
        turnover(&spec, 49).unwrap();
        assert_eq!(
            VotingHistory::get(49 % EVIDENCE_WINDOW).unwrap().2[0],
            (A, key)
        );
    })
}

#[test]
fn conflicting_checkpoint_evidence_is_bound_to_instance_view_phase_and_historical_membership() {
    sp_io::TestExternalities::default().execute_with(|| {
        let spec = spec(1);
        let signer = Signer::from_seed(&[24; 32]);
        let offender = signer.account();
        start(&[(offender, 100)]);
        turnover(&spec, 33).unwrap();
        let instance = Instance {
            genesis: GENESIS,
            anchor: crate::System::parent_hash().into(),
            height: 33,
        };
        let members = [(offender, 100)];
        let committee = Committee {
            equal_votes: false,
            members: &members,
            min_signers: 1,
            min_stake: 50,
        };
        // Independent test attestations for two fixed alternatives of the same
        // synthetic decision produce the evidence consumed by the verifier.
        let vote_for = |byte: u8| {
            let value = Proposal {
                genesis: GENESIS,
                parent: instance.anchor,
                height: 33,
                hash: [byte; 32],
            };
            let directory = std::env::temp_dir().join(format!(
                "silt-conflict-fixture-{}-{byte}",
                std::process::id()
            ));
            std::fs::create_dir(&directory).unwrap();
            let vote = signer
                .prepare(
                    &directory,
                    &instance,
                    0,
                    &value,
                    &checkpoint::NewView { promises: vec![] },
                    &committee,
                )
                .unwrap();
            std::fs::remove_dir_all(directory).unwrap();
            vote
        };
        let evidence = Conflict {
            height: 33,
            view: 0,
            phase: VotePhase::Prepare,
            first_value: [4; 32],
            first_vote: vote_for(4),
            second_value: [5; 32],
            second_vote: vote_for(5),
        };
        let verify = |h, p| act(&spec, &N, h, StakeCall::Report { evidence: p });
        for invalid in [
            Conflict {
                phase: VotePhase::Commit,
                ..evidence.clone()
            },
            Conflict {
                view: 1,
                ..evidence.clone()
            },
            Conflict {
                first_value: evidence.second_value,
                ..evidence.clone()
            },
            Conflict {
                height: 34,
                ..evidence.clone()
            },
        ] {
            assert!(verify(35, invalid).is_err());
        }
        assert!(verify(66, evidence.clone()).is_err());
        assert!(dispatch(
            &[33; 32],
            &spec,
            34,
            &N,
            &StakeCall::Report {
                evidence: evidence.clone()
            }
        )
        .is_err());
        verify(34, evidence.clone()).unwrap();
        assert!(verify(34, evidence).is_err());
        assert!(!eligible(&offender));
        heights(&spec, 34, 64);
        assert_eq!(session().unwrap().installed, 0);
        assert_eq!(crate::committee(), vec![(offender, 100)]);
        Bonds::<Runtime>::insert(B, 80);
        heights(&spec, 65, 80);
        assert_eq!(crate::committee(), vec![(B, 80)]);
        heights(&spec, 81, 127);
        assert!(!eligible(&offender));
        turnover(&spec, 128).unwrap();
        assert!(eligible(&offender));
        assert!(!Penalties::contains_key(offender));
        assert_eq!(Expirations::iter().count(), 0);
        assert_eq!(crate::committee(), vec![(B, 80)]);
        heights(&spec, 129, 144);
        assert_eq!(crate::committee(), vec![(offender, 100)]);
        assert_eq!(VotingHistory::iter().count(), EVIDENCE_WINDOW as usize);
    })
}

#[test]
fn restored_state_applies_queued_key_and_unbonding_custody_once() {
    let s = spec(2);
    let new = Signer::from_seed(&[55; 32]);
    let key = new.account();
    let mut original = sp_io::TestExternalities::default();
    original.execute_with(|| {
        start(&[(A, 100), (B, 100)]);
        heights(&s, 33, 35);
        act(
            &s,
            &A,
            36,
            StakeCall::Rotate {
                key,
                proof: new.sign_action(&GENESIS, &rotation_payload(&A, &key, 0)),
            },
        )
        .unwrap();
        act(&s, &B, 36, StakeCall::UnbondSelf { amount: 100 }).unwrap();
        Bonds::<Runtime>::insert(C, 100);
        heights(&s, 36, 47);
    });
    original.commit_all().unwrap();
    let (raw, root) = original.into_raw_snapshot();
    let mut expected = None;
    for _ in 0..2 {
        let mut restored =
            sp_io::TestExternalities::from_raw_snapshot(raw.clone(), root, Default::default());
        restored.execute_with(|| {
            assert_eq!(signing_key(A), A);
            assert_eq!(position(&A).next_key, Some(key));
            assert_eq!(unbonding_total(), 100);
            heights(&s, 48, 67);
            assert_eq!(signing_key(A), key);
            assert!(act(&s, &B, 67, StakeCall::Withdraw).is_err());
            act(&s, &B, 68, StakeCall::Withdraw).unwrap();
            assert!(act(&s, &B, 68, StakeCall::Withdraw).is_err());
            assert_eq!(Free::<Runtime>::get(B), 100);
            assert_eq!(unbonding_total(), 0);
            act(&s, &A, 68, StakeCall::UnbondSelf { amount: 100 }).unwrap();
            assert!(!can_bond(&key)); // This key still has to certify the retiring session.
            Bonds::<Runtime>::insert(N, 100);
            heights(&s, 68, 80);
            assert!(can_bond(&key));
            assert_eq!(ActiveKeys::get(A), None);
            let result = sp_io::storage::root(sp_runtime::StateVersion::V1);
            if let Some(before) = &expected {
                assert_eq!(before, &result);
            } else {
                expected = Some(result);
            }
        });
    }
}

#[cfg(feature = "instant-exit-v29")]
#[test]
fn liquid_nomination_and_self_exit_preserve_one_funded_successor_and_legacy_custody() {
    sp_io::TestExternalities::default().execute_with(|| {
        let s = spec(2);
        start(&[(A, 80), (B, 80)]);
        Nominees::<Runtime>::insert(N, (100, vec![A]));
        let founders = crate::elect_funded_stake(2).unwrap();
        Elected::<Runtime>::put(&founders);

        // Construct actual v28-style queued principal against the current
        // snapshot. A protected successor activates payouts without scanning
        // every historic account or mutating its queue in the upgrade block.
        act(&s, &N, 35, StakeCall::UnbondNomination { amount: 25 }).unwrap();
        assert!(!instant::active());
        assert_eq!(position(&N).unlocking, [(67, 25)]);
        assert!(act(&s, &N, 36, StakeCall::Withdraw).is_err());
        instant::activate_founders(&s, [A, B]).unwrap();
        act(&s, &N, 36, StakeCall::Withdraw).unwrap();
        assert!(act(&s, &N, 36, StakeCall::Withdraw).is_err());
        act(&s, &N, 36, StakeCall::UnbondNomination { amount: 75 }).unwrap();
        assert_eq!(Free::<Runtime>::get(N), 100);
        assert_eq!(unbonding_total(), 0);
        assert!(position(&N).unlocking.is_empty());
        assert_eq!(Elected::<Runtime>::get(), founders);
        crate::basic_action(&s, &N, &crate::Action::Transfer { to: C, amount: 100 }).unwrap();
        assert_eq!(Free::<Runtime>::get(C), 100);
        let state = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(act(&s, &A, 36, StakeCall::UnbondSelf { amount: 80 }).is_err());
        assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), state);
        crate::basic_action(&s, &C, &crate::Action::Bond { amount: 100 }).unwrap();
        act(&s, &A, 36, StakeCall::UnbondSelf { amount: 80 }).unwrap();
        assert_eq!(Free::<Runtime>::get(A), 80);
        assert_eq!(Elected::<Runtime>::get(), founders);
        assert!(instant::currently_signs(&A));
        let next = instant::successor(&s, crate::elect_funded_stake(2).unwrap()).unwrap();
        assert_eq!(next, [(B, [(B, 80)].into()), (C, [(C, 100)].into())].into());
        assert!(!instant::currently_signs(&A));
        assert_eq!(next.values().flat_map(|row| row.values()).sum::<u64>(), 180);
    });
}

#[cfg(feature = "instant-exit-v29")]
#[test]
fn nominations_never_satisfy_the_self_funding_floor_and_suspension_fallback_drops_old_rewards() {
    sp_io::TestExternalities::default().execute_with(|| {
        let mut s = spec(2);
        s.min_signing_stake = 95;
        start(&[(A, 50), (B, 40)]);
        Nominees::<Runtime>::insert(N, (200, vec![B]));
        let old = crate::elect_funded_stake(2).unwrap();
        Elected::<Runtime>::put(&old);
        instant::activate_founders(&s, [A, B]).unwrap();
        assert!(!instant::active());
        assert_eq!(instant::successor(&s, old.clone()).unwrap(), old);
        assert!(!instant::active());
        Bonds::<Runtime>::insert(A, 55);
        let ordinary = crate::elect_funded_stake(2).unwrap();
        assert_eq!(instant::successor(&s, ordinary.clone()).unwrap(), ordinary);
        assert!(instant::active());
        let at_floor = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(act(&s, &B, 36, StakeCall::UnbondSelf { amount: 1 }).is_err());
        assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), at_floor);
        act(&s, &N, 36, StakeCall::UnbondNomination { amount: 200 }).unwrap();
        Penalties::insert(A, (4, 35));
        let fallback = instant::successor(&s, crate::elect_funded_stake(2).unwrap()).unwrap();
        assert_eq!(
            fallback,
            [(A, [(A, 55)].into()), (B, [(B, 40)].into())].into()
        );
        Elected::<Runtime>::put(fallback);
        crate::pay_elected(95, 49).unwrap();
        assert_eq!(Free::<Runtime>::get(N), 200);
        assert_eq!((Free::<Runtime>::get(A), Free::<Runtime>::get(B)), (55, 40));
    });
}

#[cfg(feature = "instant-exit-v29")]
#[test]
fn retained_committee_does_not_advance_suspension_clock_or_admit_a_suspended_standby() {
    sp_io::TestExternalities::default().execute_with(|| {
        let s = spec(2);
        start(&[(A, 100), (B, 100)]);
        crate::sdk::transactions::Enabled::<Runtime>::put(true);
        crate::sdk::transactions::NativeTotals::<Runtime>::put(
            crate::NativeHoldings::from_records().unwrap(),
        );
        turnover(&s, 33).unwrap();
        assert!(instant::active());
        // C signed recently and the proof window is still open. It cannot
        // guarantee an instant exit as the sole replacement in that window.
        Bonds::<Runtime>::insert(C, 150);
        crate::sdk::transactions::NativeTotals::<Runtime>::put(
            crate::NativeHoldings::from_records().unwrap(),
        );
        let recently: Voters = alloc::vec![(C, C)].try_into().unwrap();
        VotingHistory::insert(23, (23, [0; 32], recently));
        assert!(act(&s, &A, 34, StakeCall::UnbondSelf { amount: 100 }).is_err());
        assert_eq!(Bonds::<Runtime>::get(A), 100);
        Penalties::insert(C, (4, 23));
        Penalties::insert(A, (4, 33));
        // Only B is eligible. A keeps signing in the incumbent fallback; C
        // cannot enter it. The pending key also remains pending.
        let rotate = Signer::from_seed(&[87; 32]);
        let key = rotate.account();
        let proof = rotate.sign_action(&GENESIS, &rotation_payload(&B, &key, 0));
        act(&s, &B, 34, StakeCall::Rotate { key, proof }).unwrap();
        heights(&s, 34, 96);
        assert_eq!(session().unwrap().installed, 0);
        assert_eq!(crate::committee(), [(A, 100), (B, 100)]);
        assert_eq!(position(&B).next_key, Some(key));
        assert!(!eligible(&A) && !eligible(&C));
        assert!(instant::retaining_committee());
        Bonds::<Runtime>::insert(N, 120);
        heights(&s, 97, 112);
        assert_eq!(session().unwrap().installed, 1);
        assert_eq!(signing_key(B), key);
        assert!(instant::currently_signs(&N));
        assert!(!instant::retaining_committee());
        assert!(!eligible(&A) && !eligible(&C));
    });
}

#[cfg(feature = "instant-exit-v29")]
#[test]
fn launch_funding_requires_self_bonds_and_can_choose_a_self_funded_alternative() {
    sp_io::TestExternalities::default().execute_with(|| {
        let mut s = spec(2);
        s.min_signing_stake = 100;
        start(&[(A, 10), (B, 10)]);
        Nominees::<Runtime>::insert(N, (1_000, vec![A]));
        let ordinary = crate::elect_funded_stake(2).unwrap();
        assert!(crate::funded(&ordinary, 2, 100));
        assert!(!crate::funded(
            &instant::founding_candidates(&s, 2, ordinary),
            2,
            100
        ));
        Bonds::<Runtime>::insert(C, 90);
        let next = instant::founding_candidates(&s, 2, crate::elect_funded_stake(2).unwrap());
        assert!(instant::independently_funded(&s, 2, next.keys().copied()));
        assert!(next.contains_key(&C));
    });
}

#[cfg(feature = "instant-exit-v29")]
#[test]
fn four_full_electorates_fit_one_fallback_suspension_bucket() {
    let old: BoundedVec<Account, ConstU32<192>> = (0u16..192)
        .map(|i| {
            let mut key = [0; 32];
            key[..2].copy_from_slice(&i.to_le_bytes());
            key
        })
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let mut bucket: BoundedVec<Account, ExpiryLimit> =
        Decode::decode(&mut old.encode().as_slice()).unwrap();
    for i in 192u16..256 {
        let mut key = [0; 32];
        key[..2].copy_from_slice(&i.to_le_bytes());
        bucket.try_push(key).unwrap();
    }
    assert!(bucket.try_push([255; 32]).is_err());
}

#[cfg(feature = "private-scp-v40")]
#[test]
fn migrated_mining_positions_exit_under_their_original_owner() {
    sp_io::TestExternalities::default().execute_with(|| {
        let spec = spec(1);
        SessionsEnabled::<Runtime>::put(true);
        instant::initialize_genesis();
        Bonds::<Runtime>::insert(A, 100);
        Nominees::<Runtime>::insert(N, (80, Targets::try_from(vec![A]).unwrap()));
        queue(&N, 4, 13).unwrap();
        crate::TerminalPow::<Runtime>::put([7;32]);
        let record = crate::sdk::pow_bridge::Transition { genesis: GENESIS, parent_height: 2,
            parent_hash:[7;32], predecessor_code:[8;32], roster:[9;32]};
        sp_io::storage::set(crate::sdk::pow_bridge::MIGRATION, &record.encode());
        let height = crate::sdk::scp::TERMINAL + 2;
        assert!(act(&spec, &C, height, StakeCall::UnbondSelf{amount:100}).is_err());
        assert!(act(&spec, &C, height, StakeCall::Withdraw).is_err());
        for (who, call) in [(A,StakeCall::UnbondSelf{amount:100}),
            (N,StakeCall::UnbondNomination{amount:80}),(N,StakeCall::Withdraw)] {
            assert!(crate::sdk::scp::accepts_action(&crate::Action::Paid {
                fee: crate::FeePayment::Native, call:crate::EconomicCall::Stake(call.clone())}));
            act(&spec,&who,height,call).unwrap();
        }
        assert_eq!(Free::<Runtime>::get(A),100);
        assert_eq!(Free::<Runtime>::get(N),93);
        assert_eq!(Free::<Runtime>::get(C),0);
        assert_eq!(UnlockTotal::get(),0);
        assert!(act(&spec,&N,height,StakeCall::Withdraw).is_err());
    });
}
