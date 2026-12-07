use super::*;
use crate::{
    economy::{EconomicCall, FeePayment},
    Runtime, RuntimeCall, SignedTx,
};
use frame_support::dispatch::{DispatchClass, GetDispatchInfo};
use silt_consensus::Signer;

fn signed_call(signer: &Signer, call: EpochCall) -> RuntimeCall {
    let action = crate::Action::Paid {
        fee: FeePayment::Native,
        call: EconomicCall::Epoch(call),
    };
    let tx = SignedTx {
        nonce: 0,
        auth: signer.sign_action(&[7; 32], &(0u64, &action).encode()),
        action,
    };
    RuntimeCall::SiltTransactions(crate::sdk::transactions::Call::submit { transaction: tx })
}

// Measure actual trie proofs for two legal operations on the largest two-lane
// Null roster. A historical lane may contain full rows from former permit holders.
#[test]
fn secondary_grade_and_child_call_cover_their_storage_proofs() {
    let mut ext = sp_io::TestExternalities::new_with_state_version(
        Default::default(),
        sp_core::storage::StateVersion::V1,
    );
    let signer = Signer::from_seed(&[77; 32]); // The replay's funded signer.
    let who = signer.account();
    let (id, grade, child) = ext.execute_with(|| {
        // The optional compiled replay overlays these records after VECTOR.
        let next_id = frame_support::storage::storage_prefix(b"SiltSubnets", b"LastNetuid");
        sp_io::storage::set(&next_id, &1u64.encode());
        let id = create(b"RESOURCE", Mode::Null, 10);
        dispatch(&who, 11, &EpochCall::Enroll { asset: id.clone() }).unwrap();
        dispatch(
            &account(99),
            12,
            &EpochCall::ScheduleMechanisms {
                asset: id.clone(),
                version: subnets::get(&id).unwrap().version,
                split: vec![32_768, 32_767].try_into().unwrap(),
            },
        )
        .unwrap();
        run(&id, 14).unwrap();
        let mut s = state(&id).unwrap();
        let n = mechanisms::roster_limit(&id, Mode::Null);
        let mut keys = vec![who];
        for i in 1..n {
            let account = sp_io::hashing::blake2_256(&i.to_le_bytes());
            s.add_member(Member {
                account,
                registered: 11,
                updated: 12,
                permitted: false,
                weights: Default::default(),
                bonds: Default::default(),
            })
            .unwrap();
            keys.push(account);
        }
        save(&id, &s);
        let links = |i: usize| -> children::Links {
            (1..=5)
                .map(|j| (u64::MAX / 5, keys[(i + j) % keys.len()]))
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        };
        for (i, key) in keys.iter().enumerate() {
            children::configure(&id, &s, key, key, Some(&links(i)), None).unwrap();
        }
        let mut dense: Weights = (0..n)
            .chain([BURN_UID])
            .map(|uid| (uid, 1))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        for member in s.members.iter_mut().flatten() {
            member.weights = dense.clone();
        }
        mechanisms::save_history(&id, 1, s, None);
        dense[0].1 = 2;
        let mut revised_links = links(0);
        revised_links[0].0 -= 1;
        (
            id.clone(),
            EpochCall::SetMechanismWeights {
                asset: id.clone(),
                mechanism: 1,
                weights: dense,
                version_key: 0,
            },
            EpochCall::SetChildren {
                asset: id,
                operator: who,
                children: revised_links,
            },
        )
    });
    ext.commit_all().unwrap();
    if let Some(path) = std::env::var_os("SILT_GRADING_FIXTURE") {
        let entries = ext.execute_with(|| {
            let mut entries = Vec::new();
            let last_reg =
                frame_support::storage::storage_prefix(b"SiltSubnets", b"LastRegistration");
            for pallet in [
                b"SiltSubnets".as_slice(),
                b"SiltEpochs",
                b"SiltDelegation",
                b"SiltDiscovery",
                b"SiltKeys",
            ] {
                let prefix = sp_io::hashing::twox_128(pallet);
                let mut cursor = prefix.to_vec();
                while let Some(key) = sp_io::storage::next_key(&cursor) {
                    if !key.starts_with(&prefix) {
                        break;
                    }
                    if key != last_reg {
                        entries.push((key.clone(), sp_io::storage::get(&key).unwrap().to_vec()));
                    }
                    cursor = key;
                }
            }
            entries
        });
        std::fs::write(path, (entries, [&grade, &child]).encode()).unwrap();
    }
    for call in [&grade, &child] {
        let wrapper = signed_call(&signer, call.clone());
        let (reservation, proof) = ext.execute_and_prove(|| {
            let info = wrapper.get_dispatch_info();
            frame_system::CheckWeight::<Runtime>::do_validate(&info, wrapper.encoded_size())
                .unwrap();
            dispatch(&who, 15, call).unwrap();
            info.call_weight.proof_size()
        });
        assert!(proof.encoded_size() as u64 <= reservation);
        std::println!(
            "{} proof {} bytes, reserved {} bytes",
            if matches!(call, EpochCall::SetChildren { .. }) {
                "children"
            } else {
                "secondary grade"
            },
            proof.encoded_size(),
            reservation
        );
    }
    ext.execute_with(|| {
        let mk = |grade| EpochCall::MechanismGrade {
            asset: id.clone(),
            mechanism: 1,
            grade,
        };
        let cost = |call: EpochCall| signed_call(&signer, call).get_dispatch_info().call_weight;
        let lane_commit = cost(mk(lane_grade::Grade::Commit {
            commit_hash: [1; 32],
        }));
        let primary_commit = cost(EpochCall::CommitWeights {
            asset: id.clone(),
            commit_hash: [1; 32],
        });
        assert!(lane_commit.all_gt(primary_commit));
        let lane_plain = cost(grade);
        assert!(lane_commit.all_gt(lane_plain));
        let limits = <Runtime as frame_system::Config>::BlockWeights::get();
        assert_eq!(limits.max_block, crate::sdk::weights::BLOCK_LIMIT);
        assert!(lane_commit.all_lte(limits.get(DispatchClass::Normal).max_extrinsic.unwrap()));
    });
}

