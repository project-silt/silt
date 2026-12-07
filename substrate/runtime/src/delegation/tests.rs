use super::*;
use crate::market::{MarketCall, Side};
use crate::subnets::{Assignment, Output, Policy, Rules, Split, SubnetCall};
use crate::{add_balance, Free, Runtime};

const ISSUER: Account = [1; 32];
const HOLDER: Account = [2; 32];
const OTHER: Account = [3; 32];
const VALI: Account = [4; 32];
const ALT: Account = [5; 32];

fn earned_asset() -> AssetId {
    earned_named(b"VEC")
}
fn earned_named(symbol: &[u8]) -> AssetId {
    let asset: AssetId = symbol.to_vec().try_into().unwrap();
    let price = subnets::registration_price(1).unwrap();
    add_balance(&ISSUER, price).unwrap();
    let rules = Rules {
        policy: Policy::Dot,
        admission: Admission::Open,
        split: Split {
            miner: 10_000,
            reviewers: 0,
            owner: 0,
        },
    };
    let send = |call| subnets::dispatch(&ISSUER, &[9; 32], 1, &call).unwrap();
    send(SubnetCall::Register {
        id: asset.clone(),
        rules,
        fixed: false,
        lot_size: 1,
        max_burn: price,
        bootstrap_miner: None,
    });
    let v: BoundedVec<i32, ConstU32<64>> = alloc::vec![2].try_into().unwrap();
    send(SubnetCall::Open {
        id: asset.clone(),
        version: 1,
        worker: ISSUER,
        deadline: 10,
        bounty: 0,
        fee_per_vote: 0,
        assignment: Assignment::Dot {
            left: v.clone(),
            right: v,
        },
    });
    send(SubnetCall::Submit {
        id: asset.clone(),
        task: 1,
        output: Output::Integer(4),
    });
    asset
}
fn fund(asset: &AssetId, to: &Account, x: u64) {
    subnets::debit(asset, &ISSUER, x).unwrap();
    subnets::credit(asset, to, x).unwrap()
}
fn terms(asset: &AssetId, actor: &Account, at: u32, take: u16) -> Result<()> {
    dispatch(
        actor,
        at,
        &DelegationCall::SetCommission {
            asset: asset.clone(),
            take,
        },
    )
}
fn stake(asset: &AssetId, holder: &Account, vali: Account, amount: u64) -> Result<()> {
    dispatch(
        holder,
        10,
        &DelegationCall::Stake {
            asset: asset.clone(),
            validator: vali,
            amount,
        },
    )
}
fn redeem(asset: &AssetId, holder: &Account, vali: Account, amount: Option<u64>) -> Result<()> {
    dispatch(
        holder,
        20,
        &DelegationCall::Withdraw {
            asset: asset.clone(),
            validator: vali,
            amount,
        },
    )
}
fn check(asset: &AssetId) {
    audit(asset).unwrap();
    subnets::audit(asset, market::token_escrow(asset)).unwrap()
}
fn epoch_dividend(asset: &AssetId, who: &Account, amount: u64) {
    subnets::debit(asset, &ISSUER, amount).unwrap(); // Stand-in for the epoch's already-accounted budget.
    pay_dividend_at(asset, who, amount, u32::MAX).unwrap();
}

#[test]
fn commission_compounds_then_holder_can_switch_and_withdraw_without_silt_or_bids() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = earned_asset();
        terms(&a, &VALI, 2, 6_553).unwrap();
        terms(&a, &ALT, 2, 0).unwrap();
        fund(&a, &HOLDER, 4_000);
        fund(&a, &OTHER, 6_000);
        stake(&a, &HOLDER, VALI, 4_000).unwrap();
        stake(&a, &OTHER, VALI, 6_000).unwrap();
        // Take is floor(1,001 * 6,553 / 65,535) = 100. 901 remaining grains
        // compound to the two original nominators before the operator acquires shares.
        epoch_dividend(&a, &VALI, 1_001);
        assert_eq!(validator(&a, &VALI).unwrap().commission_earned, 100);
        let first = position(&a, &HOLDER, &VALI);
        assert_eq!((first.stake, first.earned), (4_360, 360));
        assert_eq!(token_escrow(&a), 11_001);
        assert_eq!(Free::<Runtime>::get(HOLDER), 0);
        assert!(market::book(&a).unwrap().bids.is_empty());
        let move_all = DelegationCall::Switch {
            asset: a.clone(),
            from: VALI,
            to: ALT,
            amount: None,
        };
        dispatch(&HOLDER, 12, &move_all).unwrap();
        assert_eq!(position(&a, &HOLDER, &VALI).earned, 360);
        assert_eq!(position(&a, &HOLDER, &ALT).stake, 4_360);
        redeem(&a, &HOLDER, ALT, Some(360)).unwrap();
        redeem(&a, &HOLDER, ALT, None).unwrap();
        assert_eq!(subnets::balance(&a, &HOLDER), 4_360);
        redeem(&a, &OTHER, VALI, None).unwrap();
        redeem(&a, &VALI, VALI, None).unwrap();
        assert_eq!(token_escrow(&a), 0);
        check(&a)
    });
}

