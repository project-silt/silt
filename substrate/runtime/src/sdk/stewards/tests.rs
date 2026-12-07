use super::*;
use silt_consensus::Signer;

fn sorted(keys: [&Signer; 3]) -> [Account; 3] {
    let mut roster = keys.map(Signer::account);
    roster.sort_unstable();
    roster
}

fn signed(intent: &Intent, left: &Signer, right: &Signer, genesis: &[u8; 32]) -> [Vote; 2] {
    [left, right].map(|s| s.sign_action(genesis, &signing_payload(intent)))
}

fn context(roster: [Account; 3]) -> State {
    State {
        members: roster,
        notice_blocks: NOTICE_BLOCKS,
        generation: 0,
        nonce: 0,
    }
}

fn reset_block(height: u32) {
    System::set_block_number(height);
    System::set_extrinsic_index(1);
    transactions::Current::<Runtime>::put(Pending {
        stage: Stage::Pos,
        signed: Default::default(),
        fees: 0,
        transactions: 0,
        bytes: 0,
        changed_stake: false,
        upgraded: false,
    });
}

fn message(gen: u64, nonce: u64, change: Change) -> Intent {
    Intent {
        spec_version: VERSION.spec_version,
        generation: gen,
        nonce,
        change,
    }
}

#[test]
fn configured_or_disabled_genesis_and_nonce_domains() {
    let members = [[1; 32], [2; 32], [3; 32]];
    let enabled = cfg!(feature = "release-stewards-v26");
    let config = |group, notice_blocks| Config {
        members: group,
        notice_blocks,
    };
    assert_eq!(
        State::found(config(members, NOTICE_BLOCKS)),
        enabled
            .then(|| context(members))
            .ok_or("invalid release steward configuration")
    );
    assert!(State::found(config([[0; 32], [2; 32], [3; 32]], NOTICE_BLOCKS)).is_err());
    assert!(State::found(config([members[0], members[1], members[1]], NOTICE_BLOCKS)).is_err());
    assert!(State::found(config([members[1], members[0], members[2]], NOTICE_BLOCKS)).is_err());
    assert!(State::found(config(members, 2)).is_err());
    assert_eq!(
        State::found(config(members, 3)).is_ok(),
        cfg!(feature = "localnet-steward-notice")
    );
    let both = serde_json::json!({"release_stewards":config(members,NOTICE_BLOCKS),"scheduled_upgrade":{}});
    assert!(launch_parameters(both).is_err());
    let empty = serde_json::json!({});
    assert_eq!(launch_parameters(empty.clone()).unwrap(), (empty, None));
    let mut malformed = serde_json::json!({"release_stewards":config(members,NOTICE_BLOCKS)});
    malformed["release_stewards"]["nonce"] = 999.into();
    assert!(launch_parameters(malformed).is_err());
    sp_io::TestExternalities::default().execute_with(|| {
        TerminalPow::<Runtime>::put([8; 32]);
        assert!(state().is_err());
        transactions::ReleaseStewards::<Runtime>::put(context(members));
        assert_eq!(state().is_ok(), enabled);
        TerminalPow::<Runtime>::kill();
        assert!(state().is_err());
    });
}

