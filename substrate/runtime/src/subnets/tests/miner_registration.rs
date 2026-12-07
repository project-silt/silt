use super::*;

#[test]
fn miner_can_enroll_before_start_and_his_hotkey_cannot_authorize_owner_start() {
    setup(|| {
        let r = REGISTERED_AT;
        register_network(OWNER, WORKER, r, u64::MAX).unwrap();
        let asset = id("SN-1");
        // Silt's linked-participant call requires a proposal signed by the coldkey.
        let register_uid = SubnetCall::RegisterUid {
            id: asset.clone(),
            version: 1,
            proof_nonce: None,
            coldkey: Some(BUYER),
            max_admission: 0,
        };
        rejected_without_writes(|| dispatch(&A, &GENESIS, r + 1, &register_uid));
        let proposal = epochs::EpochCall::PrepareHotkey {
            asset: asset.clone(),
            hotkey: A,
            operator: None,
        };
        epochs::dispatch(&BUYER, r + 1, &proposal).unwrap();
        rejected_without_writes(|| dispatch(&BUYER, &GENESIS, r + 2, &register_uid));
        rejected_without_writes(|| dispatch(&B, &GENESIS, r + 2, &register_uid));
        dispatch(&A, &GENESIS, r + 2, &register_uid).unwrap();
        rejected_without_writes(|| dispatch(&A, &GENESIS, r + 3, &register_uid));
        let neurons = epochs::discovery::neurons(&asset).unwrap();
        assert_eq!(neurons.len(), 2);
        assert_eq!(
            (neurons[1].uid, neurons[1].coldkey, neurons[1].hotkey),
            (1, BUYER, A)
        );
        assert_eq!(schedule(1, r + 3).unwrap().first_emission_block, None);
        rejected_without_writes(|| start(A, r + 3, 1));
    });
}

#[test]
fn coldkey_only_miner_registration_checks_associations_subnet_version_and_duplicates_before_charging(
) {
    setup(|| {
        let r = REGISTERED_AT;
        register_network(OWNER, WORKER, r, GRAIN_UNIT).unwrap();
        let enroll = |cold, netuid, hotkey, version, max_burn| {
            dispatch(
                &cold,
                &GENESIS,
                r,
                &SubnetCall::BurnedRegister {
                    netuid,
                    hotkey,
                    version,
                    max_burn,
                },
            )
        };
        rejected_without_writes(|| enroll(BUYER, 999, A, 1, 0));
        rejected_without_writes(|| enroll(BUYER, 1, A, 2, 0));
        rejected_without_writes(|| enroll(BUYER, 1, WORKER, 1, 0));
        enroll(BUYER, 1, A, 1, 0).unwrap();
        rejected_without_writes(|| enroll(BUYER, 1, A, 1, 0));
        let before = get(&id("SN-1")).unwrap();
        register_network(OWNER, WORKER, r, 2 * GRAIN_UNIT).unwrap();
        rejected_without_writes(|| enroll(C, 2, A, 1, 0));
        enroll(BUYER, 2, A, 1, 0).unwrap();
        for name in ["SN-1", "SN-2"] {
            let rows = epochs::discovery::neurons(&id(name)).unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!(
                (rows[1].uid, rows[1].coldkey, rows[1].hotkey),
                (1, BUYER, A)
            );
        }
        assert_eq!(get(&id("SN-1")).unwrap(), before);
        assert_eq!(NativeBurned::<Runtime>::get(), 3 * GRAIN_UNIT);
        assert_eq!(schedule(1, r).unwrap().first_emission_block, None);
    });
}

#[test]
fn miner_admission_debits_only_the_authorizing_coldkey_in_the_quoted_currency() {
    for currency in [FeeAsset::Silt, FeeAsset::Subnet] {
        setup(|| {
            let r = REGISTERED_AT;
            register_network(OWNER, WORKER, r, GRAIN_UNIT).unwrap();
            let asset = id("TOLL");
            let mut rules = get(&id("SN-1")).unwrap().rules;
            let fee = 17;
            rules.admission = Admission::Fee {
                asset: currency,
                amount: fee,
                capacity: Some(4),
            };
            let named = SubnetCall::RegisterNamedNetwork {
                hotkey: WORKER,
                id: asset.clone(),
                rules,
                fixed: false,
                lot_size: 1,
                max_burn: 2 * GRAIN_UNIT,
            };
            dispatch(&OWNER, &GENESIS, r, &named).unwrap();
            let action = |max_burn| SubnetCall::BurnedRegister {
                netuid: 2,
                hotkey: A,
                version: 1,
                max_burn,
            };
            rejected_without_writes(|| dispatch(&BUYER, &GENESIS, r + 1, &action(fee)));
            // Alpha for this branch comes from a settled epoch, then from an ordinary transfer.
            start(OWNER, r, 2).unwrap();
            let height = r - 2 + epochs::state(&asset).unwrap().config.tempo;
            epochs::on_height(height).unwrap();
            let native_before = Free::<Runtime>::get(OWNER);
            match currency {
                FeeAsset::Silt => Free::<Runtime>::insert(BUYER, fee),
                FeeAsset::Subnet => dispatch(
                    &OWNER,
                    &GENESIS,
                    height,
                    &SubnetCall::Transfer {
                        id: asset.clone(),
                        to: BUYER,
                        amount: fee,
                    },
                )
                .unwrap(),
            }
            let alpha_before = balance(&asset, &OWNER);
            rejected_without_writes(|| dispatch(&BUYER, &GENESIS, height, &action(fee - 1)));
            dispatch(&BUYER, &GENESIS, height, &action(fee)).unwrap();
            rejected_without_writes(|| dispatch(&BUYER, &GENESIS, height, &action(fee)));
            assert_eq!(
                Free::<Runtime>::get(OWNER),
                native_before + if currency == FeeAsset::Silt { fee } else { 0 }
            );
            assert_eq!(
                balance(&asset, &OWNER),
                alpha_before + if currency == FeeAsset::Subnet { fee } else { 0 }
            );
            assert_eq!(
                (Free::<Runtime>::get(BUYER), balance(&asset, &BUYER)),
                (0, 0)
            );
            assert_eq!((Free::<Runtime>::get(A), balance(&asset, &A)), (0, 0));
            assert_eq!(NativeBurned::<Runtime>::get(), 3 * GRAIN_UNIT);
            assert!(admitted(&asset, &A));
        });
    }
}

