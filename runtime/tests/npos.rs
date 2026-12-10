//! Silt v2 (NPoS) in the runtime: one genesis validator, staking flows, slashing and the
//! stewards' limits (silt/NPOS.md, Dec 19 test bar item 1).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use frame_support::genesis_builder_helper::build_state;
use frame_support::traits::{Contains, fungible::Inspect};
use node_subtensor_runtime::{
    Balances, Executive, Header, Runtime, RuntimeCall, RuntimeGenesisConfig, RuntimeOrigin, Seats,
    Session, Staking, System, npos,
};
use pallet_staking::{ActiveEra, CurrentEra, RewardDestination, UnappliedSlashes};
use sp_core::{H256, Pair, sr25519};
use sp_runtime::traits::{Dispatchable, Header as _};
use sp_silt_consensus::SiltPreDigest;
use subtensor_runtime_common::{AccountId, TaoBalance, time::SLOT_DURATION};

const S0: u64 = 600_000_000;
const SILT: u64 = 1_000_000_000;
/// Short sessions for tests: 10 slots, so an era is 60 blocks.
const EPOCH: u64 = 10;

fn account(seed: &str) -> AccountId {
    AccountId::from(sr25519::Pair::from_string(seed, None).unwrap().public())
}

fn alice() -> AccountId {
    account("//Alice")
}

fn bob() -> AccountId {
    account("//Bob")
}

fn merge(base: &mut serde_json::Value, patch: serde_json::Value) {
    match (base, patch) {
        (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
            for (k, v) in p {
                merge(b.entry(k).or_insert(serde_json::Value::Null), v);
            }
        }
        (b, p) => *b = p,
    }
}

fn ext() -> sp_io::TestExternalities {
    let mut ext = sp_io::TestExternalities::new_empty();
    let mut full = serde_json::to_value(RuntimeGenesisConfig::default()).unwrap();
    let patch: serde_json::Value =
        serde_json::from_slice(&node_subtensor_runtime::generate_genesis_json()).unwrap();
    merge(&mut full, patch);
    merge(&mut full, serde_json::json!({ "seats": { "epochLength": EPOCH } }));
    ext.execute_with(|| {
        build_state::<RuntimeGenesisConfig>(serde_json::to_vec(&full).unwrap()).expect("genesis builds");
    });
    ext
}

/// Produce block `n` (slot `S0 + n`, led by Alice's seat 0) through `Executive`.
fn produce(n: u32) {
    let parent = if n == 1 { H256::repeat_byte(0x11) } else { System::parent_hash() };
    let slot = S0 + u64::from(n);
    let digest = sp_runtime::Digest { logs: vec![SiltPreDigest { slot, seat: 0, key_gen: 0 }.to_digest_item()] };
    Executive::initialize_block(&Header::new(n, Default::default(), Default::default(), parent, digest));
    RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: slot * SLOT_DURATION })
        .dispatch(RuntimeOrigin::none())
        .unwrap();
    Executive::finalize_block();
}

fn run_to(n: u32) {
    let from = System::block_number() + 1;
    for b in from..=n {
        produce(b);
    }
}

/// Run until era `era` is active.
fn run_to_era(era: u32) {
    while ActiveEra::<Runtime>::get().map(|e| e.index).unwrap_or(0) < era {
        run_to(System::block_number() + 1);
        assert!(System::block_number() < 100_000, "era {era} never started");
    }
}

fn signed(who: &AccountId, call: RuntimeCall) -> sp_runtime::DispatchResultWithInfo<frame_support::dispatch::PostDispatchInfo> {
    call.dispatch(RuntimeOrigin::signed(who.clone()))
}

fn free(who: &AccountId) -> u64 {
    u64::from(Balances::balance(who))
}

fn staking(call: pallet_staking::Call<Runtime>) -> RuntimeCall {
    RuntimeCall::Staking(call)
}

#[test]
fn genesis_has_one_validator_and_its_session() {
    ext().execute_with(|| {
        assert_eq!(Session::validators(), vec![alice()]);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 1);
        assert_eq!(CurrentEra::<Runtime>::get(), Some(0));
        assert!(pallet_staking::Validators::<Runtime>::contains_key(alice()));
        assert_eq!(Staking::ledger(alice().into()).unwrap().active, TaoBalance::from(1_000 * SILT));
        assert_eq!(pallet_silt_seats::EligibleCount::<Runtime>::get(), 1);
        assert_eq!(pallet_silt_seats::SessionSeats::<Runtime>::get().into_inner(), vec![Some(0)]);
        // Blocks run and sessions follow the seats epoch.
        run_to(EPOCH as u32 * 2 + 1);
        assert!(Session::current_index() >= 2);
        assert_eq!(Session::validators(), vec![alice()]);
    });
}

