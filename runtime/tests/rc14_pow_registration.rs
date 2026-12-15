#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]
//! rc14 (Lee, Dec 15): proof-of-work registration is not part of Silt. `pow_register` is
//! closed for every origin (`npos::always_closed`), directly and inside every wrapper, and the
//! pool refuses it, so the fee-free call can't land in a block. Registration burns SILT.
//! Each test failed on 05c66100e.

use frame_support::traits::Contains;
use node_subtensor_runtime::{
    BuildStorage, Runtime, RuntimeCall, RuntimeGenesisConfig, RuntimeOrigin, npos,
};
use sp_runtime::{AccountId32, traits::Dispatchable};
use subtensor_runtime_common::NetUid;

fn ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig::default()
        .build_storage()
        .expect("runtime genesis builds")
        .into();
    ext.execute_with(|| frame_system::Pallet::<Runtime>::set_block_number(1));
    ext
}

fn acct(seed: u8) -> AccountId32 {
    AccountId32::new([seed; 32])
}

fn pow_register() -> RuntimeCall {
    RuntimeCall::SubtensorModule(pallet_subtensor::Call::pow_register {
        netuid: NetUid::from(1u16),
        work_block: 1,
        nonce: 1,
        work: [1u8; 32],
        hotkey: acct(2),
    })
}

type BaseFilter = <Runtime as frame_system::Config>::BaseCallFilter;

fn validate(who: &AccountId32, call: &RuntimeCall) -> bool {
    use frame_support::dispatch::GetDispatchInfo;
    use sp_runtime::traits::{TransactionExtension, TxBaseImplication};
    node_subtensor_runtime::sudo_wrapper::SudoTransactionExtension::<Runtime>::new()
        .validate(
            RuntimeOrigin::signed(who.clone()),
            call,
            &call.get_dispatch_info(),
            0,
            (),
            &TxBaseImplication(()),
            sp_runtime::transaction_validity::TransactionSource::External,
        )
        .is_ok()
}

/// The call itself and the call inside every wrapper that carries one.
fn wrapped(call: &RuntimeCall) -> Vec<RuntimeCall> {
    let b = |c: &RuntimeCall| Box::new(c.clone());
    vec![
        call.clone(),
        RuntimeCall::Utility(pallet_subtensor_utility::Call::batch { calls: vec![call.clone()] }),
        RuntimeCall::Utility(pallet_subtensor_utility::Call::batch_all { calls: vec![call.clone()] }),
        RuntimeCall::Utility(pallet_subtensor_utility::Call::force_batch { calls: vec![call.clone()] }),
        RuntimeCall::Utility(pallet_subtensor_utility::Call::as_derivative { index: 0, call: b(call) }),
        RuntimeCall::Proxy(pallet_subtensor_proxy::Call::proxy {
            real: sp_runtime::MultiAddress::Id(acct(9)),
            force_proxy_type: None,
            call: b(call),
        }),
        RuntimeCall::Multisig(pallet_multisig::Call::as_multi_threshold_1 {
            other_signatories: vec![acct(9)],
            call: b(call),
        }),
        RuntimeCall::Scheduler(pallet_scheduler::Call::schedule {
            when: 10,
            maybe_periodic: None,
            priority: 0,
            call: b(call),
        }),
        RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: b(call) }),
        RuntimeCall::Sudo(pallet_sudo::Call::sudo_as {
            who: sp_runtime::MultiAddress::Id(acct(1)),
            call: b(call),
        }),
    ]
}

/// Wrappers whose own dispatch fails when the inner call does (a plain batch, force_batch and
/// proxy report the inner failure in an event instead).
fn fails_with_inner(outer: &RuntimeCall) -> bool {
    !matches!(
        outer,
        RuntimeCall::Utility(
            pallet_subtensor_utility::Call::batch { .. } | pallet_subtensor_utility::Call::force_batch { .. }
        ) | RuntimeCall::Proxy(_)
    )
}

#[test]
fn rc14_pow_register_is_closed_for_every_origin() {
    ext().execute_with(|| {
        let steward = acct(7);
        pallet_sudo::Key::<Runtime>::put(steward.clone());
        let call = pow_register();
        assert!(npos::always_closed(&call), "pow_register is always closed");
        assert!(!BaseFilter::contains(&call));
        for outer in wrapped(&call) {
            assert!(npos::contains_closed(&outer), "{outer:?}");
            // The pool refuses it for any signer, the steward included.
            assert!(!validate(&acct(1), &outer), "{outer:?}");
            assert!(!validate(&steward, &outer), "{outer:?}");
            let a = outer.clone().dispatch(RuntimeOrigin::signed(acct(1)));
            let s = outer.clone().dispatch(RuntimeOrigin::signed(steward.clone()));
            if fails_with_inner(&outer) {
                assert!(a.is_err() && s.is_err(), "{outer:?}");
            }
        }
        // Nothing registered, however it was sent.
        assert_eq!(pallet_subtensor::Uids::<Runtime>::iter().count(), 0);
        assert!(call.clone().dispatch(RuntimeOrigin::root()).is_err());
        assert!(call.dispatch(RuntimeOrigin::none()).is_err());
    });
}

// The PoW switch is closed too, so there is no dead setter: no origin turns it on (or off).
#[test]
fn rc14_the_pow_registration_switch_is_closed() {
    ext().execute_with(|| {
        let steward = acct(7);
        pallet_sudo::Key::<Runtime>::put(steward.clone());
        for registration_allowed in [true, false] {
            let call = RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_network_pow_registration_allowed {
                netuid: NetUid::from(1u16),
                registration_allowed,
            });
            assert!(npos::always_closed(&call), "{call:?}");
            assert!(!BaseFilter::contains(&call), "{call:?}");
            for outer in wrapped(&call) {
                assert!(npos::contains_closed(&outer), "{outer:?}");
                assert!(!validate(&acct(1), &outer), "{outer:?}");
                assert!(!validate(&steward, &outer), "{outer:?}");
                let s = outer.clone().dispatch(RuntimeOrigin::signed(steward.clone()));
                if fails_with_inner(&outer) {
                    assert!(s.is_err(), "{outer:?}");
                }
            }
            assert!(call.dispatch(RuntimeOrigin::root()).is_err());
        }
        assert_eq!(pallet_subtensor::NetworkPowRegistrationAllowed::<Runtime>::iter().count(), 0);
    });
}

// Burn registration stays: closing pow_register must not catch it.
#[test]
fn rc14_burn_registration_stays_open() {
    for call in [
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::burned_register {
            netuid: NetUid::from(1u16),
            hotkey: acct(2),
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::register_network { hotkey: acct(2) }),
    ] {
        assert!(!npos::always_closed(&call), "{call:?}");
        ext().execute_with(|| assert!(BaseFilter::contains(&call), "{call:?}"));
    }
}
