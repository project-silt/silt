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
        // A coordinated equivocation (k = 2) against one validator: (3·1/1)² capped at 100%
        // of its own stake. A lone one (k = 1) would cost nothing.
        let now_session = Session::current_index();
        let validators = Session::validators().len() as u32;
        report_coordinated(alice(), now_session, validators);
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
            now_session,
            validators,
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
        // Post-quantum accounts are a constant (A-H1): the switch is closed both ways.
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
        assert!(!npos::NposCallFilter::contains(&RuntimeCall::Sudo(pallet_sudo::Call::sudo {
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
fn an_upgrade_authorized_before_day_90_cannot_be_applied_after_it() {
    // C-H1: `apply_authorized_upgrade` needs no origin. The authorize/apply calls are always
    // filtered, also under sudo, and the cutoff clears any authorization already stored.
    ext().execute_with(|| {
        run_to(1);
        let hash = H256::repeat_byte(7);
        for call in [
            frame_system::Call::authorize_upgrade { code_hash: hash },
            frame_system::Call::authorize_upgrade_without_checks { code_hash: hash },
            frame_system::Call::apply_authorized_upgrade { code: vec![1, 2, 3] },
        ] {
            let call = RuntimeCall::System(call);
            assert!(!npos::NposCallFilter::contains(&call));
            assert!(!npos::NposCallFilter::contains(&RuntimeCall::Sudo(pallet_sudo::Call::sudo {
                call: Box::new(call.clone())
            })));
        }
        // An authorization that got in anyway (here written directly) is gone at the cutoff,
        // and applying is refused after it.
        let key = frame_support::storage::storage_prefix(b"System", b"AuthorizedUpgrade");
        System::do_authorize_upgrade(hash, false);
        assert!(frame_support::storage::unhashed::exists(&key));
        System::set_block_number(npos::STEWARD_UNTIL - 1);
        produce(npos::STEWARD_UNTIL);
        assert!(!frame_support::storage::unhashed::exists(&key));
        let apply = RuntimeCall::System(frame_system::Call::apply_authorized_upgrade { code: vec![1, 2, 3] });
        assert!(apply.dispatch(RuntimeOrigin::none()).is_err());
    });
}

#[test]
fn closed_calls_stay_closed_inside_every_wrapper() {
    // A-H1 / C-L1: sudo dispatches as Root, which skips the base filter, so the sudo guard
    // opens every wrapper that carries a call.
    ext().execute_with(|| {
        run_to(1);
        let off = RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_hashed_accounts_enabled { enabled: false });
        let b = |c: RuntimeCall| Box::new(c);
        let wrapped = [
            RuntimeCall::Utility(pallet_subtensor_utility::Call::with_weight { call: b(off.clone()), weight: Default::default() }),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::dispatch_as {
                as_origin: Box::new(node_subtensor_runtime::OriginCaller::system(frame_system::RawOrigin::Root)),
                call: b(off.clone()),
            }),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::if_else { main: b(off.clone()), fallback: b(off.clone()) }),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::as_derivative { index: 0, call: b(off.clone()) }),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::batch {
                calls: vec![RuntimeCall::Utility(pallet_subtensor_utility::Call::with_weight {
                    call: b(off.clone()),
                    weight: Default::default(),
                })],
            }),
            RuntimeCall::Scheduler(pallet_scheduler::Call::schedule {
                when: 10,
                maybe_periodic: None,
                priority: 0,
                call: b(off.clone()),
            }),
            RuntimeCall::System(frame_system::Call::set_storage { items: vec![] }),
            RuntimeCall::System(frame_system::Call::kill_prefix { prefix: vec![], subkeys: 0 }),
            // R11-L5: no upgrade without set_code's spec_name / spec_version checks.
            RuntimeCall::System(frame_system::Call::set_code_without_checks { code: vec![] }),
        ];
        for w in wrapped {
            assert!(npos::contains_closed(&w), "{w:?}");
            assert!(!npos::NposCallFilter::contains(&RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: b(w) })));
        }
        // The Root-only wrappers are closed even with an ordinary call inside.
        let remark = RuntimeCall::System(frame_system::Call::remark { remark: vec![] });
        let ww = RuntimeCall::Utility(pallet_subtensor_utility::Call::with_weight { call: b(remark.clone()), weight: Default::default() });
        assert!(!npos::NposCallFilter::contains(&ww));
        // R11-L5: set_code (with its checks) stays open to sudo before day 90.
        let set_code = RuntimeCall::System(frame_system::Call::set_code { code: vec![] });
        assert!(!npos::contains_closed(&set_code));
        assert!(npos::NposCallFilter::contains(&RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: b(set_code) })));
        // An ordinary sudo call still runs before day 90.
        let count = staking(pallet_staking::Call::set_validator_count { new: 2 });
        assert!(npos::NposCallFilter::contains(&RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: b(count) })));
    });
}

#[test]
fn equivocations_are_dated_by_their_evidence_and_reported_once() {
    use pallet_silt_seats::{Error, OffenceTime, ReportedOffences, SessionHistory};
    ext().execute_with(|| {
        run_to_era(2);
        // The seats session counter follows pallet-session.
        assert_eq!(Seats::current_session(), Session::current_index());
        // C-H2: a block from the genesis epoch, and a vote in set 0, are dated to session 0,
        // not to today's session.
        let genesis_slot = pallet_silt_seats::GenesisSlot::<Runtime>::get().unwrap();
        assert_eq!(Seats::offence_session(OffenceTime::Slot(genesis_slot)).ok(), Some((0, 1)));
        assert_eq!(Seats::offence_session(OffenceTime::Set(0)).ok(), Some((0, 1)));
        // A slot in the future is not evidence of anything.
        assert!(Seats::offence_session(OffenceTime::Slot(u64::MAX)).is_err());
        // Staking slashes the era the offence happened in (era 0), not the active era.
        // (Coordinated, k = 2: a lone equivocation slashes nothing.)
        report_coordinated(alice(), 0, 1);
        let defer = <Runtime as pallet_staking::Config>::SlashDeferDuration::get();
        assert_eq!(UnappliedSlashes::<Runtime>::get(defer + 1).len(), 1, "slashed for era 0");
        // C-M1: one canonical key per offence; a second report of it (however its proof is
        // encoded, halves swapped or not) is refused.
        let key = Seats::block_offence_key(0, genesis_slot);
        ReportedOffences::<Runtime>::insert(0, key, ());
        assert!(matches!(
            Seats::ensure_new_offence(key, OffenceTime::Slot(genesis_slot)),
            Err(Error::<Runtime>::AlreadySlashed)
        ));
        assert_eq!(
            Seats::vote_offence_key(0, 3, 7, 1),
            Seats::vote_offence_key(0, 3, 7, 1),
        );
        assert_ne!(Seats::vote_offence_key(0, 3, 7, 0), Seats::vote_offence_key(0, 3, 7, 1));
        // C-H2: proofs older than the slash deferral are refused, and their dedup entries go.
        SessionHistory::<Runtime>::mutate(|h| {
            if let Some(last) = h.last_mut() {
                last.0 = pallet_silt_seats::OFFENCE_MAX_AGE_SESSIONS + 1;
            }
        });
        assert!(matches!(
            Seats::offence_session(OffenceTime::Slot(genesis_slot)),
            Err(Error::<Runtime>::ProofTooOld)
        ));
    });
}