#[cfg(feature = "release-stewards-v26")]
#[test]
fn exact_threshold_notice_chain_target_consent_and_atomic_rollover() {
    sp_io::TestExternalities::default().execute_with(|| {
        let old = [1, 2, 3].map(|s| Signer::from_seed(&[s; 32]));
        let new = [4, 5].map(|s| Signer::from_seed(&[s; 32]));
        let incumbent = sorted([&old[0], &old[1], &old[2]]);
        let next = sorted([&old[0], &new[0], &new[1]]);
        let height = 19;
        let due = height + NOTICE_BLOCKS;
        reset_block(height);
        TerminalPow::<Runtime>::put([8; 32]);
        transactions::ReleaseStewards::<Runtime>::put(context(incumbent));
        let genesis = System::block_hash(0).0;
        let rotate = message(
            0,
            0,
            Change::Rotate {
                members: next,
                earliest_height: due,
            },
        );
        let id = proposal_hash(&rotate);
        let proof = signed(&rotate, &old[0], &old[1], &genesis);
        let rejected = |intent: &Intent, auth: &[Vote; 2]| {
            assert!(approve(intent, auth).is_err());
            assert_eq!(
                transactions::ReleaseStewards::<Runtime>::get(),
                Some(context(incumbent))
            );
            assert!(!transactions::StewardProposal::<Runtime>::exists());
        };
        rejected(&rotate, &[proof[0].clone(), proof[0].clone()]);
        rejected(&rotate, &signed(&rotate, &old[0], &new[0], &genesis));
        rejected(&rotate, &signed(&rotate, &old[1], &old[2], &[231; 32]));
        let mut wrong = proof.clone();
        wrong[1].signature[14] ^= 1;
        rejected(&rotate, &wrong);
        let mut one_sr = proof.clone();
        one_sr[1] = Vote {
            public_key: vec![1; 32],
            signature: vec![1; 64],
        };
        rejected(&rotate, &one_sr);
        for altered in [
            message(
                0,
                0,
                Change::Rotate {
                    members: next,
                    earliest_height: due - 1,
                },
            ),
            message(
                0,
                0,
                Change::Rotate {
                    members: [next[0], next[0], next[1]],
                    earliest_height: due,
                },
            ),
            message(
                0,
                0,
                Change::Rotate {
                    members: incumbent,
                    earliest_height: due,
                },
            ),
            message(0, 1, rotate.change.clone()),
            message(1, 0, rotate.change.clone()),
            Intent {
                spec_version: VERSION.spec_version - 1,
                ..rotate.clone()
            },
        ] {
            rejected(&altered, &signed(&altered, &old[0], &old[1], &genesis));
        }
        let different = message(
            0,
            0,
            Change::Upgrade {
                code_hash: H256([6; 32]),
                spec_version: VERSION.spec_version + 1,
                earliest_height: due,
            },
        );
        rejected(&different, &proof);
        let late = signed(&rotate, &old[1], &old[2], &genesis);
        // Pool validity predicts inclusion in the next block, which misses the notice.
        assert!(validate_approval(&rotate, &late).is_err());
        System::set_block_number(height - 1);
        assert!(validate_approval(&rotate, &late).is_ok());
        System::set_block_number(height);
        assert_eq!(
            validate_rotation(id),
            Err(UnknownTransaction::CannotLookup.into())
        );
        assert_eq!(
            validate_accept(id, &new[0].sign_action(&genesis, &accept_payload(id))),
            Err(UnknownTransaction::CannotLookup.into())
        );
        approve(&rotate, &proof).unwrap();
        assert_eq!(state().unwrap().members, incumbent);
        assert_eq!(state().unwrap().nonce, 1);
        assert!(approve(&rotate, &proof).is_err());
        assert!(check_approval(&message(0, 1, different.change.clone()), &proof, height).is_err());
        let consent = |key: &Signer| key.sign_action(&genesis, &accept_payload(id));
        assert!(accept(id, &consent(&old[0])).is_err());
        assert!(accept(id, &consent(&old[1])).is_err());
        assert!(accept(H256([44; 32]), &consent(&new[0])).is_err());
        assert!(accept(id, &proof[0]).is_err());
        reset_block(due);
        assert!(activate(id).is_err());
        assert_eq!(
            validate_rotation(id),
            Err(UnknownTransaction::CannotLookup.into())
        );
        accept(id, &consent(&new[1])).unwrap();
        assert!(activate(id).is_err());
        assert!(accept(id, &consent(&new[1])).is_err());
        assert!(accept(id, &new[0].sign_action(&[231; 32], &accept_payload(id))).is_err());
        accept(id, &consent(&new[0])).unwrap();
        System::set_block_number(due - 1);
        assert!(activate(id).is_err());
        assert!(validate_rotation(id).is_ok());
        System::set_block_number(due);
        assert!(activate(H256([4; 32])).is_err());
        activate(id).unwrap();
        assert!(activate(id).is_err());
        assert_eq!(
            state().unwrap(),
            State {
                members: next,
                generation: 1,
                nonce: 1,
                notice_blocks: NOTICE_BLOCKS
            }
        );
        assert!(!transactions::StewardAcceptances::<Runtime>::exists());
        assert!(!transactions::StewardProposal::<Runtime>::exists());
        let new_intent = message(
            1,
            1,
            Change::Upgrade {
                code_hash: H256([6; 32]),
                spec_version: VERSION.spec_version + 1,
                earliest_height: due + NOTICE_BLOCKS,
            },
        );
        let stale = Intent {
            generation: 0,
            ..new_intent.clone()
        };
        assert!(approve(&stale, &signed(&stale, &new[0], &new[1], &genesis)).is_err());
        assert!(approve(
            &new_intent,
            &signed(&new_intent, &old[1], &old[2], &genesis)
        )
        .is_err());
        approve(
            &new_intent,
            &signed(&new_intent, &new[0], &new[1], &genesis),
        )
        .unwrap();
        assert_eq!(
            upgrade::status().1,
            Some(upgrade::Plan {
                code_hash: H256([6; 32]),
                spec_version: VERSION.spec_version + 1,
                earliest_height: due + NOTICE_BLOCKS
            })
        );
        let cancel = message(
            1,
            2,
            Change::Cancel {
                proposal_hash: proposal_hash(&new_intent),
            },
        );
        let wrong = message(1, 2, Change::Cancel { proposal_hash: id });
        assert!(approve(&wrong, &signed(&wrong, &new[0], &new[1], &genesis)).is_err());
        approve(&cancel, &signed(&cancel, &old[0], &new[1], &genesis)).unwrap();
        assert!(!transactions::ScheduledUpgrade::<Runtime>::exists());
        assert!(!transactions::StewardProposal::<Runtime>::exists());
        assert_eq!(state().unwrap().nonce, 3);
        assert!(approve(
            &new_intent,
            &signed(&new_intent, &new[0], &new[1], &genesis)
        )
        .is_err());
    });
}

