use super::*;
use crate::subnets::{Admission, Assignment, Output, Policy, Rules, Split, SubnetCall, GRAIN_UNIT};
use crate::{
    Action, EconomicCall, EconomyEnabled, FeePayment, Free, Genesis, SignedTx, TerminalPow,
};
use silt_consensus::Signer;

const NETWORK: [u8; 32] = [61; 32];
fn signed(who: &Signer, nonce: u64, fee: FeePayment, call: ServiceCall) -> SignedTx {
    let action = Action::Paid {
        fee,
        call: EconomicCall::Service(call),
    };
    let auth = who.sign_action(&NETWORK, &(nonce, &action).encode());
    SignedTx {
        action,
        nonce,
        auth,
    }
}
fn apply(height: u32, tx: &SignedTx) -> Result<bool, String> {
    crate::apply_tx(&NETWORK, &Genesis::default(), height, tx)?;
    Ok(crate::economy::receipts().last().unwrap().error.is_none())
}

fn fund_service_actors(provider: &Signer, buyer: &Signer, asset: &AssetId) {
    crate::add_balance(&provider.account(), 2 * GRAIN_UNIT).unwrap();
    let rules = Rules {
        policy: Policy::Dot,
        admission: Admission::Open,
        split: Split {
            miner: 10_000,
            owner: 0,
            reviewers: 0,
        },
    };
    let input: BoundedVec<i32, ConstU32<64>> = vec![1].try_into().unwrap();
    let call = |who: &Signer, h, c| subnets::dispatch(&who.account(), &NETWORK, h, &c).unwrap();
    call(
        provider,
        1,
        SubnetCall::Register {
            id: asset.clone(),
            rules,
            fixed: true,
            lot_size: 1000,
            max_burn: GRAIN_UNIT,
            bootstrap_miner: None,
        },
    );
    call(
        provider,
        2,
        SubnetCall::Open {
            id: asset.clone(),
            version: 1,
            worker: buyer.account(),
            deadline: 4,
            bounty: 0,
            fee_per_vote: 0,
            assignment: Assignment::Dot {
                left: input.clone(),
                right: input,
            },
        },
    );
    call(
        buyer,
        3,
        SubnetCall::Submit {
            id: asset.clone(),
            task: 1,
            output: Output::Integer(1),
        },
    );
}

#[test]
fn same_order_delivery_and_refund_in_both_orders_on_both_sides_of_deadline() {
    let provider = Signer::from_seed(&[1; 32]);
    let buyer = Signer::from_seed(&[2; 32]);
    let asset: AssetId = b"VEC".to_vec().try_into().unwrap();
    let offer = object_id(&NETWORK, &provider.account(), 0, false);
    let order = object_id(&NETWORK, &buyer.account(), 0, true);
    let commitment: Commitment = vec![7; 48].try_into().unwrap();
    let mut before = sp_io::TestExternalities::default();
    before.execute_with(|| {
        EconomyEnabled::<Runtime>::put(true);
        TerminalPow::<Runtime>::put([3; 32]);
        fund_service_actors(&provider, &buyer, &asset);
        assert_eq!(
            apply(
                4,
                &signed(
                    &provider,
                    0,
                    FeePayment::Native,
                    ServiceCall::Publish {
                        asset: asset.clone(),
                        terms: commitment.clone(),
                        endpoint: b"local".to_vec().try_into().unwrap(),
                        price: 1,
                        window: 2,
                        sponsorship: 3 * BASE_FEE
                    }
                )
            ),
            Ok(true)
        );
        assert_eq!(
            apply(
                5,
                &signed(
                    &buyer,
                    0,
                    FeePayment::Service,
                    ServiceCall::Buy {
                        offer,
                        request: commitment.clone(),
                        max_price: 1,
                        valid_until: 5
                    }
                )
            ),
            Ok(true)
        );
        assert_eq!(purchase(&order).unwrap().deadline, 7);
    });
    before.commit_all().unwrap();
    let (snapshot, root) = before.into_raw_snapshot();
    let proof = buyer.sign_action(&NETWORK, &acceptance(&order, &commitment));
    let deliver = signed(
        &provider,
        1,
        FeePayment::Native,
        ServiceCall::Deliver {
            order,
            result: commitment.clone(),
            buyer_acceptance: proof,
        },
    );
    let refund = signed(
        &buyer,
        1,
        FeePayment::Service,
        ServiceCall::Refund { order },
    );
    for height in [7, 8] {
        let mut expected_root = None;
        for refund_first in [false, true] {
            let mut stored = sp_io::TestExternalities::from_raw_snapshot(
                snapshot.clone(),
                root,
                Default::default(),
            );
            stored.execute_with(|| {
                crate::economy::begin_block();
                let liquid = Free::<Runtime>::get(provider.account());
                let buyer_tokens = subnets::balance(&asset, &buyer.account());
                let sequence = if refund_first {
                    [&refund, &deliver]
                } else {
                    [&deliver, &refund]
                };
                let mut successes = 0;
                for tx in sequence {
                    let result = apply(height, tx);
                    if tx == &refund && height == 7 {
                        assert!(result.is_err()); // The provider reserve never pays for an invalid refund.
                    } else {
                        let success = result.unwrap();
                        assert_eq!(success, (tx == &deliver) == (height == 7));
                        successes += u32::from(success);
                    }
                }
                assert_eq!(successes, 1);
                assert!(purchase(&order).is_none());
                assert_eq!(token_escrow(&asset), 0);
                assert_eq!(native_escrow(), BASE_FEE);
                assert_eq!(Offers::get(offer).unwrap().sponsorship, BASE_FEE);
                assert_eq!(Free::<Runtime>::get(buyer.account()), 0);
                assert_eq!(
                    subnets::balance(&asset, &provider.account()),
                    u64::from(height == 7)
                );
                assert_eq!(
                    subnets::balance(&asset, &buyer.account()),
                    buyer_tokens + u64::from(height == 8)
                );
                // Timely fulfillment returns the unused purchase refund reserve.
                // At expiry the reserve pays the refund and the late provider
                // pays its own fee for an included failed delivery.
                assert_eq!(
                    Free::<Runtime>::get(provider.account()),
                    liquid - if height == 8 { BASE_FEE } else { 0 }
                );
                crate::subnets::audit(&asset, 0).unwrap();
                super::dispatch(
                    &provider.account(),
                    &NETWORK,
                    height,
                    &ServiceCall::Close { offer },
                    false,
                )
                .unwrap();
                assert_eq!(native_escrow(), 0);
                assert_eq!(
                    Free::<Runtime>::get(provider.account()),
                    liquid + if height == 7 { BASE_FEE } else { 0 }
                );
                // Receipt order reflects inclusion order; economic state is identical.
                crate::economy::begin_block();
                let after = sp_io::storage::root(sp_runtime::StateVersion::V1);
                if let Some(expected) = &expected_root {
                    assert_eq!(&after, expected);
                } else {
                    expected_root = Some(after);
                }
            });
        }
    }
}