#[test]
fn a_seat_that_keeps_missing_sits_out_from_the_next_session_but_never_the_last_one() {
    // C-M2: missed slots never change the leader schedule mid-session; a flagged seat sits out
    // the next session, unless it is the only one (then it stays, so slots have a leader).
    ext().execute_with(|| {
        run_to(1);
        let seat = pallet_silt_seats::SeatOf::<Runtime>::get(alice()).unwrap();
        pallet_silt_seats::SitOutNextSession::<Runtime>::insert(seat, ());
        let session = Session::current_index();
        while Session::current_index() == session {
            produce(System::block_number() + 1);
        }
        assert!(pallet_silt_seats::SitOutNextSession::<Runtime>::iter().next().is_none());
        assert_eq!(pallet_silt_seats::EligibleCount::<Runtime>::get(), 1);
        assert_eq!(pallet_silt_seats::Eligible::<Runtime>::get(0), Some(seat));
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

// ---------------------------------------------------------------- review P-1: the guaranteed seat

use frame_election_provider_support::ElectionProvider;
use pallet_silt_seats::OnValidatorKey;

/// A funded candidate that bonds `bond` SILT and validates; with session keys if `keys`.
fn candidate(seed: &str, bond: u64, keys: bool) -> AccountId {
    let who = account(seed);
    pallet_balances::Pallet::<Runtime>::force_set_balance(RuntimeOrigin::root(), who.clone().into(), ((bond + 10) * SILT).into()).unwrap();
    assert!(signed(&who, staking(pallet_staking::Call::bond { value: (bond * SILT).into(), payee: RewardDestination::Stash })).is_ok());
    assert!(signed(&who, staking(pallet_staking::Call::validate { prefs: Default::default() })).is_ok());
    if keys {
        npos::SetSessionKeys::key_set(&who, sp_core::blake2_256(seed.as_bytes()).into()).unwrap();
    }
    who
}

/// `count` nominators, each backing `targets` with `bond` SILT.
fn nominators(tag: &str, count: u32, bond: u64, targets: &[AccountId]) {
    for i in 0..count {
        let who = account(&format!("//{tag}{i}"));
        pallet_balances::Pallet::<Runtime>::force_set_balance(RuntimeOrigin::root(), who.clone().into(), ((bond + 10) * SILT).into()).unwrap();
        assert!(signed(&who, staking(pallet_staking::Call::bond { value: (bond * SILT).into(), payee: RewardDestination::Stash })).is_ok());
        let targets = targets.iter().cloned().map(sp_runtime::MultiAddress::Id).collect();
        assert!(signed(&who, staking(pallet_staking::Call::nominate { targets })).is_ok());
    }
}

fn winners() -> Vec<AccountId> {
    let mut w: Vec<_> = npos::SiltElection::elect(0).unwrap().0.into_iter().map(|(v, _)| v).collect();
    w.sort();
    w
}

fn end_guarantee(who: &AccountId) -> sp_runtime::DispatchResultWithInfo<frame_support::dispatch::PostDispatchInfo> {
    signed(who, RuntimeCall::Seats(pallet_silt_seats::Call::end_guaranteed_seat {}))
}

#[test]
fn c1_takeover_fails_against_the_guaranteed_seat_with_and_without_keys() {
    ext().execute_with(|| {
        run_to(1);
        assert_eq!(pallet_silt_seats::GuaranteedValidator::<Runtime>::get(), Some(alice()));
        // The reproduction from review P-1: richer candidates, many nominators, count 1.
        let keyed = candidate("//Keyed", 2_000, true);
        let keyless = candidate("//Keyless", 3_000, false);
        nominators("Nom", 20, 200, &[keyed.clone(), keyless.clone()]);
        assert_eq!(winners(), vec![alice()]);
        run_to_era(2);
        assert_eq!(Session::validators(), vec![alice()]);
        // The seat's exposure is Alice's real backing only (the election's voter is removed).
        let era = ActiveEra::<Runtime>::get().unwrap().index;
        let exposure = pallet_staking::ErasStakersOverview::<Runtime>::get(era, alice()).unwrap();
        assert_eq!(exposure.total, TaoBalance::from(1_000 * SILT));

        // Once Alice ends her guarantee the election is open: the keyed candidate wins, and
        // the richer keyless one is never elected (option c).
        assert!(end_guarantee(&alice()).is_ok());
        assert_eq!(winners(), vec![keyed.clone()]);
        // (rc12: chill through the call, so the voter list follows; a raw storage removal would
        // leave a stale list entry.)
        assert!(signed(&keyed, staking(pallet_staking::Call::chill {})).is_ok());
        assert_eq!(winners(), vec![alice()], "keyless candidates are not electable");
    });
}

#[test]
fn ending_the_guarantee_is_stash_only_one_way_and_open_after_day_90() {
    ext().execute_with(|| {
        run_to(1);
        assert!(end_guarantee(&bob()).is_err());
        // Root cannot end it either: the call needs the stash's own signature.
        assert!(RuntimeCall::Seats(pallet_silt_seats::Call::end_guaranteed_seat {})
            .dispatch(RuntimeOrigin::root())
            .is_err());
        let call = RuntimeCall::Seats(pallet_silt_seats::Call::end_guaranteed_seat {});
        System::set_block_number(npos::STEWARD_UNTIL + 1);
        assert!(npos::NposCallFilter::contains(&call));
        assert!(node_subtensor_runtime::SafeModeWhitelistedCalls::contains(&call));
        assert!(end_guarantee(&alice()).is_ok());
        assert_eq!(pallet_silt_seats::GuaranteedValidator::<Runtime>::get(), None);
        // One-way: a second call fails, and there is no call that sets it.
        assert!(end_guarantee(&alice()).is_err());
        // Keys can be replaced but never removed (a purged winner would leave the seat empty).
        let purge = RuntimeCall::Session(pallet_session::Call::purge_keys {});
        assert!(!npos::NposCallFilter::contains(&purge));
    });
}

#[test]
fn with_count_4_the_guaranteed_seat_and_the_3_best_are_elected() {
    ext().execute_with(|| {
        run_to(1);
        let c: Vec<_> = (0..5).map(|i| candidate(&format!("//Cand{i}"), 2_000 + 500 * i, true)).collect();
        nominators("Back", 10, 300, &c[2..]);
        pallet_staking::ValidatorCount::<Runtime>::put(4);
        let mut want = vec![alice(), c[2].clone(), c[3].clone(), c[4].clone()];
        want.sort();
        assert_eq!(winners(), want);
    });
}

#[test]
fn the_guaranteed_validator_is_slashable_and_an_unready_seat_keeps_the_previous_set() {
    ext().execute_with(|| {
        run_to(1);
        let other = candidate("//Other", 5_000, true);
        run_to_era(2);
        // Full (100%) slash of Alice's own stake for a coordinated equivocation (k = 2),
        // applied after the delay.
        let now_session = Session::current_index();
        let validators = Session::validators().len() as u32;
        report_coordinated(alice(), now_session, validators);
        let era = ActiveEra::<Runtime>::get().unwrap().index;
        let apply_at = era + <Runtime as pallet_staking::Config>::SlashDeferDuration::get() + 1;
        assert_eq!(UnappliedSlashes::<Runtime>::get(apply_at).len(), 1);
        let before = Staking::ledger(alice().into()).unwrap().active;
        run_to_era(apply_at);
        let after = Staking::ledger(alice().into()).map(|l| l.active).unwrap_or_default();
        assert!(after < before, "the guaranteed validator was slashed");
        // Below the minimum bond the guaranteed seat is not ready: the election fails and
        // staking keeps the previous set rather than electing nobody or handing the seat on.
        assert!(!npos::guaranteed_seat_ready(&alice()));
        assert!(npos::SiltElection::elect(0).is_err());
        let era_now = ActiveEra::<Runtime>::get().unwrap().index;
        run_to(System::block_number() + 3 * 6 * EPOCH as u32);
        assert_eq!(Session::validators(), vec![alice()]);
        assert_eq!(ActiveEra::<Runtime>::get().unwrap().index, era_now, "no new era while not ready");
        let _ = other;
    });
}

#[test]
fn ending_the_guarantee_works_before_day_90_too() {
    ext().execute_with(|| {
        // Lee's decision: the stash may end its guarantee at any time; there is no day-90 gate.
        run_to(1);
        assert!(System::block_number() < npos::STEWARD_UNTIL);
        let call = RuntimeCall::Seats(pallet_silt_seats::Call::end_guaranteed_seat {});
        assert!(npos::NposCallFilter::contains(&call));
        assert!(node_subtensor_runtime::SafeModeWhitelistedCalls::contains(&call));
        assert!(end_guarantee(&bob()).is_err());
        assert!(end_guarantee(&alice()).is_ok());
        assert_eq!(pallet_silt_seats::GuaranteedValidator::<Runtime>::get(), None);
        assert!(end_guarantee(&alice()).is_err());
        // From now on the election is open: a richer keyed candidate wins the single seat.
        let rich = candidate("//Rich", 3_000, true);
        assert_eq!(winners(), vec![rich]);
    });
}

// ---------------------------------------------------------------- R-H1 / R-M6 (W7, Dec 10)

use sp_silt_consensus::{KeyGen, SeatId, Signer};

fn dev_signer(name: &str) -> Signer {
    Signer::from_seed(sp_silt_consensus::dev_seed(name))
}

/// Produce the next block in the next slot that has a leader (a banned seat's slots stay
/// empty, C-L2), sealed (in the digest) by that leader. Returns the leader's seat.
fn produce_led() -> SeatId {
    let n = System::block_number() + 1;
    let mut slot = pallet_silt_seats::CurrentSlot::<Runtime>::get().max(S0) + 1;
    let (seat, key_gen, _) = loop {
        if let Some(l) = Seats::slot_leader(slot) {
            break l;
        }
        slot += 1;
        assert!(slot < S0 + 10_000_000, "R-H1: no slot has a leader");
    };
    let parent = if n == 1 { H256::repeat_byte(0x11) } else { System::parent_hash() };
    let digest = sp_runtime::Digest { logs: vec![SiltPreDigest { slot, seat, key_gen }.to_digest_item()] };
    Executive::initialize_block(&Header::new(n, Default::default(), Default::default(), parent, digest));
    RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: slot * SLOT_DURATION })
        .dispatch(RuntimeOrigin::none())
        .unwrap();
    Executive::finalize_block();
    seat
}

/// Note a finality certificate for the previous block, signed by every member of the
/// current set whose (seat, key_gen) has a signer in `signers`. Returns the set's size.
fn finalize_previous(signers: &[(SeatId, KeyGen, &Signer)]) -> usize {
    let set = pallet_silt_seats::CurrentSetId::<Runtime>::get();
    let members = pallet_silt_seats::Committee::<Runtime>::get(set).expect("current set");
    let target = System::block_number() - 1;
    let hash = System::block_hash(target);
    let genesis = pallet_silt_seats::GenesisHash::<Runtime>::get();
    let msg = sp_silt_consensus::VoteMessage::Precommit(hash, target);
    let payload = sp_silt_consensus::vote_payload(&genesis, set, 1, &msg);
    let precommits = members
        .iter()
        .filter_map(|(seat, kg)| signers.iter().find(|(s, g, _)| s == seat && g == kg))
        .map(|(seat, _, signer)| sp_silt_consensus::CertPrecommit {
            seat: *seat,
            target_hash: hash,
            target_number: target,
            signature: signer.sign(sp_silt_consensus::context::FINALITY_VOTE, &payload),
        })
        .collect();
    let cert = sp_silt_consensus::FinalityCertificate { set_id: set, round: 1, target_hash: hash, target_number: target, precommits };
    RuntimeCall::Seats(pallet_silt_seats::Call::note_finality { cert })
        .dispatch(RuntimeOrigin::none())
        .expect("finality advances");
    assert_eq!(pallet_silt_seats::LastNoted::<Runtime>::get().0, target);
    members.len()
}

/// Two different headers for one slot, both sealed by `signer` as `seat` (a double seal, as
/// a botched failover makes), reported and included as an unsigned call.
fn report_double_seal(seat: SeatId, signer: &Signer) {
    let key_gen = pallet_silt_seats::Seats::<Runtime>::get(seat).unwrap().key_gen;
    let slot = pallet_silt_seats::CurrentSlot::<Runtime>::get();
    let genesis = pallet_silt_seats::GenesisHash::<Runtime>::get();
    let sealed = |extra: u8| {
        let mut h = Header::new(7, H256::repeat_byte(extra), H256::zero(), System::parent_hash(), Default::default());
        h.digest_mut().push(SiltPreDigest { slot, seat, key_gen }.to_digest_item());
        let sig = signer.sign(sp_silt_consensus::context::SEAL, &sp_silt_consensus::seal_payload(&genesis, &h.hash()));
        h.digest_mut().push(sp_silt_consensus::seal_item(&sig));
        h
    };
    let proof = sp_silt_consensus::BlockEquivocationProof { slot, seat, key_gen, first: sealed(1), second: sealed(2) };
    RuntimeCall::Seats(pallet_silt_seats::Call::report_block_equivocation { proof: Box::new(proof) })
        .dispatch(RuntimeOrigin::none())
        .expect("the report is included");
    assert!(Seats::current_key_banned(seat));
}

/// Produce blocks to the end of the session, noting finality after every block.
fn finish_session_finalizing(signers: &[(SeatId, KeyGen, &Signer)]) {
    let session = Session::current_index();
    while Session::current_index() == session {
        produce_led();
        finalize_previous(signers);
    }
}

fn set_key(who: &AccountId, signer: &Signer) {
    let genesis = pallet_silt_seats::GenesisHash::<Runtime>::get();
    let pop = signer.sign(
        sp_silt_consensus::context::SEAT_POP,
        &sp_silt_consensus::pop_payload(&genesis, who, &signer.key_hash()),
    );
    assert!(signed(who, RuntimeCall::Seats(pallet_silt_seats::Call::set_validator_key {
        key: signer.public(),
        pop: Box::new(pop),
    })).is_ok());
}

#[test]
fn one_validator_that_double_seals_keeps_blocks_and_finality_going_and_replaces_its_key() {
    // R-H1: with one validator, as at mainnet launch, its node reports its own double seal.
    // Its key is banned, but with every eligible key banned the seat still leads, so blocks
    // and finality continue and a block can carry the replacement key. Without that the
    // chain would halt for good and only a hard fork could restart it.
    ext().execute_with(|| {
        run_to(1);
        let seat = pallet_silt_seats::SeatOf::<Runtime>::get(alice()).unwrap();
        let one = dev_signer("//One");
        produce_led();
        let stake = Staking::ledger(alice().into()).unwrap().active;
        report_double_seal(seat, &one);
        // A lone equivocation (k = 1) slashes nothing (Lee, Dec 10): no slash is queued.
        assert!(pallet_staking::UnappliedSlashes::<Runtime>::iter().next().is_none());
        let (block, noted) = (System::block_number(), pallet_silt_seats::LastNoted::<Runtime>::get().0);
        finish_session_finalizing(&[(seat, 0, &one)]);
        finish_session_finalizing(&[(seat, 0, &one)]);
        assert!(System::block_number() >= block + 2, "blocks continue");
        assert!(pallet_silt_seats::LastNoted::<Runtime>::get().0 > noted + 1, "finality advances");
        assert_eq!(pallet_silt_seats::EligibleCount::<Runtime>::get(), 1, "never an empty set");
        // The validator sets a new key; from the next epoch it is current and not banned.
        let new = dev_signer("//One-replacement");
        set_key(&alice(), &new);
        let both = [(seat, 0, &one), (seat, 1, &new)];
        finish_session_finalizing(&both);
        assert!(!Seats::current_key_banned(seat), "the replacement key is current");
        finish_session_finalizing(&both);
        assert_eq!(Staking::ledger(alice().into()).unwrap().active, stake, "no stake burned");
    });
}

#[test]
fn of_two_validators_the_banned_one_leads_nothing_and_the_next_set_is_the_other_alone() {
    // C-L2, R-H1 and R-M6: Alice's key is banned. Her slots stay empty (never handed to Bob),
    // Bob's are unchanged; from the next session only Bob is eligible, the next committee
    // has one member with threshold 1, and finality continues with Bob alone.
    ext().execute_with(|| {
        run_to(1);
        let one = dev_signer("//One");
        let bob_signer = dev_signer("//Bob-seat");
        let bob = candidate("//Bob", 5_000, false);
        set_key(&bob, &bob_signer);
        pallet_staking::ValidatorCount::<Runtime>::put(2);
        let alice_seat = pallet_silt_seats::SeatOf::<Runtime>::get(alice()).unwrap();
        let bob_seat = pallet_silt_seats::SeatOf::<Runtime>::get(&bob).unwrap();
        let both = [(alice_seat, 0, &one), (bob_seat, 0, &bob_signer)];
        let mut tries = 0;
        while pallet_silt_seats::EligibleCount::<Runtime>::get() < 2 {
            finish_session_finalizing(&both);
            tries += 1;
            assert!(tries < 40, "Bob never became eligible");
        }
        // Let the committee with both seats become the current set. Bob joins the committee
        // only once he has produced (W7 SR-4: a new validator joins finality a session later).
        let mut tries = 0;
        let set_before = loop {
            finish_session_finalizing(&both);
            let set = pallet_silt_seats::CurrentSetId::<Runtime>::get();
            if pallet_silt_seats::Committee::<Runtime>::get(set).unwrap().len() == 2 {
                break set;
            }
            tries += 1;
            assert!(tries < 4, "the two-member set never took over");
        };

        let schedule: Vec<_> = (1..=40u64)
            .map(|d| Seats::slot_leader(pallet_silt_seats::CurrentSlot::<Runtime>::get() + d).map(|l| l.0))
            .collect();
        report_double_seal(alice_seat, &one);
        for (d, before) in (1..=40u64).zip(schedule) {
            let now = Seats::slot_leader(pallet_silt_seats::CurrentSlot::<Runtime>::get() + d).map(|l| l.0);
            if before == Some(alice_seat) {
                assert_eq!(now, None, "Alice's slots stay empty, not handed on");
            } else {
                assert_eq!(now, before);
            }
        }
        // The rest of this session: only Bob produces; Alice's still-valid set key (R-M5)
        // keeps the 2-member set finalizing until the change.
        let session = Session::current_index();
        while Session::current_index() == session {
            assert_eq!(produce_led(), bob_seat);
            finalize_previous(&both);
        }
        assert_eq!(pallet_silt_seats::EligibleCount::<Runtime>::get(), 1);
        assert_eq!(pallet_silt_seats::Eligible::<Runtime>::get(0), Some(bob_seat));
        // The next set is Bob alone; once enacted, Bob's precommit alone finalizes.
        let mut tries = 0;
        loop {
            produce_led();
            let size = finalize_previous(&[(bob_seat, 0, &bob_signer), (alice_seat, 0, &one)]);
            let set = pallet_silt_seats::CurrentSetId::<Runtime>::get();
            if set > set_before && size == 1 {
                break;
            }
            tries += 1;
            assert!(tries < 200, "the one-member set never took over");
        }
        let set = pallet_silt_seats::CurrentSetId::<Runtime>::get();
        assert_eq!(pallet_silt_seats::Committee::<Runtime>::get(set).unwrap().into_inner(), vec![(bob_seat, 0)]);
        assert_eq!(sp_silt_consensus::threshold(1), 1);
        for _ in 0..(2 * EPOCH) {
            assert_eq!(produce_led(), bob_seat);
            finalize_previous(&[(bob_seat, 0, &bob_signer)]);
        }
    });
}

// ---------------------------------------------------------------- slash formula (Lee, Dec 10)

/// Report `offender` and an accomplice for one session: k = 2 offenders, so the slash is
/// `min((3·1/n)², 1)`. (A lone equivocation, k = 1, slashes nothing.)
fn report_coordinated(offender: AccountId, session: u32, validators: u32) {
    for who in [offender, account("//Accomplice")] {
        <npos::ReportEquivocation as pallet_silt_seats::SeatOffence<AccountId>>::report(
            who,
            pallet_silt_seats::EquivocationKind::Block,
            session,
            validators,
        );
    }
}

#[test]
fn the_equivocation_slash_is_polkadots_3_k_minus_1_over_n_squared() {
    use sp_runtime::Perbill;
    use sp_staking::offence::Offence;
    let fraction = |k: u32, n: u32| {
        npos::SiltEquivocationOffence { session_index: 0, validator_set_count: n, offender: (alice(), ()) }.slash_fraction(k)
    };
    for n in [1, 2, 3, 4, 10, 150, 1000] {
        assert_eq!(fraction(1, n), Perbill::zero(), "a lone equivocation costs nothing (n = {n})");
    }
    assert_eq!(fraction(2, 4), Perbill::from_rational(9u32, 16u32));
    assert_eq!(fraction(2, 3), Perbill::one());
    assert_eq!(fraction(2, 1), Perbill::one(), "capped at 100%");
    assert_eq!(fraction(51, 150), Perbill::one());
}

// W6 stress A4: the 200-block cutoff exists only behind the test feature, which also renames the
// runtime. A default (release) build keeps day 90 and the release name.
#[test]
#[cfg(not(feature = "test-fast-limits"))]
fn release_builds_keep_the_day_90_cutoff() {
    assert_eq!(npos::STEWARD_UNTIL, 2_592_000);
    assert_eq!(&*node_subtensor_runtime::VERSION.impl_name, "node-subtensor");
    assert_eq!(&*node_subtensor_runtime::VERSION.spec_name, "node-subtensor");
}

#[test]
#[cfg(feature = "test-fast-limits")]
fn the_test_cutoff_build_is_named_as_a_test() {
    assert_eq!(npos::STEWARD_UNTIL, 200);
    assert_eq!(&*node_subtensor_runtime::VERSION.impl_name, "silt-test-fast-limits");
    // R11-L1: set_code checks spec_name, so a release chain refuses this wasm.
    assert_eq!(&*node_subtensor_runtime::VERSION.spec_name, "silt-test-fast-limits");
}

// ---------------------------------------------------------------- stall recovery (rc12)

/// Produce the next block at least `gap` slots after the last one, in the first slot whose
/// leader is not in `offline`.
fn produce_led_skipping(gap: u64, offline: &[SeatId]) -> SeatId {
    let n = System::block_number() + 1;
    let mut slot = pallet_silt_seats::CurrentSlot::<Runtime>::get().max(S0) + gap;
    let (seat, key_gen, _) = loop {
        if let Some(l) = Seats::slot_leader(slot) {
            if !offline.contains(&l.0) {
                break l;
            }
        }
        slot += 1;
    };
    let parent = System::parent_hash();
    let digest = sp_runtime::Digest { logs: vec![SiltPreDigest { slot, seat, key_gen }.to_digest_item()] };
    Executive::initialize_block(&Header::new(n, Default::default(), Default::default(), parent, digest));
    RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: slot * SLOT_DURATION })
        .dispatch(RuntimeOrigin::none())
        .unwrap();
    Executive::finalize_block();
    seat
}