#[test]
fn late_join_does_not_buy_past_rewards_and_failed_switch_rolls_back() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = earned_asset();
        terms(&a, &VALI, 2, 0).unwrap();
        fund(&a, &HOLDER, 1);
        fund(&a, &OTHER, 100);
        stake(&a, &HOLDER, VALI, 1).unwrap();
        epoch_dividend(&a, &VALI, 99);
        stake(&a, &OTHER, VALI, 100).unwrap();
        assert_eq!(position(&a, &HOLDER, &VALI).stake, 100);
        assert_eq!(position(&a, &OTHER, &VALI).stake, 100);
        let missing = DelegationCall::Switch {
            asset: a.clone(),
            from: VALI,
            to: ALT,
            amount: Some(70),
        };
        assert!(dispatch(&OTHER, 8, &missing).is_err());
        assert!(redeem(&a, &OTHER, VALI, Some(101)).is_err());
        assert_eq!(subnets::balance(&a, &OTHER), 0);
        assert_eq!(position(&a, &OTHER, &VALI).stake, 100);
        redeem(&a, &OTHER, VALI, None).unwrap();
        redeem(&a, &HOLDER, VALI, None).unwrap();
        assert_eq!(
            (subnets::balance(&a, &OTHER), subnets::balance(&a, &HOLDER)),
            (100, 100)
        );
        check(&a)
    });
}

#[test]
fn epoch_miners_default_to_own_stake_and_can_choose_destination() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = earned_asset();
        terms(&a, &ALT, 2, 0).unwrap();
        subnets::debit(&a, &ISSUER, 30).unwrap();
        credit_miner_reward(&a, &HOLDER, 10).unwrap();
        assert_eq!(validator(&a, &HOLDER).unwrap().take, MAX_TAKE);
        assert_eq!(position(&a, &HOLDER, &HOLDER).stake, 10);
        dispatch(
            &HOLDER,
            3,
            &DelegationCall::SetRewardDestination {
                asset: a.clone(),
                validator: Some(ALT),
            },
        )
        .unwrap();
        credit_miner_reward(&a, &HOLDER, 20).unwrap();
        assert_eq!(reward_destination(&a, &HOLDER), ALT);
        assert_eq!(position(&a, &HOLDER, &ALT).stake, 20);
        assert_eq!(position(&a, &HOLDER, &ALT).earned, 0); // Work income is principal for delegation.
        let page = validators(&a, None, 1).unwrap();
        let more = validators(&a, page.next_after.as_ref(), 1).unwrap();
        assert_ne!(page.entries[0].0, more.entries[0].0);
        assert_eq!(more.next_after, None);
        check(&a)
    });
}

#[test]
fn take_limit_increase_delay_and_instant_decrease() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = earned_asset();
        assert!(terms(&a, &VALI, 3, MAX_TAKE + 1).is_err());
        terms(&a, &VALI, 3, 10_000).unwrap();
        terms(&a, &VALI, 4, 0).unwrap();
        assert!(terms(&a, &VALI, TAKE_INCREASE_INTERVAL + 3, 1000).is_err());
        terms(&a, &VALI, TAKE_INCREASE_INTERVAL + 4, 1000).unwrap();
        assert_eq!(validator(&a, &VALI).unwrap().take, 1000)
    });
}

#[test]
fn buy_and_stake_reverts_entire_purchase_on_invalid_delegate_or_short_depth() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = earned_asset();
        terms(&a, &VALI, 2, 0).unwrap();
        add_balance(&HOLDER, 100).unwrap();
        market::dispatch(
            &ISSUER,
            4,
            &MarketCall::Place {
                asset: a.clone(),
                side: Side::Sell,
                quantity: 9,
                price: 3,
            },
        )
        .unwrap();
        let buy = |v, amt, max| {
            dispatch(
                &HOLDER,
                5,
                &DelegationCall::BuyAndStake {
                    asset: a.clone(),
                    validator: v,
                    amount: amt,
                    max_price: 3,
                    max_spend: max,
                },
            )
        };
        assert!(buy(ALT, 8, 24).is_err());
        assert!(buy(VALI, 10, 100).is_err());
        assert!(buy(VALI, 8, 23).is_err());
        assert_eq!(Free::<Runtime>::get(HOLDER), 100);
        assert_eq!(market::token_escrow(&a), 9);
        buy(VALI, 8, 24).unwrap();
        assert_eq!(Free::<Runtime>::get(HOLDER), 76);
        assert_eq!(market::token_escrow(&a), 1);
        assert_eq!(position(&a, &HOLDER, &VALI).stake, 8);
        check(&a)
    });
}

