use super::*;
use crate::{
    apply_block, economy::receipts, genesis_storage, Action, EconomicCall, FeePayment, Genesis,
    NextNonce, Payload, SignedTx, BASE_FEE,
};
use silt_consensus::Signer;

const GENESIS_HASH: [u8; 32] = [9; 32];

fn sign(signer: &Signer, nonce: u64, action: Action) -> SignedTx {
    let auth = signer.sign_action(&GENESIS_HASH, &(nonce, &action).encode());
    SignedTx {
        nonce,
        action,
        auth,
    }
}

struct Tip {
    height: u32,
    hash: [u8; 32],
}
impl Tip {
    fn append(&mut self, body: Payload) -> Result<()> {
        let height = self.height + 1;
        let header = apply_block(&GENESIS_HASH, &self.hash, height, &body)?;
        self.hash = header.hash().into();
        self.height = height;
        Ok(())
    }
    fn transactions(&mut self, txs: Vec<SignedTx>) -> Result<()> {
        self.append(Payload::PosTransactions { txs })
    }
}

fn owner_actions(owner: &Signer, calls: Vec<EconomicCall>) -> Vec<SignedTx> {
    let nonce = NextNonce::<Runtime>::get(owner.account());
    calls
        .into_iter()
        .enumerate()
        .map(|(i, call)| {
            sign(
                owner,
                nonce + i as u64,
                Action::Paid {
                    fee: FeePayment::Native,
                    call,
                },
            )
        })
        .collect()
}

fn open_market(owner: Account, id: &AssetId, lot_size: u64) -> Vec<EconomicCall> {
    let coord: BoundedVec<i32, ConstU32<64>> = vec![2].try_into().unwrap();
    [
        SubnetCall::Register {
            id: id.clone(),
            rules: Rules {
                policy: Policy::Dot,
                admission: Admission::Open,
                split: Split {
                    miner: 10_000,
                    reviewers: 0,
                    owner: 0,
                },
            },
            fixed: true,
            lot_size,
            max_burn: 2 * GRAIN_UNIT,
            bootstrap_miner: None,
        },
        SubnetCall::Open {
            id: id.clone(),
            version: 1,
            worker: owner,
            deadline: 20,
            bounty: 0,
            fee_per_vote: 0,
            assignment: Assignment::Dot {
                left: coord.clone(),
                right: coord,
            },
        },
        SubnetCall::Submit {
            id: id.clone(),
            task: 1,
            output: Output::Integer(4),
        },
    ]
    .into_iter()
    .map(EconomicCall::Subnet)
    .collect()
}

fn maker(asset: &AssetId, side: Side, quantity: u64, price: u64) -> EconomicCall {
    EconomicCall::Market(MarketCall::Place {
        asset: asset.clone(),
        side,
        quantity,
        price,
    })
}

