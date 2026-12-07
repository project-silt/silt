use super::*;
use codec::DecodeAll;
use silt_consensus::{
    checkpoint::{self, Committee, Instance, Prepared},
    Proposal, Signer,
};
use sp_core::{storage::StateVersion, H256};
use sp_runtime::generic::Digest;

mod yuma_isolation;
mod sr25519_spending;
mod overdue_exit;
mod market_capacity;
mod stake_capacity;

pub(super) fn config() -> Genesis {
    Genesis {
        pow_blocks: 9,
        snapshot_height: 6,
        bootstrap_height: 3,
        mining_start_ms: 1_000,
        difficulty: 1,
        seats: 1,
        min_signers: 1,
        min_self_bond: 100,
        min_signing_stake: 100,
        maturity: 1,
        anchored_launch: true,
        sessions: true,
        economy: true,
        ..Default::default()
    }
}

fn chain() -> (sp_io::TestExternalities, H256) {
    let code = [1, 2, 3];
    let mut ext = sp_io::TestExternalities::new_with_code(
        &code,
        genesis_storage(&config(), code.to_vec()).unwrap(),
    );
    let root = ext.execute_with(|| H256::from_slice(&sp_io::storage::root(StateVersion::V1)));
    let empty =
        <BlakeTwo256 as sp_runtime::traits::Hash>::ordered_trie_root(Vec::new(), StateVersion::V1);
    let header = Header::new(0, empty, root, H256::zero(), Digest::default());
    (ext, header.hash())
}

fn call<I: Encode, O: Decode>(name: &str, input: &I) -> O {
    O::decode_all(&mut &api::dispatch(name, &input.encode()).unwrap()[..]).unwrap()
}

fn skeleton(parent: H256, number: u32, stage: Stage, difficulty: u32) -> Header {
    let logs = if matches!(stage, Stage::Pow(_)) {
        vec![DigestItem::PreRuntime(
            ENGINE,
            (1_000 + u64::from(number) * 3_000, difficulty).encode(),
        )]
    } else {
        #[cfg(feature = "aligned-slots-v33")]
        if transactions::StakingSlot::<Runtime>::exists() {
            vec![DigestItem::PreRuntime(slots::ENGINE, u64::from(number).encode())]
        } else {
            vec![]
        }
        #[cfg(not(feature = "aligned-slots-v33"))]
        vec![]
    };
    Header::new(number, H256::zero(), H256::zero(), parent, Digest { logs })
}