#[cfg(feature = "subnet-start-v35")]
#[test]
fn first_funded_stake_to_a_registered_hotkey_on_an_owner_only_subnet() {
    use crate::epochs::{self, Config, EpochCall, Mode};
    sp_io::TestExternalities::default().execute_with(|| {
        let asset: AssetId = b"OWN".to_vec().try_into().unwrap();
        let registration = 16;
        let close = 31;
        let rules = Rules {
            policy: Policy::Epoch {
                config: Config {
                    mode: Mode::Yuma,
                    tempo: 16,
                    permits: 3,
                    activity_cutoff: 32,
                    bonds_moving_average: 900_000,
                    kappa: 32_767,
                    bonds_penalty: u16::MAX,
                },
            },
            admission: Admission::Open,
            split: Split {
                miner: 0,
                reviewers: 0,
                owner: 10_000,
            },
        };
        add_balance(&ISSUER, subnets::GRAIN_UNIT).unwrap();
        subnets::dispatch(
            &ISSUER,
            &[9; 32],
            registration,
            &SubnetCall::RegisterNamedNetwork {
                id: asset.clone(),
                hotkey: [8; 32],
                rules,
                lot_size: 1,
                fixed: true,
                max_burn: subnets::GRAIN_UNIT,
            },
        )
        .unwrap();
        let purchased = [6; 32];
        let retired = [7; 32];
        for hotkey in [VALI, ALT, purchased, retired] {
            subnets::dispatch(
                &OTHER,
                &[9; 32],
                registration,
                &SubnetCall::BurnedRegister {
                    netuid: 1,
                    hotkey,
                    version: 1,
                    max_burn: 0,
                },
            )
            .unwrap();
        }
        subnets::dispatch(
            &ISSUER,
            &[9; 32],
            registration,
            &SubnetCall::StartCall { netuid: 1 },
        )
        .unwrap();
        epochs::on_height(close).unwrap();
        assert_eq!(
            subnets::balance(&asset, &ISSUER),
            15 * crate::INITIAL_SUBSIDY
        );
        assert_eq!(validators(&asset, None, 64).unwrap().entries.len(), 0);
        let deposit = |target, amount| {
            dispatch(
                &HOLDER,
                close,
                &DelegationCall::Stake {
                    asset: asset.clone(),
                    validator: target,
                    amount,
                },
            )
        };
        assert!(deposit(VALI, 0).is_err());
        assert!(deposit(VALI, 1).is_err()); // Holder has no liquid alpha yet.
        fund(&asset, &HOLDER, 100);
        assert!(deposit([99; 32], 1).is_err());
        let operator = epochs::operator_for(&asset, &retired);
        epochs::dispatch(
            &OTHER,
            close,
            &EpochCall::RetireHotkey {
                asset: asset.clone(),
                operator,
            },
        )
        .unwrap();
        assert!(deposit(retired, 1).is_err());
        assert!(deposit(operator, 1).is_err());
        assert!(dispatch(
            &HOLDER,
            close,
            &DelegationCall::SetRewardDestination {
                asset: asset.clone(),
                validator: Some(VALI),
            }
        )
        .is_err());
        assert_eq!(validators(&asset, None, 64).unwrap().entries.len(), 0);
        assert_eq!(token_escrow(&asset), 0);

        #[cfg(not(feature = "serving-v36"))]
        {
            assert_eq!(deposit(VALI, 100).unwrap_err(), "unknown subnet validator");
            assert_eq!(subnets::balance(&asset, &HOLDER), 100);
        }
        #[cfg(feature = "serving-v36")]
        {
            deposit(VALI, 100).unwrap();
            let active = epochs::operator_for(&asset, &VALI);
            let pool = validator(&asset, &active).unwrap();
            assert_eq!(
                (pool.take, pool.stake, pool.shares),
                (MAX_TAKE, 100, 100 * INITIAL_SHARES)
            );
            assert_eq!(position(&asset, &HOLDER, &VALI).stake, 100);
            assert_eq!(position(&asset, &HOLDER, &active).stake, 100);
            assert_eq!(subnets::balance(&asset, &HOLDER), 0);

            // A different destination inherits globally published terms on first funding.
            let alternate = epochs::operator_for(&asset, &ALT);
            publish_terms(&alternate, registration, 200).unwrap();
            dispatch(
                &HOLDER,
                close,
                &DelegationCall::Switch {
                    asset: asset.clone(),
                    from: VALI,
                    to: alternate,
                    amount: Some(35),
                },
            )
            .unwrap();
            let pool = validator(&asset, &alternate).unwrap();
            assert_eq!(
                (pool.take, pool.last_take_change, pool.stake),
                (200, registration, 35)
            );
            assert_eq!(position(&asset, &HOLDER, &VALI).stake, 65);
            assert_eq!(position(&asset, &HOLDER, &ALT).stake, 35);

            add_balance(&HOLDER, 100).unwrap();
            market::dispatch(
                &ISSUER,
                close,
                &MarketCall::Place {
                    asset: asset.clone(),
                    side: Side::Sell,
                    quantity: 9,
                    price: 3,
                },
            )
            .unwrap();
            let buy = |target, amount| {
                dispatch(
                    &HOLDER,
                    close,
                    &DelegationCall::BuyAndStake {
                        asset: asset.clone(),
                        validator: target,
                        amount,
                        max_price: 3,
                        max_spend: 30,
                    },
                )
            };
            assert!(buy([99; 32], 9).is_err());
            assert!(buy(purchased, 10).is_err());
            assert!(!has_pool(&asset, &purchased));
            assert_eq!(Free::<Runtime>::get(HOLDER), 100);
            assert_eq!(market::token_escrow(&asset), 9);
            buy(purchased, 9).unwrap();
            assert_eq!(position(&asset, &HOLDER, &purchased).stake, 9);
            assert_eq!(Free::<Runtime>::get(HOLDER), 73);
            assert_eq!(market::token_escrow(&asset), 0);
            assert_eq!(token_escrow(&asset), 109);
        }
        check(&asset);
    });
}