#[test]
fn competing_signed_fees_then_quoted_invoice_settle_once_on_pos_history() {
    let spec = Genesis {
        pow_blocks: 8,
        snapshot_height: 6,
        bootstrap_height: 3,
        anchored_launch: true,
        pow_bootstrap_recovery: false,
        bootstrap_ratification: false,
        economy: true,
        mining_start_ms: 0,
        session_upgrade_at: 0,
        sessions: false,
        difficulty: 1,
        seats: 1,
        min_signers: 1,
        min_signing_stake: 5,
        min_self_bond: 5,
        maturity: 1,
    };
    let owner = Signer::from_seed(&[31; 32]);
    let first = Signer::from_seed(&[32; 32]);
    let second = Signer::from_seed(&[33; 32]);
    sp_io::TestExternalities::new(genesis_storage(&spec).unwrap()).execute_with(|| {
        let mut tip = Tip {
            height: 0,
            hash: GENESIS_HASH,
        };
        for height in 1..=8 {
            let txs = if height == 2 {
                vec![sign(
                    &owner,
                    0,
                    Action::Bond {
                        amount: GRAIN_UNIT / 10,
                    },
                )]
            } else {
                vec![]
            };
            tip.append(Payload::Pow {
                miner: owner.account(),
                txs,
            })
            .unwrap();
        }
        tip.append(Payload::Pos).unwrap();
        for _ in 10..=16 {
            tip.transactions(vec![]).unwrap();
        }
        let vec = AssetId::try_from(b"VEC".to_vec()).unwrap();
        let edit = AssetId::try_from(b"EDIT".to_vec()).unwrap();
        let mut setup = open_market(owner.account(), &vec, 1_000);
        setup.extend(open_market(owner.account(), &edit, 10));
        for to in [first.account(), second.account()] {
            setup.push(EconomicCall::Subnet(SubnetCall::Transfer {
                id: vec.clone(),
                to,
                amount: 1_000_000,
            }));
        }
        setup.push(maker(&vec, Side::Buy, 500_000, BASE_FEE / 500));
        setup.push(maker(&vec, Side::Buy, 2_000, 20));
        tip.transactions(owner_actions(&owner, setup)).unwrap();
        assert!(
            receipts().iter().all(|r| r.error.is_none()),
            "{:?}",
            receipts()
        );
        let invoice = EconomicCall::Market(MarketCall::PathPay {
            sell: vec.clone(),
            buy: edit.clone(),
            recipient: OTHER,
            max_input: 1000,
            min_output: 25,
            valid_until: 19,
        });
        let limits = BookFee {
            asset: vec.clone(),
            min_price: BASE_FEE / 500,
            max_tokens: 500_000,
            max_change: Some(0),
            valid_until: 19,
        };
        let offer = Action::Paid {
            fee: FeePayment::Book(limits),
            call: invoice,
        };
        let a = sign(&first, 0, offer.clone());
        let b = sign(&second, 0, offer);
        for worker in [&first, &second] {
            assert_eq!(Free::<Runtime>::get(worker.account()), 0);
        }
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        // The second tx cannot prepay. Importing the pair is invalid and its
        // speculative changes, including the first tx, disappear.
        assert!(tip.transactions(vec![a.clone(), b.clone()]).is_err());
        assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
        let selected = with_transaction_opaque_err(|| {
            TransactionOutcome::Rollback(crate::preview_pos_actions(
                &GENESIS_HASH,
                [&a, &b].into_iter(),
                false,
            ))
        })
        .unwrap()
        .unwrap();
        assert_eq!(selected, vec![a]);
        let validator_before = Free::<Runtime>::get(owner.account());
        tip.transactions(selected).unwrap();
        let report = receipts();
        assert_eq!(report.len(), 1);
        assert!(core::str::from_utf8(report[0].error.as_ref().unwrap())
            .unwrap()
            .contains("asks"));
        assert_eq!(
            (report[0].fee, report[0].asset_sold, report[0].native_change),
            (BASE_FEE, 500_000, 0)
        );
        assert_eq!(
            Free::<Runtime>::get(owner.account()),
            validator_before + crate::subsidy(18) + BASE_FEE
        );
        assert_eq!(NextNonce::<Runtime>::get(first.account()), 1);
        assert_eq!(NextNonce::<Runtime>::get(second.account()), 0);
        assert_eq!(native_escrow(), 40);
        assert_eq!(subnets::balance(&edit, &OTHER), 0);
        assert_eq!(subnets::balance(&vec, &first.account()), 500_000);
        // The same still-valid tx from the losing payer now has genuine depth
        // for its fee and both business legs. Quotes consumed by the first tx
        // did not reserve the later replacement order.
        let mut child = owner_actions(
            &owner,
            vec![
                maker(&vec, Side::Buy, 500_000, BASE_FEE / 500),
                maker(&edit, Side::Sell, 20, 3),
                maker(&edit, Side::Sell, 20, 5),
            ],
        );
        child.push(b.clone());
        tip.transactions(child).unwrap();
        let report = receipts();
        assert!(report.iter().all(|r| r.error.is_none()), "{report:?}");
        assert_eq!(report.last().unwrap().asset_sold, 500_000);
        assert_eq!(NextNonce::<Runtime>::get(second.account()), 1);
        assert_eq!(subnets::balance(&vec, &second.account()), 499_000);
        assert_eq!(subnets::balance(&edit, &OTHER), 25);
        assert_eq!(subnets::balance(&edit, &second.account()), 5);
        assert_eq!(Free::<Runtime>::get(second.account()), 9);
        assert_eq!(native_escrow(), 20);
        let after = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(tip.transactions(vec![b]).is_err());
        assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), after);
        audit_markets(&[&vec, &edit]);
    })
}
