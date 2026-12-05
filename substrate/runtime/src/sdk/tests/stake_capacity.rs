use super::*;
use sp_runtime::traits::Hash as _;

fn top_up(actor: &Account, action: Action) -> Result<(), String> {
    // Run the same inner transaction as a fee-paying economic action.
    frame_support::storage::transactional::with_transaction_opaque_err(|| {
        let result = basic_action(&Params::<Runtime>::get(), actor, &action);
        if result.is_ok() {
            TransactionOutcome::Commit(result)
        } else {
            TransactionOutcome::Rollback(result)
        }
    })
    .unwrap()
}

#[test]
fn funded_position_limit_preserves_election_seats_and_legacy_exits() {
    let (mut ext, _) = chain();
    ext.execute_with(|| {
        // Rehearse a legacy NPoS state before v29 has installed a self-funded
        // successor. Its already queued withdrawals retain the old semantics.
        TerminalPow::<Runtime>::put([0; 32]);
        let mut spec = config();
        spec.seats = 16;
        Params::<Runtime>::put(&spec);
        let first = [1; 32];
        add_balance(&first, 5_000).unwrap();
        top_up(&first, Action::Bond { amount: 1_000 }).unwrap();
        for index in 0..1_008u32 {
            let account = sp_io::hashing::blake2_256(&index.to_le_bytes());
            add_balance(&account, 1).unwrap();
            top_up(
                &account,
                Action::Nominate {
                    amount: 1,
                    targets: vec![first],
                },
            )
            .unwrap();
        }
        let nominate = || Action::Nominate {
            amount: 1,
            targets: vec![first],
        };
        // A second role takes a second slot, even for an existing validator.
        let before = Free::<Runtime>::get(first);
        assert!(top_up(&first, nominate()).unwrap_err().contains("occupied"));
        assert_eq!(Free::<Runtime>::get(first), before);
        // All reserved validator positions can still open.
        for i in 2u8..=16 {
            add_balance(&[i; 32], 1_000).unwrap();
            top_up(&[i; 32], Action::Bond { amount: 1_000 }).unwrap();
        }
        let totals = || transactions::NativeTotals::<Runtime>::get();
        assert_eq!((totals().candidates, totals().nominators), (16, 1_008));
        let fresh = [99; 32];
        add_balance(&fresh, 2_000).unwrap();
        assert!(top_up(&fresh, Action::Bond { amount: 1_000 }).is_err());
        assert!(top_up(&fresh, nominate()).is_err());
        assert_eq!(Free::<Runtime>::get(fresh), 2_000);
        assert!(!Nominees::<Runtime>::contains_key(fresh));

        // Restore one genuine pre-limit staking record and its matching totals.
        // New runtime code must honor this outstanding principal.
        let legacy = [98; 32];
        Nominees::<Runtime>::insert(legacy, (10, vec![first]));
        transactions::NativeTotals::<Runtime>::mutate(|h| {
            h.nominations += 10;
            h.nominators += 1;
        });
        add_balance(&legacy, 2).unwrap();
        top_up(&legacy, nominate()).unwrap();
        top_up(&first, Action::Bond { amount: 1 }).unwrap();
        staking::dispatch(
            &[0; 32],
            &spec,
            20,
            &legacy,
            &staking::StakeCall::Retarget {
                targets: vec![[2; 32]].try_into().unwrap(),
            },
        )
        .unwrap();
        assert_eq!(Nominees::<Runtime>::get(legacy), Some((11, vec![[2; 32]])));
        staking::dispatch(
            &[0; 32],
            &spec,
            20,
            &legacy,
            &staking::StakeCall::UnbondNomination { amount: 1 },
        )
        .unwrap();
        assert_eq!(totals().nominators, 1_009);
        assert!(top_up(&fresh, nominate()).is_err());
        staking::dispatch(
            &[0; 32],
            &spec,
            21,
            &legacy,
            &staking::StakeCall::UnbondNomination { amount: 10 },
        )
        .unwrap();
        assert!(top_up(&fresh, nominate()).is_err()); // count is still exactly full
        let old = sp_io::hashing::blake2_256(&0u32.to_le_bytes());
        staking::dispatch(
            &[0; 32],
            &spec,
            21,
            &old,
            &staking::StakeCall::UnbondNomination { amount: 1 },
        )
        .unwrap();
        top_up(&fresh, nominate()).unwrap();
        staking::dispatch(&[0; 32], &spec, 60, &legacy, &staking::StakeCall::Withdraw).unwrap();
        assert_eq!(Free::<Runtime>::get(legacy), 12);
        assert_eq!(totals(), NativeHoldings::from_records().unwrap());
        assert_eq!(
            totals().candidates + totals().nominators,
            accounting::MAX_FUNDED_POSITIONS
        );
    });
}