#[test]
fn rounding_conserves_funded_grains_through_partial_and_full_exits() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = earned_asset();
        terms(&a, &VALI, 2, 0).unwrap();
        for who in [HOLDER, OTHER] {
            fund(&a, &who, 13);
            stake(&a, &who, VALI, 13).unwrap();
        }
        for _ in 0..37 {
            epoch_dividend(&a, &VALI, 1);
        }
        for n in [1, 3, 7] {
            redeem(&a, &HOLDER, VALI, Some(n)).unwrap();
            check(&a);
        }
        redeem(&a, &OTHER, VALI, None).unwrap();
        redeem(&a, &HOLDER, VALI, None).unwrap();
        assert_eq!(
            subnets::balance(&a, &HOLDER) + subnets::balance(&a, &OTHER),
            63
        );
        assert_eq!(position(&a, &HOLDER, &VALI).shares, 0);
        assert_eq!(position(&a, &OTHER, &VALI).shares, 0);
        check(&a)
    });
}

#[test]
fn losing_admission_disables_new_backing_without_locking_existing_stake() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = earned_asset();
        terms(&a, &VALI, 2, 0).unwrap();
        fund(&a, &HOLDER, 2);
        stake(&a, &HOLDER, VALI, 1).unwrap();
        let mut rules = subnets::get(&a).unwrap().rules;
        rules.admission = Admission::Fee {
            asset: subnets::FeeAsset::Subnet,
            amount: 1,
            capacity: None,
        };
        subnets::dispatch(
            &ISSUER,
            &[9; 32],
            5,
            &SubnetCall::Edit {
                id: a.clone(),
                version: 1,
                rules,
            },
        )
        .unwrap();
        assert!(stake(&a, &HOLDER, VALI, 1).is_err());
        assert!(terms(&a, &ALT, 6, 0).is_err());
        redeem(&a, &HOLDER, VALI, None).unwrap();
        assert_eq!(subnets::balance(&a, &HOLDER), 2);
        check(&a);
    });
}

#[test]
fn one_grain_gets_no_zero_value_stake_and_can_still_be_paid_as_reward() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = earned_asset();
        terms(&a, &VALI, 2, 0).unwrap();
        fund(&a, &HOLDER, 2);
        stake(&a, &HOLDER, VALI, 2).unwrap();
        epoch_dividend(&a, &VALI, 1); // 1 deposited grain buys 2^65/3 share units, inexact.
        fund(&a, &OTHER, 1);
        assert!(stake(&a, &OTHER, VALI, 1).is_err());
        assert_eq!(position(&a, &OTHER, &VALI).shares, 0);
        assert_eq!(subnets::balance(&a, &OTHER), 1);
        dispatch(
            &OTHER,
            4,
            &DelegationCall::SetRewardDestination {
                asset: a.clone(),
                validator: Some(VALI),
            },
        )
        .unwrap();
        subnets::debit(&a, &ISSUER, 1).unwrap();
        credit_miner_reward(&a, &OTHER, 1).unwrap();
        assert_eq!(subnets::balance(&a, &OTHER), 2);
        assert_eq!(token_escrow(&a), 3);
        check(&a);
    });
}

