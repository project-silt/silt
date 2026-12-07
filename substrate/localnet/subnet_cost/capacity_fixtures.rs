//! Compiled only in the benchmark's temporary source snapshot.
use super::*;
use crate::subnets::{Admission, Policy, Rules, Split, SubnetCall};
use std::{env, fs, path::Path};

fn account(uid: u32) -> Account {
    sp_io::hashing::blake2_256(&uid.to_le_bytes())
}

#[test]
fn epoch_capacity_fixtures() {
    let dir = env::var("SILT_COST_DIR").unwrap();
    let loaded = env::var_os("SILT_CAPACITY_LINKED").is_some();
    let total_edges = env::var("SILT_CAPACITY_EDGES")
        .unwrap()
        .parse::<u64>()
        .unwrap();
    // mode:UIDs:permits:stored-degree. Cap total historical Null edges in the
    // fixture; current Null votes and payouts still see the entire roster.
    for spec in env::var("SILT_CAPACITY_CASES").unwrap().split(',') {
        let fields: Vec<_> = spec.split(':').collect();
        let n: usize = fields[1].parse().unwrap();
        let permits: usize = fields[2].parse().unwrap();
        let degree: usize = fields[3].parse().unwrap();
        let label = fields.join("_");
        let mode = match fields[0] {
            "null" => Mode::Null,
            "yuma" => Mode::Yuma,
            "liquid" => Mode::YumaLiquid {
                low: 46000,
                high: 62000,
                steepness: 1000,
                consensus: Consensus::Auto,
            },
            _ => panic!("unknown scoring mode"),
        };
        let cfg = Config {
            mode,
            tempo: 4,
            permits: permits.try_into().unwrap(),
            activity_cutoff: 1000,
            bonds_moving_average: 900000,
            kappa: 32767,
            bonds_penalty: 65535,
        };
        let asset: AssetId = b"VECTOR".to_vec().try_into().unwrap();
        let owner = account(u32::MAX);
        let mut ext = sp_io::TestExternalities::default();
        ext.execute_with(|| {
            crate::sdk::transactions::Enabled::<crate::Runtime>::put(true);
            crate::add_balance(&owner, subnets::GRAIN_UNIT).unwrap();
            subnets::dispatch(
                &owner,
                &[0; 32],
                10,
                &SubnetCall::Register {
                    id: asset.clone(),
                    lot_size: 1,
                    fixed: false,
                    max_burn: subnets::GRAIN_UNIT,
                    bootstrap_miner: None,
                    rules: Rules {
                        admission: Admission::Open,
                        split: Split {
                            miner: 4100,
                            reviewers: 4100,
                            owner: 1800,
                        },
                        policy: Policy::Epoch { config: cfg },
                    },
                },
            )
            .unwrap();
            let mut operators = Vec::with_capacity(n);
            for i in 0..n {
                let cold = account(i as u32);
                if loaded {
                    let hot = account(0x80000000 + i as u32);
                    dispatch(
                        &cold,
                        11,
                        &EpochCall::PrepareHotkey {
                            asset: asset.clone(),
                            hotkey: hot,
                            operator: None,
                        },
                    )
                    .unwrap();
                    dispatch(
                        &hot,
                        11,
                        &EpochCall::AcceptHotkey {
                            asset: asset.clone(),
                            coldkey: cold,
                        },
                    )
                    .unwrap();
                    let op = operator_for(&asset, &hot);
                    dispatch(
                        &cold,
                        11,
                        &EpochCall::SetHotkeyCommission {
                            asset: asset.clone(),
                            operator: op,
                            take: delegation::MAX_TAKE,
                        },
                    )
                    .unwrap();
                    operators.push(op);
                } else {
                    dispatch(
                        &cold,
                        11,
                        &EpochCall::Enroll {
                            asset: asset.clone(),
                        },
                    )
                    .unwrap();
                    operators.push(cold);
                }
            }
            on_height(14).unwrap();
            on_height(18).unwrap();
            if loaded {
                for i in 0..n {
                    delegation::dispatch(
                        &account(i as u32),
                        19,
                        &delegation::DelegationCall::SetRewardDestination {
                            asset: asset.clone(),
                            validator: Some(operators[(i + 1) % n]),
                        },
                    )
                    .unwrap();
                }
            }
            let s = state(&asset).unwrap();
            assert!(s.members.iter().all(|m| delegation::validator(
                &asset,
                &m.as_ref().unwrap().account
            )
            .unwrap()
            .stake
                > 0));
            // Fill worst-case historical state directly. This bounds stored
            // rows/bonds of former permitted signers even for a one-winner Null epoch.
            let mut s = s;
            let mut remaining = if mode == Mode::Null {
                usize::try_from(total_edges).unwrap_or(usize::MAX)
            } else {
                usize::MAX
            };
            let mut uids: Vec<_> = (0..n).collect();
            uids.sort_by_key(|&i| !s.members[i].as_ref().unwrap().permitted);
            for i in uids {
                let m = s.members[i].as_mut().unwrap();
                m.updated = 19;
                let k = degree.min(n + 1).min(remaining);
                remaining -= k;
                let mut weights: Vec<_> = (0..k)
                    .map(|j| {
                        let dest = if j + 1 == k {
                            BURN_UID
                        } else {
                            ((i + j + 1) % n) as u16
                        };
                        let w = sp_io::hashing::twox_64(&(i as u32, j as u32).encode());
                        (dest, u16::from_le_bytes([w[0], w[1]]).max(1))
                    })
                    .collect();
                weights.sort_by_key(|v| v.0);
                if mode != Mode::Null {
                    scoring::upscale_row(&mut weights);
                }
                m.weights = weights.try_into().unwrap();
            }
            if mode == Mode::Null {
                // v18 extracts existing history four rows per write. Exercise a
                // fully migrated large subnet with every historical vote retained.
                for _ in 0..n.div_ceil(4) { save(&asset, &s); }
                assert_eq!(state(&asset).unwrap().members, s.members);
            } else {
                save(&asset, &s);
            }
            let version = subnets::get(&asset).unwrap().version;
            dispatch(
                &owner,
                19,
                &EpochCall::ScheduleCommitReveal {
                    asset: asset.clone(),
                    version,
                    period: 100,
                },
            )
            .unwrap();
            on_height(22).unwrap(); // persists prior bonds, consensus, role shares, and burn column
            for (i, who) in operators.into_iter().enumerate() {
                for j in 0..10u32 {
                    commit_reveal::commit(
                        &asset,
                        &who,
                        sp_io::hashing::blake2_256(&(who, j).encode()),
                        23,
                    )
                    .unwrap();
                }
                if loaded && i + 1 == n {
                    let version = subnets::get(&asset).unwrap().version;
                    dispatch(
                        &owner,
                        23,
                        &EpochCall::ScheduleCommitReveal {
                            asset: asset.clone(),
                            version,
                            period: 0,
                        },
                    )
                    .unwrap();
                }
            }
        });
        ext.commit_all().unwrap();
        ext.execute_with(|| {
            let mut kvs = Vec::new();
            let mut key = Vec::new();
            while let Some(next) = sp_io::storage::next_key(&key) {
                kvs.push((next.clone(), sp_io::storage::get(&next).unwrap().to_vec()));
                key = next;
            }
            on_height(26).unwrap();
            let epoch = state(&asset).unwrap();
            let r = epoch.last.unwrap();
            let burnt = LastBurn::get(&asset);
            assert_eq!(r.payouts.len(), n);
            assert_eq!(r.issued, r.scheduled);
            assert_eq!(
                r.owner_reward + burnt + r.payouts.iter().map(|(_, m, d)| m + d).sum::<u64>(),
                r.issued
            );
            subnets::audit(&asset, 0).unwrap();
            let expected = sp_io::storage::root(sp_runtime::StateVersion::V1);
            fs::write(
                Path::new(&dir).join(format!("{label}.fixture")),
                (0u8, kvs, expected).encode(),
            )
            .unwrap();
        });
    }
}
