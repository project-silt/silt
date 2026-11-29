use super::*;
use codec::DecodeAll;
use silt_consensus::Signer;
use sp_core::{storage::StateVersion, H256};
use sp_runtime::generic::Digest;

fn config() -> Genesis {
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
        vec![]
    };
    Header::new(number, H256::zero(), H256::zero(), parent, Digest { logs })
}

fn build(
    parent: H256,
    height: u32,
    stage: Stage,
    transactions: impl IntoIterator<Item = SignedTx>,
) -> Block {
    let draft = skeleton(parent, height, stage, consensus_state().next_difficulty);
    let _: ExtrinsicInclusionMode = call("Core_initialize_block", &draft);
    let mut data = InherentData::new();
    data.put_data(STAGE_INHERENT, &stage).unwrap();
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
            build(parent, height, stage, (height == 2).then(|| tx.clone()))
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
            parent = build(parent, height, stage, txs).header.hash();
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
                assert_eq!(staking::unbonding_total(), 12_000_000);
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

#[test]
fn only_successful_mining_stake_changes_trigger_an_election_retry() {
    let (mut ext, genesis) = chain();
    ext.execute_with(|| {
        let signer = Signer::from_seed(&[6; 32]);
        let stage = Stage::Pow(signer.account());
        let parent = build(genesis, 1, stage, None).header.hash();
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
            parent = build(parent, h, stage, tx).header.hash();
        }
        initialize(&skeleton(parent, 11, Stage::Pos, 1));
        apply(stage_extrinsic(Stage::Pos)).unwrap().unwrap();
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
