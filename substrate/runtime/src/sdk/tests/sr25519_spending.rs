use super::*;
use account_auth::{sr25519_account, sr25519_action_payload};
use sp_core::{sr25519::Pair as SrPair, Pair};

fn sign(pair: &SrPair, genesis: &[u8; 32], nonce: u64, action: Action) -> SignedTx {
    let payload = sr25519_action_payload(genesis, &(nonce, &action).encode());
    SignedTx {
        action,
        nonce,
        auth: Vote {
            public_key: pair.public().0.to_vec(),
            signature: pair.sign(&payload).0.to_vec(),
        },
    }
}

#[cfg(not(feature = "quantum-accounts-v32"))]
#[test]
fn imported_account_spends_and_nominates_without_authorizing_consensus() {
    let (mut ext, genesis) = chain();
    let chain_signer = Signer::from_seed(&[31; 32]);
    let classic = SrPair::from_seed(&[17; 32]);
    let raw = classic.public().0;
    let ledger = sr25519_account(&raw);
    assert_ne!(ledger, raw);
    let transfer = Action::Transfer {
        to: raw,
        amount: 123,
    };
    let nominee = Action::Nominate {
        targets: vec![chain_signer.account()],
        amount: 100,
    };
    ext.execute_with(|| {
        let mut parent = genesis;
        for height in 1..=11 {
            let stage = if height <= 9 {
                Stage::Pow(chain_signer.account())
            } else {
                Stage::Pos
            };
            let next = match height {
                2 | 3 => {
                    let action = if height == 2 {
                        Action::Bond { amount: 100 }
                    } else {
                        Action::Transfer {
                            to: ledger,
                            amount: 4 * BASE_FEE,
                        }
                    };
                    let nonce = NextNonce::<Runtime>::get(chain_signer.account());
                    Some(SignedTx {
                        auth: chain_signer.sign_action(&genesis.0, &(nonce, &action).encode()),
                        nonce,
                        action,
                    })
                }
                4 => Some(sign(&classic, &genesis.0, 0, transfer.clone())),
                5 => Some(sign(&classic, &genesis.0, 1, nominee.clone())),
                _ => None,
            };
            if height == 4 {
                let check = |tx: SignedTx| validate(transaction_extrinsic(tx), parent);
                assert!(check(next.clone().unwrap()).is_ok());
                assert_eq!(account_auth::sr25519_public(&ledger), None);
                assert!(check(sign(&classic, &[0xff; 32], 0, transfer.clone())).is_err());
                let mut altered = next.clone().unwrap();
                altered.action = nominee.clone();
                assert!(check(altered).is_err());
                let mut short = next.clone().unwrap();
                short.auth.signature.pop();
                assert!(check(short).is_err());
                assert!(
                    check(sign(&classic, &genesis.0, 0, Action::Bond { amount: 100 })).is_err()
                );
            }
            parent = build(parent, height, stage, &chain_signer, next)
                .header
                .hash();
            if height == 4 {
                assert_eq!(Free::<Runtime>::get(raw), 123);
                assert_eq!(NextNonce::<Runtime>::get(raw), 0);
                assert_eq!(account_auth::sr25519_public(&ledger), Some(raw));
                assert_eq!(account_auth::sr25519_public(&raw), None);
                assert_eq!(NextNonce::<Runtime>::get(ledger), 1);
                assert_eq!(Free::<Runtime>::get(ledger), 3 * BASE_FEE - 123);
                assert!(validate(
                    transaction_extrinsic(sign(&classic, &genesis.0, 0, transfer.clone())),
                    parent
                )
                .is_err());
            }
        }
        assert_eq!(NextNonce::<Runtime>::get(ledger), 2);
        assert_eq!(Nominees::<Runtime>::get(ledger).unwrap().0, 100);
        assert!(!Bonds::<Runtime>::contains_key(ledger));
        assert_eq!(committee()[0].0, chain_signer.account());
        assert!(participation::credit(&ledger) > 0);
        assert!(consensus_state().pos_active);
    });
}

#[cfg(not(feature = "quantum-accounts-v32"))]
#[test]
fn classical_service_proof_is_bound_to_the_order_buyer_and_chain() {
    let (mut ext, genesis) = chain();
    let buyer = SrPair::from_seed(&[4; 32]);
    let result = vec![123; 48].try_into().unwrap();
    let order = [8; 32];
    let message = services::acceptance(&order, &result);
    let signature = buyer.sign(&sr25519_action_payload(&genesis.0, &message));
    let proof = Vote {
        public_key: buyer.public().0.to_vec(),
        signature: signature.0.to_vec(),
    };
    ext.execute_with(|| {
        assert_eq!(
            account_auth::verify(&genesis.0, &message, &proof),
            Ok(sr25519_account(&buyer.public().0))
        );
        assert!(account_auth::verify(&[9; 32], &message, &proof).is_err());
        assert!(account_auth::verify(
            &genesis.0,
            &services::acceptance(&[10; 32], &result),
            &proof
        )
        .is_err());
        // The independently encoded chain-signing rotation proof cannot be a classical credential.
        assert!(silt_consensus::verify_action(&genesis.0, &message, &proof).is_err());
        assert!(silt_consensus::verify_vote(
            &Proposal {
                genesis: genesis.0,
                parent: order,
                height: 1,
                hash: order
            },
            &proof
        )
        .is_err());
    });
}

