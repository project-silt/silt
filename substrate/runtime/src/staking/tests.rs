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
