use super::*;
use epochs::{EpochCall, Mode, BURN_UID};
use subnets::{Admission, AssetId, Policy, Rules, Split, SubnetCall, GRAIN_UNIT};

#[test]
fn pool_admission_projects_an_activating_weight_floor_and_preserves_alpha_fee_simulation() {
    let (mut ext, _) = chain();
    ext.execute_with(|| {
        let who = Signer::from_seed(&[9; 32]);
        let asset: AssetId = b"VECTOR".to_vec().try_into().unwrap();
        let config = epochs::Config {
            mode: Mode::Yuma,
            tempo: 4,
            permits: 1,
            activity_cutoff: 8,
            bonds_moving_average: 900_000,
            kappa: 32767,
            bonds_penalty: 65535,
        };
        let rules = Rules {
            policy: Policy::Epoch { config },
            admission: Admission::Open,
            split: Split {
                miner: 4100,
                reviewers: 4100,
                owner: 1800,
            },
        };
        add_balance(&who.account(), 10 * GRAIN_UNIT).unwrap();
        subnets::register_historical_fixture(
            &who.account(),
            &[1; 32],
            10,
            &SubnetCall::Register {
                id: asset.clone(),
                rules,
                fixed: false,
                lot_size: 1,
                max_burn: 10 * GRAIN_UNIT,
                bootstrap_miner: None,
            },
        )
        .unwrap();
        let version = subnets::get(&asset).unwrap().version;
        epochs::dispatch(
            &who.account(),
            12,
            &EpochCall::ScheduleWeightsVersion {
                asset: asset.clone(),
                version,
                minimum: 17,
            },
        )
        .unwrap();
        let grade = EpochCall::SetWeights {
            asset: asset.clone(),
            weights: Default::default(),
        };
        let with = |fee| Action::Paid {
            fee,
            call: EconomicCall::Epoch(grade.clone()),
        };
        assert!(!epoch_affects_pool_admission(&with(FeePayment::Native), 13));
        assert!(epoch_affects_pool_admission(&with(FeePayment::Native), 14));
        assert!(epoch_affects_pool_admission(
            &with(FeePayment::Grant { sponsor: [5; 32] }),
            14
        ));
        let fee = market::BookFee {
            asset: asset.clone(),
            min_price: BASE_FEE,
            max_tokens: 1,
            max_change: Some(0),
            valid_until: 20,
        };
        assert!(epoch_affects_pool_admission(
            &with(FeePayment::Book(fee.clone())),
            14
        ));
        assert!(epoch_affects_pool_admission(
            &with(FeePayment::StakedBook {
                validator: [3; 32],
                limits: fee.clone()
            }),
            14
        ));
        assert!(epoch_affects_pool_admission(&with(FeePayment::Service), 14));
        let ordinary = Action::Paid {
            fee: FeePayment::Native,
            call: EconomicCall::Transfer {
                to: [2; 32],
                amount: 1,
            },
        };
        assert!(!epoch_affects_pool_admission(&ordinary, 14));
        assert!(!epoch_affects_pool_admission(
            &Action::Nominate {
                amount: 1,
                targets: vec![who.account()]
            },
            14
        ));
        assert!(epochs::weights_version::check(&grade).is_ok());
        epochs::dispatch(
            &who.account(),
            11,
            &EpochCall::Enroll {
                asset: asset.clone(),
            },
        )
        .unwrap();
        let maker = [88; 32];
        add_balance(&maker, BASE_FEE).unwrap();
        market::dispatch(
            &maker,
            12,
            &market::MarketCall::Place {
                asset: asset.clone(),
                side: market::Side::Buy,
                quantity: 1,
                price: BASE_FEE,
            },
        )
        .unwrap();
        TerminalPow::<Runtime>::put([9; 32]);
        System::set_block_number(13);
        let genesis = System::block_hash(0).0;
        let signed = |action: Action| SignedTx {
            nonce: 0,
            auth: who.sign_action(&genesis, &(0u64, &action).encode()),
            action,
        };
        let obsolete = signed(with(FeePayment::Native));
        assert!(validate(transaction_extrinsic(obsolete), H256::zero()).is_err());
        let order_paid = signed(Action::Paid {
            fee: FeePayment::Book(fee),
            call: EconomicCall::Subnet(SubnetCall::Transfer {
                id: asset.clone(),
                to: [99; 32],
                amount: 1,
            }),
        });
        // The account owns no liquid alpha when this transaction enters the pool.
        assert_eq!(subnets::balance(&asset, &who.account()), 0);
        assert!(validate(transaction_extrinsic(order_paid.clone()), H256::zero()).is_ok());
        assert_eq!(subnets::balance(&asset, &who.account()), 0);
        assert_eq!(NextNonce::<Runtime>::get(who.account()), 0);
        epochs::on_height(14).unwrap();
        assert!(epochs::weights_version::check(&grade).is_err());
        let (_, success) = apply_authenticated_tx(
            &genesis,
            &Params::<Runtime>::get(),
            14,
            &order_paid,
            who.account(),
        )
        .unwrap();
        assert!(success);
        assert_eq!(subnets::balance(&asset, &maker), 1);
        assert_eq!(subnets::balance(&asset, &[99; 32]), 1);
    });
}

