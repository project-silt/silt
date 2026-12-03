use super::*;
use delegation::DelegationCall;

const PRINCIPAL: u64 = 125_000_000;
const DIVIDEND: u64 = 500_000_000;

fn stake(id: &AssetId, who: u8, height: u32) -> Result<()> {
    delegation::dispatch(
        &account(who),
        height,
        &DelegationCall::Stake {
            asset: id.clone(),
            validator: account(1),
            amount: PRINCIPAL,
        },
    )
}

fn exit(id: &AssetId, who: u8, height: u32, amount: Option<u64>) -> Result<()> {
    delegation::dispatch(
        &account(who),
        height,
        &DelegationCall::Withdraw {
            asset: id.clone(),
            validator: account(1),
            amount,
        },
    )
}

fn liquid(id: &AssetId, who: u8) -> u64 {
    subnets::balance(id, &account(who))
}

fn position(id: &AssetId, who: u8) -> delegation::Position {
    delegation::position(id, &account(who), &account(1))
}

fn gamma() -> AssetId {
    let id = create(b"GAMMA", Mode::Null, 10);
    enroll(&id, 1, 11);
    delegation::dispatch(
        &account(1),
        11,
        &DelegationCall::SetCommission {
            asset: id.clone(),
            take: 0,
        },
    )
    .unwrap();
    run(&id, 14).unwrap();
    exit(&id, 1, 15, None).unwrap();
    for to in [2, 3, 4] {
        subnets::dispatch(
            &account(1),
            &[7; 32],
            15,
            &SubnetCall::Transfer {
                id: id.clone(),
                to: account(to),
                amount: PRINCIPAL,
            },
        )
        .unwrap();
    }
    id
}

fn reconcile(id: &AssetId) {
    delegation::audit(id).unwrap();
    subnets::audit(id, 0).unwrap();
}

#[test]
fn paid_and_overdue_null_windows_preserve_the_cutoff_holders_dividend() {
    for payment_height in [18, 20] {
        sp_io::TestExternalities::default().execute_with(|| {
            let id = gamma();
            stake(&id, 2, 16).unwrap();
            stake(&id, 3, 16).unwrap();
            exit(&id, 2, 17, None).unwrap();
            let mut late_staked = false;
            if payment_height == 18 {
                on_height(18).unwrap();
                exit(&id, 3, 19, None).unwrap();
            } else {
                exit(&id, 3, 19, None).unwrap();
                assert_eq!(liquid(&id, 3), PRINCIPAL);
                assert_eq!(position(&id, 3).stake, 0);
                assert!(exit(&id, 3, 19, None).is_err());
                late_staked = stake(&id, 4, 19).is_ok();
                reconcile(&id);
                on_height(20).unwrap();
            }
            assert_eq!(liquid(&id, 3), PRINCIPAL + DIVIDEND);
            let receipt = state(&id).unwrap().last.unwrap();
            assert_eq!(receipt.through, 18);
            assert_eq!(&receipt.payouts[..], &[(account(1), DIVIDEND, DIVIDEND)]);
            assert!(run(&id, payment_height.max(19)).is_err());
            if !late_staked {
                stake(&id, 4, payment_height.max(19)).unwrap();
            }
            exit(&id, 4, payment_height.max(19), None).unwrap();
            assert_eq!(liquid(&id, 2), PRINCIPAL);
            assert_eq!(liquid(&id, 4), PRINCIPAL);
            assert_eq!(position(&id, 3).earned, u128::from(DIVIDEND));
            assert_eq!(delegation::token_escrow(&id), DIVIDEND);
            assert_eq!(
                subnets::get(&id).unwrap().issued,
                8 * crate::INITIAL_SUBSIDY
            );
            reconcile(&id);
        });
    }
}

#[test]
fn two_holders_and_repeated_partial_exit_preserve_the_closed_split() {
    sp_io::TestExternalities::default().execute_with(|| {
        let id = gamma();
        stake(&id, 2, 16).unwrap();
        stake(&id, 3, 16).unwrap();
        exit(&id, 2, 18, Some(1)).unwrap();
        exit(&id, 2, 19, Some(PRINCIPAL / 2)).unwrap();
        assert_eq!(liquid(&id, 2), 1 + PRINCIPAL / 2);
        reconcile(&id);
        on_height(20).unwrap();
        // One release is credited with the window, then the bounded payout worker
        // completes the second partial exit on the next block.
        reconcile(&id);
        on_height(21).unwrap();
        for who in [3, 2] {
            assert_eq!(
                position(&id, who).stake + liquid(&id, who),
                PRINCIPAL + DIVIDEND / 2
            );
            exit(&id, who, 21, None).unwrap();
            assert_eq!(liquid(&id, who), PRINCIPAL + DIVIDEND / 2);
            assert_eq!(position(&id, who).earned, u128::from(DIVIDEND / 2));
        }
        assert!(run(&id, 21).is_err());
        reconcile(&id);
    });
}