// Seed existing PoW proceeds into the two staking roles before the measured
// block. Give each nominator the maximum 16 distinct targets across 64 seats.
pub(super) fn fund_election(spec: &Genesis, keys: &[Signer], candidates: usize) {
    let funder = keys[0].account();
    let mut elected: Vec<_> = keys.iter().map(Signer::account).collect();
    elected.extend(
        (64..candidates).map(|i| sp_io::hashing::blake2_256(&(b"candidate", i as u32).encode())),
    );
    for key in &elected[1..] {
        basic_action(
            spec,
            &funder,
            &Action::Transfer {
                to: *key,
                amount: 1000,
            },
        )
        .unwrap();
        basic_action(spec, key, &Action::Bond { amount: 1000 }).unwrap();
    }
    for i in 0..1_024 - candidates {
        let owner = sp_io::hashing::blake2_256(&(b"cap", i as u32).encode());
        let targets = (0..16).map(|n| elected[(i + n) % elected.len()]).collect();
        basic_action(
            spec,
            &funder,
            &Action::Transfer {
                to: owner,
                amount: 1_600,
            },
        )
        .unwrap();
        basic_action(
            spec,
            &owner,
            &Action::Nominate {
                amount: 1_600,
                targets,
            },
        )
        .unwrap();
    }
    let totals = transactions::NativeTotals::<Runtime>::get();
    assert_eq!(
        (totals.candidates, totals.nominators),
        (candidates as u64, 1_024 - candidates as u64)
    );
    assert_eq!(totals, NativeHoldings::from_records().unwrap());
}

fn record_method(dir: &std::path::Path, label: &str, method: &str, input: &[u8]) -> Vec<u8> {
    let mut records = Vec::new();
    let mut key = Vec::new();
    while let Some(next) = sp_io::storage::next_key(&key) {
        records.push((next.clone(), sp_io::storage::get(&next).unwrap().to_vec()));
        key = next;
    }
    let output = api::dispatch(method, input).expect("available runtime API");
    let root = sp_io::storage::root(StateVersion::V1);
    std::fs::write(
        dir.join(format!("{label}.scale")),
        (records, method.as_bytes(), input, &output, root).encode(),
    )
    .unwrap();
    output
}

#[test]
fn export_chain_staking_capacity_cases() {
    let Some(dir) = std::env::var_os("SILT_STAKING_CAPACITY") else {
        return;
    };
    let dir = std::path::Path::new(&dir);
    let keys: Vec<_> = (1..=64).map(|i| Signer::from_seed(&[i; 32])).collect();
    let actor = &keys[0];
    let spec = Genesis {
        seats: 64,
        ..config()
    };
    let code =
        std::fs::read(std::env::var_os("SILT_CAPACITY_WASM").expect("matching release Wasm"))
            .unwrap();
    for (first_election, candidates) in [
        (true, 64),
        (false, 64),
        (true, 512),
        (false, 512),
        (true, 1_024),
        (false, 1_024),
    ] {
        let mut ext = sp_io::TestExternalities::new_with_code(
            &code,
            genesis_storage(&spec, code.clone()).unwrap(),
        );
        ext.execute_with(|| {
            let genesis = Header::new(
                0,
                BlakeTwo256::ordered_trie_root(Vec::new(), StateVersion::V1),
                H256::from_slice(&sp_io::storage::root(StateVersion::V1)),
                H256::zero(),
                Digest::default(),
            )
            .hash();
            let mut parent = genesis;
            let action = Action::Bond { amount: 1_000 };
            let bond = SignedTx {
                nonce: 0,
                auth: actor.sign_action(&genesis.0, &(0u64, &action).encode()),
                action,
            };
            let end = match (first_election, candidates) {
                (false, _) => 25,
                (true, 64) => 10,
                _ => 3,
            };
            for height in 1..=end {
                let stage = if height <= 9 {
                    Stage::Pow(actor.account())
                } else {
                    Stage::Pos
                };
                if height == if first_election { 3 } else { 25 } {
                    fund_election(&spec, &keys, candidates);
                }
                let measure_election =
                    (first_election && height == 3) || (!first_election && height == 25);
                let measure_certificate = first_election && height == 10;
                if measure_election || measure_certificate {
                    let draft = skeleton(parent, height, stage, consensus_state().next_difficulty);
                    initialize(&draft);
                    let stage_xt = if stage == Stage::Pos {
                        let signers: Vec<_> = if measure_certificate {
                            keys.iter().collect()
                        } else {
                            vec![actor]
                        };
                        participation::commit_extrinsic(
                            0,
                            parent_commits(height, &committee(), &signers),
                        )
                    } else {
                        stage_extrinsic(stage)
                    };
                    if measure_certificate {
                        let result = record_method(
                            dir,
                            "certificate_64",
                            "BlockBuilder_apply_extrinsic",
                            &stage_xt.encode(),
                        );
                        assert_eq!(
                            ApplyExtrinsicResult::decode_all(&mut &result[..]).unwrap(),
                            Ok(Ok(()))
                        );
                        let raw =
                            record_method(dir, "reward_1024", "BlockBuilder_finalize_block", &[]);
                        parent = Header::decode_all(&mut &raw[..]).unwrap().hash();
                        #[cfg(feature = "staking-payee-v34")]
                        record_compounding_capacity(dir, &actor.account(), &keys, parent, height + 1);
                    } else {
                        apply(stage_xt).unwrap().unwrap();
                        let label = if first_election {
                            "founding"
                        } else {
                            "turnover"
                        };
                        let raw = record_method(
                            dir,
                            &format!("{label}_{candidates}"),
                            "BlockBuilder_finalize_block",
                            &[],
                        );
                        parent = Header::decode_all(&mut &raw[..]).unwrap().hash();
                        assert_eq!(committee().len(), 64);
                    }
                } else {
                    parent = build(
                        parent,
                        height,
                        stage,
                        actor,
                        (height == 2).then(|| bond.clone()),
                    )
                    .header
                    .hash();
                }
            }
        });
    }
}

