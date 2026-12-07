use super::*;
use crate::market::{MarketCall, Side};
use crate::subnets::{Admission, Assignment, Output, Policy, Rules, Split, SubnetCall, GRAIN_UNIT};
use crate::{Free, Runtime};

const SELLER: Account = [1; 32];
const BUYER: Account = [2; 32];
const OTHER: Account = [3; 32];

fn earned_asset() -> AssetId {
    let owner = [99; 32];
    let asset: AssetId = b"VEC".to_vec().try_into().unwrap();
    let rules = Rules {
        policy: Policy::Dot,
        admission: Admission::Open,
        split: Split {
            miner: 10_000,
            reviewers: 0,
            owner: 0,
        },
    };
    add_balance(&owner, GRAIN_UNIT).unwrap();
    subnets::dispatch(
        &owner,
        &[9; 32],
        1,
        &SubnetCall::Register {
            id: asset.clone(),
            rules,
            fixed: true,
            lot_size: 10,
            max_burn: GRAIN_UNIT,
            bootstrap_miner: None,
        },
    )
    .unwrap();
    subnets::dispatch(
        &owner,
        &[9; 32],
        2,
        &SubnetCall::Open {
            id: asset.clone(),
            version: 1,
            worker: SELLER,
            deadline: 10,
            bounty: 0,
            fee_per_vote: 0,
            assignment: Assignment::Dot {
                left: vec![2].try_into().unwrap(),
                right: vec![2].try_into().unwrap(),
            },
        },
    )
    .unwrap();
    subnets::dispatch(
        &SELLER,
        &[9; 32],
        3,
        &SubnetCall::Submit {
            id: asset.clone(),
            task: 1,
            output: Output::Integer(4),
        },
    )
    .unwrap();
    asset
}

fn config(asset: &AssetId, bps: u16, max_price: u64, max_spend: u64) -> RewardBuyCall {
    RewardBuyCall::Configure {
        asset: asset.clone(),
        bps,
        max_price,
        max_spend,
    }
}

fn ask(owner: Account, asset: &AssetId, quantity: u64, price: u64) {
    market::dispatch(
        &owner,
        10,
        &MarketCall::Place {
            asset: asset.clone(),
            side: Side::Sell,
            quantity,
            price,
        },
    )
    .unwrap();
}

fn balances(owner: Account, asset: &AssetId) -> (u64, u64) {
    (Free::<Runtime>::get(owner), subnets::balance(asset, &owner))
}

#[test]
fn scheduled_buy_limits_funds_to_actual_rewards_and_refunds_unfilled_budget() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset();
        subnets::debit(&asset, &SELLER, 30).unwrap();
        subnets::credit(&asset, &BUYER, 30).unwrap();
        ask(BUYER, &asset, 30, 1);
        ask(SELLER, &asset, 20, 3);
        ask(SELLER, &asset, 10, 5);
        ask(SELLER, &asset, 10, 8);
        add_balance(&BUYER, 1000).unwrap();
        dispatch(&BUYER, 9, &config(&asset, 1000, 5, 17)).unwrap();
        credit_staking_reward(&BUYER, 96, 10).unwrap();
        credit_staking_reward(&BUYER, 4, 11).unwrap();
        credit_staking_reward(&BUYER, 200, 12).unwrap();
        assert_eq!((plan(&BUYER).unwrap().pending, native_escrow()), (17, 17));
        assert_eq!(balances(BUYER, &asset), (1283, 0));
        let day = 10 + INTERVAL_BLOCKS - 1;
        assert!(!due(day - 1));
        on_block(day - 1).unwrap();
        assert!(due(day));
        on_block(day).unwrap();
        assert_eq!(balances(BUYER, &asset), (1289, 30));
        assert_eq!(Free::<Runtime>::get(SELLER), 11);
        assert_eq!(
            plan(&BUYER).unwrap().last,
            Some(Execution {
                height: day,
                spent: 11,
                bought: 30,
                refunded: 6
            })
        );
        assert_eq!(native_escrow(), 0);
        assert_eq!(market::book(&asset).unwrap().asks.len(), 2);
        assert_eq!(market::book(&asset).unwrap().asks[0].owner, BUYER);
        assert!(market::book(&asset).unwrap().bids.is_empty());
        subnets::audit(&asset, market::token_escrow(&asset)).unwrap();
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        on_block(day).unwrap();
        assert_eq!(before, sp_io::storage::root(sp_runtime::StateVersion::V1));

        credit_staking_reward(&BUYER, 50, day + 1).unwrap();
        on_block(day + INTERVAL_BLOCKS).unwrap();
        assert_eq!(
            plan(&BUYER).unwrap().last,
            Some(Execution {
                height: day + INTERVAL_BLOCKS,
                spent: 0,
                bought: 0,
                refunded: 5
            })
        );
    });
}