#[test]
fn ordinary_and_mandatory_proof_limits_hold_with_execution_time_remaining() {
    use frame_support::weights::Weight;
    use sp_runtime::transaction_validity::{InvalidTransaction, TransactionValidityError};
    let signer = Signer::from_seed(&[17; 32]);
    for (class, extra) in [
        (DispatchClass::Normal, 0),
        (DispatchClass::Normal, 1),
        (DispatchClass::Mandatory, 0),
        (DispatchClass::Mandatory, 1),
    ] {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset = create(b"PROOFLIMIT", Mode::Null, 10);
            let call = if class == DispatchClass::Mandatory {
                RuntimeCall::SiltTransactions(crate::sdk::transactions::Call::begin {
                    stage: crate::sdk::Stage::Pow(signer.account()),
                })
            } else {
                signed_call(
                    &signer,
                    EpochCall::CommitWeights {
                        asset,
                        commit_hash: [1; 32],
                    },
                )
            };
            let info = call.get_dispatch_info();
            let len = call.encoded_size();
            let (_, next_len) =
                frame_system::CheckWeight::<Runtime>::do_validate(&info, len).unwrap();
            let limits = <Runtime as frame_system::Config>::BlockWeights::get();
            assert!(limits.clone().validate().is_ok());
            let capacity = limits.get(class).max_total.unwrap().proof_size();
            let needed = info.total_weight().proof_size()
                + limits.get(class).base_extrinsic.proof_size()
                + len as u64;
            // Start the block meter one call short of its proof budget,
            // with no time booked, and then go one byte beyond that boundary.
            crate::System::register_extra_weight_unchecked(
                Weight::from_parts(0, capacity - needed + extra),
                class,
            );
            let before = crate::System::block_weight();
            let res = frame_system::CheckWeight::<Runtime>::do_prepare(&info, len, next_len);
            if extra == 0 {
                res.unwrap();
                assert_eq!(
                    crate::System::block_weight().get(class).proof_size(),
                    capacity
                );
            } else {
                assert_eq!(
                    res,
                    Err(TransactionValidityError::Invalid(
                        InvalidTransaction::ExhaustsResources
                    ))
                );
                assert_eq!(crate::System::block_weight(), before);
            }
        });
    }
}

#[test]
fn pool_checks_individual_limits_and_ignores_previous_block_usage() {
    use sp_core::H256;
    use sp_runtime::transaction_validity::{
        InvalidTransaction, TransactionSource, TransactionValidity,
    };
    let signer = Signer::from_seed(&[22; 32]);
    let genesis = H256([7; 32]);
    let validate = |action: crate::Action| {
        // A future nonce goes into the pool waiting for its predecessor. It
        // still has to pass the caps that the block builder applies to each call.
        let nonce = 1u64;
        let tx = SignedTx {
            nonce,
            auth: signer.sign_action(&genesis.0, &(nonce, &action).encode()),
            action,
        };
        let args = (
            TransactionSource::External,
            crate::sdk::transaction_extrinsic(tx),
            genesis,
        )
            .encode();
        let bytes = crate::sdk::api::dispatch("TaggedTransactionQueue_validate_transaction", &args)
            .unwrap();
        <TransactionValidity as codec::DecodeAll>::decode_all(&mut &bytes[..]).unwrap()
    };
    sp_io::TestExternalities::default().execute_with(|| {
        frame_system::BlockSize::<Runtime>::put(u32::MAX);
        assert!(validate(crate::Action::Transfer {
            to: account(4),
            amount: 1
        })
        .is_ok());
        // Boundary metadata rather than constructing an out-of-profile roster.
        let asset = create(b"POOLMETER", Mode::Null, 10);
        EpochLoads::insert(
            &asset,
            Load {
                slots: 1,
                bytes: 32 * 1024 * 1024,
                null: true,
            },
        );
        let grade = crate::Action::Paid {
            fee: FeePayment::Native,
            call: EconomicCall::Epoch(EpochCall::CommitWeights {
                asset,
                commit_hash: [1; 32],
            }),
        };
        assert_eq!(
            validate(grade),
            Err(InvalidTransaction::ExhaustsResources.into())
        );
    });
}