#[cfg(feature = "private-fee-v38")]
#[test]
fn cold_prepaid_refund_rejects_early_and_duplicate_claims_without_charging() {
    sp_io::TestExternalities::default().execute_with(|| {
        EconomyEnabled::<Runtime>::put(true);
        crate::sdk::transactions::Enabled::<Runtime>::put(true);
        TerminalPow::<Runtime>::put(NETWORK);
        let provider_key = Signer::from_seed(&[81; 32]);
        let provider = provider_key.account();
        let buyer = Signer::from_seed(&[82; 32]);
        let buyer_id = buyer.account();
        let asset: AssetId = b"SCI".to_vec().try_into().unwrap();
        let order = object_id(&NETWORK, &buyer_id, 0, true);
        let old_reserve = 1_000_000_u64;
        let price = 17;
        let deadline = 7;
        fund_service_actors(&provider_key, &buyer, &asset);
        debit_free(&provider, old_reserve).unwrap();
        subnets::debit(&asset, &buyer_id, price).unwrap();
        let provider_free = Free::<Runtime>::get(provider);
        let buyer_tokens = subnets::balance(&asset, &buyer_id);
        // The order's v37 SCALE row contains the actual reservation, independent of the new fee.
        Purchases::insert(order, Purchase {
            offer: [4; 32], provider, buyer: buyer_id, asset: asset.clone(),
            price, request: vec![1; 48].try_into().unwrap(), deadline, refund_fee: old_reserve,
        });
        Sponsors::put(old_reserve);
        Escrow::insert(&asset, price);
        NextNonce::<Runtime>::insert(buyer_id, 1);
        let call = ServiceCall::Refund { order };
        let refund = signed(&buyer, 1, FeePayment::Service, call.clone());
        let reject = |height, tx: &SignedTx, reason: &str| {
            let root = sp_io::storage::root(sp_runtime::StateVersion::V1);
            assert_eq!(apply(height, tx), Err(reason.into()));
            assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), root);
        };
        reject(deadline - 1, &refund, "refund unavailable");
        reject(deadline, &refund, "refund unavailable");
        assert!(crate::economy::receipts().is_empty());
        assert_eq!((native_escrow(), token_escrow(&asset)), (old_reserve, price));
        assert_eq!(NextNonce::<Runtime>::get(buyer_id), 1);

        assert_eq!(apply(deadline + 1, &refund), Ok(true));
        let receipt = crate::economy::receipts().pop().unwrap();
        assert_eq!((receipt.account, receipt.nonce, receipt.fee), (buyer_id, 1, BASE_FEE));
        assert!(purchase(&order).is_none());
        assert_eq!((native_escrow(), token_escrow(&asset)), (0, 0));
        assert_eq!(Free::<Runtime>::get(provider), provider_free + old_reserve - BASE_FEE);
        assert_eq!(Free::<Runtime>::get(buyer_id), 0);
        assert_eq!(subnets::balance(&asset, &buyer_id), buyer_tokens + price);
        assert_eq!(NextNonce::<Runtime>::get(buyer_id), 2);

        reject(deadline + 2, &refund, "invalid account nonce");
        let duplicate = signed(&buyer, 2, FeePayment::Service, call);
        reject(deadline + 2, &duplicate, "unknown purchase");
        assert_eq!(crate::economy::receipts().len(), 1);
        assert_eq!(NextNonce::<Runtime>::get(buyer_id), 2);
        assert_eq!(Free::<Runtime>::get(provider) + receipt.fee, provider_free + old_reserve);
    });
}