#[test]
fn bond_nominate_payout_and_instant_unstake() {
    ext().execute_with(|| {
        run_to(1);
        assert!(signed(&bob(), staking(pallet_staking::Call::bond {
            value: (100 * SILT).into(),
            payee: RewardDestination::Stash,
        })).is_ok());
        assert!(signed(&bob(), staking(pallet_staking::Call::nominate {
            targets: vec![sp_runtime::MultiAddress::Id(alice())],
        })).is_ok());
        // Bob's nomination is in the exposure of the era after next.
        run_to_era(2);
        let exposure = Staking::eras_stakers(2, &alice());
        assert_eq!(exposure.others.len(), 1);
        run_to_era(3);

        let issuance = Balances::total_issuance();
        let pot = free(&Seats::pot_account());
        let bob_before = free(&bob());
        let alice_before = free(&alice());
        assert!(signed(&bob(), staking(pallet_staking::Call::payout_stakers { validator_stash: alice(), era: 2 })).is_ok());
        let bob_reward = free(&bob()) - bob_before;
        let alice_reward = Staking::ledger(alice().into()).unwrap().active - TaoBalance::from(1_000 * SILT);
        assert!(bob_reward > 0, "nominator paid");
        assert!(u64::from(alice_reward) > 0 || free(&alice()) > alice_before, "validator paid");
        // A payout moves SILT out of the reward pot; issuance does not change.
        assert_eq!(Balances::total_issuance(), issuance);
        assert!(free(&Seats::pot_account()) < pot);

        // Instant unstake: free at once, no unlocking chunk.
        let before = free(&bob());
        assert!(signed(&bob(), staking(pallet_staking::Call::unbond { value: (40 * SILT).into() })).is_ok());
        assert_eq!(free(&bob()), before + 40 * SILT);
        assert!(Staking::ledger(bob().into()).unwrap().unlocking.is_empty());
    });
}

#[test]
fn validator_slash_is_deferred_and_the_stewards_can_cancel_until_day_90() {
    ext().execute_with(|| {
        run_to(1);
        assert!(signed(&bob(), staking(pallet_staking::Call::bond {
            value: (100 * SILT).into(),
            payee: RewardDestination::Stash,
        })).is_ok());
        assert!(signed(&bob(), staking(pallet_staking::Call::nominate {
            targets: vec![sp_runtime::MultiAddress::Id(alice())],
        })).is_ok());
        run_to_era(2);
        // An equivocation by the only validator: (3·1/1)² capped at 100% of its own stake.
        <npos::ReportEquivocation as pallet_silt_seats::SeatOffence<AccountId>>::report(
            alice(),
            pallet_silt_seats::EquivocationKind::Block,
        );
        let era = ActiveEra::<Runtime>::get().unwrap().index;
        // Staking applies a slash at the start of era slash_era + SlashDeferDuration + 1.
        let apply_at = era + <Runtime as pallet_staking::Config>::SlashDeferDuration::get() + 1;
        let pending = UnappliedSlashes::<Runtime>::get(apply_at);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].validator, alice());
        assert!(pending[0].others.is_empty(), "nominators are never slashed");
        // A second report of the same offence is a duplicate.
        <npos::ReportEquivocation as pallet_silt_seats::SeatOffence<AccountId>>::report(
            alice(),
            pallet_silt_seats::EquivocationKind::Vote,
        );
        assert_eq!(UnappliedSlashes::<Runtime>::get(apply_at).len(), 1);

        // After day 90 the stewards cannot cancel.
        let cancel = staking(pallet_staking::Call::cancel_deferred_slash { era: apply_at, slash_indices: vec![0] });
        let now = System::block_number();
        System::set_block_number(npos::STEWARD_UNTIL);
        assert!(cancel.clone().dispatch(RuntimeOrigin::root()).is_err());
        System::set_block_number(now);
        // Before, sudo (Root) can.
        assert!(cancel.dispatch(RuntimeOrigin::root()).is_ok());
        assert!(UnappliedSlashes::<Runtime>::get(apply_at).is_empty());
    });
}