#[cfg(feature = "release-stewards-v26")]
#[test]
fn cancellation_discards_consents_and_does_not_install_pending_keys() {
    sp_io::TestExternalities::default().execute_with(|| {
        let [a, b, c, d] = [17, 18, 19, 20].map(|s| Signer::from_seed(&[s; 32]));
        let from = sorted([&a, &b, &c]);
        let to = sorted([&a, &b, &d]);
        reset_block(8);
        TerminalPow::<Runtime>::put([3; 32]);
        transactions::ReleaseStewards::<Runtime>::put(context(from));
        let genesis = System::block_hash(0).0;
        let rotate = message(
            0,
            0,
            Change::Rotate {
                members: to,
                earliest_height: 8 + NOTICE_BLOCKS,
            },
        );
        let id = proposal_hash(&rotate);
        approve(&rotate, &signed(&rotate, &a, &b, &genesis)).unwrap();
        let old_consent = d.sign_action(&genesis, &accept_payload(id));
        accept(id, &old_consent).unwrap();
        let cancel = message(0, 1, Change::Cancel { proposal_hash: id });
        approve(&cancel, &signed(&cancel, &a, &c, &genesis)).unwrap();
        assert!(!transactions::StewardAcceptances::<Runtime>::exists());
        assert_eq!(state().unwrap().members, from);
        let again = message(0, 2, rotate.change);
        let again_id = proposal_hash(&again);
        approve(&again, &signed(&again, &b, &c, &genesis)).unwrap();
        assert!(accept(again_id, &old_consent).is_err());
        reset_block(8 + NOTICE_BLOCKS);
        assert!(activate(again_id).is_err());
        accept(
            again_id,
            &d.sign_action(&genesis, &accept_payload(again_id)),
        )
        .unwrap();
        activate(again_id).unwrap();
        assert_eq!(state().unwrap().members, to);
    });
}

