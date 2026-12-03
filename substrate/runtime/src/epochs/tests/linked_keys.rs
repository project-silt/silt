use super::*;
use crate::delegation::{self, DelegationCall};

#[test]
fn linked_keys_separate_work_from_custody_and_keep_stake_after_rotation_and_retirement() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = create(b"LINK", Mode::Yuma, 10);
        let cold = account(61);
        let hot = account(62);
        let new_hot = account(63);
        let miner_hot = account(64);
        let outsider = account(65);
        let prepare = |who, height, hotkey, operator| {
            dispatch(
                who,
                height,
                &EpochCall::PrepareHotkey {
                    asset: asset.clone(),
                    hotkey,
                    operator,
                },
            )
        };
        let accept = |who, height, coldkey| {
            dispatch(
                who,
                height,
                &EpochCall::AcceptHotkey {
                    asset: asset.clone(),
                    coldkey,
                },
            )
        };
        let commission = |who, height, operator, take| {
            dispatch(
                who,
                height,
                &EpochCall::SetHotkeyCommission {
                    asset: asset.clone(),
                    operator,
                    take,
                },
            )
        };
        let retire = |who, height, operator| {
            dispatch(
                who,
                height,
                &EpochCall::RetireHotkey {
                    asset: asset.clone(),
                    operator,
                },
            )
        };
        let withdraw = |who, height, validator, amount| {
            delegation::dispatch(
                who,
                height,
                &DelegationCall::Withdraw {
                    asset: asset.clone(),
                    validator,
                    amount,
                },
            )
        };

        assert!(accept(&hot, 11, cold).is_err());
        prepare(&cold, 11, hot, None).unwrap();
        assert!(accept(&outsider, 11, cold).is_err());
        accept(&hot, 11, cold).unwrap();
        assert!(accept(&hot, 11, cold).is_err());
        let operator = operator_for(&asset, &hot);
        assert_ne!(operator, cold);
        assert_ne!(operator, hot);
        assert_eq!(
            state(&asset).unwrap().members[0].as_ref().unwrap().account,
            operator
        );
        run(&asset, 14).unwrap();
        let earned = delegation::position(&asset, &cold, &operator).stake;
        assert_eq!(earned, 4 * crate::INITIAL_SUBSIDY);
        assert_eq!(delegation::position(&asset, &hot, &operator).stake, 0);
        assert!(withdraw(&hot, 15, operator, None).is_err());
        assert!(commission(&hot, 15, operator, 6553).is_err());
        assert!(commission(&outsider, 15, operator, 6553).is_err());
        commission(&cold, 15, operator, 6553).unwrap();
        assert!(delegation::dispatch(
            &hot,
            15,
            &DelegationCall::SetCommission {
                asset: asset.clone(),
                take: 0
            }
        )
        .is_err());

        let backing = earned / 10;
        withdraw(&cold, 15, hot, Some(backing)).unwrap();
        subnets::debit(&asset, &cold, backing).unwrap();
        subnets::credit(&asset, &outsider, backing).unwrap();
        delegation::dispatch(
            &outsider,
            15,
            &DelegationCall::Stake {
                asset: asset.clone(),
                validator: hot,
                amount: backing,
            },
        )
        .unwrap();
        assert_eq!(
            delegation::position(&asset, &outsider, &operator).stake,
            backing
        );

        // One coldkey operates two separately scored UIDs with distinct pools.
        prepare(&cold, 15, miner_hot, None).unwrap();
        accept(&miner_hot, 15, cold).unwrap();
        let miner_op = operator_for(&asset, &miner_hot);
        assert_ne!(miner_op, operator);
        run(&asset, 18).unwrap();
        weights(&asset, 62, 19, &[(1, 100)]).unwrap();
        assert!(weights(&asset, 61, 19, &[(1, 100)]).is_err());
        let staker_before = delegation::position(&asset, &outsider, &hot).stake;
        run(&asset, 22).unwrap();
        let payout = state(&asset).unwrap().last.unwrap();
        let miner_reward = payout.payouts.iter().find(|r| r.0 == miner_op).unwrap().1;
        assert_eq!(miner_reward, 2 * crate::INITIAL_SUBSIDY);
        assert_eq!(
            delegation::position(&asset, &cold, &miner_op).stake,
            miner_reward
        );
        assert_eq!(delegation::position(&asset, &miner_hot, &miner_op).stake, 0);
        assert!(delegation::position(&asset, &outsider, &hot).stake > staker_before);
        assert!(
            delegation::validator(&asset, &operator)
                .unwrap()
                .commission_earned
                > 0
        );
        assert_eq!(delegation::position(&asset, &hot, &operator).stake, 0);
        let stake_before = delegation::position(&asset, &cold, &operator).stake;
        let pending = prepare(&outsider, 23, new_hot, Some(operator));
        assert!(pending.is_err());
        prepare(&cold, 23, new_hot, Some(operator)).unwrap();
        accept(&new_hot, 23, cold).unwrap();
        assert_eq!(discovery::neurons(&asset).unwrap()[0].hotkey, new_hot);
        assert_eq!(discovery::neurons(&asset).unwrap()[0].coldkey, cold);
        assert_eq!(
            delegation::position(&asset, &cold, &new_hot).stake,
            stake_before
        );
        assert!(weights(&asset, 62, 23, &[(1, 1)]).is_err());
        weights(&asset, 63, 23, &[(1, 1)]).unwrap();
        assert!(retire(&new_hot, 23, operator).is_err());
        retire(&cold, 23, operator).unwrap();
        assert!(weights(&asset, 63, 23, &[(1, 1)]).is_err());
        // A fresh UID receives fresh weights and starts without the old permit.
        enroll(&asset, 66, 23);
        let epoch = state(&asset).unwrap();
        let replacement = epoch.members[0].as_ref().unwrap();
        assert_eq!(replacement.account, account(66));
        assert!(
            !replacement.permitted
                && replacement.weights.is_empty()
                && replacement.bonds.is_empty()
        );
        assert!(prepare(&outsider, 23, new_hot, None).is_err());
        assert!(delegation::dispatch(
            &outsider,
            23,
            &DelegationCall::Stake {
                asset: asset.clone(),
                validator: new_hot,
                amount: 1,
            }
        )
        .is_err());
        withdraw(&cold, 23, hot, None).unwrap();
        assert_eq!(subnets::balance(&asset, &cold), stake_before);
        withdraw(&outsider, 23, new_hot, None).unwrap();
        delegation::audit(&asset).unwrap();
        subnets::audit(&asset, 0).unwrap();
    });
}