#[test]
fn coldkey_enrollment_keeps_pending_key_proposals_and_requires_existing_proof_admission() {
    setup(|| {
        let r = REGISTERED_AT;
        register_network(OWNER, WORKER, r, GRAIN_UNIT).unwrap();
        let asset = id("PROOF");
        let mut rules = get(&id("SN-1")).unwrap().rules;
        rules.admission = Admission::Pow {
            bits: 1,
            capacity: Some(3),
        };
        let named = SubnetCall::RegisterNamedNetwork {
            id: asset.clone(),
            hotkey: WORKER,
            rules,
            fixed: false,
            lot_size: 1,
            max_burn: 2 * GRAIN_UNIT,
        };
        dispatch(&OWNER, &GENESIS, r, &named).unwrap();
        let enroll = SubnetCall::BurnedRegister {
            netuid: 2,
            hotkey: A,
            version: 1,
            max_burn: u64::MAX,
        };
        rejected_without_writes(|| dispatch(&BUYER, &GENESIS, r + 1, &enroll));
        let proof = (0..1024)
            .find(|nonce| admission_hash(&GENESIS, &asset, &A, 1, 0, *nonce)[0] < 128)
            .expect("one-bit local registration proof");
        let join = SubnetCall::Join {
            id: asset.clone(),
            version: 1,
            proof_nonce: Some(proof),
        };
        dispatch(&A, &GENESIS, r + 1, &join).unwrap();
        let prepare = epochs::EpochCall::PrepareHotkey {
            asset: asset.clone(),
            hotkey: A,
            operator: None,
        };
        epochs::dispatch(&BUYER, r + 1, &prepare).unwrap();
        rejected_without_writes(|| dispatch(&BUYER, &GENESIS, r + 2, &enroll));
        epochs::dispatch(
            &BUYER,
            r + 2,
            &epochs::EpochCall::CancelHotkey {
                asset: asset.clone(),
            },
        )
        .unwrap();
        dispatch(&BUYER, &GENESIS, r + 3, &enroll).unwrap();
        let rows = epochs::discovery::neurons(&asset).unwrap();
        assert_eq!(
            (rows[1].uid, rows[1].coldkey, rows[1].hotkey),
            (1, BUYER, A)
        );
    });
}

#[test]
fn new_single_account_enrollments_and_coldkey_enrollments_share_work_key_ownership() {
    setup(|| {
        let r = REGISTERED_AT;
        register_network(OWNER, OWNER, r, GRAIN_UNIT).unwrap();
        register_network(OWNER, OWNER, r, 2 * GRAIN_UNIT).unwrap();
        let first = id("SN-1");
        let second = id("SN-2");
        let enroll = |asset: &AssetId| epochs::EpochCall::Enroll {
            asset: asset.clone(),
        };
        let linked = |cold, netuid, hotkey| {
            dispatch(
                &cold,
                &GENESIS,
                r,
                &SubnetCall::BurnedRegister {
                    netuid,
                    hotkey,
                    version: 1,
                    max_burn: 0,
                },
            )
        };
        linked(BUYER, 1, A).unwrap();
        rejected_without_writes(|| epochs::dispatch(&A, r, &enroll(&second)));
        linked(BUYER, 2, A).unwrap();
        epochs::dispatch(&B, r, &enroll(&first)).unwrap();
        rejected_without_writes(|| linked(BUYER, 2, B));
        epochs::dispatch(&B, r, &enroll(&second)).unwrap();
        for asset in [&first, &second] {
            let neurons = epochs::discovery::neurons(asset).unwrap();
            assert!(neurons
                .iter()
                .any(|row| row.hotkey == A && row.coldkey == BUYER));
            assert!(neurons
                .iter()
                .any(|row| row.hotkey == B && row.coldkey == B));
        }
    });
}