#[test]
fn after_day_90_a_stall_with_two_of_five_offline_is_recovered_by_the_three_that_produce() {
    // Day-90 gate 2 (deviation 14): five validators, Dave and Eve go offline after day 90, so
    // 3 of 5 can't reach the 4-of-5 threshold. After 48 h (57,600 slots) and 14,400 blocks
    // with no checkpoint, Alice, Bob and Carol become the finality set by a forced change, and
    // finalize alone. (Five, not three: from day 90 the validator-count formula sets the count
    // to 1 below 4 candidates, so a three-validator set can't exist then.)
    ext().execute_with(|| {
        run_to(1);
        let one = dev_signer("//One");
        let names = ["Bob", "Carol", "Dave", "Eve"];
        let signers: Vec<Signer> = names.iter().map(|n| dev_signer(&format!("//{n}-seat"))).collect();
        let stashes: Vec<AccountId> = names.iter().map(|n| candidate(&format!("//{n}"), 5_000, false)).collect();
        for (who, signer) in stashes.iter().zip(&signers) {
            set_key(who, signer);
        }
        pallet_staking::ValidatorCount::<Runtime>::put(5);
        let seat = |a: &AccountId| pallet_silt_seats::SeatOf::<Runtime>::get(a).unwrap();
        let a = seat(&alice());
        let others: Vec<SeatId> = stashes.iter().map(seat).collect();
        let (b, c, d, e) = (others[0], others[1], others[2], others[3]);
        let mut all = vec![(a, 0, &one)];
        all.extend(others.iter().zip(&signers).map(|(s, k)| (*s, 0, k)));
        let mut tries = 0;
        loop {
            finish_session_finalizing(&all);
            let set = pallet_silt_seats::CurrentSetId::<Runtime>::get();
            if pallet_silt_seats::Committee::<Runtime>::get(set).unwrap().len() == 5 {
                break;
            }
            tries += 1;
            assert!(tries < 40, "the five-member set never took over");
        }
        let stalled = pallet_silt_seats::CurrentSetId::<Runtime>::get();
        assert_eq!(sp_silt_consensus::threshold(5), 4);

        // Day 90: no upgrade can add this any more. Dave and Eve go offline; nothing is noted.
        System::set_block_number(npos::STEWARD_UNTIL);
        let era_at_day_90 = pallet_staking::CurrentEra::<Runtime>::get().unwrap();
        assert!(npos::LastFormulaEra::get().is_none(), "the formula never ran before day 90");
        let (noted, _, noted_slot) = pallet_silt_seats::LastNoted::<Runtime>::get();
        let mut blocks = 0u32;
        while pallet_silt_seats::PendingForced::<Runtime>::get().is_none() {
            produce_led_skipping(2, &[d, e]);
            blocks += 1;
            assert!(blocks < 40_000, "no forced change");
        }
        // The formula ran for the eras planned since day 90 (W7), and kept the count at 5
        // (5 candidates: min(5, 100, max(4, 5 + 1))).
        let formula_era = npos::LastFormulaEra::get().expect("the formula ran after day 90");
        assert!(formula_era > era_at_day_90, "era {formula_era} planned after day 90 (era {era_at_day_90})");
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 5);
        let now = pallet_silt_seats::CurrentSlot::<Runtime>::get();
        assert!(now >= noted_slot + 57_600, "not before 48 h: slot {now}");
        assert!(System::block_number() as u32 >= npos::STEWARD_UNTIL as u32);
        assert!(System::block_number() as u32 - noted >= 14_400);
        let (forced, enact_at, base) = pallet_silt_seats::PendingForced::<Runtime>::get().unwrap();
        assert!(forced > stalled);
        assert_eq!(base.0, noted);
        let mut members: Vec<SeatId> =
            pallet_silt_seats::Committee::<Runtime>::get(forced).unwrap().iter().map(|m| m.0).collect();
        members.sort();
        let mut expected = vec![a, b, c];
        expected.sort();
        assert_eq!(members, expected);
        while (System::block_number() as u32) < enact_at {
            produce_led_skipping(1, &[d, e]);
        }
        assert_eq!(pallet_silt_seats::CurrentSetId::<Runtime>::get(), forced);
        // Alice, Bob and Carol alone now finalize.
        produce_led_skipping(1, &[d, e]);
        assert_eq!(finalize_previous(&[(a, 0, &one), (b, 0, &signers[0]), (c, 0, &signers[1])]), 3);
    });
}