#[test]
fn miner_income_follows_custody_through_rerouting_rotation_and_uid_reuse() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = create(b"REW", Mode::Yuma, 10);
        let (cold, hot, rotated, dest) = (account(71), account(72), account(73), account(74));
        let prepare = |height, work, prior| {
            dispatch(&cold, height, &EpochCall::PrepareHotkey {
                asset: asset.clone(), hotkey: work, operator: prior,
            }).unwrap();
            dispatch(&work, height, &EpochCall::AcceptHotkey {
                asset: asset.clone(), coldkey: cold,
            }).unwrap();
        };
        prepare(11, hot, None);
        let operator = operator_for(&asset, &hot);
        enroll(&asset, 74, 11);
        run(&asset, 14).unwrap();
        run(&asset, 18).unwrap();
        // The destination is merely where the coldkey chooses to hold its alpha.
        delegation::dispatch(&cold, 19, &DelegationCall::SetRewardDestination {
            asset: asset.clone(), validator: Some(dest),
        }).unwrap();
        weights(&asset, 74, 19, &[(0, 100)]).unwrap();
        run(&asset, 22).unwrap();
        let earned = miner_income::read(&asset, &cold).unwrap().miner_income;
        assert!(earned > 0);
        assert_eq!(delegation::position(&asset, &cold, &dest).stake, earned);
        for who in [hot, rotated, dest, operator] {
            assert_eq!(miner_income::read(&asset, &who).unwrap().miner_income, 0);
        }
        prepare(23, rotated, Some(operator));
        dispatch(&cold, 23, &EpochCall::RetireHotkey {
            asset: asset.clone(), operator,
        }).unwrap();
        enroll(&asset, 75, 23);
        assert_eq!(miner_income::read(&asset, &cold).unwrap().miner_income, earned);
        assert_eq!(miner_income::read(&asset, &account(75)).unwrap().miner_income, 0);
    });
}