#[test]
fn global_validator_take_is_shared_across_assets_and_delayed_epochs_keep_opening_terms() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = earned_asset();
        let b = earned_named(b"SCI");
        terms(&a, &VALI, 3, 10_000).unwrap();
        assert!(terms(&b, &VALI, 4, MAX_TAKE).is_err()); // Cannot reset rate limit by registering on a new subnet.
        terms(&b, &VALI, 5, 10_000).unwrap();
        assert_eq!(validator(&b, &VALI).unwrap().last_take_change, 3);
        fund(&a, &HOLDER, 500);
        stake(&a, &HOLDER, VALI, 500).unwrap();
        fund(&b, &HOLDER, 500);
        stake(&b, &HOLDER, VALI, 500).unwrap();
        terms(&a, &VALI, 8, 5000).unwrap();
        terms(&a, &VALI, 9, 0).unwrap();
        assert_eq!(validator(&b, &VALI).unwrap().take, 0);
        assert_eq!(validators(&b, None, 64).unwrap().entries[0].1.take, 0);
        assert_eq!(
            [2, 3, 4, 5, 7, 8, 9, 10].map(|h| take_at(&VALI, h)),
            [MAX_TAKE, 10_000, 10_000, 10_000, 10_000, 5000, 0, 0]
        );
        terms(&b, &VALI, TAKE_INCREASE_INTERVAL + 9, MAX_TAKE).unwrap();
        assert!(terms(&a, &VALI, TAKE_INCREASE_INTERVAL + 8, 500).is_err());
        for (asset, opening, expected) in [(&b, 7, 1000u64), (&a, 8, 500u64)] {
            subnets::debit(asset, &ISSUER, 6554).unwrap();
            pay_dividend_at(asset, &VALI, 6554, opening).unwrap();
            assert_eq!(validator(asset, &VALI).unwrap().commission_earned, expected);
            check(asset)
        }
        assert_eq!(take_at(&VALI, TAKE_INCREASE_INTERVAL + 9), MAX_TAKE);
    });
}

#[test]
fn manual_sell_requires_full_depth_at_signed_floor_or_restores_stake_and_book() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = earned_asset();
        terms(&a, &VALI, 2, 0).unwrap();
        fund(&a, &HOLDER, 9);
        stake(&a, &HOLDER, VALI, 9).unwrap();
        let sell = |amount, min_price| {
            dispatch(
                &HOLDER,
                12,
                &DelegationCall::WithdrawAndSell {
                    asset: a.clone(),
                    validator: VALI,
                    amount,
                    min_price,
                },
            )
        };
        assert!(sell(9, 4).is_err());
        add_balance(&OTHER, 100).unwrap();
        market::dispatch(
            &OTHER,
            4,
            &MarketCall::Place {
                asset: a.clone(),
                side: Side::Buy,
                quantity: 6,
                price: 4,
            },
        )
        .unwrap();
        let book = market::book(&a).unwrap();
        assert!(sell(9, 4).is_err()); // Even the executable six grains roll back.
        assert!(sell(6, 5).is_err());
        assert_eq!(market::book(&a).unwrap(), book);
        assert_eq!(position(&a, &HOLDER, &VALI).stake, 9);
        sell(6, 4).unwrap();
        assert_eq!(position(&a, &HOLDER, &VALI).stake, 3);
        assert_eq!(Free::<Runtime>::get(HOLDER), 24);
        assert_eq!(subnets::balance(&a, &OTHER), 6);
        check(&a);
    })
}

#[test]
fn commission_matches_pinned_subtensor_fixed_point_oracle() {
    // Obtained directly from encointer/substrate-fixed @ d5f70362f2e05b5f33fb51cd7baa825323e4e6c5
    // with get_hotkey_take_float and the integer operator-credit conversion in
    // RaoFoundation/subtensor @ 24e1fc7, coinbase/run_coinbase.rs.
    for (gross, take, operator) in [
        (65_535, 11_796, 11_795),
        (65_535, 1, 0),
        (1_001, 6_553, 100),
        (6_554, 10_000, 1_000),
        (6_554, 5_000, 500),
        (21_000_000_000_000_000, 11_796, 3_779_903_867_281_973),
        (1, 11_796, 0),
    ] {
        assert_eq!(commission_grains(gross, take), operator);
    }
}