#[test]
fn founding_and_rotation_weights_reserve_the_full_candidate_scan() {
    let (mut ext, _) = chain();
    ext.execute_with(|| {
        let spec = Genesis {
            seats: 64,
            ..config()
        };
        Params::<Runtime>::put(&spec);
        transactions::NativeTotals::<Runtime>::mutate(|h| {
            h.candidates = 64;
            h.nominators = 960;
        });
        let measured_allowance = |stage: Stage, ordinary_height, election_height| {
            System::set_block_number(ordinary_height);
            let ordinary = weights::stage(stage);
            System::set_block_number(election_height);
            weights::stage(stage).saturating_sub(ordinary)
        };
        let founding = measured_allowance(Stage::Pow([1; 32]), 2, 3);
        assert!(founding.ref_time() >= 600_000_000_000);
        assert!(founding.proof_size() >= 1_024 * 2_048);
        FirstElection::<Runtime>::put(3);
        staking::turnover(&spec, 10).unwrap();
        let rotation = measured_allowance(Stage::Pos, 24, 25);
        assert_eq!(rotation, founding);
        // The founding set's required inputs are the same for an election with
        // a different candidate/nominator split at the same total population.
        transactions::NativeTotals::<Runtime>::mutate(|h| {
            h.candidates = 1_024;
            h.nominators = 0;
        });
        let dense = measured_allowance(Stage::Pos, 24, 25);
        if cfg!(feature = "instant-exit-v29") {
            // The fallback inspects candidate self-bonds independently of nominations.
            assert!(dense.ref_time() > rotation.ref_time() && dense.proof_size() > rotation.proof_size());
        } else {
            assert_eq!(dense, rotation);
        }
    });
}

#[cfg(feature = "staking-payee-v34")]
fn record_compounding_capacity(dir: &std::path::Path, founder: &Account, keys: &[Signer], parent: H256, height: u32) {
    use crate::{reward_buy::RewardBuyCall, subnets::{Admission, Policy, Rules, Split, SubnetCall, GRAIN_UNIT}};
    let asset: subnets::AssetId = b"LOAD".to_vec().try_into().unwrap();
    subnets::dispatch(founder, &[99; 32], height, &SubnetCall::Register {
        id: asset.clone(), rules: Rules {
            policy: Policy::Dot, admission: Admission::Open,
            split: Split { miner: 10_000, reviewers: 0, owner: 0 }
        },
        fixed: true, lot_size: 1, max_burn: GRAIN_UNIT, bootstrap_miner: None,
    }).unwrap();
    let owners: Vec<_> = Bonds::<Runtime>::iter_keys().chain(Nominees::<Runtime>::iter_keys()).collect();
    assert_eq!(owners.len(), 1_024);
    for owner in &owners {
        staking::payee::set(owner, staking::payee::Destination::Staked).unwrap();
        reward_buy::dispatch(owner, height, &RewardBuyCall::Configure {
            asset: asset.clone(), bps: 1000, max_price: 1, max_spend: u64::MAX,
        }).unwrap();
    }
    let before = transactions::NativeTotals::<Runtime>::get();
    let draft = skeleton(parent, height, Stage::Pos, consensus_state().next_difficulty);
    initialize(&draft);
    let commits = parent_commits(height, &committee(), &keys.iter().collect::<Vec<_>>());
    apply(participation::commit_extrinsic(0, commits)).unwrap().unwrap();
    record_method(dir, "payee_reward_1024", "BlockBuilder_finalize_block", &[]);
    let after = transactions::NativeTotals::<Runtime>::get();
    let reserved = reward_buy::native_escrow();
    assert!(reserved > 0 && after.bonds > before.bonds && after.nominations > before.nominations);
    assert_eq!(before.free, after.free);
    assert_eq!(subsidy(height), after.bonds - before.bonds + after.nominations - before.nominations + reserved);
    assert_eq!(after, NativeHoldings::from_records().unwrap());
}
