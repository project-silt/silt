use super::*;
use crate::{
    epochs,
    market::{self, MarketCall, Side},
    subnets::{self, Admission, Policy, Rules, Split, SubnetCall},
    Runtime,
};
use alloc::collections::BTreeMap;
use std::time::Instant;

fn who(i: u32) -> Account {
    let mut a = [0; 32];
    a[..4].copy_from_slice(&i.to_le_bytes());
    a
}
fn ext() -> sp_io::TestExternalities {
    let mut e = sp_io::TestExternalities::default();
    e.execute_with(|| crate::sdk::transactions::Enabled::<Runtime>::put(true));
    e
}
fn register(policy: Policy) -> AssetId {
    let asset: AssetId = b"VEC".to_vec().try_into().unwrap();
    let reviewers = if matches!(policy, Policy::Epoch { .. }) {
        5000
    } else {
        0
    };
    crate::add_balance(&who(99999), subnets::GRAIN_UNIT).unwrap();
    let call = SubnetCall::Register {
        id: asset.clone(),
        rules: Rules {
            admission: Admission::Open,
            split: Split {
                miner: 10_000 - reviewers,
                reviewers,
                owner: 0,
            },
            policy,
        },
        fixed: false,
        lot_size: 1,
        max_burn: subnets::GRAIN_UNIT,
        bootstrap_miner: None,
    };
    subnets::dispatch(&who(99999), &[0; 32], 10, &call).unwrap();
    asset
}
fn timed(e: &mut sp_io::TestExternalities, label: &str, mut f: impl FnMut()) {
    e.commit_all().unwrap();
    let tag = if label.starts_with("epoch") {
        0u8
    } else if label.starts_with("purchase") {
        1
    } else if label.ends_with("_16_signers") {
        4
    } else if label.ends_with("_12_signers") {
        5
    } else if label.contains("already_funded") {
        3
    } else {
        2
    };
    let storage = e.execute_with(|| {
        let mut data = Vec::new();
        let mut k = vec![];
        while let Some(next) = sp_io::storage::next_key(&k) {
            let v = sp_io::storage::get(&next).unwrap();
            data.push((next.clone(), v.to_vec()));
            k = next;
        }
        data
    });
    crate::EXP_COST_COUNT.store(0, core::sync::atomic::Ordering::Relaxed);
    let expected = e.execute_with(|| {
        sp_io::storage::start_transaction();
        f();
        let h = sp_io::storage::root(sp_runtime::StateVersion::V1);
        sp_io::storage::rollback_transaction();
        h
    });
    let exponentials = crate::EXP_COST_COUNT.load(core::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        exponentials,
        if label.starts_with("epoch_32_YumaLiquid") {
            32 * 31
        } else {
            0
        }
    );
    println!("EXP {label} {exponentials}");
    use codec::Encode;
    let safe = label.split_whitespace().next().unwrap();
    let d = std::env::var("SILT_COST_DIR").unwrap();
    std::fs::write(
        format!("{d}/{safe}.fixture"),
        (tag, storage, expected).encode(),
    )
    .unwrap();
    let mut samples = Vec::new();
    for i in 0..25 {
        e.execute_with(|| {
            sp_io::storage::start_transaction();
            let start = Instant::now();
            f();
            let elapsed = start.elapsed().as_nanos();
            sp_io::storage::rollback_transaction();
            if i > 0 {
                samples.push(elapsed);
            }
        });
    }
    samples.sort_unstable();
    println!(
        "COST {} samples={} median_ns={} p95_ns={} max_ns={}",
        label,
        samples.len(),
        samples[12],
        samples[22],
        samples[23]
    );
}