#[test]
fn maximum_supply_share_math_uses_wide_intermediates() {
    let cap = silt_election::MAX_ISSUED_GRAINS;
    let shares = u128::from(cap / 2) * INITIAL_SHARES;
    let p = Validator {
        take: 0,
        last_take_change: 0,
        stake: cap,
        shares,
        commission_earned: 0,
    };
    for amount in [1, 2, cap / 3, cap - 1, cap] {
        let expected = u128::from(amount) * (INITIAL_SHARES / 2);
        assert_eq!(share_units(&p, amount, false).unwrap(), expected);
        assert_eq!(share_units(&p, amount, true).unwrap(), expected);
        assert_eq!(redeemable(&p, expected), amount);
    }
}

#[test]
fn interleaved_shares_reconcile_through_full_exit() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset();
        let nominees = [VALI, ALT];
        let holders = [HOLDER, OTHER, VALI, ALT];
        for validator in nominees {
            terms(&asset, &validator, 2, 6553).unwrap();
        }
        for holder in holders {
            fund(&asset, &holder, 5000);
        }
        let accepts_or_rejects_dust = |outcome: Result<()>| {
            if let Err(reason) = outcome {
                assert_eq!(reason, "deposit too small at current share price");
            }
        };
        let mut seed = 0x9e37_79b9u32;
        for step in 0..400 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let holder = holders[(seed >> 9) as usize % holders.len()];
            let i = (seed >> 5) as usize % nominees.len();
            let nominee = nominees[i];
            let amount = u64::from(seed % 101) + 1;
            let liquid = subnets::balance(&asset, &holder);
            let current = position(&asset, &holder, &nominee);
            match (seed >> 12) % 4 {
                0 if liquid >= amount => {
                    accepts_or_rejects_dust(stake(&asset, &holder, nominee, amount));
                }
                1 if current.stake >= amount => {
                    redeem(&asset, &holder, nominee, Some(amount)).unwrap();
                }
                2 if current.stake >= amount => {
                    accepts_or_rejects_dust(dispatch(
                        &holder,
                        20,
                        &DelegationCall::Switch {
                            asset: asset.clone(),
                            from: nominee,
                            to: nominees[1 - i],
                            amount: Some(amount),
                        },
                    ));
                }
                3 if validator(&asset, &nominee).unwrap().stake > 0 => {
                    epoch_dividend(&asset, &nominee, amount);
                }
                _ => {}
            }
            check(&asset);
            for nominee in nominees {
                let quoted: u64 = holders
                    .iter()
                    .map(|h| position(&asset, h, &nominee).stake)
                    .sum();
                let backing = validator(&asset, &nominee).unwrap().stake;
                assert!(
                    quoted <= backing && backing - quoted < holders.len() as u64,
                    "step {step}"
                );
            }
        }
        for nominee in nominees {
            for holder in holders {
                if position(&asset, &holder, &nominee).shares != 0 {
                    redeem(&asset, &holder, nominee, None).unwrap();
                }
            }
        }
        assert_eq!(token_escrow(&asset), 0);
        check(&asset)
    });
}

#[cfg(feature = "sdk")]
mod position_fees {
    use super::*;
    use crate::{Action, EconomicCall, FeePayment, Genesis, SignedTx, BASE_FEE};
    use silt_consensus::Signer;

    const GENESIS: [u8; 32] = [9; 32];
    const PRICE: u64 = BASE_FEE * 3 / 5;
    const CHANGE: u64 = 2 * PRICE - BASE_FEE;

