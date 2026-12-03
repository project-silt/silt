//! Export independently replayable, signed alternatives for the same fully funded parent.
use super::*;
use crate::market::{BookFee, MarketCall, Side};
use subnets::{Admission, AssetId, Assignment, Output, Policy, Rules, Split, SubnetCall};

fn asset(name: &[u8]) -> AssetId {
    name.to_vec().try_into().unwrap()
}

fn fund_market(owner: Account, genesis: H256, name: &AssetId, bid: u64, ask: u64, price_step: u64) {
    let call = |action| subnets::dispatch(&owner, &genesis.0, 36, &action).unwrap();
    call(SubnetCall::Register {
        id: name.clone(),
        rules: Rules {
            admission: Admission::Open,
            policy: Policy::Dot,
            split: Split {
                miner: 10_000,
                reviewers: 0,
                owner: 0,
            },
        },
        fixed: false,
        lot_size: 1,
        max_burn: 4 * subnets::GRAIN_UNIT,
        bootstrap_miner: None,
    });
    call(SubnetCall::Open {
        id: name.clone(),
        version: 1,
        worker: owner,
        deadline: 40,
        assignment: Assignment::Dot {
            left: vec![2].try_into().unwrap(),
            right: vec![3].try_into().unwrap(),
        },
        bounty: 0,
        fee_per_vote: 0,
    });
    call(SubnetCall::Submit {
        id: name.clone(),
        task: 1,
        output: Output::Integer(6),
    });
    let spec = Params::<Runtime>::get();
    for side in [Side::Buy, Side::Sell] {
        for i in 0..1024u32 {
            let offset = u64::from(i) * price_step;
            let price = match side {
                Side::Buy => bid - offset,
                Side::Sell => ask + offset,
            };
            // Scan 768 self quotes before reaching 256 distinct eligible maker balances.
            let maker = if i < 1024 - market::MAX_MAKERS_PER_LEG as u32 {
                owner
            } else {
                let key = sp_io::hashing::blake2_256(&(name, side, i).encode());
                basic_action(
                    &spec,
                    &owner,
                    &Action::Transfer {
                        to: key,
                        amount: price + 3,
                    },
                )
                .unwrap();
                call(SubnetCall::Transfer {
                    id: name.clone(),
                    to: key,
                    amount: 3,
                });
                key
            };
            market::dispatch(
                &maker,
                36,
                &MarketCall::Place {
                    asset: name.clone(),
                    side,
                    quantity: 1,
                    price,
                },
            )
            .unwrap();
        }
    }
    let book = market::book(name).unwrap();
    assert_eq!((book.bids.len(), book.asks.len()), (1024, 1024));
    subnets::audit(name, market::token_escrow(name)).unwrap();
}

