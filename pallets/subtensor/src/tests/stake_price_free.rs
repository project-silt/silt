//! Silt (Dec 10, binding): no staking rule reads the alpha price. These tests pin the two
//! staking rules that used to read it (the child-key `StakeThreshold` total and the
//! small-nomination minimum): moving the price, even to 0 or to an extreme, changes nothing.
//! A price that a tiny self-trade on a thin order book can move must not decide who keeps a
//! nomination or who may have children (audit O-H1).
#![allow(clippy::unwrap_used)]

use super::mock::*;
use crate::*;
use sp_core::U256;
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{AlphaBalance, NetUid};

const PRICES: [f64; 4] = [0.0, 0.000_000_001, 1.0, 1_000_000_000.0];

#[test]
fn hotkey_total_for_the_child_threshold_is_raw_alpha_whatever_the_price() {
    new_test_ext(1).execute_with(|| {
        let (one, two) = (NetUid::from(1), NetUid::from(2));
        add_network(one, 1, 0);
        add_network(two, 1, 0);
        let (hotkey, coldkey) = (U256::from(1), U256::from(2));
        SubtensorModule::create_account_if_non_existent(&coldkey, &hotkey).unwrap();
        for netuid in [one, two] {
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &coldkey,
                netuid,
                AlphaBalance::from(1_000_000),
            );
        }
        for price in PRICES {
            set_mock_alpha_price(one, U64F64::from_num(price));
            set_mock_alpha_price(two, U64F64::from_num(price));
            assert_eq!(
                SubtensorModule::get_total_alpha_stake_for_hotkey(&hotkey),
                AlphaBalance::from(2_000_000),
                "price {price}"
            );
        }
    });
}

#[test]
fn the_small_nomination_minimum_is_alpha_whatever_the_price() {
    for price in PRICES {
        new_test_ext(1).execute_with(|| {
            let netuid = NetUid::from(1);
            add_network(netuid, 1, 0);
            NominatorMinRequiredStake::<Test>::put(1_000_000);
            let min = SubtensorModule::get_nominator_min_required_stake();
            assert!(min > 1);
            let (hotkey, owner) = (U256::from(1), U256::from(2));
            let (keeps, cleared) = (U256::from(3), U256::from(4));
            SubtensorModule::create_account_if_non_existent(&owner, &hotkey).unwrap();
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &keeps,
                netuid,
                AlphaBalance::from(min),
            );
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &cleared,
                netuid,
                AlphaBalance::from(min - 1),
            );
            set_mock_alpha_price(netuid, U64F64::from_num(price));

            SubtensorModule::clear_small_nominations();

            assert_eq!(
                SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                    &hotkey, &keeps, netuid
                ),
                AlphaBalance::from(min),
                "a nomination at the minimum stays staked at price {price}"
            );
            assert_eq!(
                SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
                    &hotkey, &cleared, netuid
                ),
                AlphaBalance::ZERO,
                "a nomination below the minimum is moved to free alpha at price {price}"
            );
        });
    }
}