#[test]
fn fractional_rewards_sum_without_rounding_up_or_taking_principal() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset();
        dispatch(&BUYER, 4, &config(&asset, 1250, 1, 100)).unwrap();
        for height in 5..12 {
            credit_staking_reward(&BUYER, 1, height).unwrap();
        }
        assert!(Head::get().is_none());
        assert_eq!((balances(BUYER, &asset).0, native_escrow()), (7, 0));
        credit_staking_reward(&BUYER, 1, 12).unwrap();
        assert_eq!((balances(BUYER, &asset).0, native_escrow()), (7, 1));
        let old = plan(&BUYER).unwrap();
        assert!(dispatch(&BUYER, 13, &config(&asset, 10_001, 1, 100)).is_err());
        assert_eq!(plan(&BUYER).unwrap(), old);
        assert_eq!(Head::get(), Some(BUYER));
        dispatch(&BUYER, 14, &RewardBuyCall::Cancel).unwrap();
        assert_eq!((balances(BUYER, &asset).0, native_escrow()), (8, 0));
        assert!(Head::get().is_none() && Tail::get().is_none());
        assert!(!Queue::contains_key(BUYER));
        credit_staking_reward(&BUYER, 9, 15).unwrap();
        assert_eq!(balances(BUYER, &asset).0, 17);
        assert!(!Plans::contains_key(BUYER));
    });
}

#[test]
fn only_funded_plans_enter_fifo_and_cancel_unlinks_without_tombstones() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset();
        let middle = [4; 32];
        for owner in [BUYER, middle, OTHER] {
            dispatch(&owner, 8, &config(&asset, 10_000, 1, 10)).unwrap();
            credit_staking_reward(&owner, 8, 9).unwrap();
        }
        dispatch(&middle, 10, &RewardBuyCall::Cancel).unwrap();
        assert_eq!(Queue::get(BUYER).unwrap().next, Some(OTHER));
        assert_eq!(Queue::get(OTHER).unwrap().previous, Some(BUYER));
        assert_eq!(balances(middle, &asset).0, 8);
        let day = 9 + INTERVAL_BLOCKS - 1;
        on_block(day).unwrap();
        assert_eq!(Head::get(), Some(OTHER));
        assert_eq!(native_escrow(), 8);
        on_block(day + 1).unwrap();
        assert!(Head::get().is_none() && Tail::get().is_none());
        assert_eq!(balances(OTHER, &asset).0, 8);
        assert_eq!(native_escrow(), 0);
    });
}

#[cfg(not(feature = "localnet-reward-buy"))]
#[test]
fn one_full_reward_day_buys_once_and_keeps_principal_available() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset();
        let first = 100;
        let last = first + DAY_BLOCKS - 1;
        let principal = 101;
        add_balance(&BUYER, principal).unwrap();
        crate::Elected::<Runtime>::put(alloc::collections::BTreeMap::from([(
            BUYER,
            alloc::collections::BTreeMap::from([(BUYER, 10u64)]),
        )]));
        dispatch(&BUYER, first - 1, &config(&asset, 1000, 2, 100_000)).unwrap();
        ask(SELLER, &asset, 30_000, 2);
        for height in first..last {
            crate::pay_elected(13, height).unwrap();
            on_block(height).unwrap();
        }
        assert_eq!(plan(&BUYER).unwrap().last, None);
        assert_eq!(balances(BUYER, &asset).1, 0);
        assert_eq!(native_escrow(), (u64::from(DAY_BLOCKS) - 1) * 13 / 10);
        crate::pay_elected(13, last).unwrap();
        on_block(last).unwrap();
        let earned = u64::from(DAY_BLOCKS) * 13;
        let spent = 6_000;
        assert_eq!(
            plan(&BUYER).unwrap().last,
            Some(Execution {
                height: last,
                spent,
                bought: 30_000,
                refunded: earned / 10 - spent,
            })
        );
        assert_eq!(
            balances(BUYER, &asset),
            (principal + earned - spent, 30_000)
        );
        assert_eq!(Free::<Runtime>::get(SELLER), spent);
        assert_eq!(native_escrow(), 0);
        assert!(market::book(&asset).unwrap().asks.is_empty());
        crate::pay_elected(13, last + 1).unwrap();
        on_block(last + 1).unwrap();
        assert_eq!(
            plan(&BUYER).unwrap().next_execution,
            Some(last + DAY_BLOCKS)
        );
        assert_eq!(native_escrow(), 1);
        subnets::audit(&asset, market::token_escrow(&asset)).unwrap();
    });
}