    fn bid(asset: &AssetId, quantity: u64) {
        add_balance(&OTHER, quantity * PRICE).unwrap();
        market::dispatch(
            &OTHER,
            10,
            &MarketCall::Place {
                asset: asset.clone(),
                side: Side::Buy,
                quantity,
                price: PRICE,
            },
        )
        .unwrap()
    }
    fn fee_limits(asset: &AssetId) -> market::BookFee {
        market::BookFee {
            asset: asset.clone(),
            min_price: PRICE,
            max_tokens: 2,
            max_change: Some(CHANGE),
            valid_until: 20,
        }
    }
    fn fee(asset: &AssetId) -> FeePayment {
        FeePayment::StakedBook {
            validator: VALI,
            limits: fee_limits(asset),
        }
    }
    fn withdrawal(asset: &AssetId, net: Option<u64>) -> EconomicCall {
        EconomicCall::Delegation(DelegationCall::Withdraw {
            asset: asset.clone(),
            validator: VALI,
            amount: net,
        })
    }
    fn signed(signer: &Signer, fee: FeePayment, call: EconomicCall) -> SignedTx {
        let nonce = crate::NextNonce::<Runtime>::get(signer.account());
        let action = Action::Paid { fee, call };
        SignedTx {
            nonce,
            auth: signer.sign_action(&GENESIS, &(nonce, &action).encode()),
            action,
        }
    }
    fn submit(tx: &SignedTx) -> Result<(u64, bool)> {
        crate::apply_tx_with_outcome(&GENESIS, &Genesis::default(), 11, tx)
    }
    fn prepare(signer: &Signer, amount: u64) -> AssetId {
        let asset = earned_asset();
        crate::EconomyEnabled::<Runtime>::put(true);
        crate::sdk::transactions::Enabled::<Runtime>::put(true);
        crate::TerminalPow::<Runtime>::put(GENESIS);
        terms(&asset, &VALI, 2, 0).unwrap();
        fund(&asset, &signer.account(), amount + 4);
        stake(&asset, &signer.account(), VALI, amount).unwrap();
        asset
    }

    #[test]
    fn exact_net_withdrawal_and_fee_only_full_exit_use_the_signed_position() {
        sp_io::TestExternalities::default().execute_with(|| {
            let signer = Signer::from_seed(&[71; 32]);
            let who = signer.account();
            let asset = prepare(&signer, 20);
            bid(&asset, 8);
            assert_eq!(Free::<Runtime>::get(who), 0);
            let base_tokens = subnets::balance(&asset, &who);
            assert_eq!(
                submit(&signed(&signer, fee(&asset), withdrawal(&asset, Some(7)))),
                Ok((BASE_FEE, true))
            );
            assert_eq!(position(&asset, &who, &VALI).stake, 11);
            assert_eq!(subnets::balance(&asset, &who), base_tokens + 7);
            assert_eq!(subnets::balance(&asset, &OTHER), 2);
            let last = crate::economy::receipts().pop().unwrap();
            assert_eq!(
                (last.fee, last.asset_sold, last.native_change),
                (BASE_FEE, 2, CHANGE)
            );
            assert_eq!(Free::<Runtime>::get(who), CHANGE);
            assert_eq!(
                submit(&signed(&signer, fee(&asset), withdrawal(&asset, None))),
                Ok((BASE_FEE, true))
            );
            assert_eq!(position(&asset, &who, &VALI).shares, 0);
            assert_eq!(subnets::balance(&asset, &who), base_tokens + 7 + 9);
            stake(&asset, &who, VALI, 2).unwrap();
            let before_tokens = subnets::balance(&asset, &who);
            assert_eq!(
                submit(&signed(&signer, fee(&asset), withdrawal(&asset, None))),
                Ok((BASE_FEE, true))
            );
            assert_eq!(subnets::balance(&asset, &who), before_tokens);
            assert_eq!(position(&asset, &who, &VALI).shares, 0);
            assert_eq!(subnets::balance(&asset, &OTHER), 6);
            assert_eq!(crate::NextNonce::<Runtime>::get(who), 3);
            check(&asset);
        });
    }