#[test]
fn changing_yuma_votes_preserves_npos_rewards_issuance_and_funded_bid() {
    let (mut common, genesis) = chain();
    let chain_vali = Signer::from_seed(&[1; 32]);
    let subnet_vali = Signer::from_seed(&[2; 32]);
    let miner = Signer::from_seed(&[3; 32]);
    let asset: AssetId = b"VECTOR".to_vec().try_into().unwrap();
    let paid = |call| Action::Paid {
        fee: FeePayment::Native,
        call,
    };
    let sign = |who: &Signer, action| {
        let nonce = NextNonce::<Runtime>::get(who.account());
        let auth = who.sign_action(&genesis.0, &(nonce, &action).encode());
        SignedTx {
            nonce,
            action,
            auth,
        }
    };
    let enroll = || {
        paid(EconomicCall::Epoch(EpochCall::Enroll {
            asset: asset.clone(),
        }))
    };

    let mut parent = genesis;
    common.execute_with(|| {
        for height in 1..=20 {
            let transaction = match height {
                2 => Some(sign(&chain_vali, Action::Bond { amount: 100 })),
                3 => Some(sign(
                    &chain_vali,
                    Action::Transfer {
                        to: miner.account(),
                        amount: 20 * BASE_FEE,
                    },
                )),
                4 => Some(sign(
                    &miner,
                    Action::Nominate {
                        amount: 100,
                        targets: vec![chain_vali.account()],
                    },
                )),
                9 => Some(sign(
                    &chain_vali,
                    Action::Transfer {
                        to: subnet_vali.account(),
                        amount: GRAIN_UNIT + 20 * BASE_FEE,
                    },
                )),
                11 => Some(sign(
                    &subnet_vali,
                    paid(EconomicCall::Subnet(SubnetCall::Register {
                        id: asset.clone(),
                        lot_size: 1,
                        fixed: true,
                        bootstrap_miner: None,
                        max_burn: GRAIN_UNIT,
                        rules: Rules {
                            admission: Admission::Open,
                            policy: Policy::Epoch {
                                config: epochs::Config {
                                    mode: Mode::Yuma,
                                    permits: 1,
                                    tempo: 4,
                                    activity_cutoff: 8,
                                    bonds_moving_average: 0,
                                    bonds_penalty: u16::MAX,
                                    kappa: 32767,
                                },
                            },
                            split: Split {
                                miner: 4100,
                                reviewers: 4100,
                                owner: 1800,
                            },
                        },
                    })),
                )),
                12 => Some(sign(&subnet_vali, enroll())),
                14 => Some(sign(
                    &chain_vali,
                    paid(EconomicCall::Market(market::MarketCall::Place {
                        asset: asset.clone(),
                        side: market::Side::Buy,
                        quantity: 10,
                        price: 300,
                    })),
                )),
                20 => Some(sign(&miner, enroll())),
                _ => None,
            };
            let stage = if height <= 9 {
                Stage::Pow(chain_vali.account())
            } else {
                Stage::Pos
            };
            // This replay checks voting on an already-active custom v34 epoch, including
            // its four-block accounting windows. Install its historical state on v35.
            let transaction = transaction.filter(|tx| {
                if cfg!(feature = "subnet-start-v35") {
                    if let Action::Paid { call: EconomicCall::Subnet(call @ SubnetCall::Register { .. }), .. } = &tx.action {
                        subnets::register_historical_fixture(&subnet_vali.account(), &genesis.0, height, call).unwrap();
                        return false;
                    }
                }
                true
            });
            parent = build(parent, height, stage, &chain_vali, transaction)
                .header
                .hash();
            assert!(
                economy::receipts().iter().all(|r| r.error.is_none()),
                "setup at {height}"
            );
        }
    });

    common.commit_all().unwrap();
    let (storage, root) = common.into_raw_snapshot();
    let settle = |target| {
        let mut ext =
            sp_io::TestExternalities::from_raw_snapshot(storage.clone(), root, StateVersion::V1);
        ext.execute_with(|| {
            let mut head = parent;
            let before = subnets::get(&asset).unwrap().issued;
            let burned_before = subnets::Burned::get(&asset);
            let miner_stake =
                || delegation::position(&asset, &miner.account(), &miner.account()).stake;
            let stake_before = miner_stake();
            let original_book = market::book(&asset).unwrap();
            let escrow = market::native_escrow();
            assert!(escrow > 0);
            let accounts = [chain_vali.account(), subnet_vali.account(), miner.account()];
            let mut rewards = Vec::new();
            for height in 21..=23 {
                let vote = (height == 21).then(|| {
                    sign(
                        &subnet_vali,
                        paid(EconomicCall::Epoch(EpochCall::SetWeights {
                            asset: asset.clone(),
                            weights: vec![(target, 1)].try_into().unwrap(),
                        })),
                    )
                });
                head = build(head, height, Stage::Pos, &chain_vali, vote)
                    .header
                    .hash();
                if height == 21 {
                    let receipts = economy::receipts();
                    assert_eq!(receipts.len(), 1);
                    assert_eq!((receipts[0].fee, &receipts[0].error), (BASE_FEE, &None));
                }
                let credits = accounts.map(|a| participation::credit(&a));
                assert!(credits[0] > 0 && credits[2] > 0);
                assert_eq!(credits[1], 0);
                assert_eq!(
                    credits.iter().sum::<u64>(),
                    subsidy(height) + if height == 21 { BASE_FEE } else { 0 }
                );
                rewards.push(credits);
            }
            let last = epochs::state(&asset).unwrap().last.unwrap();
            let issued = subnets::get(&asset).unwrap().issued;
            assert_eq!(last.through, 23);
            assert_eq!(last.scheduled, 4 * INITIAL_SUBSIDY);
            assert_eq!(issued - before, last.scheduled);
            let burned = subnets::Burned::get(&asset) - burned_before;
            let miner_payout = last
                .payouts
                .iter()
                .find(|row| row.0 == miner.account())
                .unwrap()
                .1;
            assert_eq!(miner_payout + burned, last.scheduled * 41 / 100);
            assert_eq!(miner_stake() - stake_before, miner_payout);
            assert_eq!(burned > 0, target == BURN_UID);
            assert_eq!(miner_payout > 0, target != BURN_UID);
            subnets::audit(&asset, 0).unwrap();
            assert_eq!(market::native_escrow(), escrow);
            assert_eq!(market::book(&asset).unwrap(), original_book);
            let state = consensus_state();
            assert!(state.pos_active);
            (
                state,
                rewards,
                accounts.map(Free::<Runtime>::get),
                NativeHoldings::from_records().unwrap(),
                PowIssued::<Runtime>::get(),
                PosIssued::<Runtime>::get(),
                NativeBurned::<Runtime>::get(),
                issued,
            )
        })
    };
    assert_eq!(settle(1), settle(BURN_UID));
}