#[test]
fn benchmark_elected_share_payouts() {
    for dense in [false, true] {
        let mut e = ext();
        e.execute_with(|| {
            let asset = register(Policy::Dot);
            let mut exposure = crate::Exposures::new();
            for i in 0..1024u32 {
                let owner = who(i);
                dispatch(
                    &owner,
                    15,
                    &RewardBuyCall::Configure {
                        asset: asset.clone(),
                        bps: 1000,
                        max_price: 1,
                        max_spend: 99_999_999,
                    },
                )
                .unwrap();
                for key in 1..=16u8 {
                    if dense || i % 16 + 1 == u32::from(key) {
                        exposure.entry([key; 32]).or_default().insert(owner, 100);
                    }
                }
            }
            crate::install_election(exposure);
            crate::System::set_block_number(16);
        });
        let layout = if dense { "dense" } else { "single" };
        for count in [12, 16] {
            timed(
                &mut e,
                &format!("pay_1024_{layout}_{count}_signers"),
                || crate::sdk::measure_signer_payout(count).unwrap(),
            );
        }
    }
}
#[test]
fn benchmark_accounting() {
    for mode in [
        epochs::Mode::Null,
        epochs::Mode::Yuma,
        epochs::Mode::YumaLiquid {
            low: 46000,
            high: 62000,
            steepness: 1000,
            consensus: epochs::Consensus::Auto,
        },
    ] {
        let mut e = ext();
        let asset = e.execute_with(|| {
            let cfg = epochs::Config {
                mode,
                tempo: 4,
                permits: 32,
                activity_cutoff: 1000,
                bonds_moving_average: 900000,
                kappa: 32767,
                bonds_penalty: 65535,
            };
            let asset = register(Policy::Epoch { config: cfg });
            for i in 0..32 {
                epochs::dispatch(
                    &who(i),
                    11,
                    &epochs::EpochCall::Enroll {
                        asset: asset.clone(),
                    },
                )
                .unwrap();
            }
            epochs::on_height(14).unwrap();
            epochs::on_height(18).unwrap();
            for i in 0..32 {
                // Null accepts one row. Yuma accepts full 32x32 UID input.
                if epochs::state(&asset).unwrap().members[i as usize]
                    .as_ref()
                    .unwrap()
                    .permitted
                {
                    let weights = (0..32)
                        .map(|j| (j, 50000 - ((i + j as u32) * 97 % 9000) as u16))
                        .collect::<Vec<_>>()
                        .try_into()
                        .unwrap();
                    epochs::dispatch(
                        &who(i),
                        19,
                        &epochs::EpochCall::SetWeights {
                            asset: asset.clone(),
                            weights,
                        },
                    )
                    .unwrap();
                }
            }
            epochs::on_height(22).unwrap();
            asset
        });
        timed(&mut e, &format!("epoch_32_{mode:?}"), || {
            epochs::on_height(26).unwrap()
        });
        e.execute_with(|| {
            epochs::on_height(26).unwrap();
            assert!(epochs::state(&asset).unwrap().last.unwrap().issued > 0);
        });
    }
    let mut e = ext();
    e.execute_with(|| {
        let asset = register(Policy::Dot);
        for i in 0..256 {
            let maker = who(i);
            subnets::credit(&asset, &maker, 1).unwrap();
            market::dispatch(
                &maker,
                15,
                &MarketCall::Place {
                    asset: asset.clone(),
                    side: Side::Sell,
                    quantity: 1,
                    price: 1,
                },
            )
            .unwrap();
        }
        dispatch(
            &who(8888),
            15,
            &RewardBuyCall::Configure {
                asset,
                bps: 10000,
                max_price: 1,
                max_spend: 256,
            },
        )
        .unwrap();
        credit_staking_reward(&who(8888), 256, 16).unwrap();
    });
    timed(&mut e, "purchase_256_distinct_asks", || {
        on_block(16 + DAY_BLOCKS - 1).unwrap()
    });
    e.execute_with(|| {
        on_block(16 + DAY_BLOCKS - 1).unwrap();
        assert_eq!(plan(&who(8888)).unwrap().last.unwrap().bought, 256);
    });
    for n in [32, 256, 1024] {
        let mut e = ext();
        let asset = e.execute_with(|| {
            let asset = register(Policy::Dot);
            let mut b = BTreeMap::new();
            for i in 0..n {
                b.insert(who(i), 100u64);
            }
            crate::Elected::<Runtime>::put(BTreeMap::from([(who(0), b)]));
            asset
        });
        timed(&mut e, &format!("pay_{n}_no_plans"), || {
            crate::pay_elected(250000000, 16).unwrap()
        });
        e.execute_with(|| {
            for i in 0..n {
                dispatch(
                    &who(i),
                    15,
                    &RewardBuyCall::Configure {
                        asset: asset.clone(),
                        bps: 1000,
                        max_price: 1,
                        max_spend: 99999999,
                    },
                )
                .unwrap()
            }
        });
        timed(&mut e, &format!("pay_{n}_first_enqueue"), || {
            crate::pay_elected(250000000, 16).unwrap()
        });
        e.execute_with(|| crate::pay_elected(250000000, 16).unwrap());
        timed(&mut e, &format!("pay_{n}_already_funded"), || {
            crate::pay_elected(250000000, 17).unwrap()
        });
    }
}