#[cfg(feature = "release-stewards-v26")]
#[test]
fn approved_wasm_retries_after_notice_and_remains_spent() {
    use sp_core::traits::{Externalities, ReadRuntimeVersion, ReadRuntimeVersionExt};
    struct Version;
    impl ReadRuntimeVersion for Version {
        fn read_runtime_version(
            &self,
            _: &[u8],
            _: &mut dyn Externalities,
        ) -> Result<Vec<u8>, String> {
            Ok(sp_version::RuntimeVersion {
                spec_version: VERSION.spec_version + 1,
                ..VERSION
            }
            .encode())
        }
    }
    let mut ext = sp_io::TestExternalities::default();
    ext.register_extension(ReadRuntimeVersionExt::new(Version));
    ext.execute_with(|| {
        let [a, b, c] = [31, 32, 33].map(|s| Signer::from_seed(&[s; 32]));
        reset_block(7);
        transactions::Enabled::<Runtime>::put(true);
        TerminalPow::<Runtime>::put([9; 32]);
        transactions::ReleaseStewards::<Runtime>::put(context(sorted([&a, &b, &c])));
        let genesis = System::block_hash(0).0;
        let code: upgrade::Code = vec![1, 2, 3, 4].try_into().unwrap();
        let hash = H256(sp_io::hashing::blake2_256(&code));
        let due = 7 + NOTICE_BLOCKS;
        let proposal = message(
            0,
            0,
            Change::Upgrade {
                code_hash: hash,
                spec_version: VERSION.spec_version + 1,
                earliest_height: due,
            },
        );
        assert_eq!(
            upgrade::validate(&code),
            Err(UnknownTransaction::CannotLookup.into())
        );
        approve(&proposal, &signed(&proposal, &a, &b, &genesis)).unwrap();
        assert_eq!(
            upgrade::validate(&code),
            Err(UnknownTransaction::CannotLookup.into())
        );
        assert_eq!(
            upgrade::validate(&[4, 3, 2, 1]),
            Err(InvalidTransaction::Call.into())
        );
        assert!(upgrade::enact(code.clone()).is_err());
        assert_eq!(
            transactions::StewardProposal::<Runtime>::get(),
            Some((proposal.clone(), 7))
        );
        reset_block(due - 1);
        assert!(upgrade::validate(&code).is_ok());
        assert!(upgrade::enact(code.clone()).is_err());
        reset_block(due);
        upgrade::enact(code.clone()).unwrap();
        assert!(!transactions::StewardProposal::<Runtime>::exists());
        assert!(!transactions::ScheduledUpgrade::<Runtime>::exists());
        assert_eq!(
            transactions::AppliedUpgrade::<Runtime>::get()
                .unwrap()
                .code_hash,
            hash
        );
        assert_eq!(state().unwrap().members, sorted([&a, &b, &c]));
        assert_eq!(state().unwrap().nonce, 1);
        assert_eq!(
            upgrade::validate(&code),
            Err(InvalidTransaction::Stale.into())
        );
        assert!(upgrade::enact(code).is_err());
    });
}

#[cfg(feature = "release-stewards-v26")]
#[test]
fn raw_state_cannot_override_notice_or_pair_stewards_with_unapproved_legacy_code() {
    sp_io::TestExternalities::default().execute_with(|| {
        reset_block(NOTICE_BLOCKS + 10);
        TerminalPow::<Runtime>::put([9; 32]);
        let members = [[1; 32], [2; 32], [3; 32]];
        let mut st = context(members);
        let code = vec![1u8, 2, 3];
        let plan = upgrade::Plan {
            code_hash: H256(sp_io::hashing::blake2_256(&code)),
            spec_version: VERSION.spec_version + 1,
            earliest_height: NOTICE_BLOCKS + 9,
        };
        transactions::ScheduledUpgrade::<Runtime>::put(&plan);
        // A chain genuinely configured for one genesis commitment still admits its exact code.
        assert!(upgrade::validate(&code).is_ok());
        transactions::ReleaseStewards::<Runtime>::put(&st);
        assert!(upgrade::validate(&code).is_err()); // no steward proposal
        let approved = message(
            0,
            0,
            Change::Upgrade {
                code_hash: plan.code_hash,
                spec_version: plan.spec_version,
                earliest_height: plan.earliest_height,
            },
        );
        transactions::StewardProposal::<Runtime>::put((&approved, 9));
        assert!(upgrade::validate(&code).is_err()); // unconsumed nonce
        st.nonce = 1;
        transactions::ReleaseStewards::<Runtime>::put(&st);
        assert!(upgrade::validate(&code).is_ok());
        let wrong = Intent {
            change: Change::Upgrade {
                code_hash: H256([22; 32]),
                spec_version: plan.spec_version,
                earliest_height: plan.earliest_height,
            },
            ..approved.clone()
        };
        transactions::StewardProposal::<Runtime>::put((&wrong, 9));
        assert!(upgrade::validate(&code).is_err());
        transactions::StewardProposal::<Runtime>::put((&approved, 10));
        assert!(upgrade::validate(&code).is_err()); // signed activation misses the full notice by one
        transactions::StewardProposal::<Runtime>::put((&approved, 9));
        st.notice_blocks = 1;
        transactions::ReleaseStewards::<Runtime>::put(&st);
        assert!(state().is_err());
        assert!(upgrade::validate(&code).is_err());
        st.notice_blocks = NOTICE_BLOCKS;
        st.members = [members[0], members[0], members[2]];
        transactions::ReleaseStewards::<Runtime>::put(&st);
        assert!(upgrade::validate(&code).is_err());
    });
}
