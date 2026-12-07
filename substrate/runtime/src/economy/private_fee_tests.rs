use super::*;
use crate::{apply_tx_with_outcome, EconomyEnabled, Free, NextNonce};
use silt_consensus::Signer;

const NETWORK: [u8; 32] = [86; 32];

fn signed(signer: &Signer, nonce: u64, fee: FeePayment, call: EconomicCall) -> SignedTx {
    let action = Action::Paid { fee, call };
    SignedTx {
        auth: signer.sign_action(&NETWORK, &(nonce, &action).encode()),
        action,
        nonce,
    }
}

fn apply(height: u32, tx: &SignedTx) -> Result<(u64, bool), String> {
    apply_tx_with_outcome(&NETWORK, &Genesis::default(), height, tx)
}

fn rejected_without_writes(height: u32, tx: &SignedTx, reason: &str) {
    let root = sp_io::storage::root(sp_runtime::StateVersion::V1);
    assert_eq!(apply(height, tx), Err(reason.into()));
    assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), root);
}

#[test]
fn cold_grant_rejections_failed_dispatch_and_repeated_revoke_reconcile_at_v38() {
    sp_io::TestExternalities::default().execute_with(|| {
        EconomyEnabled::<Runtime>::put(true);
        crate::sdk::transactions::Enabled::<Runtime>::put(true);
        TerminalPow::<Runtime>::put(NETWORK);
        let owner = Signer::from_seed(&[32; 32]);
        let worker = Signer::from_seed(&[33; 32]);
        let sponsor = owner.account();
        let signer = worker.account();
        let liquid = 4 * BASE_FEE;
        let old = HISTORICAL_BASE_FEE;
        add_balance(&sponsor, liquid + 2 * old).unwrap();
        debit_free(&sponsor, 2 * old).unwrap();
        let transfer = EconomicCall::Transfer {
            to: sponsor,
            amount: 1,
        };
        let payment = FeePayment::Grant { sponsor };
        // V37 only persisted the signed call hash/expiry and the total escrow.
        for nonce in [0, 1] {
            let key = (sponsor, signer, nonce);
            Grants::insert(key, (call_hash(&transfer), 7));
            assert!(!GrantReserves::contains_key(key));
        }
        GrantEscrow::put(2 * old);

        let wrong_call = EconomicCall::Transfer {
            to: sponsor,
            amount: 2,
        };
        let wrong = signed(&worker, 0, payment.clone(), wrong_call);
        rejected_without_writes(5, &wrong, "fee grant does not authorize this call");
        assert!(receipts().is_empty());
        assert_eq!(sponsor_escrow(), 2 * old);
        assert_eq!(NextNonce::<Runtime>::get(signer), 0);

        // The grant funds the fee. The worker lacks the grain needed for the transfer.
        let spend = signed(&worker, 0, payment.clone(), transfer.clone());
        assert_eq!(apply(6, &spend), Ok((BASE_FEE, false)));
        let receipt = receipts().pop().unwrap();
        assert_eq!(
            receipt.error.as_ref().unwrap().as_slice(),
            b"insufficient free balance"
        );
        assert_eq!(
            (receipt.account, receipt.nonce, receipt.fee),
            (signer, 0, BASE_FEE)
        );
        assert!(grant_terms(sponsor, signer, 0).is_none());
        assert_eq!(sponsor_escrow(), old);
        assert_eq!(Free::<Runtime>::get(sponsor), liquid + old - BASE_FEE);
        assert_eq!(Free::<Runtime>::get(signer), 0);
        assert_eq!(NextNonce::<Runtime>::get(signer), 1);
        rejected_without_writes(7, &spend, "invalid account nonce");

        let expired = signed(&worker, 1, payment, transfer);
        rejected_without_writes(8, &expired, "fee grant does not authorize this call");
        assert_eq!(sponsor_escrow(), old);
        let revoke = EconomicCall::Revoke {
            worker: signer,
            nonce: 1,
        };
        let close = signed(&owner, 0, FeePayment::Native, revoke.clone());
        assert_eq!(apply(9, &close), Ok((BASE_FEE, true)));
        assert!(grant_terms(sponsor, signer, 1).is_none());
        assert_eq!(sponsor_escrow(), 0);
        assert_eq!(
            Free::<Runtime>::get(sponsor),
            liquid + 2 * old - 2 * BASE_FEE
        );
        rejected_without_writes(10, &close, "invalid account nonce");
        rejected_without_writes(10, &expired, "missing fee grant");

        // A fresh native-paid revoke enters dispatch and pays once even though the grant is gone.
        let duplicate = signed(&owner, 1, FeePayment::Native, revoke);
        assert_eq!(apply(11, &duplicate), Ok((BASE_FEE, false)));
        let receipt = receipts().pop().unwrap();
        assert_eq!(receipt.error.unwrap().as_slice(), b"unknown fee grant");
        assert_eq!(sponsor_escrow(), 0);
        assert_eq!(
            (
                NextNonce::<Runtime>::get(sponsor),
                NextNonce::<Runtime>::get(signer)
            ),
            (2, 1)
        );
        assert_eq!(
            Free::<Runtime>::get(sponsor),
            liquid + 2 * old - 3 * BASE_FEE
        );
        assert_eq!(receipts().iter().map(|r| r.fee).sum::<u64>(), 3 * BASE_FEE);
    });
}