    #[test]
    fn position_authority_price_depth_and_all_limits_fail_without_consuming_nonce_or_custody() {
        sp_io::TestExternalities::default().execute_with(|| {
            let signer = Signer::from_seed(&[72; 32]);
            let who = signer.account();
            let asset = prepare(&signer, 5);
            let unchanged = |tx: SignedTx| {
                let root = sp_io::storage::root(sp_runtime::StateVersion::V1);
                assert!(submit(&tx).is_err());
                assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), root);
                assert_eq!(crate::NextNonce::<Runtime>::get(who), 0);
            };
            let attempt = |f, c| unchanged(signed(&signer, f, c));
            attempt(fee(&asset), withdrawal(&asset, None)); // no bid
            bid(&asset, 1);
            attempt(fee(&asset), withdrawal(&asset, None)); // insufficient depth
            bid(&asset, 7);
            attempt(fee(&asset), withdrawal(&asset, Some(4))); // 4+2 > 5
            attempt(fee(&asset), withdrawal(&asset, Some(0)));
            attempt(fee(&asset), withdrawal(&asset, Some(u64::MAX)));
            attempt(
                fee(&asset),
                EconomicCall::Transfer {
                    to: OTHER,
                    amount: 1,
                },
            );
            attempt(
                fee(&asset),
                EconomicCall::Delegation(DelegationCall::Switch {
                    asset: asset.clone(),
                    from: VALI,
                    to: ALT,
                    amount: None,
                }),
            );
            let mut l = fee_limits(&asset);
            attempt(
                FeePayment::StakedBook {
                    validator: ALT,
                    limits: l.clone(),
                },
                withdrawal(&asset, None),
            );
            let other_asset: AssetId = b"SCI".to_vec().try_into().unwrap();
            l.asset = other_asset;
            attempt(
                FeePayment::StakedBook {
                    validator: VALI,
                    limits: l,
                },
                withdrawal(&asset, None),
            );
            for limits in [
                market::BookFee {
                    valid_until: 10,
                    ..fee_limits(&asset)
                },
                market::BookFee {
                    min_price: PRICE + 1,
                    ..fee_limits(&asset)
                },
                market::BookFee {
                    max_tokens: 1,
                    ..fee_limits(&asset)
                },
                market::BookFee {
                    max_change: Some(CHANGE - 1),
                    ..fee_limits(&asset)
                },
            ] {
                attempt(
                    FeePayment::StakedBook {
                        validator: VALI,
                        limits,
                    },
                    withdrawal(&asset, None),
                );
            }
            let mut altered = signed(&signer, fee(&asset), withdrawal(&asset, None));
            if let Action::Paid {
                fee: FeePayment::StakedBook { limits, .. },
                ..
            } = &mut altered.action
            {
                limits.max_tokens += 1;
            }
            unchanged(altered);
            let outsider = Signer::from_seed(&[73; 32]);
            fund(&asset, &outsider.account(), 100);
            unchanged(signed(&outsider, fee(&asset), withdrawal(&asset, None)));
            redeem(&asset, &who, VALI, Some(4)).unwrap(); // only one staked, enough tokens liquid
            attempt(fee(&asset), withdrawal(&asset, None));
            assert!(subnets::balance(&asset, &who) >= 2);
            assert!(crate::economy::receipts().is_empty());
            check(&asset);
        });
    }

    #[test]
    fn staked_fee_and_partial_request_share_one_rounding_step() {
        sp_io::TestExternalities::default().execute_with(|| {
            let signer = Signer::from_seed(&[75; 32]);
            let who = signer.account();
            let asset = prepare(&signer, 3);
            for holder in [OTHER, ALT] {
                fund(&asset, &holder, 3);
                stake(&asset, &holder, VALI, 3).unwrap();
            }
            epoch_dividend(&asset, &VALI, 6); // Each position has exactly five redeemable grains.
            let before = position(&asset, &who, &VALI);
            assert_eq!((before.stake, before.max_partial), (5, 4));
            add_balance(&OTHER, BASE_FEE).unwrap();
            market::dispatch(
                &OTHER,
                10,
                &MarketCall::Place {
                    asset: asset.clone(),
                    side: Side::Buy,
                    quantity: 1,
                    price: BASE_FEE,
                },
            )
            .unwrap();
            let liquid = subnets::balance(&asset, &who);
            // A separate one-grain debit would ceiling the share count and
            // leave only three whole redeemable grains. The signed gross is five.
            assert_eq!(
                submit(&signed(&signer, fee(&asset), withdrawal(&asset, Some(4)))),
                Ok((BASE_FEE, true))
            );
            assert_eq!(position(&asset, &who, &VALI).shares, 0);
            assert_eq!(subnets::balance(&asset, &who), liquid + 4);
            assert_eq!(crate::economy::receipts()[0].asset_sold, 1);
            check(&asset);
        })
    }
    #[test]
    fn historical_fee_encodings_are_stable_and_new_shape_is_gated() {
        sp_io::TestExternalities::default().execute_with(|| {
            let signer = Signer::from_seed(&[74; 32]);
            let asset = prepare(&signer, 10);
            bid(&asset, 5);
            assert_eq!(FeePayment::Native.encode(), vec![0]);
            assert_eq!(FeePayment::Book(fee_limits(&asset)).encode()[0], 1);
            assert_eq!(FeePayment::Service.encode(), vec![2]);
            assert_eq!(FeePayment::Grant { sponsor: OTHER }.encode()[0], 3);
            assert_eq!(fee(&asset).encode()[0], 4);
            crate::sdk::transactions::Enabled::<Runtime>::put(false);
            let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
            assert!(submit(&signed(&signer, fee(&asset), withdrawal(&asset, None))).is_err());
            assert!(submit(&signed(
                &signer,
                fee(&asset),
                EconomicCall::Transfer {
                    to: OTHER,
                    amount: 1
                }
            ))
            .is_err());
            assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
        });
    }
}