#[cfg(feature = "sdk")]
#[test]
fn reported_interval_matches_the_first_eligible_execution_height() {
    sp_io::TestExternalities::default().execute_with(|| {
        use crate::holder::{execute, Answer, Query};
        let expected = if cfg!(feature = "localnet-reward-buy") {
            12
        } else {
            28_800
        };
        assert_eq!(
            execute(Query::RewardBuyInterval),
            Answer::RewardBuyInterval(expected)
        );
        let asset = earned_asset();
        dispatch(&BUYER, 40, &config(&asset, 10_000, 1, 10)).unwrap();
        credit_staking_reward(&BUYER, 5, 45).unwrap();
        assert_eq!(
            plan(&BUYER).unwrap().next_execution,
            Some(45 + expected - 1)
        );
        assert!(!due(45 + expected - 2));
        assert!(due(45 + expected - 1));
    });
}

#[test]
fn exact_buy_rolls_back_without_fill_when_price_budget_depth_or_funds_are_short() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset();
        ask(SELLER, &asset, 20, 4);
        ask(SELLER, &asset, 30, 5);
        add_balance(&BUYER, 18).unwrap();
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        for (quantity, max_price, max_spend) in [
            (35, 5, 18),
            (40, 4, 18),
            (40, 5, 17),
            (60, 5, 30),
            (50, 5, 30),
        ] {
            assert!(market::buy_exact(&BUYER, &asset, quantity, max_price, max_spend).is_err());
            assert_eq!(before, sp_io::storage::root(sp_runtime::StateVersion::V1));
        }
        assert_eq!(market::buy_exact(&BUYER, &asset, 40, 5, 18).unwrap(), 18);
        assert_eq!(balances(BUYER, &asset), (0, 40));
        assert_eq!(market::token_escrow(&asset), 10);
        assert_eq!(balances(SELLER, &asset).0, 18);
        subnets::audit(&asset, market::token_escrow(&asset)).unwrap();
    });
}

#[cfg(feature = "staking-payee-v34")]
#[test]
fn native_payee_reserves_only_the_buy_slice_and_returns_unfilled_budget_to_free() {
    use crate::{staking::payee, Bonds, Nominees};
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset();
        Bonds::<Runtime>::insert(BUYER, 100);
        Nominees::<Runtime>::insert(BUYER, (100u64, vec![OTHER]));
        payee::set(&BUYER, payee::Destination::Staked).unwrap();
        dispatch(&BUYER, 9, &config(&asset, 1000, 5, 100)).unwrap();
        credit_staking_reward(&BUYER, 101, 10).unwrap();
        // Ten grains go to the buy plan. Forty-five go to the bond, 46 to the nomination.
        assert_eq!(native_escrow(), 10);
        assert_eq!(Free::<Runtime>::get(BUYER), 0);
        assert_eq!(Bonds::<Runtime>::get(BUYER), 145);
        assert_eq!(Nominees::<Runtime>::get(BUYER), Some((146, vec![OTHER])));
        on_block(10 + INTERVAL_BLOCKS - 1).unwrap();
        assert_eq!(native_escrow(), 0);
        assert_eq!(Free::<Runtime>::get(BUYER), 10);
        assert_eq!(subnets::balance(&asset, &BUYER), 0);
    });
}

#[cfg(feature = "private-scp-v41")]
#[test]
fn migrating_a_plan_requires_fresh_consent_and_preserves_legacy_escrow() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset();
        let legacy = config(&asset, 2500, 3, 100);
        let attendance = RewardBuyCall::ConfigureAttendance {
            asset: asset.clone(), bps: 2500, max_price: 3, max_spend: 100,
        };
        assert!(dispatch(&BUYER, 9, &attendance).is_err());
        dispatch(&BUYER, 9, &legacy).unwrap();
        assert_eq!(reserve_purchase(&BUYER, 200, 10).unwrap(),150);
        assert_eq!(native_escrow(),50);
        sp_io::storage::set(crate::sdk::pow_bridge::MIGRATION,b"private fixture");
        assert!(!uses_attendance(&BUYER));
        assert!(dispatch(&BUYER, 11, &legacy).is_err());
        assert_eq!(plan(&BUYER).unwrap().pending,50);
        assert!(dispatch(&BUYER, 11, &RewardBuyCall::ConfigureAttendance {
            asset:asset.clone(), bps:0, max_price:3, max_spend:100,
        }).is_err());
        assert!(!uses_attendance(&BUYER));
        assert_eq!(native_escrow(),50);
        dispatch(&BUYER, 12, &attendance).unwrap();
        assert!(uses_attendance(&BUYER));
        assert_eq!(balances(BUYER,&asset),(50,0));
        assert_eq!(native_escrow(),0);
        ask(SELLER,&asset,20,3);
        assert_eq!(reserve_purchase(&BUYER,400,13).unwrap(),300);
        on_block(13 + INTERVAL_BLOCKS - 1).unwrap();
        assert_eq!(balances(BUYER,&asset),(144,20));
        assert_eq!(native_escrow(),0);
        dispatch(&BUYER, 14 + INTERVAL_BLOCKS, &RewardBuyCall::Cancel).unwrap();
        assert!(!uses_attendance(&BUYER));
        assert!(plan(&BUYER).is_none());
    });
}
