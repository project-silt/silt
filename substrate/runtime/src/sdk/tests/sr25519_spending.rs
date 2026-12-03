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