// Generate real parent commits using the same phase and journal as election validators.
fn parent_commits(height: u32, electorate: &[(Account, u64)], signers: &[&Signer]) -> CommitVotes {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let directory = std::env::temp_dir().join(format!(
        "silt-reward-votes-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&directory).unwrap();
    let spec = Params::<Runtime>::get();
    let term = terminal_height(&spec).unwrap();
    let ancestor = System::block_hash(height - 2).0;
    let genesis = System::block_hash(0).0;
    let instance = Instance {
        genesis,
        anchor: if height == term + 1 {
            let offset =
                FirstElection::<Runtime>::get().unwrap() - BootstrapHeight::<Runtime>::get();
            System::block_hash(spec.snapshot_height + offset).0
        } else {
            ancestor
        },
        height: u64::from(height - 1),
    };
    let value = Proposal {
        genesis,
        parent: ancestor,
        hash: System::parent_hash().0,
        height: instance.height,
    };
    let committee = Committee {
        equal_votes: participation::parent_equal_votes(height, &spec).unwrap(),
        members: electorate,
        min_signers: spec.min_signers,
        min_stake: spec.min_signing_stake,
    };
    let votes = signers
        .iter()
        .map(|s| {
            s.prepare(
                &directory,
                &instance,
                0,
                &value,
                &checkpoint::NewView { promises: vec![] },
                &committee,
            )
            .unwrap()
        })
        .collect();
    let prepared = Prepared {
        view: 0,
        value,
        votes,
    };
    let mut commits: Vec<_> = signers
        .iter()
        .map(|s| {
            s.commit_checkpoint(&directory, &instance, &prepared, &committee)
                .unwrap()
        })
        .collect();
    std::fs::remove_dir_all(directory).unwrap();
    commits.sort_by_key(|vote| silt_consensus::account_id(&vote.public_key));
    commits
        .into_iter()
        .map(|v| participation::CommitVote::try_from(v).unwrap())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

fn build(
    parent: H256,
    height: u32,
    stage: Stage,
    signer: &Signer,
    transactions: impl IntoIterator<Item = SignedTx>,
) -> Block {
    let draft = skeleton(parent, height, stage, consensus_state().next_difficulty);
    let _: ExtrinsicInclusionMode = call("Core_initialize_block", &draft);
    let mut data = InherentData::new();
    data.put_data(STAGE_INHERENT, &stage).unwrap();
    if stage == Stage::Pos {
        data.put_data(
            PARENT_COMMITS_INHERENT,
            &(
                0u64,
                parent_commits(
                    height,
                    &[(signer.account(), Params::<Runtime>::get().min_signing_stake)],
                    &[signer],
                ),
            ),
        )
        .unwrap();
    }
    let mut xts: Vec<Extrinsic> = call("BlockBuilder_inherent_extrinsics", &data);
    xts.extend(transactions.into_iter().map(transaction_extrinsic));
    for xt in &xts {
        assert_eq!(
            call::<_, ApplyExtrinsicResult>("BlockBuilder_apply_extrinsic", xt),
            Ok(Ok(()))
        );
    }
    Block {
        header: call("BlockBuilder_finalize_block", &()),
        extrinsics: xts,
    }
}

#[test]
fn sdk_block_builder_core_replay_and_pq_pool_agree_through_handoff() {
    let (mut author, genesis) = chain();
    let (mut follower, same_genesis) = chain();
    assert_eq!(genesis, same_genesis);
    let signer = Signer::from_seed(&[19; 32]);
    let action = Action::Bond { amount: 100 };
    let auth = signer.sign_action(&genesis.0, &(0u64, &action).encode());
    let tx = SignedTx {
        nonce: 0,
        action,
        auth,
    };
    let mut parent = genesis;
    for height in 1..=11 {
        let stage = if height <= 9 {
            Stage::Pow(signer.account())
        } else {
            Stage::Pos
        };
        let block = author.execute_with(|| {
            assert!(subnets::parallel_work_enabled());
            let version: sp_version::RuntimeVersion = call("Core_version", &());
            assert_eq!(version, Version::get());
            if height == 2 {
                let args = (
                    TransactionSource::External,
                    transaction_extrinsic(tx.clone()),
                    parent,
                );
                let result: TransactionValidity =
                    call("TaggedTransactionQueue_validate_transaction", &args);
                assert!(result.is_ok(), "{result:?}");
                assert_eq!(NextNonce::<Runtime>::get(signer.account()), 0);
            }
            build(
                parent,
                height,
                stage,
                &signer,
                (height == 2).then(|| tx.clone()),
            )
        });
        follower.execute_with(|| {
            let mut data = InherentData::new();
            data.put_data(STAGE_INHERENT, &stage).unwrap();
            let valid: CheckInherentsResult = call("BlockBuilder_check_inherents", &(&block, data));
            assert!(valid.ok());
            let _: () = call("Core_execute_block", &block);
            assert_eq!(System::block_number(), height);
            assert_eq!(PowIssued::<Runtime>::get(), issued_through(height.min(9)));
            assert_eq!(
                PosIssued::<Runtime>::get(),
                issued_through(height) - issued_through(height.min(9))
            );
            assert_eq!(FirstElection::<Runtime>::get(), (height >= 3).then_some(3));
        });
        parent = block.header.hash();
    }
}

#[test]
fn invalid_stage_and_transaction_leave_the_builder_usable() {
    let (mut ext, genesis) = chain();
    ext.execute_with(|| {
        let miner = [2; 32];
        let pow = Stage::Pow(miner);
        initialize(&skeleton(genesis, 1, pow, 1));
        assert!(apply(stage_extrinsic(Stage::Pos)).is_err());
        assert!(!transactions::Current::<Runtime>::exists());
        assert!(apply(stage_extrinsic(pow)).is_ok());
        assert!(apply(stage_extrinsic(pow)).is_err());
        let action = Action::Transfer {
            to: [3; 32],
            amount: 1,
        };
        let signer = Signer::from_seed(&[4; 32]);
        let wrong = signer.sign_action(&[0xff; 32], &(0u64, &action).encode());
        let xt = transaction_extrinsic(SignedTx {
            nonce: 0,
            action,
            auth: wrong,
        });
        assert!(matches!(
            validate(xt.clone(), genesis),
            Err(
                sp_runtime::transaction_validity::TransactionValidityError::Invalid(
                    InvalidTransaction::BadProof
                )
            )
        ));
        assert!(apply(xt).is_err());
        assert_eq!(System::extrinsic_index(), Some(1));
        let completed = finalize();
        assert_eq!(*completed.number(), 1);
        assert_eq!(PowIssued::<Runtime>::get(), INITIAL_SUBSIDY);
        assert!(!transactions::Current::<Runtime>::exists());
    });
}

#[test]
fn tracked_custody_matches_all_native_records_across_fees_burn_escrow_and_unbonding() {
    use subnets::{Admission, AssetId, Policy, Rules, Split, SubnetCall, GRAIN_UNIT};
    let (mut ext, genesis) = chain();
    let signer = Signer::from_seed(&[18; 32]);
    let owner = signer.account();
    let id: AssetId = b"AUDIT".to_vec().try_into().unwrap();
    let mut parent = genesis;
    ext.execute_with(|| {
        for height in 1..=14 {
            let stage = if height <= 9 {
                Stage::Pow(owner)
            } else {
                Stage::Pos
            };
            let paid = |call| Action::Paid {
                fee: FeePayment::Native,
                call,
            };
            let actions = match height {
                2 => vec![Action::Bond {
                    amount: 100_000_000,
                }],
                4 => vec![Action::Nominate {
                    amount: 40_000_000,
                    targets: vec![owner],
                }],
                11 => vec![
                    paid(EconomicCall::Subnet(SubnetCall::Register {
                        id: id.clone(),
                        lot_size: 1,
                        fixed: true,
                        bootstrap_miner: None,
                        max_burn: GRAIN_UNIT,
                        rules: Rules {
                            policy: Policy::Dot,
                            admission: Admission::Open,
                            split: Split {
                                miner: 10000,
                                reviewers: 0,
                                owner: 0,
                            },
                        },
                    })),
                    paid(EconomicCall::Market(market::MarketCall::Place {
                        asset: id.clone(),
                        side: market::Side::Buy,
                        quantity: 10,
                        price: 300,
                    })),
                    paid(EconomicCall::Grant {
                        worker: [6; 32],
                        nonce: 0,
                        expires: 25,
                        call_hash: [1; 32],
                    }),
                ],
                12 => vec![
                    paid(EconomicCall::Stake(staking::StakeCall::UnbondSelf {
                        amount: 99_999_999,
                    })),
                    paid(EconomicCall::Stake(staking::StakeCall::UnbondSelf {
                        amount: 5_000_000,
                    })),
                    paid(EconomicCall::Stake(staking::StakeCall::UnbondNomination {
                        amount: 7_000_000,
                    })),
                ],
                13 => vec![
                    paid(EconomicCall::Market(market::MarketCall::Cancel {
                        asset: id.clone(),
                        id: 1,
                    })),
                    paid(EconomicCall::Revoke {
                        worker: [6; 32],
                        nonce: 0,
                    }),
                ],
                _ => vec![],
            };
            let nonce = NextNonce::<Runtime>::get(owner);
            let txs = actions.into_iter().enumerate().map(|(idx, action)| {
                let nonce = nonce + idx as u64;
                let auth = signer.sign_action(&genesis.0, &(nonce, &action).encode());
                SignedTx {
                    nonce,
                    action,
                    auth,
                }
            });
            parent = build(parent, height, stage, &signer, txs).header.hash();
            let totals = transactions::NativeTotals::<Runtime>::get();
            assert_eq!(
                totals,
                NativeHoldings::from_records().unwrap(),
                "height {height}"
            );
            let burned = NativeBurned::<Runtime>::get();
            let locked = market::native_escrow()
                + economy::sponsor_escrow()
                + staking::unbonding_total()
                + services::native_escrow();
            assert_eq!(
                totals.sum() + u128::from(locked + burned),
                u128::from(issued_through(height))
            );
            if height == 11 {
                assert_eq!(burned, GRAIN_UNIT);
                assert_eq!(market::native_escrow(), 3000);
                assert_eq!(economy::sponsor_escrow(), BASE_FEE);
                assert!(economy::receipts().iter().all(|r| r.error.is_none()));
            }
            if height == 12 {
                let receipts = economy::receipts();
                let events = System::events()
                    .into_iter()
                    .filter_map(|record| match record.event {
                        RuntimeEvent::SiltTransactions(
                            transactions::Event::TransactionSettled { receipt },
                        ) => Some(receipt),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(events, receipts);
                assert_eq!(receipts[0].fee, BASE_FEE);
                assert!(receipts[0].error.is_some());
                assert_eq!(totals.bonds, 95_000_000);
                assert_eq!(totals.nominations, 33_000_000);
                assert_eq!(staking::unbonding_total(), if cfg!(feature = "instant-exit-v29") { 0 } else { 12_000_000 });
            }
            if height == 13 {
                assert!(economy::receipts().iter().all(|r| r.error.is_none()));
                assert_eq!(market::native_escrow() + economy::sponsor_escrow(), 0);
            }
        }
    });
}

#[test]
fn runtime_checks_retarget_and_keeps_mining_until_bonds_are_ready() {
    let (mut ext, genesis) = chain();
    ext.execute_with(|| {
        let stage = Stage::Pow([7; 32]);
        let mut parent = genesis;
        for height in 1..=35 {
            let diff = consensus_state().next_difficulty;
            let draft = Header::new(
                height,
                H256::zero(),
                H256::zero(),
                parent,
                Digest {
                    logs: vec![DigestItem::PreRuntime(
                        ENGINE,
                        (1000 + u64::from(height), diff).encode(),
                    )],
                },
            );
            initialize(&draft);
            assert!(apply(stage_extrinsic(Stage::Pos)).is_err());
            apply(stage_extrinsic(stage)).unwrap().unwrap();
            parent = finalize().hash();
            let expected = if height < 18 {
                1
            } else if height < 34 {
                4
            } else {
                16
            };
            assert_eq!(consensus_state().next_difficulty, expected);
            assert_eq!(consensus_state().terminal_height, None);
        }
        initialize(&skeleton(parent, 36, stage, 17));
        assert!(apply(stage_extrinsic(stage)).is_err());
        assert!(!transactions::Current::<Runtime>::exists());
    });
}

#[test]
fn raw_sdk_spec_and_genesis_builder_create_the_same_storage_root() {
    let (mut raw, _) = chain();
    let mut sdk = sp_io::TestExternalities::new_empty();
    let state_root = || sp_io::storage::root(StateVersion::V1);
    let result = sdk.execute_with(|| {
        let wrong: sp_genesis_builder::Result = call("GenesisBuilder_build_state", &b"{}".to_vec());
        assert!(wrong.is_err());
        let result: sp_genesis_builder::Result = call(
            "GenesisBuilder_build_state",
            &serde_json::to_vec(&config()).unwrap(),
        );
        result.unwrap();
        sp_io::storage::set(sp_core::storage::well_known_keys::CODE, &[1, 2, 3]);
        state_root()
    });
    assert_eq!(result, raw.execute_with(state_root));
}

#[cfg(feature = "launch-quorum-v28")]
#[test]
fn founding_count_is_validated_and_omission_preserves_the_original_threshold() {
    let spec = Genesis { seats: 4, min_signers: 3, ..config() };
    for (count, expected) in [
        (None, Ok(3)), (Some(3), Ok(3)), (Some(4), Ok(4)),
        (Some(0), Err(())), (Some(2), Err(())), (Some(5), Err(())),
    ] {
        sp_io::TestExternalities::new_empty().execute_with(|| {
            let mut parameters = serde_json::to_value(&spec).unwrap();
            if let Some(count) = count {
                parameters["min_launch_validators"] = serde_json::json!(count);
            }
            let result: sp_genesis_builder::Result =
                call("GenesisBuilder_build_state", &serde_json::to_vec(&parameters).unwrap());
            assert_eq!(result.map(|()| launch_minimum(&spec)).map_err(|_| ()), expected);
            assert_eq!(transactions::MinLaunchValidators::<Runtime>::get(), count.filter(|_| expected.is_ok()));
        });
    }
}

#[cfg(not(feature = "launch-quorum-v28"))]
#[test]
fn earlier_runtime_rejects_a_spec_requiring_the_founding_quorum() {
    sp_io::TestExternalities::new_empty().execute_with(|| {
        let mut parameters = serde_json::to_value(Genesis {
            seats: 4,
            min_signers: 3,
            ..config()
        }).unwrap();
        parameters["min_launch_validators"] = serde_json::json!(4);
        let result: sp_genesis_builder::Result =
            call("GenesisBuilder_build_state", &serde_json::to_vec(&parameters).unwrap());
        assert!(result.unwrap_err().contains("min_launch_validators"));
        assert!(!transactions::Enabled::<Runtime>::exists());
    });
}

#[cfg(feature = "launch-quorum-v28")]
#[test]
fn fourth_funded_electee_starts_the_full_overlap_after_the_nominal_mining_cutoff() {
    let spec = Genesis { seats: 4, min_signers: 3, min_signing_stake: 300, ..config() };
    let mut parameters = serde_json::to_value(&spec).unwrap();
    parameters["min_launch_validators"] = serde_json::json!(4);
    let signers: Vec<_> = (1..=4).map(|i| Signer::from_seed(&[i; 32])).collect();
    sp_io::TestExternalities::new_empty().execute_with(|| {
        let result: sp_genesis_builder::Result =
            call("GenesisBuilder_build_state", &serde_json::to_vec(&parameters).unwrap());
        result.unwrap();
        let genesis = H256::repeat_byte(31);
        let mut parent = genesis;
        for height in 1..=11 {
            let miner = &signers[(height as usize - 1) % 4];
            let bonds: &[Signer] = match height {
                5 => &signers[..3],
                11 => &signers[3..],
                _ => &[],
            };
            let txs = bonds.iter().map(|signer| {
                let action = Action::Bond { amount: 100 };
                let auth = signer.sign_action(&genesis.0, &(0u64, &action).encode());
                SignedTx { nonce: 0, action, auth }
            });
            parent = build(parent, height, Stage::Pow(miner.account()), miner, txs).header.hash();
            let status = consensus_state();
            assert_eq!(status.min_signers, 3);
            if height < 11 {
                assert_eq!(status.first_election, None);
                assert_eq!(status.terminal_height, None);
                if height >= 5 {
                    assert_eq!(projected_election().unwrap(), (3, 300));
                }
            } else {
                assert_eq!(status.committee.len(), 4);
                assert_eq!(status.first_election, Some(11));
                assert_eq!(status.terminal_height, Some(11 + spec.pow_blocks - spec.bootstrap_height));
            }
        }
    });
}

#[test]
fn only_successful_mining_stake_changes_trigger_an_election_retry() {
    let (mut ext, genesis) = chain();
    ext.execute_with(|| {
        let signer = Signer::from_seed(&[6; 32]);
        let stage = Stage::Pow(signer.account());
        let parent = build(genesis, 1, stage, &signer, None).header.hash();
        initialize(&skeleton(parent, 2, stage, 1));
        apply(stage_extrinsic(stage)).unwrap().unwrap();
        for (nonce, action, changed) in [
            (0u64, Action::Bond { amount: u64::MAX }, false),
            (
                1,
                Action::Transfer {
                    to: [8; 32],
                    amount: 5,
                },
                false,
            ),
            (2, Action::Bond { amount: 1000 }, true),
        ] {
            let auth = signer.sign_action(&genesis.0, &(nonce, &action).encode());
            apply(transaction_extrinsic(SignedTx {
                nonce,
                action,
                auth,
            }))
            .unwrap()
            .unwrap();
            assert_eq!(
                transactions::Current::<Runtime>::get()
                    .unwrap()
                    .changed_stake,
                changed
            );
        }
        let receipts = economy::receipts();
        assert!(receipts[0].error.is_some());
        assert!(receipts[1..].iter().all(|r| r.error.is_none()));
        assert_eq!(Bonds::<Runtime>::get(signer.account()), 1000);
        finalize();
    });
}

#[test]
fn standard_weight_exhaustion_is_atomic_and_preserves_a_lighter_payer() {
    use sp_runtime::transaction_validity::TransactionValidityError;
    let (mut ext, genesis) = chain();
    let key = Signer::from_seed(&[9; 32]);
    let owner = key.account();
    ext.execute_with(|| {
        let mut parent = genesis;
        for h in 1..=10 {
            let stage = if h <= 9 {
                Stage::Pow(owner)
            } else {
                Stage::Pos
            };
            let tx = (h == 2).then(|| {
                let action = Action::Bond { amount: 1000 };
                SignedTx {
                    nonce: 0,
                    auth: key.sign_action(&genesis.0, &(0u64, &action).encode()),
                    action,
                }
            });
            parent = build(parent, h, stage, &key, tx).header.hash();
        }
        initialize(&skeleton(parent, 11, Stage::Pos, 1));
        let commits = parent_commits(11, &committee(), &[&key]);
        apply(participation::commit_extrinsic(0, commits))
            .unwrap()
            .unwrap();
        let asset: subnets::AssetId = b"UNLISTED".to_vec().try_into().unwrap();
        let expensive = EconomicCall::Market(market::MarketCall::PathPay {
            sell: asset.clone(),
            buy: asset,
            recipient: [3; 32],
            max_input: 1,
            min_output: 1,
            valid_until: 12,
        });
        let make = |nonce: u64, call| {
            let action = Action::Paid {
                fee: FeePayment::Native,
                call,
            };
            transaction_extrinsic(SignedTx {
                nonce,
                auth: key.sign_action(&genesis.0, &(nonce, &action).encode()),
                action,
            })
        };
        let mut nonce = 1;
        loop {
            let before = System::block_weight();
            let result = apply(make(nonce, expensive.clone()));
            if result.is_err() {
                assert_eq!(
                    result,
                    Err(TransactionValidityError::Invalid(
                        InvalidTransaction::ExhaustsResources
                    ))
                );
                assert_eq!(System::block_weight(), before);
                assert_eq!(NextNonce::<Runtime>::get(owner), nonce);
                break;
            }
            assert!(System::block_weight().total().ref_time() > before.total().ref_time());
            nonce += 1;
            assert!(nonce < MAX_BLOCK_TRANSACTIONS as u64);
        }
        let native_fee = Free::<Runtime>::get(owner);
        assert!(apply(make(
            nonce,
            EconomicCall::Transfer {
                to: [3; 32],
                amount: 1
            }
        ))
        .unwrap()
        .is_ok());
        assert_eq!(Free::<Runtime>::get(owner), native_fee - BASE_FEE - 1);
        finalize();
    });
}

#[test]
fn first_reward_purchase_enqueues_fit_the_pos_weight_reservation() {
    let (mut ext, _) = chain();
    ext.execute_with(|| {
        transactions::RewardAccounts::<Runtime>::put(0);
        let base = weights::stage(Stage::Pos);
        transactions::RewardAccounts::<Runtime>::put(1_024);
        let full = weights::stage(Stage::Pos);
        // The worst of 24 Wasm runs for 1,024 first enqueues exceeded 189 ms.
        // Keep margin for variance when updating the per-account reservation.
        assert!(full.ref_time() - base.ref_time() >= 300_000_000_000);
        assert!(full.proof_size() > base.proof_size());
        let mut spec = Params::<Runtime>::get();
        spec.seats = 16;
        Params::<Runtime>::put(spec);
        let dense = weights::stage(Stage::Pos);
        assert!(dense.ref_time() - base.ref_time() >= 650_000_000_000);
    });
}

#[test]
fn parent_commit_quorum_filters_split_backing_and_preserves_reward_grains() {
    let (mut ext, _) = chain();
    ext.execute_with(|| {
        let signers: Vec<_> = (1u8..=4).map(|i| Signer::from_seed(&[i; 32])).collect();
        let keys: Vec<_> = signers.iter().map(Signer::account).collect();
        let mixed = [95; 32];
        let absent = [96; 32];
        let spec = Genesis {
            min_signers: 3,
            seats: 4,
            ..config()
        };
        Params::<Runtime>::put(&spec);
        FirstElection::<Runtime>::put(3);
        install_election(BTreeMap::from([
            (keys[0], BTreeMap::from([(keys[0], 50), (mixed, 50)])),
            (keys[1], BTreeMap::from([(keys[1], 100)])),
            (keys[2], BTreeMap::from([(keys[2], 100)])),
            (
                keys[3],
                BTreeMap::from([(keys[3], 40), (mixed, 40), (absent, 20)]),
            ),
        ]));
        let accounting_before = Elected::<Runtime>::get();
        System::set_block_number(10);
        initialize(&skeleton(H256::repeat_byte(72), 11, Stage::Pos, 1));
        let commits = parent_commits(11, &committee(), &[&signers[0], &signers[1], &signers[2]]);
        let verify = |votes| participation::verify(11, 0, votes, &spec);
        let mut short = commits.clone();
        short.pop();
        assert!(verify(short).is_err());
        let mut duplicate = commits.clone();
        duplicate[0] = duplicate[1].clone();
        assert!(verify(duplicate).is_err());
        let mut reversed = commits.clone();
        reversed.as_mut().swap(0, 1);
        assert!(verify(reversed).is_err());
        // Give the missing signer exactly one third of the backing. The same
        // three commits meet the equal-seat rule and fail the older weighted rule.
        let mut no_supermajority = accounting_before.clone();
        no_supermajority
            .get_mut(&keys[3])
            .unwrap()
            .insert(keys[3], 90);
        Elected::<Runtime>::put(no_supermajority);
        assert_eq!(verify(commits.clone()).is_ok(), cfg!(feature = "equal-votes-v30"));
        Elected::<Runtime>::put(&accounting_before);
        assert!(participation::verify(11, 1, commits.clone(), &spec).is_err());
        assert!(participation::verify(12, 0, commits.clone(), &spec).is_err());
        assert!(apply(stage_extrinsic(Stage::Pos)).is_err());
        let signed = verify(commits).unwrap();
        for (pool, credits) in [(400, vec![67, 133, 133, 0, 67, 0]), (1, vec![])] {
            let owners = [keys[0], keys[1], keys[2], keys[3], mixed, absent];
            let before = owners.map(Free::<Runtime>::get);
            let burned = NativeBurned::<Runtime>::get();
            participation::pay(11, pool, signed.clone()).unwrap();
            let actual = owners.map(|who| call::<_, u64>("SiltApi_staking_reward", &who));
            for i in 0..owners.len() {
                assert_eq!(actual[i], Free::<Runtime>::get(owners[i]) - before[i]);
            }
            assert_eq!(NativeBurned::<Runtime>::get(), burned);
            assert_eq!(actual.iter().sum::<u64>(), pool);
            if !credits.is_empty() {
                assert_eq!(&actual[..], &credits);
            } else {
                // Equal largest remainders go to the lower owner account.
                assert_eq!(participation::credit(&keys[1].min(keys[2])), 1);
            }
            assert_eq!(Elected::<Runtime>::get(), accounting_before);
        }
    });
}

#[test]
fn every_grain_goes_to_active_backing_including_split_nominations() {
    let (mut ext, _) = chain();
    ext.execute_with(|| {
        let validators = [[1; 32], [2; 32], [3; 32], [4; 32]];
        let mixed = [5; 32];
        let owners = [
            validators[0],
            validators[1],
            validators[2],
            validators[3],
            mixed,
        ];
        // Each validator has seven grains. The fifth owner's five grains are
        // divided 3:2 between the first and last. Every three-key proof is a quorum.
        install_election(BTreeMap::from([
            (
                validators[0],
                BTreeMap::from([(validators[0], 4), (mixed, 3)]),
            ),
            (validators[1], BTreeMap::from([(validators[1], 7)])),
            (validators[2], BTreeMap::from([(validators[2], 7)])),
            (
                validators[3],
                BTreeMap::from([(validators[3], 5), (mixed, 2)]),
            ),
        ]));
        System::set_block_number(11);
        let pay = |budget, missing: Option<usize>| {
            let signers = validators
                .iter()
                .enumerate()
                .filter_map(|(i, key)| (Some(i) != missing).then_some(*key))
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            let before = owners.map(Free::<Runtime>::get);
            let burned = NativeBurned::<Runtime>::get();
            participation::pay(11, budget, signers).unwrap();
            let credits = owners.map(|owner| participation::credit(&owner));
            for (i, owner) in owners.iter().enumerate() {
                assert_eq!(credits[i], Free::<Runtime>::get(owner) - before[i]);
            }
            assert_eq!(credits.iter().sum::<u64>(), budget);
            assert_eq!(NativeBurned::<Runtime>::get(), burned);
            credits
        };
        for budget in (0..=29).chain([INITIAL_SUBSIDY + BASE_FEE, 21_000_000 * subnets::GRAIN_UNIT])
        {
            for missing in [None, Some(0), Some(1), Some(2), Some(3)] {
                let actual = pay(budget, missing);
                let mut stake = [4u64, 7, 7, 5, 5];
                if let Some(i) = missing {
                    stake[i] = 0;
                    stake[4] -= [3, 0, 0, 2][i];
                }
                let total: u128 = stake.iter().map(|s| u128::from(*s)).sum();
                let mut rounding = Vec::new();
                for (i, grains) in stake.into_iter().enumerate() {
                    let exact = u128::from(grains) * u128::from(budget);
                    let floor = (exact / total) as u64;
                    assert!(actual[i] == floor || actual[i] == floor + 1);
                    if grains == 0 {
                        assert_eq!(actual[i], 0);
                    }
                    rounding.push((exact % total, owners[i], actual[i] > floor));
                }
                // Those winning the extra grain precede every nonwinner in
                // remainder order, with the account ID breaking equal remainders.
                rounding.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                assert!(rounding.windows(2).all(|w| w[0].2 || !w[1].2));
            }
        }
    });
}

#[test]
fn child_uses_old_keys_and_backing_for_the_rotation_checkpoint() {
    let (mut ext, genesis) = chain();
    let stash = Signer::from_seed(&[6; 32]);
    let replacement = Signer::from_seed(&[9; 32]);
    let nominator = Signer::from_seed(&[10; 32]);
    let mut parent = genesis;
    ext.execute_with(|| {
        for height in 1..=27 {
            let owner = stash.account();
            let nominee = nominator.account();
            let stage = if height <= 9 {
                Stage::Pow(if height == 3 { nominee } else { owner })
            } else {
                Stage::Pos
            };
            let outgoing = if height <= 26 { &stash } else { &replacement };
            let tx = match height {
                2 => Some((
                    &stash,
                    Action::Bond {
                        amount: 100_000_000,
                    },
                )),
                11 => Some((
                    &nominator,
                    Action::Nominate {
                        amount: 50_000_000,
                        targets: vec![owner],
                    },
                )),
                12 => {
                    let nonce = NextNonce::<Runtime>::get(owner);
                    let proof = replacement.sign_action(
                        &genesis.0,
                        &staking::rotation_payload(&owner, &replacement.account(), nonce),
                    );
                    Some((
                        &stash,
                        Action::Paid {
                            fee: FeePayment::Native,
                            call: EconomicCall::Stake(staking::StakeCall::Rotate {
                                key: replacement.account(),
                                proof,
                            }),
                        },
                    ))
                }
                _ => None,
            }
            .map(|(signer, action)| {
                let nonce = NextNonce::<Runtime>::get(signer.account());
                SignedTx {
                    nonce,
                    auth: signer.sign_action(&genesis.0, &(nonce, &action).encode()),
                    action,
                }
            });
            let before = [owner, nominee].map(Free::<Runtime>::get);
            parent = build(parent, height, stage, outgoing, tx).header.hash();
            if height == 25 {
                assert_eq!(committee(), vec![(replacement.account(), 150_000_000)]);
            }
            let credits = [owner, nominee].map(|id| call::<_, u64>("SiltApi_staking_reward", &id));
            if height <= 9 {
                assert_eq!(credits, [0, 0]);
            }
            if (24..=27).contains(&height) {
                let expected = if height == 27 {
                    [166_666_667, 83_333_333]
                } else {
                    [250_000_000, 0]
                };
                assert_eq!(credits, expected);
                assert_eq!(Free::<Runtime>::get(owner) - before[0], expected[0]);
                assert_eq!(Free::<Runtime>::get(nominee) - before[1], expected[1]);
                assert_eq!(participation::credit(&replacement.account()), 0);
            }
        }
    });
}

#[test]
fn proof_decoding_caps_signatures_and_committee_size() {
    let max = Vote {
        public_key: vec![1; 1952],
        signature: vec![2; 3309],
    };
    let wire = vec![max.clone(); 64].encode();
    let decoded = CommitVotes::decode_all(&mut &wire[..]).unwrap();
    assert_eq!(decoded.len(), 64);
    assert_eq!(decoded.encode(), wire);
    let mut oversized = max.clone();
    oversized.public_key.push(0);
    assert!(CommitVotes::decode_all(&mut &vec![oversized].encode()[..]).is_err());
    let mut oversized = max.clone();
    oversized.signature.push(0);
    assert!(CommitVotes::decode_all(&mut &vec![oversized].encode()[..]).is_err());
    assert!(CommitVotes::decode_all(&mut &vec![max; 65].encode()[..]).is_err());
}

#[cfg(feature = "instant-exit-v29")]
#[test]
fn pow_exits_return_principal_charge_the_miner_fee_and_preserve_both_founding_snapshots() {
    let (mut ext, genesis) = chain();
    let signer = Signer::from_seed(&[29;32]);
    let owner = signer.account();
    ext.execute_with(|| {
        let unbond = |amount| Action::Paid{ fee: FeePayment::Native, call: EconomicCall::Stake(staking::StakeCall::UnbondSelf{amount}) };
        let unstake = |amount| Action::Paid{ fee: FeePayment::Native, call: EconomicCall::Stake(staking::StakeCall::UnbondNomination{amount}) };
        let mut parent = genesis;
        let mut handoff = None;
        for h in 1..=10 {
            assert!(call::<_,bool>("SiltStakeExitApi_active",&()));
            let actions = match h {
                2 => vec![Action::Bond {amount:80_000_000},unbond(80_000_000),
                    Action::Bond {amount:80_000_000},Action::Nominate{amount:50_000_000,targets:vec![owner]},unstake(50_000_000)],
                4 => vec![Action::Bond {amount:10_000_000},unbond(10_000_000),unbond(1),
                    Action::Nominate{amount:20_000_000,targets:vec![owner]},unstake(20_000_000)],
                7 => vec![unbond(1)],
                _ => vec![],
            };
            let nonce = NextNonce::<Runtime>::get(owner);
            let signed = |nonce:u64, action:Action| SignedTx { nonce, auth:signer.sign_action(&genesis.0,&(nonce,&action).encode()),action };
            if h == 5 {
                for action in [
                    Action::Paid{fee:FeePayment::Native,call:EconomicCall::Transfer{to:[14;32],amount:1}},
                    Action::Paid{fee:FeePayment::Grant{sponsor:owner},call:EconomicCall::Stake(staking::StakeCall::UnbondSelf{amount:1})},
                    Action::Paid{fee:FeePayment::Native,call:EconomicCall::Stake(staking::StakeCall::Withdraw)},
                ] {
                    assert!(apply_tx(&genesis.0,&config(),h,&signed(nonce,action)).is_err());
                    assert_eq!(NextNonce::<Runtime>::get(owner),nonce);
                }
            }
            let fees = actions.len() as u64 * BASE_FEE;
            let txs = actions.into_iter().enumerate().map(|(idx,action)| signed(nonce+idx as u64,action));
            parent = build(parent,h,if h<=9 {Stage::Pow(owner)} else {Stage::Pos},&signer,txs).header.hash();
            if h<=9 {
                assert_eq!(Immature::<Runtime>::get(h+1),Some((owner,subsidy(h)+fees)));
                assert_eq!(PowIssued::<Runtime>::get(),issued_through(h));
            }
            if [2,4,7].contains(&h) {
                let errors: Vec<_>=economy::receipts().iter().filter_map(|r| r.error.as_ref().map(|err|err.to_vec())).collect();
                assert_eq!(errors.len(),usize::from(h!=2));
                if h!=2 {assert!(errors[0].starts_with(b"this self bond is committed"));}
                assert_eq!(Bonds::<Runtime>::get(owner),80_000_000);
                assert!(!Nominees::<Runtime>::contains_key(owner));
                assert_eq!(staking::unbonding_total(),0);
            }
            if h==3 {handoff=Some(Elected::<Runtime>::get());}
            if h>=3 {assert_eq!(Elected::<Runtime>::get(),*handoff.as_ref().unwrap());}
        }
        assert_eq!(PosIssued::<Runtime>::get(),subsidy(10));
        assert!(!staking::instant::mining());
        assert!(call::<_,bool>("SiltStakeExitApi_active",&()));
    });
}

#[cfg(feature = "equal-votes-v30")]
#[test]
fn equal_votes_activate_at_the_electorate_and_do_not_reinterpret_previous_certificates() {
    let spec = Genesis { seats: 4, min_signers: 3, min_signing_stake: 300, ..config() };
    assert!(configuration(&spec).is_ok());
    let invalid_floor = Genesis { min_signing_stake: 301, ..spec.clone() };
    let unanimity = Genesis { min_signers: 4, ..spec.clone() };
    assert!(configuration(&invalid_floor).is_err());
    assert!(configuration(&unanimity).is_err());
    sp_io::TestExternalities::new_empty().execute_with(|| {
        // An incompatible historical config is still executable after a code upgrade.
        participation::activate_equal_votes(&invalid_floor, 50);
        assert!(!participation::equal_at(51));
        // A compatible chain starts using seats for the ballot whose electorate is 51.
        participation::activate_equal_votes(&spec, 51);
        participation::activate_equal_votes(&spec, 99);
        assert!(!participation::equal_at(50));
        assert!(participation::equal_at(51));
        FirstElection::<Runtime>::put(3);
        BootstrapHeight::<Runtime>::put(3);
        assert!(!participation::parent_equal_votes(52, &spec).unwrap());
        assert!(participation::parent_equal_votes(53, &spec).unwrap());
    });
    sp_io::TestExternalities::new_empty().execute_with(|| {
        FirstElection::<Runtime>::put(3);
        BootstrapHeight::<Runtime>::put(3);
        AnchoredLaunch::<Runtime>::put(true);
        participation::activate_equal_votes(&spec, 7); // after the block-six snapshot
        assert!(!participation::parent_equal_votes(10, &spec).unwrap()); // terminal 9
        assert!(!participation::parent_equal_votes(11, &spec).unwrap()); // first PoS 10
        assert!(participation::parent_equal_votes(12, &spec).unwrap());
    });
}


#[cfg(feature = "aligned-slots-v33")]
#[test]
fn shared_slots_enforce_handoff_and_keep_an_upgraded_legacy_chain_unslotted() {
    let (mut state, _) = chain();
    state.execute_with(|| {
        let stamped = |slot: u64| vec![DigestItem::PreRuntime(slots::ENGINE, slot.encode())];
        assert!(matches!(transactions::StakingSlot::<Runtime>::get(), Some(slots::Phase::WaitingForHandoff)));
        assert!(validate_staking_digest(9, &stamped(10)).is_err());
        transactions::MiningTimestamps::<Runtime>::insert(9, 28_000);
        assert!(validate_staking_digest(9, &[]).is_err());
        assert!(validate_staking_digest(9, &stamped(9)).is_err());
        assert_eq!(validate_staking_digest(9, &stamped(10)), Ok(Some(10)));
        transactions::StakingSlot::<Runtime>::put(slots::Phase::Active(10));
        assert!(validate_staking_digest(10, &stamped(10)).is_err());
        assert_eq!(validate_staking_digest(10, &stamped(12)), Ok(Some(12)));
        let mut duplicate = stamped(12);
        duplicate.extend(stamped(13));
        assert!(validate_staking_digest(10, &duplicate).is_err());
        assert!(validate_staking_digest(10, &[DigestItem::PreRuntime(slots::ENGINE, vec![0; 9])]).is_err());
        // This is the layout inherited on a running chain that installs the new Wasm.
        transactions::StakingSlot::<Runtime>::kill();
        assert_eq!(validate_staking_digest(10, &[]), Ok(None));
        assert!(validate_staking_digest(10, &stamped(12)).is_err());
    });
}