// ---------------------------------------------------------------- voter list (rc12, deviation 24)

use frame_election_provider_support::{ElectionDataProvider, SortedListProvider};
use node_subtensor_runtime::VoterList;

type Bags = pallet_bags_list::Instance1;

/// `who` is in the list exactly when it is a validator or nominator, with its current active
/// stake as score, in the bag that score belongs to.
fn listed_right(who: &AccountId) {
    let voter = pallet_staking::Validators::<Runtime>::contains_key(who)
        || pallet_staking::Nominators::<Runtime>::contains_key(who);
    assert_eq!(VoterList::contains(who), voter, "listed iff a voter");
    if voter {
        let score = Staking::weight_of(who);
        assert_eq!(VoterList::get_score(who).unwrap(), score, "score is the active stake");
        let node = pallet_bags_list::ListNodes::<Runtime, Bags>::get(who).unwrap();
        assert_eq!(node.bag_upper, pallet_bags_list::notional_bag_for::<Runtime, Bags>(score), "in its bag");
    }
}

fn list_is_whole() {
    let expected = pallet_staking::Validators::<Runtime>::count() + pallet_staking::Nominators::<Runtime>::count();
    assert_eq!(VoterList::count(), expected, "each voter exactly once");
    let mut ids: Vec<AccountId> = VoterList::iter().collect();
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), n, "no voter twice");
    assert_eq!(n as u32, expected);
    // (`try_state` is try-runtime only; this checks the same per voter.)
    for who in ids {
        listed_right(&who);
    }
}