#[test]
fn export_full_market_blocks() {
    let Some(path) = std::env::var_os("SILT_MARKET_FIXTURE") else {
        return;
    };
    let wasm = std::fs::read(std::env::var_os("SILT_CAPACITY_WASM").unwrap()).unwrap();
    let mut ext = sp_io::TestExternalities::new_with_code(
        &wasm,
        genesis_storage(&config(), wasm.clone()).unwrap(),
    );
    let next_wasm = std::env::var_os("SILT_UPGRADE_CAPACITY_WASM").map(|path| std::fs::read(path).unwrap());
    ext.execute_with(|| {
        if let Some(target) = &next_wasm {
            assert_eq!(VERSION.spec_version, 23, "use the pre-upgrade-v23 feature to build the predecessor fixture");
            transactions::ScheduledUpgrade::<Runtime>::put(upgrade::Plan {
                code_hash: H256::from(sp_io::hashing::blake2_256(target)), spec_version: 24, earliest_height: 37,
            });
        }
        let root = H256::from_slice(&sp_io::storage::root(StateVersion::V1));
        let empty = <BlakeTwo256 as sp_runtime::traits::Hash>::ordered_trie_root(
            Vec::new(),
            StateVersion::V1,
        );
        let genesis = Header::new(0, empty, root, H256::zero(), Digest::default()).hash();
        let seats = if next_wasm.is_some() { 64 } else { 16 };
        let keys: Vec<_> = (1..=seats).map(|i| Signer::from_seed(&[i; 32])).collect();
        let signer = &keys[0];
        let owner = signer.account();
        let signed = |nonce: u64, action: Action| SignedTx {
            nonce,
            auth: signer.sign_action(&genesis.0, &(nonce, &action).encode()),
            action,
        };
        let mut parent = genesis;
        for height in 1..=36 {
            let stage = if height <= 9 {
                Stage::Pow(owner)
            } else {
                Stage::Pos
            };
            parent = build(
                parent,
                height,
                stage,
                signer,
                (height == 2).then(|| signed(0, Action::Bond { amount: 1_000 })),
            )
            .header
            .hash();
        }
        let (source, target, fee_asset) = (asset(b"SRC"), asset(b"DST"), asset(b"FEE"));
        let sparse = std::env::var_os("SILT_MARKET_SPARSE_PRICES").is_some();
        let prices = if sparse {
            [(3000, 3001), (1208, 1209), (4802, 4803)]
        } else {
            [(2, 3), (1, 2), (3907, 3908)]
        };
        let step = u64::from(sparse);
        for (name, (bid, ask)) in [&source, &target, &fee_asset].into_iter().zip(prices) {
            fund_market(owner, genesis, name, bid, ask, step);
        }
        market::audit_native_escrow().unwrap();
        let mut spec = Params::<Runtime>::get();
        spec.seats = seats.into();
        spec.min_signers = (2 * u32::from(seats)) / 3 + 1;
        Params::<Runtime>::put(&spec);
        super::stake_capacity::fund_election(&spec, &keys, keys.len());
        let targets: Vec<_> = keys.iter().map(Signer::account).collect();
        let mut exposure: Exposures = targets
            .iter()
            .map(|v| (*v, BTreeMap::from([(*v, 1_000)])))
            .collect();
        for i in 0..1024 - u32::from(seats) {
            let who = sp_io::hashing::blake2_256(&(b"cap", i).encode());
            for shares in exposure.values_mut() {
                shares.insert(who, 100);
            }
        }
        install_election(exposure);
        assert_eq!(transactions::RewardAccounts::<Runtime>::get(), 1024);
        let mut entries = Vec::new();
        let mut cursor = Vec::new();
        while let Some(key) = sp_io::storage::next_key(&cursor) {
            entries.push((key.clone(), sp_io::storage::get(&key).unwrap().to_vec()));
            cursor = key;
        }
        let root = H256::from_slice(&sp_io::storage::root(StateVersion::V1));
        if next_wasm.is_some() {
            let header = skeleton(parent, 37, Stage::Pos, 1);
            initialize(&header);
            let votes = parent_commits(37, &committee(), &keys.iter().collect::<Vec<_>>());
            let stage = participation::commit_extrinsic(0, votes);
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(path).unwrap();
            std::io::Write::write_all(&mut out, &(root, entries, header, stage).encode()).unwrap();
            return;
        }
        let fee = BookFee {
            asset: fee_asset.clone(),
            min_price: prices[2].0 - 1023 * step,
            max_tokens: 256,
            max_change: Some(192),
            valid_until: 37,
        };
        let paid = |fee, call| Action::Paid {
            fee,
            call: EconomicCall::Market(call),
        };
        let recipient = [99; 32];
        let path_call = MarketCall::PathPay {
            sell: source.clone(),
            buy: target.clone(),
            recipient,
            max_input: 256,
            min_output: 256,
            valid_until: 37,
        };
        let cases = [
            (
                "baseline",
                Action::Transfer {
                    to: recipient,
                    amount: 1,
                },
            ),
            (
                "cancel",
                paid(
                    FeePayment::Native,
                    MarketCall::Cancel {
                        asset: source.clone(),
                        id: 768,
                    },
                ),
            ),
            (
                "replace",
                paid(
                    FeePayment::Native,
                    MarketCall::Replace {
                        asset: source.clone(),
                        id: 768,
                        side: Side::Buy,
                        quantity: 1,
                        price: 1,
                    },
                ),
            ),
            (
                "immediate",
                paid(
                    FeePayment::Native,
                    MarketCall::Immediate {
                        asset: target.clone(),
                        side: Side::Buy,
                        quantity: 256,
                        price: prices[1].1 + 1023 * step,
                        min_fill: 256,
                    },
                ),
            ),
            ("path_and_book_fee", paid(FeePayment::Book(fee), path_call)),
        ];
        let mut cases: Vec<_> = cases
            .into_iter()
            .map(|(label, call)| (label, vec![call]))
            .collect();
        let mut trades = Vec::new();
        for (asset, (best_bid, best_ask)) in [&source, &target, &fee_asset].into_iter().zip(prices)
        {
            let (bid, ask) = (best_bid - 1023 * step, best_ask + 1023 * step);
            for (side, price) in [(Side::Sell, bid), (Side::Buy, ask)] {
                trades.push(paid(
                    FeePayment::Native,
                    MarketCall::Immediate {
                        asset: asset.clone(),
                        side,
                        quantity: 256,
                        price,
                        min_fill: 256,
                    },
                ));
            }
        }
        cases.push(("six_sweeps", trades));
        let mut blocks = Vec::new();
        for (label, actions) in cases {
            sp_io::storage::start_transaction();
            initialize(&skeleton(parent, 37, Stage::Pos, 1));
            let votes = parent_commits(37, &committee(), &keys.iter().collect::<Vec<_>>());
            let mut xts = vec![participation::commit_extrinsic(0, votes)];
            for (i, action) in actions.into_iter().enumerate() {
                xts.push(transaction_extrinsic(signed(i as u64 + 1, action)));
            }
            for xt in &xts {
                assert_eq!(apply(xt.clone()), Ok(Ok(())), "{label}");
            }
            let receipts = economy::receipts();
            assert_eq!(receipts.len(), xts.len() - 1);
            assert!(
                receipts.iter().all(|row| row.error.is_none()),
                "{label}: {receipts:?}"
            );
            if label == "six_sweeps" {
                for asset in [&source, &target, &fee_asset] {
                    let book = market::book(asset).unwrap();
                    assert_eq!((book.bids.len(), book.asks.len()), (768, 768));
                }
            }
            if label == "path_and_book_fee" {
                assert_eq!(subnets::balance(&target, &recipient), 256);
                assert_eq!(market::book(&source).unwrap().bids.len(), 768);
                assert_eq!(market::book(&target).unwrap().asks.len(), 768);
                assert_eq!(market::book(&fee_asset).unwrap().bids.len(), 768);
            }
            let block = Block {
                header: finalize(),
                extrinsics: xts,
            };
            for name in [&source, &target, &fee_asset] {
                subnets::audit(name, market::token_escrow(name)).unwrap();
            }
            market::audit_native_escrow().unwrap();
            blocks.push((label.to_owned(), block));
            sp_io::storage::rollback_transaction();
        }
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .unwrap();
        std::io::Write::write_all(&mut out, &(root, entries, blocks).encode()).unwrap();
    });
}
