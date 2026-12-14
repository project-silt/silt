#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]
//! rc13 (audit Dec 14, coordinator's scope): features that are not part of Silt because their
//! inherited code could stall or halt the chain.
//! - CK-1: child keys (`set_children` wrote `PendingChildKeys` rows that were all applied
//!   in one block). It is the only call that writes them, so no row can exist.
//! - FW-B1: the fee-free weight batches.
// FW-B1 and CK-1: the transaction pool refuses the calls, directly and in every wrapper, so
// a fee-free closed call can't land in a block (dispatch-time filtering alone would let it).
#[test]
fn rc13_switched_off_calls_fail_validation_in_every_wrapper() {
    ext().execute_with(|| {
        let steward = acct(7);
        pallet_sudo::Key::<Runtime>::put(steward.clone());
        for call in switched_off() {
            for outer in wrapped(&call) {
                assert!(!validate(&acct(1), &outer), "{outer:?}");
                assert!(!validate(&steward, &outer), "{outer:?}");
            }
        }
        // Open calls in the same wrappers still validate.
        let open = RuntimeCall::System(frame_system::Call::remark { remark: vec![1] });
        for outer in wrapped(&open) {
            if matches!(outer, RuntimeCall::Sudo(_)) {
                assert!(validate(&steward, &outer), "{outer:?}");
            } else {
                assert!(validate(&acct(1), &outer), "{outer:?}");
            }
        }
    });
}

// CK-1 and FW-B1: the calls are refused for every origin, directly, inside a batch, and
// under sudo.
#[test]
fn rc13_child_keys_and_weight_batches_are_switched_off() {
    ext().execute_with(|| {
        let steward = acct(7);
        pallet_sudo::Key::<Runtime>::put(steward.clone());
        for call in switched_off() {
            assert!(npos::always_closed(&call), "{call:?}");
            assert!(!BaseFilter::contains(&call), "{call:?}");
            assert!(
                call.clone().dispatch(RuntimeOrigin::signed(acct(1))).is_err(),
                "{call:?}"
            );
            let batch = RuntimeCall::Utility(pallet_subtensor_utility::Call::batch_all {
                calls: vec![call.clone()],
            });
            assert!(npos::contains_closed(&batch), "{call:?}");
            assert!(batch.dispatch(RuntimeOrigin::signed(acct(1))).is_err(), "{call:?}");
            let sudo = RuntimeCall::Sudo(pallet_sudo::Call::sudo {
                call: Box::new(call.clone()),
            });
            assert!(!BaseFilter::contains(&sudo), "{call:?}");
            assert!(sudo.dispatch(RuntimeOrigin::signed(steward.clone())).is_err(), "{call:?}");
        }
        // Nothing reached PendingChildKeys.
        assert_eq!(
            pallet_subtensor::PendingChildKeys::<Runtime>::iter().count(),
            0
        );
    });
}

// The single weight calls stay open (switching off the batches must not catch them).
#[test]
fn rc13_single_weight_calls_stay_open() {
    let netuid = NetUid::from(1u16);
    for call in [
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_weights {
            netuid,
            dests: vec![0],
            weights: vec![1],
            version_key: 0,
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::commit_weights {
            netuid,
            commit_hash: [1u8; 32].into(),
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::reveal_weights {
            netuid,
            uids: vec![0],
            values: vec![1],
            salt: vec![1],
            version_key: 0,
        }),
    ] {
        assert!(!npos::always_closed(&call), "{call:?}");
    }
}