#[test]
fn genesis_puts_every_voter_in_the_list_once() {
    ext().execute_with(|| {
        list_is_whole();
        listed_right(&alice());
    });
}

#[test]
fn every_change_of_active_stake_moves_the_voter_in_the_list() {
    ext().execute_with(|| {
        run_to(1);
        let n = account("//ListNominator");
        pallet_balances::Pallet::<Runtime>::force_set_balance(RuntimeOrigin::root(), n.clone().into(), (500 * SILT).into()).unwrap();
        assert!(signed(&n, staking(pallet_staking::Call::bond { value: (2 * SILT).into(), payee: RewardDestination::Stash })).is_ok());
        assert!(!VoterList::contains(&n), "bonded but not voting: not listed");
        assert!(signed(&n, staking(pallet_staking::Call::nominate { targets: vec![sp_runtime::MultiAddress::Id(alice())] })).is_ok());
        listed_right(&n);
        let bag_before = pallet_bags_list::ListNodes::<Runtime, Bags>::get(&n).unwrap().bag_upper;
        // Restake.
        assert!(signed(&n, staking(pallet_staking::Call::bond_extra { max_additional: (100 * SILT).into() })).is_ok());
        listed_right(&n);
        assert!(pallet_bags_list::ListNodes::<Runtime, Bags>::get(&n).unwrap().bag_upper > bag_before);
        // Instant unstake (nominators unbond at once).
        assert!(signed(&n, staking(pallet_staking::Call::unbond { value: (50 * SILT).into() })).is_ok());
        listed_right(&n);
        assert_eq!(Staking::weight_of(&n), 52 * SILT);
        // Chill: out of the list.
        assert!(signed(&n, staking(pallet_staking::Call::chill {})).is_ok());
        listed_right(&n);
        assert!(!VoterList::contains(&n));
        list_is_whole();

        // A validator: unbond (delayed, it validates), then rebond.
        let v = candidate("//ListValidator", 5_000, true);
        listed_right(&v);
        assert!(signed(&v, staking(pallet_staking::Call::unbond { value: (3_000 * SILT).into() })).is_ok());
        listed_right(&v);
        assert_eq!(Staking::weight_of(&v), 2_000 * SILT);
        assert!(signed(&v, staking(pallet_staking::Call::rebond { value: (2_500 * SILT).into() })).is_ok());
        listed_right(&v);
        assert_eq!(Staking::weight_of(&v), 4_500 * SILT);
        list_is_whole();
    });
}

#[test]
fn a_slash_moves_the_validator_in_the_list() {
    ext().execute_with(|| {
        run_to(1);
        pallet_balances::Pallet::<Runtime>::force_set_balance(RuntimeOrigin::root(), alice().into(), (50_000 * SILT).into()).unwrap();
        assert!(signed(&alice(), staking(pallet_staking::Call::bond_extra { max_additional: (20_000 * SILT).into() })).is_ok());
        run_to_era(2);
        let before = Staking::weight_of(&alice());
        let bag_before = pallet_bags_list::ListNodes::<Runtime, Bags>::get(alice()).unwrap().bag_upper;
        let now_session = Session::current_index();
        let validators = Session::validators().len() as u32;
        report_coordinated(alice(), now_session, validators);
        let era = ActiveEra::<Runtime>::get().unwrap().index;
        let apply_at = era + <Runtime as pallet_staking::Config>::SlashDeferDuration::get() + 1;
        // Applied at the start of era `apply_at`. (Not later: the slash takes the guaranteed
        // validator below the minimum bond, so the next election keeps the set and no new era
        // starts.)
        run_to_era(apply_at);
        assert!(UnappliedSlashes::<Runtime>::get(apply_at).is_empty(), "applied");
        assert!(Staking::weight_of(&alice()) < before, "slashed");
        listed_right(&alice());
        assert!(pallet_bags_list::ListNodes::<Runtime, Bags>::get(alice()).unwrap().bag_upper < bag_before);
        list_is_whole();
    });
}

/// `count` nominators backing `targets`, nominator i with 1 SILT + i × 0.01 SILT: they spread
/// over about 80 bags.
fn spread_nominators(count: u32, targets: &[AccountId]) -> Vec<AccountId> {
    (0..count)
        .map(|i| {
            let who = account(&format!("//Spread{i}"));
            let bond = SILT + u64::from(i) * (SILT / 100);
            pallet_balances::Pallet::<Runtime>::force_set_balance(RuntimeOrigin::root(), who.clone().into(), (bond + 10 * SILT).into()).unwrap();
            assert!(signed(&who, staking(pallet_staking::Call::bond { value: bond.into(), payee: RewardDestination::Stash })).is_ok());
            let t = targets.iter().cloned().map(sp_runtime::MultiAddress::Id).collect();
            assert!(signed(&who, staking(pallet_staking::Call::nominate { targets: t })).is_ok());
            who
        })
        .collect()
}

