//! Exercise the v38 native FRAME subnet transitions in a private in-memory trie.
//! The header numbers and terminal checkpoint are fixture inputs, not mined history.
use super::*;
use serde_json::json;
use silt_consensus::Signer;
use silt_runtime::{
    delegation::DelegationCall,
    epochs::{Config, EpochCall, Mode},
    pallet::Free,
    subnets::{Admission, Policy, Rules, Split, SubnetCall},
    Runtime,
};
use sp_state_machine::{prove_read_on_trie_backend, TestExternalities};
use std::{fs, path::Path};

fn header(height: u32, parent_hash: H256, state_root: H256) -> Header {
    Header {
        parent_hash,
        number: height,
        state_root,
        extrinsics_root: H256::zero(),
        digest: Default::default(),
    }
}
fn witness(ext: &TestExternalities<Blake2Hasher>, at: H256, keys: &Keys) -> Value {
    let proof = prove_read_on_trie_backend(&ext.backend, keys.all()).unwrap();
    json!({"at":at,"proof":proof.into_iter_nodes().map(|b|format!("0x{}",hex::encode(b))).collect::<Vec<_>>()})
}

#[cfg(feature = "private-scp-native")]
#[test]
fn transition_requires_a_matching_terminal_and_authenticated_roster_record() {
    use silt_runtime::sdk::pow_bridge::{Transition, MIGRATION};
    let original = include_bytes!("../../../../localnet/scp_handoff/verified-v39-anchor.json");
    let base = Anchor::from_json(original).unwrap();
    let plan = Transition {
        genesis: base.genesis(),
        parent_height: 27_591,
        parent_hash: [0x31; 32],
        predecessor_code: [0x32; 32],
        roster: base.roster_commitment(),
    };
    let mut ext = TestExternalities::<Blake2Hasher>::new_empty();
    ext.insert(MIGRATION.to_vec(), plan.encode());
    let terminal = header(LAST_MINED, H256::repeat_byte(7), *ext.backend.root());
    let mut config: Value = serde_json::from_slice(original).unwrap();
    config["terminal"] = json!(hex::encode(terminal.hash()));
    let expected = Anchor::from_json(&serde_json::to_vec(&config).unwrap()).unwrap();
    let proof = prove_read_on_trie_backend(&ext.backend, [MIGRATION]).unwrap();
    let witness = json!({"header": terminal, "state": {"at":terminal.hash(),
        "proof":proof.into_iter_nodes().map(|n|format!("0x{}",hex::encode(n))).collect::<Vec<_>>()}});
    let read = || serde_json::from_value(witness.clone()).unwrap();
    assert!(verify_transition_for(&expected, read()).is_ok());
    assert!(verify_transition_for(&base, read()).is_err());
    config["genesis"] = json!(hex::encode([0xa5;32]));
    let wrong_chain = Anchor::from_json(&serde_json::to_vec(&config).unwrap()).unwrap();
    assert!(verify_transition_for(&wrong_chain, read()).is_err());
    let mut missing = witness;
    missing["state"]["proof"] = json!([]);
    assert!(verify_transition_for(&expected, serde_json::from_value(missing).unwrap()).is_err());
}
#[test]
fn wallet_proves_three_actual_graded_epoch_credits() {
    let r = 399990;
    let mut ext = TestExternalities::<Blake2Hasher>::new_empty();
    let owner = Signer::from_seed(&[1; 32]).account();
    let miner = Signer::from_seed(&[2; 32]).account();
    let validator = Signer::from_seed(&[3; 32]).account();
    let hot: [Account; 3] = [4, 5, 6].map(|s| Signer::from_seed(&[s; 32]).account());
    let asset: subnets::AssetId = b"SCPT".to_vec().try_into().unwrap();
    ext.execute_with(|| {
        for who in [owner, miner, validator] {
            Free::<Runtime>::insert(who, 100 * subnets::GRAIN_UNIT);
        }
    });
    ext.commit_all().unwrap();
    let genesis = header(0, H256::zero(), *ext.backend.root()).hash();
    let weights = vec![(1, u16::MAX)].try_into().unwrap();
    let actors = ext.execute_with(|| {
        let named = SubnetCall::RegisterNamedNetwork {
            hotkey: hot[0],
            id: asset.clone(),
            rules: Rules {
                policy: Policy::Epoch {
                    config: Config {
                        mode: Mode::Yuma,
                        tempo: 4,
                        permits: 2,
                        activity_cutoff: 40,
                        bonds_moving_average: 975000,
                        kappa: 16384,
                        bonds_penalty: 0,
                    },
                },
                split: Split {
                    miner: 4100,
                    reviewers: 4100,
                    owner: 1800,
                },
                admission: Admission::Open,
            },
            fixed: false,
            lot_size: 1,
            max_burn: u64::MAX,
        };
        subnets::dispatch(&owner, &genesis.0, r, &named).unwrap();
        for (cold, work) in [(miner, hot[1]), (validator, hot[2])] {
            subnets::dispatch(
                &cold,
                &genesis.0,
                r,
                &SubnetCall::BurnedRegister {
                    netuid: 1,
                    hotkey: work,
                    version: 1,
                    max_burn: 0,
                },
            )
            .unwrap();
        }
        subnets::dispatch(&owner, &genesis.0, r, &SubnetCall::StartCall { netuid: 1 }).unwrap();
        let settle = EpochCall::Settle {
            asset: asset.clone(),
        };
        epochs::dispatch(&owner, 399993, &settle).unwrap();
        subnets::dispatch(
            &owner,
            &genesis.0,
            399994,
            &SubnetCall::Transfer {
                id: asset.clone(),
                to: validator,
                amount: 100_000_000,
            },
        )
        .unwrap();
        delegation::dispatch(
            &validator,
            399994,
            &DelegationCall::Stake {
                asset: asset.clone(),
                validator: hot[2],
                amount: 100_000_000,
            },
        )
        .unwrap();
        epochs::dispatch(&owner, 399997, &settle).unwrap();
        epochs::dispatch(
            &hot[2],
            399998,
            &EpochCall::SetWeights {
                asset: asset.clone(),
                weights,
            },
        )
        .unwrap();
        let members = epochs::discovery::neurons(&asset).unwrap();
        assert_eq!(members.len(), 3);
        assert_eq!(
            epochs::state(&asset).unwrap().members[2]
                .as_ref()
                .unwrap()
                .updated,
            399998
        );
        [owner, miner, validator]
            .into_iter()
            .enumerate()
            .map(|(i, cold)| {
                assert_eq!(members[i].coldkey, cold);
                (cold, members[i].account)
            })
            .collect::<Vec<_>>()
    });
    ext.commit_all().unwrap();
    let parent = header(LAST_MINED, H256::repeat_byte(0x21), *ext.backend.root());
    let readers = actors
        .iter()
        .map(|&(cold, operator)| Payout {
            asset: asset.clone(),
            cold,
            operator,
        })
        .collect::<Vec<_>>();
    let values = |ext: &mut TestExternalities<Blake2Hasher>| {
        ext.execute_with(|| {
            readers
                .iter()
                .map(|p| {
                    let liquid = subnets::balance(&asset, &p.cold);
                    liquid + delegation::position(&asset, &p.cold, &p.operator).stake
                })
                .collect::<Vec<_>>()
        })
    };
    let before_values = values(&mut ext);
    let before = readers
        .iter()
        .map(|p| witness(&ext, parent.hash(), &p.keys()))
        .collect::<Vec<_>>();
    ext.execute_with(|| {
        epochs::dispatch(
            &owner,
            400001,
            &EpochCall::Settle {
                asset: asset.clone(),
            },
        )
        .unwrap()
    });
    ext.commit_all().unwrap();
    let candidate = header(400001, parent.hash(), *ext.backend.root());
    let after_values = values(&mut ext);
    let after = readers
        .iter()
        .map(|p| witness(&ext, candidate.hash(), &p.keys()))
        .collect::<Vec<_>>();
    let receipt = ext.execute_with(|| epochs::state(&asset).unwrap().last.unwrap());
    assert_eq!(receipt.through, 400001);
    let mut roles = vec![];
    for (i, read) in readers.iter().enumerate() {
        let keys = read.keys();
        let prev = keys
            .read(&parent, serde_json::from_value(before[i].clone()).unwrap())
            .unwrap();
        let now = keys
            .read(
                &candidate,
                serde_json::from_value(after[i].clone()).unwrap(),
            )
            .unwrap();
        assert_eq!(
            read.account_balance(&keys, &prev).unwrap(),
            u128::from(before_values[i])
        );
        assert_eq!(
            read.account_balance(&keys, &now).unwrap(),
            u128::from(after_values[i])
        );
        let (_, mined, dividend) = receipt
            .payouts
            .iter()
            .find(|r| r.0 == read.operator)
            .copied()
            .unwrap_or((read.operator, 0, 0));
        let mut owner_reward = 0;
        if i == 0 {
            owner_reward = receipt.owner_reward;
            assert!(owner_reward > 0);
        }
        if i == 1 {
            assert!(mined > 0);
        }
        if i == 2 {
            assert!(dividend > 0);
        }
        assert_eq!(
            after_values[i] - before_values[i],
            owner_reward + mined + dividend
        );
        roles.push(json!({"role":(["owner","miner","validator"][i]),"cold":hex::encode(read.cold),"operator":hex::encode(read.operator),
            "before":before[i],"after":after[i],"expected":{"mining":mined,"grossDividend":dividend,
                "ownerReward":owner_reward,"before":before_values[i],"after":after_values[i]}}));
    }
    ext.execute_with(|| {
        subnets::dispatch(
            &owner,
            &genesis.0,
            400002,
            &SubnetCall::Transfer {
                id: asset.clone(),
                to: miner,
                amount: 1,
            },
        )
        .unwrap()
    });
    ext.commit_all().unwrap();
    let successor = header(400002, candidate.hash(), *ext.backend.root());
    let final_values = values(&mut ext);
    assert_eq!(final_values[1], after_values[1] + 1);
    assert_eq!(final_values[0], after_values[0] - 1);
    if let Some(dir) = std::env::var_os("SILT_SCP_WALLET_FIXTURE_DIR") {
        let successor_file = Path::new(&dir).join("runtime-successor.json");
        assert!(!successor_file.exists());
        fs::write(successor_file,serde_json::to_vec_pretty(&json!({"height":400002,"value":hex::encode(successor.hash()),"parent":hex::encode(candidate.hash()),"header":successor,
            "action":"FRAME subnet owner transfers one grain of SCPT to miner","ownerAfter":final_values[0],"minerAfter":final_values[1]})).unwrap()).unwrap();
        let output = Path::new(&dir).join("runtime-payout.json");
        assert!(!output.exists());
        fs::write(output,serde_json::to_vec_pretty(&json!({"scope":"v38 FRAME native runtime dispatch with initialized private state and fixture headers",
        "genesis":hex::encode(genesis),"terminal":hex::encode(parent.hash()),"candidate":hex::encode(candidate.hash()),
        "asset":"SCPT","height":400001,"parent":parent,"header":candidate,"roles":roles,
        "register":r,"ownerStart":r,"minerAndValidatorEnrollment":r,"stake":399994,"grade":399998,"settledThrough":receipt.through,
        "gradeRow":[[1,u16::MAX]],"issued":receipt.issued})).unwrap()).unwrap();
    }
}