#[test]
fn exit_between_two_overdue_cutoffs_matches_on_time_dividends() {
    let simulate = |delayed: bool| {
        sp_io::TestExternalities::default().execute_with(|| {
            let id = gamma();
            stake(&id, 2, 16).unwrap();
            stake(&id, 3, 16).unwrap();
            if !delayed {
                on_height(18).unwrap();
            }
            exit(&id, 2, 21, None).unwrap();
            if !delayed {
                on_height(22).unwrap();
            }
            exit(&id, 3, 23, None).unwrap();
            if delayed {
                assert_eq!((liquid(&id, 2), liquid(&id, 3)), (PRINCIPAL, PRINCIPAL));
                reconcile(&id);
                run(&id, 24).unwrap();
                assert_eq!(state(&id).unwrap().last.unwrap().through, 18);
                run(&id, 24).unwrap();
            }
            assert_eq!(state(&id).unwrap().last.unwrap().through, 22);
            assert!(run(&id, 24).is_err());
            assert_eq!(liquid(&id, 2), PRINCIPAL + DIVIDEND / 2);
            assert!(liquid(&id, 3) > liquid(&id, 2));
            reconcile(&id);
            (liquid(&id, 2), liquid(&id, 3), position(&id, 1).stake)
        })
    };
    assert_eq!(simulate(false), simulate(true));
}

#[test]
fn fractional_dividend_grains_follow_the_same_full_exit_order() {
    // Unequal small deposits and alternate redemption order exercise indivisible
    // residues. Compare every holder's actual balance against on-time settlement.
    for deposits in [[1, 1, 1], [1, 2, 4], [7, 3, 1]] {
        for order in [[2, 3, 4], [4, 3, 2]] {
            let simulate = |delayed: bool| {
                sp_io::TestExternalities::default().execute_with(|| {
                    let id = gamma();
                    for (who, amount) in [2, 3, 4].into_iter().zip(deposits) {
                        delegation::dispatch(
                            &account(who),
                            16,
                            &DelegationCall::Stake {
                                asset: id.clone(),
                                validator: account(1),
                                amount,
                            },
                        )
                        .unwrap();
                    }
                    if !delayed {
                        on_height(18).unwrap();
                    }
                    for who in order {
                        exit(&id, who, 19, None).unwrap();
                    }
                    if delayed {
                        on_height(20).unwrap();
                        on_height(21).unwrap();
                    }
                    reconcile(&id);
                    [2, 3, 4].map(|who| liquid(&id, who))
                })
            };
            assert_eq!(
                simulate(true),
                simulate(false),
                "deposits {deposits:?}, exits {order:?}"
            );
        }
    }
}

#[test]
fn delayed_yuma_scores_use_the_validator_backing_at_close() {
    for mode in [
        Mode::Yuma,
        Mode::YumaLiquid {
            low: 45875,
            high: 58982,
            steepness: 4,
            consensus: Consensus::Previous,
        },
    ] {
        let simulate = |exit_height, paid_height| {
            sp_io::TestExternalities::default().execute_with(|| {
                let id = create(b"YUMA", mode, 10);
                for who in [1, 2] {
                    enroll(&id, who, 11);
                    delegation::dispatch(
                        &account(who),
                        11,
                        &DelegationCall::SetCommission {
                            asset: id.clone(),
                            take: 0,
                        },
                    )
                    .unwrap();
                }
                run(&id, 14).unwrap();
                // Each validator owns its whole position. Back the burn vote with a clear majority.
                delegation::dispatch(
                    &account(2),
                    15,
                    &DelegationCall::Withdraw {
                        asset: id.clone(),
                        validator: account(2),
                        amount: Some(300_000_000),
                    },
                )
                .unwrap();
                subnets::dispatch(
                    &account(2),
                    &[7; 32],
                    15,
                    &SubnetCall::Transfer {
                        id: id.clone(),
                        to: account(1),
                        amount: 300_000_000,
                    },
                )
                .unwrap();
                delegation::dispatch(
                    &account(1),
                    16,
                    &DelegationCall::Stake {
                        asset: id.clone(),
                        validator: account(1),
                        amount: 300_000_000,
                    },
                )
                .unwrap();
                run(&id, 18).unwrap();
                weights(&id, 1, 19, &[(BURN_UID, u16::MAX)]).unwrap();
                weights(&id, 2, 19, &[(1, u16::MAX)]).unwrap();
                let before = position(&id, 1);
                assert_eq!(
                    before.shares,
                    delegation::validator(&id, &account(1)).unwrap().shares
                );
                if exit_height < paid_height {
                    exit(&id, 1, exit_height, None).unwrap();
                    assert_eq!(liquid(&id, 1), before.stake);
                }
                on_height(paid_height).unwrap();
                if exit_height > paid_height {
                    exit(&id, 1, exit_height, None).unwrap();
                }
                let last = state(&id).unwrap().last.unwrap();
                assert_eq!(last.through, 22);
                reconcile(&id);
                (
                    LastBurn::get(&id),
                    last.payouts.to_vec(),
                    liquid(&id, 1) + position(&id, 1).stake,
                )
            })
        };
        let on_time = simulate(23, 22);
        assert_eq!(on_time, simulate(23, 24));
        let before_close = simulate(21, 22);
        assert!(on_time.0 > before_close.0);
        assert_ne!(on_time.1, before_close.1);
    }
}