#[test]
fn above_10_000_voters_the_largest_are_kept_to_within_one_bag_and_the_guaranteed_seat_wins() {
    ext().execute_with(|| {
        run_to(1);
        let b = candidate("//Big1", 50_000, true);
        let c = candidate("//Big2", 50_000, true);
        pallet_staking::ValidatorCount::<Runtime>::put(2);
        spread_nominators(npos::MaxElectingVoters::get() + 50, &[b.clone(), c.clone()]);
        list_is_whole();
        let bound = npos::ElectionBoundsOnChain::get().voters;
        let snapshot = Staking::electing_voters(bound, 0).unwrap();
        assert_eq!(snapshot.len() as u32, npos::MaxElectingVoters::get());
        let kept: std::collections::BTreeSet<AccountId> = snapshot.iter().map(|(v, _, _)| v.clone()).collect();
        let bag = |who: &AccountId| pallet_bags_list::ListNodes::<Runtime, Bags>::get(who).unwrap().bag_upper;
        let lowest_kept = kept.iter().map(&bag).min().unwrap();
        let left_out: Vec<AccountId> = VoterList::iter().filter(|v| !kept.contains(v)).collect();
        assert!(!left_out.is_empty());
        let highest_left = left_out.iter().map(&bag).max().unwrap();
        assert!(highest_left <= lowest_kept, "a left-out voter is never in a higher bag than a kept one");
        // Within one bag: every left-out voter's stake is at most the lowest kept bag's upper
        // bound, so a kept voter can have less stake only by less than one bag (about 6%).
        let max_left_stake = left_out.iter().map(Staking::weight_of).max().unwrap();
        let min_kept_stake = kept.iter().map(Staking::weight_of).min().unwrap();
        assert!(max_left_stake <= lowest_kept);
        println!("left out {} (max stake {max_left_stake}); kept min stake {min_kept_stake}; bag {lowest_kept}", left_out.len());
        // The guaranteed seat (Alice, 1,000 SILT, backed by no nominator) still wins one of the
        // 2 seats against two 50,000-SILT candidates with 10,050 nominators.
        let started = std::time::Instant::now();
        let w = winners();
        let took = started.elapsed();
        assert!(w.contains(&alice()), "the guaranteed seat wins");
        assert_eq!(w.len(), 2);
        println!("election over {} voters and {} targets: {:?} (native, debug build)", snapshot.len(), 3, took);
    });
}

#[test]
fn the_migration_fills_the_list_once_and_fits_a_block() {
    ext().execute_with(|| {
        run_to(1);
        let b = candidate("//MigBig", 5_000, true);
        spread_nominators(10_050, &[b.clone()]);
        let expected = VoterList::count();
        // As before rc12: no list.
        VoterList::unsafe_clear();
        assert_eq!(VoterList::count(), 0);
        frame_system::LastRuntimeUpgrade::<Runtime>::put(frame_system::LastRuntimeUpgradeInfo {
            spec_version: 505u32.into(),
            spec_name: "node-subtensor".into(),
        });
        use frame_support::traits::OnRuntimeUpgrade;
        let weight = node_subtensor_runtime::upgrade_gate::FromSpecBelow::<
            506,
            node_subtensor_runtime::populate_voter_list::PopulateVoterList,
            Runtime,
        >::on_runtime_upgrade();
        assert_eq!(VoterList::count(), expected);
        list_is_whole();
        // Within weight: the cost is linear in the voters; up to 4,000 voters (far more than
        // any Silt chain has at rc12; a chain born at 506 has no migration) fit one block.
        let max = <Runtime as frame_system::Config>::BlockWeights::get().max_block;
        let per_voter = weight.ref_time() / u64::from(expected);
        let fits = max.ref_time() / per_voter;
        println!("migration of {expected} voters: {weight:?}; {per_voter} per voter; {fits} voters fit a block");
        assert!(fits >= 4_000, "only {fits} voters fit one block");
        // Twice: a filled list is left as it is.
        let order: Vec<AccountId> = VoterList::iter().collect();
        node_subtensor_runtime::populate_voter_list::PopulateVoterList::on_runtime_upgrade();
        assert_eq!(VoterList::iter().collect::<Vec<_>>(), order);
        list_is_whole();
        // A later upgrade (from 506) doesn't run it at all.
        frame_system::LastRuntimeUpgrade::<Runtime>::put(frame_system::LastRuntimeUpgradeInfo {
            spec_version: 506u32.into(),
            spec_name: "node-subtensor".into(),
        });
        VoterList::unsafe_clear();
        node_subtensor_runtime::upgrade_gate::FromSpecBelow::<
            506,
            node_subtensor_runtime::populate_voter_list::PopulateVoterList,
            Runtime,
        >::on_runtime_upgrade();
        assert_eq!(VoterList::count(), 0);
    });
}

// ---------------------------------------------------------------- validator count (rc12, 2A.4)

#[test]
fn the_validator_count_formula() {
    use npos::validator_count_target as t;
    assert_eq!(t(0, 1), 1);
    assert_eq!(t(3, 1), 1);
    assert_eq!(t(20, 1), 4, "from 1, the formula moves to 4");
    assert_eq!(t(20, 4), 5);
    assert_eq!(t(20, 6), 7);
    assert_eq!(t(20, 18), 20, "never above the candidates");
    assert_eq!(t(500, 49), 50, "never above 50");
    assert_eq!(t(10, 12), 10);
    // W7 VC-2 (NPOS.md 3.2): below 4 candidates, straight to 1, even from 20.
    assert_eq!(t(3, 20), 1);
}

/// Run blocks (any leader) until the active era is at least `era`.
fn run_led_to_era(era: u32) {
    let mut n = 0;
    while ActiveEra::<Runtime>::get().map(|e| e.index).unwrap_or(0) < era {
        produce_led();
        n += 1;
        assert!(n < 5_000, "era {era} never came");
    }
}

fn keyed_candidates(tag: &str, count: u32) -> Vec<AccountId> {
    (0..count)
        .map(|i| {
            let who = candidate(&format!("//{tag}{i}"), 2_000, false);
            set_key(&who, &dev_signer(&format!("//{tag}{i}-seat")));
            who
        })
        .collect()
}

fn era_now() -> u32 {
    ActiveEra::<Runtime>::get().map(|e| e.index).unwrap_or(0)
}

#[test]
fn after_day_90_the_formula_sets_the_count_once_per_era() {
    ext().execute_with(|| {
        run_to(1);
        keyed_candidates("Grow", 9);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 1);
        // Before day 90 the stewards set it; the formula does nothing.
        run_led_to_era(2);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 1);
        assert!(npos::LastFormulaEra::get().is_none());
        System::set_block_number(npos::STEWARD_UNTIL);
        assert_eq!(npos::formula_candidates(), 10);
        let e = era_now();
        run_led_to_era(e + 1);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 4, "1 -> 4");
        run_led_to_era(e + 2);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 5, "4 -> 5");
        run_led_to_era(e + 3);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 6, "5 -> 6");
        assert_eq!(Session::validators().len(), 6, "each era's election uses the count set just before it");
    });
}

/// W7 VC-1: an election that fails is retried every session. The count grows once for the
/// era being planned, never once per retry.
#[test]
fn a_failed_election_retried_over_several_sessions_grows_the_count_once() {
    ext().execute_with(|| {
        run_to(1);
        keyed_candidates("Retry", 9);
        System::set_block_number(npos::STEWARD_UNTIL);
        let e = era_now();
        run_led_to_era(e + 1);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 4);
        // The guaranteed validator chills: every election fails (staking keeps the set).
        assert!(signed(&alice(), staking(pallet_staking::Call::chill {})).is_ok());
        let failed_era = pallet_staking::CurrentEra::<Runtime>::get().unwrap();
        let planned = failed_era + 1;
        let start = Session::current_index();
        while Session::current_index() < start + 12 {
            produce_led();
        }
        assert_eq!(pallet_staking::CurrentEra::<Runtime>::get().unwrap(), failed_era, "elections failed");
        assert_eq!(npos::LastFormulaEra::get(), Some(planned), "applied for the planned era");
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 5, "4 -> 5 once, not once per retry");
        // It validates again: the next election succeeds with that count; then growth resumes.
        assert!(signed(&alice(), staking(pallet_staking::Call::validate { prefs: Default::default() })).is_ok());
        run_led_to_era(era_now() + 1);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 5);
        run_led_to_era(era_now() + 1);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 6);
    });
}

/// W7 VC-2: from 20, below 4 candidates the count goes straight to 1.
#[test]
fn the_count_drops_straight_to_1_below_4_candidates() {
    ext().execute_with(|| {
        run_to(1);
        let others = keyed_candidates("Drop", 19);
        pallet_staking::ValidatorCount::<Runtime>::put(20);
        System::set_block_number(npos::STEWARD_UNTIL);
        for who in others.iter().skip(2) {
            assert!(signed(who, staking(pallet_staking::Call::chill {})).is_ok());
        }
        assert_eq!(npos::formula_candidates(), 3);
        run_led_to_era(era_now() + 1);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 1);
    });
}

