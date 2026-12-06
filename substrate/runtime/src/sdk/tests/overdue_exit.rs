use super::*;

/// Paid rounds, the parent certificate and user transfers must fit in the same
/// block. The large population is constructed directly; votes and transactions
/// in the measured blocks use the real signer and transaction paths.
#[test]
fn large_subnet_pays_each_round_beside_dense_chain_staking() {
    let fixture = std::env::var_os("SILT_MIXED_FIXTURE");
    let (mut ext, genesis) = if fixture.is_some() {
        let wasm = std::fs::read(
            std::env::var_os("SILT_MIXED_WASM").expect("supply the production guest"),
        )
        .unwrap();
        let mut ext = sp_io::TestExternalities::new_with_code(
            &wasm,
            genesis_storage(&config(), wasm.clone()).unwrap(),
        );
        let root = ext.execute_with(|| H256::from_slice(&sp_io::storage::root(StateVersion::V1)));
        let empty = <BlakeTwo256 as sp_runtime::traits::Hash>::ordered_trie_root(
            Vec::new(),
            StateVersion::V1,
        );
        (
            ext,
            Header::new(0, empty, root, H256::zero(), Digest::default()).hash(),
        )
    } else {
        chain()
    };
    ext.execute_with(|| {
        let signers: Vec<_> = (1..=16)
            .map(|seed| Signer::from_seed(&[seed; 32]))
            .collect();
        let wallet = &signers[0];
        let owner = wallet.account();
        let holder_key = Signer::from_seed(&[77; 32]);
        let holder = holder_key.account();
        let signed = |nonce: u64, action: Action| SignedTx {
            nonce,
            auth: wallet.sign_action(&genesis.0, &(nonce, &action).encode()),
            action,
        };
        let mut parent = genesis;
        for height in 1..=10 {
            let stage = if height <= 9 {
                Stage::Pow(owner)
            } else {
                Stage::Pos
            };
            let tx = (height == 2).then(|| signed(0, Action::Bond { amount: 1_000 }));
            parent = build(parent, height, stage, wallet, tx).header.hash();
        }
        let asset = subnets::AssetId::try_from(b"CROWDED".to_vec()).unwrap();
        subnets::register_historical_fixture(
            &owner,
            &genesis.0,
            10,
            &subnets::SubnetCall::Register {
                id: asset.clone(),
                rules: subnets::Rules {
                    policy: subnets::Policy::Epoch {
                        config: epochs::Config {
                            mode: epochs::Mode::Null,
                            tempo: 12,
                            permits: 1,
                            activity_cutoff: 12,
                            bonds_moving_average: 975_000,
                            kappa: 32_767,
                            bonds_penalty: 0,
                        },
                    },
                    split: subnets::Split {
                        miner: 5_000,
                        reviewers: 5_000,
                        owner: 0,
                    },
                    admission: subnets::Admission::Open,
                },
                fixed: false,
                lot_size: 1,
                max_burn: subnets::GRAIN_UNIT,
                bootstrap_miner: None,
            },
        )
        .unwrap();
        for height in 11..=33 {
            for uid in (0..512u32).filter(|uid| 11 + uid / 64 == height) {
                let worker = if uid == 0 {
                    owner
                } else {
                    sp_io::hashing::blake2_256(&(b"uid", uid).encode())
                };
                epochs::dispatch(
                    &worker,
                    height,
                    &epochs::EpochCall::Enroll {
                        asset: asset.clone(),
                    },
                )
                .unwrap();
            }
            if height == 20 {
                delegation::dispatch(&owner, height, &delegation::DelegationCall::SetCommission {
                    asset: asset.clone(), take: 0,
                }).unwrap();
            }
            if height == 23 {
                let deposit = delegation::position(&asset, &owner, &owner).stake;
                assert_eq!(deposit, 5_859_375);
                delegation::dispatch(&owner, height, &delegation::DelegationCall::Withdraw {
                    asset: asset.clone(), validator: owner, amount: None,
                }).unwrap();
                subnets::dispatch(&owner, &genesis.0, height, &subnets::SubnetCall::Transfer {
                    id: asset.clone(), to: holder, amount: deposit,
                }).unwrap();
                delegation::dispatch(&holder, height, &delegation::DelegationCall::Stake {
                    asset: asset.clone(), validator: owner, amount: deposit,
                }).unwrap();
                basic_action(&Params::<Runtime>::get(), &owner, &Action::Transfer {
                    to: holder, amount: 2 * BASE_FEE,
                }).unwrap();
            }
            if height == 32 {
                let mut history = epochs::state(&asset).unwrap();
                for (uid, member) in history.members.iter_mut().enumerate() {
                    let row = member.as_mut().unwrap();
                    row.updated = height;
                    row.weights = (0..512u16).map(|target| {
                        let rank = sp_io::hashing::twox_64(&(uid as u16, target).encode());
                        (target, u16::from_le_bytes([rank[0], rank[1]]).max(1))
                    }).chain([(epochs::BURN_UID, 0)]).collect::<Vec<_>>().try_into().unwrap();
                }
                epochs::null_rows::seed_historical_rows(&asset, &history);
            }
            // The leading Null validator sends all miner income to UID 1.
            let grade = (height == 33).then(|| signed(1, Action::Paid {
                fee: FeePayment::Native,
                call: EconomicCall::Epoch(epochs::EpochCall::SetWeights {
                    asset: asset.clone(),
                    weights: (0..512u16)
                        .map(|target| (target, if target == 1 { u16::MAX } else { 0 }))
                        .chain([(epochs::BURN_UID, 0)]).collect::<Vec<_>>().try_into().unwrap(),
                }),
            }));
            parent = build(parent, height, Stage::Pos, wallet, grade).header.hash();
            if height == 33 {
                assert!(economy::receipts()[0].error.is_none());
            }
        }
        assert_eq!(epochs::state(&asset).unwrap().through, 22);
        let principal = delegation::position(&asset, &holder, &owner).stake;
        assert_eq!(principal, 5_859_375);

        // Equip every signer with a self-bond and give each nominator an equal
        // funded allocation to every signer. Preserve actual custody throughout.
        let mut spec = Params::<Runtime>::get();
        spec.seats = 16;
        spec.min_signers = 11;
        Params::<Runtime>::put(&spec);
        let targets: Vec<_> = signers.iter().map(Signer::account).collect();
        for vali in targets.iter().skip(1) {
            basic_action(
                &spec,
                &owner,
                &Action::Transfer {
                    to: *vali,
                    amount: 1_000,
                },
            )
            .unwrap();
            basic_action(&spec, vali, &Action::Bond { amount: 1_000 }).unwrap();
        }
        let mut exposure: Exposures = targets
            .iter()
            .map(|v| (*v, BTreeMap::from([(*v, 1_000)])))
            .collect();
        for index in 0..1008u32 {
            let backer = sp_io::hashing::blake2_256(&(b"backer", index).encode());
            basic_action(
                &spec,
                &owner,
                &Action::Transfer {
                    to: backer,
                    amount: 16,
                },
            )
            .unwrap();
            basic_action(
                &spec,
                &backer,
                &Action::Nominate {
                    amount: 16,
                    targets: targets.clone(),
                },
            )
            .unwrap();
            for shares in exposure.values_mut() {
                shares.insert(backer, 1);
            }
        }
        let purchase = reward_buy::RewardBuyCall::Configure {
            asset: asset.clone(), max_spend: INITIAL_SUBSIDY, max_price: 1, bps: 1_000,
        };
        let beneficiaries: std::collections::BTreeSet<_> = exposure.values().flat_map(|row| row.keys().copied()).collect();
        assert_eq!(beneficiaries.len(), 1_024);
        for who in &beneficiaries {
            reward_buy::dispatch(who, 33, &purchase).unwrap();
        }
        assert_eq!(reward_buy::native_escrow(), 0);
        install_election(exposure);
        assert_eq!(transactions::RewardAccounts::<Runtime>::get(), 1_024);
        let storage = fixture.as_ref().map(|_| {
            let mut entries = Vec::new();
            let mut cursor = Vec::new();
            while let Some(key) = sp_io::storage::next_key(&cursor) {
                let value = sp_io::storage::get(&key).unwrap().to_vec();
                entries.push((key.clone(), value));
                cursor = key;
            }
            (H256::from_slice(&sp_io::storage::root(StateVersion::V1)), entries)
        });
        let mut blocks = Vec::new();
        let to = [98; 32];
        let miner = sp_io::hashing::blake2_256(&(b"uid", 1u32).encode());
        let mut through = 22;
        let mut rounds = 0;
        let mut receipts_checked = 0;
        let mut ready = false;
        for height in 34..=59 {
            initialize(&skeleton(parent, height, Stage::Pos, 1));
            let electorate = committee();
            assert_eq!(electorate.len(), 16);
            assert_eq!(transactions::RewardAccounts::<Runtime>::get(), 1_024);
            assert_eq!(epochs::load(&asset).slots, 512);
            let votes = parent_commits(height, &electorate, &signers.iter().collect::<Vec<_>>());
            let mut xts = vec![participation::commit_extrinsic(0, votes)];
            xts.push(transaction_extrinsic(signed(u64::from(height - 32), Action::Transfer { to, amount: 1 })));
            if height == 34 {
                let action = Action::Paid {
                    fee: FeePayment::Native,
                    call: EconomicCall::Delegation(delegation::DelegationCall::Withdraw {
                        asset: asset.clone(), validator: owner, amount: None,
                    }),
                };
                xts.push(transaction_extrinsic(SignedTx {
                    auth: holder_key.sign_action(&genesis.0, &(0u64, &action).encode()),
                    nonce: 0,
                    action,
                }));
            }
            for xt in &xts {
                let result = apply(xt.clone());
                assert_eq!(result, Ok(Ok(())), "transaction at block {height}");
            }
            let receipts = economy::receipts();
            assert!(receipts.iter().all(|receipt| receipt.error.is_none()));
            assert_eq!(receipts.len(), 1 + usize::from(height == 34));
            receipts_checked += receipts.len();
            assert_eq!(Free::<Runtime>::get(to), u64::from(height - 33));
            assert_eq!(delegation::position(&asset, &holder, &owner).stake, 0);
            assert!(subnets::balance(&asset, &holder) >= principal);
            let weight = System::block_weight().total();
            let limits: frame_system::limits::BlockWeights = <Runtime as frame_system::Config>::BlockWeights::get();
            assert!(weight.all_lte(limits.max_block));
            let header = finalize();
            parent = header.hash();
            if fixture.is_some() {
                blocks.push(Block { header, extrinsics: xts });
            }

            let state = epochs::state(&asset).unwrap();
            if state.through > through {
                let round = state.last.unwrap();
                assert_eq!(state.through, through + 12);
                assert_eq!(round.through, state.through);
                assert_eq!(height, round.through, "a single due round should pay on time");
                assert_eq!(round.payouts.len(), 512);
                assert_eq!((round.scheduled, round.issued), (3_000_000_000, 3_000_000_000));
                assert_eq!(round.payouts.iter().map(|r| r.1 + r.2).sum::<u64>(), round.issued);
                if state.through == 34 {
                    assert_eq!(round.payouts[0], (owner, 0, 2_929_687));
                    assert_eq!((round.payouts[1].0, round.payouts[1].1), (miner, 1_500_000_000));
                }
                through = state.through;
                rounds += 1;
                subnets::audit(&asset, 0).unwrap();
                delegation::audit(&asset).unwrap();
            }
            if through >= 34 && !ready {
                ready = subnets::balance(&asset, &holder) == principal + 2_929_687;
            }
            if ready {
                assert_eq!(subnets::balance(&asset, &holder), principal + 2_929_687);
            }
            assert_eq!(subnets::get(&asset).unwrap().issued, u64::from(through - 10) * INITIAL_SUBSIDY);
            assert_eq!(PowIssued::<Runtime>::get() + PosIssued::<Runtime>::get(), issued_through(height));
        }
        assert!(beneficiaries.iter().all(|who| reward_buy::plan(who).unwrap().pending > 0));
        assert_eq!(receipts_checked, 27);
        assert_eq!((rounds, through, ready), (3, 58, true),
            "a full subnet must finish three rounds and pay the exiting holder under sustained chain load");
        if let (Some(path), Some((pre_root, entries))) = (fixture, storage) {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path).unwrap();
            file.write_all(&(pre_root, entries, blocks).encode()).unwrap();
        }
    });
}
