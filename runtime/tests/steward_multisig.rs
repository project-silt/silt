//! The stewards' 2-of-3 multisig on the Silt v2 (NPoS) runtime: one approval moves nothing,
//! a second executes; the multisig reaches sudo through the NPoS call filter until day 90,
//! and closed calls stay closed through it. Asserts on state, because `as_multi` and
//! `sudo` both return Ok when the call they wrap fails.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use codec::Encode;
use frame_support::assert_ok;
use frame_support::dispatch::GetDispatchInfo;
use frame_support::genesis_builder_helper::build_state;
use node_subtensor_runtime::{
    Balances, Multisig, Runtime, RuntimeCall, RuntimeGenesisConfig, RuntimeOrigin, System, npos,
};
use sp_core::{Pair, sr25519};
use sp_runtime::traits::Dispatchable;
use subtensor_runtime_common::{AccountId, TaoBalance};

const SILT: u64 = 1_000_000_000;

fn account(seed: &str) -> AccountId {
    AccountId::from(sr25519::Pair::from_string(seed, None).unwrap().public())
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
    ext.execute_with(|| {
        build_state::<RuntimeGenesisConfig>(serde_json::to_vec(&full).unwrap()).expect("genesis builds");
        System::set_block_number(1);
    });
    ext
}

fn fund(who: &AccountId, silt: u64) {
    assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        who.clone().into(),
        TaoBalance::new(silt * SILT)
    ));
}

/// Three stewards, sorted, and their 2-of-3 multisig account (funded).
struct Stewards {
    members: Vec<AccountId>,
    multisig: AccountId,
}

impl Stewards {
    fn new() -> Self {
        let mut members = vec![account("//Steward1"), account("//Steward2"), account("//Steward3")];
        members.sort();
        for m in &members {
            fund(m, 1_000);
        }
        let multisig = Multisig::multi_account_id(&members, 2);
        fund(&multisig, 1_000);
        Self { members, multisig }
    }

    fn others(&self, signer: usize) -> Vec<AccountId> {
        self.members.iter().enumerate().filter(|(i, _)| *i != signer).map(|(_, a)| a.clone()).collect()
    }

    /// Steward `signer` approves `call` by hash (the first approval).
    fn approve(&self, signer: usize, call: &RuntimeCall) {
        let approve = RuntimeCall::Multisig(pallet_multisig::Call::approve_as_multi {
            threshold: 2,
            other_signatories: self.others(signer),
            maybe_timepoint: None,
            call_hash: sp_io::hashing::blake2_256(&call.encode()),
            max_weight: call.get_dispatch_info().total_weight(),
        });
        assert_ok!(approve.dispatch(RuntimeOrigin::signed(self.members[signer].clone())));
    }

    /// The pending operation for `call`: its timepoint and who has approved.
    fn pending(&self, call: &RuntimeCall) -> Option<(pallet_multisig::Timepoint<u32>, Vec<AccountId>)> {
        pallet_multisig::Multisigs::<Runtime>::get(&self.multisig, sp_io::hashing::blake2_256(&call.encode()))
            .map(|op| (op.when, op.approvals.to_vec()))
    }

    /// Steward `signer` gives the second approval with the full call, which executes it.
    fn execute(&self, signer: usize, call: RuntimeCall) {
        let (when, _) = self.pending(&call).expect("first approval is pending");
        let weight = call.get_dispatch_info().total_weight();
        let execute = RuntimeCall::Multisig(pallet_multisig::Call::as_multi {
            threshold: 2,
            other_signatories: self.others(signer),
            maybe_timepoint: Some(when),
            call: Box::new(call),
            max_weight: weight,
        });
        assert_ok!(execute.dispatch(RuntimeOrigin::signed(self.members[signer].clone())));
    }
}

fn free(who: &AccountId) -> u64 {
    Balances::free_balance(who).into()
}

fn reserved(who: &AccountId) -> u64 {
    Balances::reserved_balance(who).into()
}

fn sudo(call: RuntimeCall) -> RuntimeCall {
    RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(call) })
}

fn set_validator_count(new: u32) -> RuntimeCall {
    RuntimeCall::Staking(pallet_staking::Call::set_validator_count { new })
}

#[test]
fn two_of_three_moves_funds_only_after_the_second_approval() {
    ext().execute_with(|| {
        let stewards = Stewards::new();
        let recipient = account("//StewardRecipient");
        let transfer = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
            dest: recipient.clone().into(),
            value: TaoBalance::new(10 * SILT),
        });
        let before = free(&stewards.multisig);

        // Any pair works; here the first and the third steward.
        stewards.approve(0, &transfer);
        assert_eq!(free(&recipient), 0);
        let (_, approvals) = stewards.pending(&transfer).unwrap();
        assert_eq!(approvals, vec![stewards.members[0].clone()]);
        assert!(reserved(&stewards.members[0]) > 0);

        stewards.execute(2, transfer.clone());
        assert_eq!(free(&recipient), 10 * SILT);
        assert_eq!(free(&stewards.multisig), before - 10 * SILT);
        assert!(stewards.pending(&transfer).is_none());
        // The first steward's deposit comes back.
        assert_eq!(reserved(&stewards.members[0]), 0);
    });
}

#[test]
fn two_of_three_reaches_sudo_until_day_90_and_closed_calls_stay_closed() {
    ext().execute_with(|| {
        let stewards = Stewards::new();
        pallet_sudo::Key::<Runtime>::put(stewards.multisig.clone());

        // An open sudo call executes with two approvals.
        let open = sudo(set_validator_count(7));
        stewards.approve(1, &open);
        assert_ne!(pallet_staking::ValidatorCount::<Runtime>::get(), 7);
        stewards.execute(0, open);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 7);

        // A closed call stays closed through the multisig and sudo.
        let invulnerables = pallet_staking::Invulnerables::<Runtime>::get();
        let closed = sudo(RuntimeCall::Staking(pallet_staking::Call::set_invulnerables {
            invulnerables: vec![stewards.members[0].clone()],
        }));
        stewards.approve(0, &closed);
        stewards.execute(1, closed);
        assert_eq!(pallet_staking::Invulnerables::<Runtime>::get(), invulnerables);

        // From day 90 the stewards' sudo is gone, even with two approvals.
        System::set_block_number(npos::STEWARD_UNTIL);
        let late = sudo(set_validator_count(9));
        stewards.approve(2, &late);
        stewards.execute(1, late);
        assert_eq!(pallet_staking::ValidatorCount::<Runtime>::get(), 7);
    });
}