// ---------------------------------------------------------------- SM-1 (rc13, W7 Dec 14)

/// Produce the next led block with its inherents applied as real bare extrinsics through
/// `Executive::apply_extrinsic`: the timestamp, then `Seats.note_finality` for the previous
/// block, signed by `signers`. This is the path a block author's inherents take.
fn produce_led_with_finality_inherent(signers: &[(SeatId, KeyGen, &Signer)]) {
    use node_subtensor_runtime::UncheckedExtrinsic;
    let n = System::block_number() + 1;
    let mut slot = pallet_silt_seats::CurrentSlot::<Runtime>::get().max(S0) + 1;
    let (seat, key_gen, _) = loop {
        if let Some(l) = Seats::slot_leader(slot) {
            break l;
        }
        slot += 1;
        assert!(slot < S0 + 10_000_000, "no slot has a leader");
    };
    let digest = sp_runtime::Digest { logs: vec![SiltPreDigest { slot, seat, key_gen }.to_digest_item()] };
    Executive::initialize_block(&Header::new(n, Default::default(), Default::default(), System::parent_hash(), digest));
    let apply = |call: RuntimeCall| {
        let r = Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(call.clone()));
        assert!(matches!(r, Ok(Ok(()))), "inherent {call:?} failed: {r:?}");
    };
    apply(RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: slot * SLOT_DURATION }));
    let set = pallet_silt_seats::CurrentSetId::<Runtime>::get();
    let members = pallet_silt_seats::Committee::<Runtime>::get(set).expect("current set");
    let target = n - 1;
    let hash = System::block_hash(target);
    let genesis = pallet_silt_seats::GenesisHash::<Runtime>::get();
    let payload =
        sp_silt_consensus::vote_payload(&genesis, set, 1, &sp_silt_consensus::VoteMessage::Precommit(hash, target));
    let precommits = members
        .iter()
        .filter_map(|(seat, kg)| signers.iter().find(|(s, g, _)| s == seat && g == kg))
        .map(|(seat, _, signer)| sp_silt_consensus::CertPrecommit {
            seat: *seat,
            target_hash: hash,
            target_number: target,
            signature: signer.sign(sp_silt_consensus::context::FINALITY_VOTE, &payload),
        })
        .collect();
    let cert = sp_silt_consensus::FinalityCertificate { set_id: set, round: 1, target_hash: hash, target_number: target, precommits };
    apply(RuntimeCall::Seats(pallet_silt_seats::Call::note_finality { cert }));
    Executive::finalize_block();
    assert_eq!(pallet_silt_seats::LastNoted::<Runtime>::get().0, target);
}

// PROTECTED_REGRESSION: SM-1 safe mode filters the mandatory note_finality inherent and halts the chain; changes require explicit human approval.
#[test]
fn sm1_in_safe_mode_blocks_finality_check_ins_reports_and_redraws_go_on() {
    // SM-1: safe mode filtered the mandatory Seats.note_finality inherent, so a chain in
    // safe mode would stop at its next finality certificate. Entered here by writing the
    // storage (force_enter is closed in rc13).
    ext().execute_with(|| {
        run_to(1);
        let one = dev_signer("//One");
        let seat = pallet_silt_seats::SeatOf::<Runtime>::get(alice()).unwrap();
        let signers = [(seat, 0, &one)];
        produce_led();
        pallet_safe_mode::EnteredUntil::<Runtime>::put(System::block_number() + 100_000);
        let block = System::block_number();
        // A full session of blocks, each carrying a finality certificate as an inherent.
        let session = Session::current_index();
        while Session::current_index() == session {
            produce_led_with_finality_inherent(&signers);
        }
        assert!(System::block_number() >= block + 2, "blocks continue in safe mode");
        assert!(pallet_safe_mode::EnteredUntil::<Runtime>::get().is_some(), "still in safe mode");
        // Check-ins and emergency redraws pass the filter; these fail on their own checks.
        let sig = Box::new(one.sign(sp_silt_consensus::context::FINALITY_VOTE, &b"not a real message"[..]));
        let filtered: sp_runtime::DispatchError = frame_system::Error::<Runtime>::CallFiltered.into();
        for call in [
            pallet_silt_seats::Call::check_in { seat, window: 0, key_gen: 0, signature: sig.clone() },
            pallet_silt_seats::Call::emergency_redraw {
                msg: sp_silt_consensus::EmergencyRedraw { nonce: 0, finalized_number: 0, finalized_hash: H256::zero() },
                signature: sig,
            },
        ] {
            let call = RuntimeCall::Seats(call);
            if let Err(err) = call.clone().dispatch(RuntimeOrigin::none()) {
                assert_ne!(err.error, filtered, "{call:?} is filtered in safe mode");
            }
        }
        // An equivocation report is included, and blocks and finality still go on (R-H1).
        report_double_seal(seat, &one);
        let block = System::block_number();
        let session = Session::current_index();
        while Session::current_index() == session {
            produce_led_with_finality_inherent(&signers);
        }
        assert!(System::block_number() > block);
    });
}

// ---------------------------------------------------------------- rc13: votes kept by target set

/// The election as it was before rc13 (a session-key lookup per vote): the reference that
/// the rc13 election must match exactly.
fn elect_before_rc13() -> String {
    use frame_election_provider_support::{InstantElectionProvider, onchain};
    let run = || -> Result<_, onchain::Error> {
        let bounds = npos::ElectionBoundsOnChain::get();
        let err = onchain::Error::DataProvider;
        let mut targets = Staking::electable_targets(bounds.targets, 0).map_err(err)?;
        targets.retain(npos::has_session_keys);
        let mut voters = Staking::electing_voters(bounds.voters, 0).map_err(err)?;
        for (_, _, votes) in voters.iter_mut() {
            votes.retain(|t| npos::has_session_keys(t));
        }
        voters.retain(|(_, _, votes)| !votes.is_empty());
        let desired = Staking::desired_targets().map_err(err)?;
        let guarantee = pallet_silt_seats::GuaranteedValidator::<Runtime>::get();
        let phantom = AccountId::new(npos::GUARANTEE_VOTER);
        if let Some(stash) = &guarantee {
            if !npos::guaranteed_seat_ready(stash) {
                return Err(err("guaranteed validator is not ready"));
            }
            let all = voters.iter().fold(1u64, |sum, (_, w, _)| sum.saturating_add(*w));
            let vote = sp_runtime::BoundedVec::truncate_from(vec![stash.clone()]);
            voters.push((phantom.clone(), all, vote));
        }
        let mut supports =
            onchain::OnChainExecution::<npos::OnChainSeqPhragmen>::instant_elect(voters, targets, desired)?;
        for (_, support) in supports.0.iter_mut() {
            if let Some(i) = support.voters.iter().position(|(v, _)| *v == phantom) {
                let (_, weight) = support.voters.remove(i);
                support.total = support.total.saturating_sub(weight);
            }
        }
        if let Some(stash) = &guarantee {
            if !supports.0.iter().any(|(v, _)| v == stash) {
                return Err(err("guaranteed validator not elected"));
            }
        }
        Ok(supports)
    };
    format!("{:?}", run())
}

fn elect_now() -> String {
    format!("{:?}", npos::SiltElection::elect(0))
}

/// A validator with session keys that then chills: votes for it stay in its nominators'
/// lists but it is no longer a target.
fn chilled_with_keys(seed: &str) -> AccountId {
    let who = candidate(seed, 1_000, true);
    assert!(signed(&who, staking(pallet_staking::Call::chill {})).is_ok());
    who
}

#[test]
fn rc13_the_election_result_is_unchanged_on_mixed_cases() {
    ext().execute_with(|| {
        run_to(1);
        let keyed: Vec<_> = (0..4).map(|i| candidate(&format!("//Mk{i}"), 2_000 + 300 * i, true)).collect();
        let keyless = candidate("//MKeyless", 5_000, false);
        let chilled = chilled_with_keys("//MChilled");
        // Mixed voters: keyed + keyless + chilled; only keyless (left with no votes); only
        // chilled (no votes left either); keyed only.
        nominators("MixA", 6, 300, &[keyed[0].clone(), keyless.clone(), chilled.clone()]);
        nominators("MixB", 3, 900, &[keyless.clone()]);
        nominators("MixC", 2, 700, &[chilled.clone()]);
        nominators("MixD", 4, 250, &[keyed[2].clone(), keyed[3].clone()]);
        for count in [1, 3, 6] {
            pallet_staking::ValidatorCount::<Runtime>::put(count);
            // Guaranteed seat on.
            assert_eq!(elect_now(), elect_before_rc13(), "count {count}, guaranteed seat on");
        }
        assert!(end_guarantee(&alice()).is_ok());
        for count in [1, 3, 6] {
            pallet_staking::ValidatorCount::<Runtime>::put(count);
            assert_eq!(elect_now(), elect_before_rc13(), "count {count}, guaranteed seat off");
        }
    });
}