#[test]
fn closed_calls_and_sudo_end_at_day_90() {
    ext().execute_with(|| {
        let keys = RuntimeCall::Session(pallet_session::Call::set_keys {
            keys: pallet_silt_seats::SiltSessionKeys::default(),
            proof: vec![],
        });
        assert!(!npos::NposCallFilter::contains(&keys));
        let configs = staking(pallet_staking::Call::set_invulnerables { invulnerables: vec![] });
        assert!(!npos::NposCallFilter::contains(&configs));
        let sudo_closed = RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(configs) });
        assert!(!npos::NposCallFilter::contains(&sudo_closed));
        let count = staking(pallet_staking::Call::set_validator_count { new: 4 });
        let sudo_count = RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(count) });
        assert!(npos::NposCallFilter::contains(&sudo_count));
        System::set_block_number(npos::STEWARD_UNTIL);
        assert!(!npos::NposCallFilter::contains(&sudo_count));
        // Post-quantum accounts can never be switched off (they could be switched on).
        let off = RuntimeCall::AdminUtils(
            pallet_admin_utils::Call::sudo_set_hashed_accounts_enabled { enabled: false },
        );
        let on = RuntimeCall::AdminUtils(
            pallet_admin_utils::Call::sudo_set_hashed_accounts_enabled { enabled: true },
        );
        System::set_block_number(1);
        assert!(!npos::NposCallFilter::contains(&RuntimeCall::Sudo(pallet_sudo::Call::sudo {
            call: Box::new(off)
        })));
        assert!(npos::NposCallFilter::contains(&RuntimeCall::Sudo(pallet_sudo::Call::sudo {
            call: Box::new(on)
        })));
        System::set_block_number(npos::STEWARD_UNTIL);
        // Ordinary staking stays open.
        let nominate = staking(pallet_staking::Call::chill {});
        assert!(npos::NposCallFilter::contains(&nominate));
    });
}

#[test]
fn at_day_90_sudo_root_schedules_and_safe_mode_end() {
    ext().execute_with(|| {
        run_to(1);
        assert!(pallet_sudo::Key::<Runtime>::get().is_some());
        // A Root call scheduled for after the cutoff, and safe mode entered.
        let remark = RuntimeCall::System(frame_system::Call::remark_with_event { remark: vec![1] });
        assert!(RuntimeCall::Scheduler(pallet_scheduler::Call::schedule {
            when: npos::STEWARD_UNTIL + 10,
            maybe_periodic: None,
            priority: 0,
            call: Box::new(remark),
        })
        .dispatch(RuntimeOrigin::root())
        .is_ok());
        pallet_safe_mode::EnteredUntil::<Runtime>::put(npos::STEWARD_UNTIL + 100);
        System::set_block_number(npos::STEWARD_UNTIL - 1);
        produce(npos::STEWARD_UNTIL);
        assert!(pallet_sudo::Key::<Runtime>::get().is_none());
        assert!(pallet_safe_mode::EnteredUntil::<Runtime>::get().is_none());
        assert!(pallet_scheduler::Agenda::<Runtime>::get(npos::STEWARD_UNTIL + 10).iter().all(|s| s.is_none()));
        // And the stewards cannot cancel slashes any more.
        let cancel = staking(pallet_staking::Call::cancel_deferred_slash { era: 1, slash_indices: vec![0] });
        assert!(cancel.dispatch(RuntimeOrigin::root()).is_err());
    });
}

#[test]
fn rewards_conserve_silt_to_the_rao() {
    ext().execute_with(|| {
        let issuance0 = u64::from(Balances::total_issuance());
        let minted0 = u64::from(pallet_subtensor::SiltMinted::<Runtime>::get());
        let pot = Seats::pot_account();
        let alice0 = u64::from(Staking::ledger(alice().into()).unwrap().active);
        run_to_era(4);
        let blocks = u64::from(System::block_number());
        let minted = u64::from(pallet_subtensor::SiltMinted::<Runtime>::get()) - minted0;
        // Exactly 0.25 SILT per block, all of it into the reward pot.
        assert_eq!(minted, blocks * SILT / 4);
        assert_eq!(u64::from(Balances::total_issuance()) - issuance0, minted);
        let pot_before = free(&pot);
        for era in 1..=3 {
            assert!(signed(&bob(), staking(pallet_staking::Call::payout_stakers { validator_stash: alice(), era })).is_ok());
        }
        let paid = u64::from(Staking::ledger(alice().into()).unwrap().active) - alice0;
        assert!(paid > 0);
        // Payouts move SILT from the pot to the staker: nothing minted, nothing lost.
        assert_eq!(pot_before - free(&pot), paid);
        assert_eq!(u64::from(Balances::total_issuance()) - issuance0, minted);
        // Every rao minted is either paid out or still in the pot (above its ED).
        let ed = u64::from(<Runtime as pallet_balances::Config>::ExistentialDeposit::get());
        assert_eq!(free(&pot) - ed + paid, minted);
    });
}