#[test]
fn eight_full_exits_receive_one_dividend_each_across_a_restart() {
    let mut db = sp_io::TestExternalities::default();
    let id = db.execute_with(|| {
        let id = gamma();
        for who in 5..=9 {
            subnets::dispatch(
                &account(1),
                &[7; 32],
                15,
                &SubnetCall::Transfer {
                    id: id.clone(),
                    to: account(who),
                    amount: PRINCIPAL,
                },
            )
            .unwrap();
        }
        for who in 2..=9 {
            stake(&id, who, 16).unwrap();
        }
        for who in 2..=9 {
            exit(&id, who, 19, None).unwrap();
            assert_eq!(liquid(&id, who), PRINCIPAL);
        }
        reconcile(&id);
        id
    });
    for (height, paid) in [(20, 1), (21, 5), (22, 8), (23, 8), (24, 8)] {
        db.execute_with(|| {
            on_height(height).unwrap();
            let completed = (2..=9)
                .filter(|&who| liquid(&id, who) == PRINCIPAL + DIVIDEND / 8)
                .count();
            assert_eq!(completed, paid);
            for who in 2..=9 {
                assert!([0, DIVIDEND / 8].contains(&(liquid(&id, who) - PRINCIPAL)));
                assert_eq!(position(&id, who).stake, 0);
            }
            reconcile(&id);
        });
        if height == 21 {
            db.commit_all().unwrap();
            let version = db.state_version;
            let (snapshot, root) = db.into_raw_snapshot();
            db = sp_io::TestExternalities::from_raw_snapshot(snapshot, root, version);
        }
    }
}

#[cfg(feature = "sdk")]
#[test]
fn overdue_withdrawal_with_a_position_fee_requires_a_funded_bid() {
    use crate::{Action, EconomicCall, FeePayment, SignedTx, BASE_FEE};
    use silt_consensus::Signer;
    sp_io::TestExternalities::default().execute_with(|| {
        let id = gamma();
        let genesis = [7; 32];
        let signer = Signer::from_seed(&[73; 32]);
        let who = signer.account();
        crate::EconomyEnabled::<crate::Runtime>::put(true);
        crate::sdk::transactions::Enabled::<crate::Runtime>::put(true);
        crate::TerminalPow::<crate::Runtime>::put(genesis);
        subnets::dispatch(
            &account(2),
            &genesis,
            16,
            &SubnetCall::Transfer {
                id: id.clone(),
                to: who,
                amount: PRINCIPAL,
            },
        )
        .unwrap();
        delegation::dispatch(
            &who,
            16,
            &DelegationCall::Stake {
                asset: id.clone(),
                validator: account(1),
                amount: PRINCIPAL,
            },
        )
        .unwrap();
        let action = Action::Paid {
            fee: FeePayment::StakedBook {
                validator: account(1),
                limits: crate::market::BookFee {
                    asset: id.clone(),
                    min_price: BASE_FEE,
                    max_tokens: 1,
                    max_change: Some(0),
                    valid_until: 19,
                },
            },
            call: EconomicCall::Delegation(DelegationCall::Withdraw {
                asset: id.clone(),
                validator: account(1),
                amount: None,
            }),
        };
        let nonce = 0u64;
        let tx = SignedTx {
            nonce,
            auth: signer.sign_action(&genesis, &(nonce, &action).encode()),
            action,
        };
        let try_exit =
            || crate::apply_tx_with_outcome(&genesis, &crate::Genesis::default(), 19, &tx);
        let root = sp_io::storage::root(sp_runtime::StateVersion::V1);
        assert!(try_exit().is_err());
        assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), root);
        crate::add_balance(&account(4), BASE_FEE).unwrap();
        crate::market::dispatch(
            &account(4),
            19,
            &crate::market::MarketCall::Place {
                asset: id.clone(),
                side: crate::market::Side::Buy,
                price: BASE_FEE,
                quantity: 1,
            },
        )
        .unwrap();
        assert_eq!(try_exit(), Ok((BASE_FEE, true)));
        assert_eq!(subnets::balance(&id, &who), PRINCIPAL - 1);
        assert_eq!(crate::Free::<crate::Runtime>::get(who), 0);
        on_height(20).unwrap();
        assert_eq!(subnets::balance(&id, &who), PRINCIPAL - 1 + DIVIDEND);
        assert!(try_exit().is_err());
        reconcile(&id);
    });
}