#[test]
fn rc13_over_the_1000_target_bound_both_elections_give_the_same_result() {
    ext().execute_with(|| {
        run_to(1);
        // 1,001 keyed validators besides Alice. Staking's own cap (1,000 at genesis) is raised
        // for the test. Past the 1,000-target bound staking refuses the target snapshot, so a
        // vote can never fall outside the bound; both elections must still agree.
        pallet_staking::MaxValidatorsCount::<Runtime>::put(2_000);
        let all: Vec<_> = (0..1_001).map(|i| candidate(&format!("//Big{i}"), 1_000, true)).collect();
        nominators("Out", 3, 2_000, &[all[1_000].clone(), all[5].clone()]);
        pallet_staking::ValidatorCount::<Runtime>::put(5);
        assert_eq!(elect_now(), elect_before_rc13(), "guaranteed seat on");
        assert!(end_guarantee(&alice()).is_ok());
        assert_eq!(elect_now(), elect_before_rc13(), "guaranteed seat off");
    });
}

// PROTECTED_REGRESSION: rc13 election reads a session key per vote, so storage reads scale with votes; changes require explicit human approval.
#[test]
fn rc13_election_reads_scale_with_candidates_not_votes() {
    let mut ext = ext();
    let chilled = ext.execute_with(|| {
        run_to(1);
        let keyed: Vec<_> = (0..3).map(|i| candidate(&format!("//Rk{i}"), 2_000, true)).collect();
        // 10 nominators, each voting for one candidate and 15 accounts of its own that have
        // session keys but are no longer validators: 150 votes outside the targets.
        let mut chilled = Vec::new();
        for n in 0..10 {
            let seeds: Vec<_> = (0..15).map(|i| format!("//Rc{n}x{i}")).collect();
            let own: Vec<_> = seeds.iter().map(|seed| candidate(seed, 1_000, true)).collect();
            let mut votes = vec![keyed[n % 3].clone()];
            votes.extend(own.iter().cloned());
            nominators(&format!("Rn{n}x"), 1, 500, &votes);
            for who in &own {
                assert!(signed(who, staking(pallet_staking::Call::chill {})).is_ok());
            }
            chilled.extend(seeds);
        }
        pallet_staking::ValidatorCount::<Runtime>::put(3);
        chilled
    });
    ext.commit_all().unwrap();
    let (result, proof) = ext.execute_and_prove(|| npos::SiltElection::elect(0));
    assert!(result.is_ok());
    // A chilled account's session key (the 32 bytes `candidate` set) is in the proof only if
    // the election read it.
    let nodes: Vec<Vec<u8>> = proof.into_iter_nodes().collect();
    let read = chilled
        .iter()
        .filter(|seed| {
            let key = sp_core::blake2_256(seed.as_bytes());
            nodes.iter().any(|n| n.windows(32).any(|w| w == key))
        })
        .count();
    // Sanity: the candidates' own keys are read (the lookup per target stays).
    let targets_read = (0..3)
        .filter(|i| {
            let key = sp_core::blake2_256(format!("//Rk{i}").as_bytes());
            nodes.iter().any(|n| n.windows(32).any(|w| w == key))
        })
        .count();
    assert_eq!(targets_read, 3, "the targets' session keys are read");
    assert_eq!(read, 0, "{read} of 150 off-target votes read a session key");
}

// rc14 (G2.3, review): the election declares at least what it was measured to cost on the
// reference machine (DigitalOcean x86, 1.5 CPU; W26, Dec 15): 262.5 us a voter and 75.5 us a
// target for staking's snapshots, and sequential Phragmén's winners x votes (the smallest
// measured slope: (6.69 s - 0.115 s) / (99 winners x 160,000 votes) = 415 ns).
const MEASURED_PS_PER_VOTER: u64 = 262_500_000;
const MEASURED_PS_PER_TARGET: u64 = 75_500_000;
const MEASURED_PS_PER_WINNER_VOTE: u64 = 415_000;

fn mandatory_ref_time() -> u64 {
    System::block_weight().get(frame_support::dispatch::DispatchClass::Mandatory).ref_time()
}

/// The mandatory weight one election (with `count` seats) declares.
fn declared_election(count: u32) -> u64 {
    pallet_staking::ValidatorCount::<Runtime>::put(count);
    let before = mandatory_ref_time();
    assert!(npos::SiltElection::elect(0).is_ok());
    mandatory_ref_time() - before
}

#[test]
fn rc14_the_election_declares_its_measured_cost_winners_times_votes() {
    ext().execute_with(|| {
        run_to(1);
        let c: Vec<_> = (0..20).map(|i| candidate(&format!("//W{i}"), 2_000, true)).collect();
        // 100 nominators with 16 votes each (staking's most).
        nominators("Wn", 100, 300, &c[..16]);
        // Alice and the 20 candidates vote for themselves; the guaranteed seat adds one vote.
        let (voters, targets, votes) = (121u64, 21u64, 21 + 100 * 16 + 1u64);
        for count in [1u64, 10, 20] {
            let declared = declared_election(count as u32);
            let floor = MEASURED_PS_PER_VOTER * voters
                + MEASURED_PS_PER_TARGET * targets
                + MEASURED_PS_PER_WINNER_VOTE * count * votes;
            assert!(declared >= floor, "{count} seats: declared {declared} ps, measured {floor} ps");
        }
        // The solver's part grows with the number of winners.
        let (one, twenty) = (declared_election(1), declared_election(20));
        assert!(
            twenty.saturating_sub(one) >= MEASURED_PS_PER_WINNER_VOTE * 19 * votes,
            "20 winners declare {twenty} ps, 1 winner {one} ps"
        );
    });
}

// rc14 (G2.1): staking refuses the whole election when there are more validators than the
// target bound, so genesis lets no more than that many validate.
#[test]
fn rc14_no_more_validators_than_the_election_takes_and_the_election_still_runs() {
    ext().execute_with(|| {
        run_to(1);
        let bound = npos::ElectionBoundsOnChain::get().targets.count.unwrap().0;
        assert_eq!(bound, 200);
        assert_eq!(pallet_staking::MaxValidatorsCount::<Runtime>::get(), Some(bound));
        // Alice and 199 more fill the bound; the next one cannot validate.
        let c: Vec<_> = (0..bound - 1).map(|i| candidate(&format!("//Full{i}"), 1_000, true)).collect();
        assert_eq!(pallet_staking::Validators::<Runtime>::count(), bound);
        let late = account("//Late");
        pallet_balances::Pallet::<Runtime>::force_set_balance(RuntimeOrigin::root(), late.clone().into(), (2_000 * SILT).into()).unwrap();
        assert!(signed(&late, staking(pallet_staking::Call::bond { value: (1_000 * SILT).into(), payee: RewardDestination::Stash })).is_ok());
        assert!(signed(&late, staking(pallet_staking::Call::validate { prefs: Default::default() })).is_err());
        nominators("FullNom", 10, 300, &c[..16]);
        pallet_staking::ValidatorCount::<Runtime>::put(50);
        assert_eq!(winners().len(), 50);
    });
}

// rc14 (G2.1, Lee Dec 15): the election's caps, sized from W26's x86 benchmarks so that it
// runs in about 1.1 s at up to 20 winners and 1.4 s at 50 (npos::election_weight).
#[test]
fn rc14_the_election_caps_are_2000_voters_200_targets_50_winners() {
    let bounds = npos::ElectionBoundsOnChain::get();
    assert_eq!(bounds.voters.count.unwrap().0, 2_000);
    assert_eq!(bounds.targets.count.unwrap().0, 200);
    assert_eq!(npos::MaxElectingVoters::get(), 2_000);
    assert_eq!(<npos::MaxValidatorSet as frame_support::traits::Get<u32>>::get(), 50);
}
