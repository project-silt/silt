// Silt: tests of the Silt diff (silt/NPOS.md 2A): unslashable nominators, instant nominator
// unbonding, mid-era forfeiture, the validator delay after chilling, and the paid ledger.

use super::*;
use frame_support::{assert_ok, traits::fungible::Inspect};
use mock::*;
use sp_runtime::Perbill;

fn free(who: AccountId) -> Balance {
	<Balances as Inspect<AccountId>>::balance(&who)
		- pallet_balances::Holds::<Test>::get(who).iter().map(|h| h.amount).sum::<Balance>()
}

#[test]
fn nominators_are_not_slashed() {
	ExtBuilder::default().validator_count(4).set_status(41, StakerStatus::Validator).build_and_execute(|| {
		start_active_era(1);
		let exposure = Staking::eras_stakers(active_era(), &11);
		assert_eq!(exposure.others.first().unwrap().who, 101);
		let nominator_stake = Staking::ledger(101.into()).unwrap().active;
		let validator_stake = Staking::ledger(11.into()).unwrap().active;

		on_offence_now(&[offence_from(11, None)], &[Perbill::from_percent(5)]);

		assert_eq!(Staking::ledger(101.into()).unwrap().active, nominator_stake);
		assert_eq!(
			Staking::ledger(11.into()).unwrap().active,
			validator_stake - Perbill::from_percent(5) * exposure.own
		);
	});
}

#[test]
fn nominator_unbonds_instantly() {
	ExtBuilder::default().build_and_execute(|| {
		start_active_era(1);
		let before = free(101);
		assert_ok!(Staking::unbond(RuntimeOrigin::signed(101), 100));
		let ledger = Staking::ledger(101.into()).unwrap();
		assert!(ledger.unlocking.is_empty());
		assert_eq!(free(101), before + 100);
	});
}

#[test]
fn nominator_full_unbond_kills_the_stash() {
	ExtBuilder::default().build_and_execute(|| {
		start_active_era(1);
		let total = Staking::ledger(101.into()).unwrap().total;
		let before = free(101);
		assert_ok!(Staking::unbond(RuntimeOrigin::signed(101), total));
		assert!(Staking::ledger(101.into()).is_err());
		assert_eq!(free(101), before + total);
	});
}

#[test]
fn validator_unbonds_with_delay_also_after_chilling() {
	ExtBuilder::default().build_and_execute(|| {
		start_active_era(1);
		// Still a validator: the usual delay.
		assert_ok!(Staking::unbond(RuntimeOrigin::signed(11), 10));
		let ledger = Staking::ledger(11.into()).unwrap();
		assert_eq!(ledger.unlocking.len(), 1);
		assert_eq!(ledger.unlocking[0].era, current_era() + BondingDuration::get());

		// Chilled and turned nominator: still the delay for `BondingDuration` eras.
		assert_ok!(Staking::chill(RuntimeOrigin::signed(11)));
		assert_ok!(Staking::nominate(RuntimeOrigin::signed(11), vec![21]));
		assert!(!Staking::unbonds_instantly(&11));
		assert_ok!(Staking::unbond(RuntimeOrigin::signed(11), 10));
		assert!(Staking::ledger(11.into()).unwrap().unlocking.iter().all(|c| c.era > current_era()));

		// After the delay it is an ordinary nominator.
		start_active_era(1 + BondingDuration::get());
		assert!(Staking::unbonds_instantly(&11));
		assert!(ValidatorUnbondFrom::<Test>::get(11).is_none());
	});
}

/// Era 1 reward of nominator 101 when it unstakes `unstake` during era 1.
fn era_one_reward_with_unstake(unstake: Balance) -> Balance {
	let mut reward = 0;
	ExtBuilder::default().nominate(true).build_and_execute(|| {
		start_active_era(1);
		assert_ok!(Staking::set_payee(RuntimeOrigin::signed(101), RewardDestination::Stash));
		if unstake > 0 {
			assert_ok!(Staking::unbond(RuntimeOrigin::signed(101), unstake));
		}
		reward_all_elected();
		start_active_era(2);
		let before = free(101);
		make_all_reward_payment(1);
		reward = free(101) - before;
	});
	reward
}

#[test]
fn unstaking_mid_era_forfeits_that_part_of_the_reward() {
	let full = era_one_reward_with_unstake(0);
	let half = era_one_reward_with_unstake(250);
	let none = era_one_reward_with_unstake(500);
	assert!(full > 0);
	assert_eq!(none, 0);
	assert!(half < full && half > 0, "full {full}, half {half}");
	// 101 bonds 500; unstaking 250 keeps half (up to rounding over two validators).
	assert!(half.abs_diff(full / 2) <= 2, "full {full}, half {half}");
}

#[test]
fn unbonded_in_era_and_paid_are_pruned_with_the_era() {
	ExtBuilder::default().nominate(true).build_and_execute(|| {
		start_active_era(1);
		assert_ok!(Staking::unbond(RuntimeOrigin::signed(101), 100));
		assert!(UnbondedInEra::<Test>::get(1, 101).is_some());
		reward_all_elected();
		start_active_era(2);
		make_all_reward_payment(1);
		assert!(ErasRewardPaid::<Test>::get(1) > 0);
		Staking::clear_era_information(1);
		assert!(UnbondedInEra::<Test>::get(1, 101).is_none());
		assert_eq!(ErasRewardPaid::<Test>::get(1), 0);
	});
}