#[cfg(all(feature = "key-migration-v31", not(feature = "quantum-accounts-v32")))]
#[test]
fn legacy_custody_can_offer_but_only_a_native_key_can_accept() {
    use crate::migration::{Call, Role};
    let (mut ext, genesis) = chain();
    ext.execute_with(|| {
        let from = SrPair::from_seed(&[131; 32]);
        let native = Signer::from_seed(&[132; 32]);
        let old = sr25519_account(&from.public().0);
        let asset: subnets::AssetId = b"KEY".to_vec().try_into().unwrap();
        let action = |call| Action::Paid {
            fee: FeePayment::Native,
            call: EconomicCall::Custody(call),
        };
        let give = action(Call::Offer {
            asset: asset.clone(),
            role: Role::SubnetOwner,
            successor: native.account(),
        });
        let claim = action(Call::Accept { asset, role: Role::SubnetOwner, previous: old });
        assert_eq!(account_auth::authenticate_tx(&genesis.0, &sign(&from, &genesis.0, 0, give)), Ok(old));
        assert!(account_auth::authenticate_tx(&genesis.0, &sign(&from, &genesis.0, 1, claim.clone())).is_err());
        let native_claim = SignedTx {
            auth: native.sign_action(&genesis.0, &(0u64, &claim).encode()),
            nonce: 0,
            action: claim,
        };
        assert_eq!(account_auth::authenticate_tx(&genesis.0, &native_claim), Ok(native.account()));
    });
}

#[cfg(feature = "quantum-accounts-v32")]
#[test]
fn quantum_genesis_rejects_valid_classical_spending_without_debiting_the_owner() {
    use sp_runtime::transaction_validity::{InvalidTransaction, TransactionValidityError};
    let (mut ext, genesis) = chain();
    let native = Signer::from_seed(&[25; 32]);
    let classic = SrPair::from_seed(&[17; 32]);
    let raw = classic.public().0;
    let ledger = sr25519_account(&raw);
    ext.execute_with(|| {
        assert_eq!(&*VERSION.spec_name, if cfg!(feature = "private-scp-v39") && !cfg!(feature = "mainnet-scp-v45") { "silt-scp-lab" } else { "silt-pq" });
        let expected = if cfg!(feature = "mainnet-scp-v45") { 46 } else if cfg!(feature = "private-scp-v45") { 45 } else if cfg!(feature = "private-scp-v44") { 44 } else if cfg!(feature = "private-scp-v43") { 43 }
            else if cfg!(feature = "private-scp-v42") { 42 }
            else if cfg!(feature = "private-scp-v41") { 41 }
            else if cfg!(feature = "private-scp-v40") { 40 }
            else if cfg!(feature = "private-scp-v39") { 39 }
            else if cfg!(feature = "private-fee-v38") { 38 }
            else if cfg!(feature = "pq-grades-v37") { 37 }
            else if cfg!(feature = "serving-v36") { 36 }
            else if cfg!(feature = "subnet-start-v35") { 35 }
            else if cfg!(feature = "staking-payee-v34") { 34 }
            else if cfg!(feature = "aligned-slots-v33") { 33 } else { 32 };
        assert_eq!(VERSION.spec_version, expected);
        let parent = build(genesis, 1, Stage::Pow(native.account()), &native, None)
            .header
            .hash();
        let funding = Action::Transfer {
            to: ledger,
            amount: 4 * BASE_FEE,
        };
        let funded = SignedTx {
            auth: native.sign_action(&genesis.0, &(0u64, &funding).encode()),
            action: funding,
            nonce: 0,
        };
        let parent = build(
            parent,
            2,
            Stage::Pow(native.account()),
            &native,
            Some(funded),
        )
        .header
        .hash();
        assert_eq!(Free::<Runtime>::get(ledger), 4 * BASE_FEE);
        for action in [
            Action::Transfer {
                to: native.account(),
                amount: 1,
            },
            Action::Nominate {
                targets: vec![native.account()],
                amount: 100,
            },
            Action::Bond { amount: 100 },
        ] {
            let bad = sign(&classic, &genesis.0, 0, action);
            let bytes = sr25519_action_payload(&genesis.0, &(0u64, &bad.action).encode());
            assert!(SrPair::verify(
                &sp_core::sr25519::Signature::from_raw(
                    bad.auth.signature.as_slice().try_into().unwrap()
                ),
                &bytes,
                &classic.public()
            ));
            let xt = transaction_extrinsic(bad);
            assert!(matches!(
                validate(xt, parent),
                Err(TransactionValidityError::Invalid(
                    InvalidTransaction::BadProof
                ))
            ));
        }
        assert_eq!(Free::<Runtime>::get(ledger), 4 * BASE_FEE);
        assert_eq!(NextNonce::<Runtime>::get(ledger), 0);
        assert_eq!(account_auth::sr25519_public(&ledger), None);
        assert!(!account_auth::matches_weight_hotkey(&raw, &ledger));
        assert!(account_auth::matches_weight_hotkey(
            &native.account(),
            &native.account()
        ));
    });
}

#[cfg(feature = "quantum-accounts-v32")]
#[test]
fn service_buyer_approval_also_requires_ml_dsa() {
    let (mut ext, genesis) = chain();
    let buyer = SrPair::from_seed(&[42; 32]);
    let native = Signer::from_seed(&[41; 32]);
    let result = vec![123; 48].try_into().unwrap();
    let message = services::acceptance(&[8; 32], &result);
    let signature = buyer.sign(&sr25519_action_payload(&genesis.0, &message));
    let approval = Vote {
        public_key: buyer.public().0.to_vec(),
        signature: signature.0.to_vec(),
    };
    ext.execute_with(|| {
        assert!(account_auth::verify(&genesis.0, &message, &approval).is_err());
        let native_approval = native.sign_action(&genesis.0, &message);
        assert_eq!(
            account_auth::verify(&genesis.0, &message, &native_approval),
            Ok(native.account())
        );
        assert!(account_auth::verify(&[11; 32], &message, &native_approval).is_err());
    });
}
