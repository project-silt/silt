#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]
//! rc13 (audit Dec 14, coordinator's scope): features that are not part of Silt because their
//! inherited code could stall or halt the chain.
//! - CK-1: child keys (`set_children` wrote `PendingChildKeys` rows that were all applied
//!   in one block). It is the only call that writes them, so no row can exist.
//! - FW-B1: the fee-free weight batches.
//! - C1-3: automatic subnet-ownership change by conviction (its leader scan read every lock
//!   row of the subnet in one block).
//! Each test failed on rc12 (a420d3731).

use frame_support::traits::Contains;
use node_subtensor_runtime::{
    BuildStorage, Runtime, RuntimeCall, RuntimeGenesisConfig, RuntimeOrigin, npos,
};
use sp_runtime::{AccountId32, traits::Dispatchable};
use subtensor_runtime_common::{AlphaBalance, NetUid};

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

fn switched_off() -> Vec<RuntimeCall> {
    let netuid = NetUid::from(1u16);
    vec![
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_children {
            hotkey: acct(2),
            netuid,
            children: vec![],
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_children {
            hotkey: acct(2),
            netuid,
            children: vec![(u64::MAX, acct(3))],
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_childkey_take {
            hotkey: acct(2),
            netuid,
            take: sp_runtime::PerU16::from_parts(1),
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_pending_childkey_cooldown {
            cooldown: 0,
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::batch_set_weights {
            netuids: vec![codec::Compact(netuid)],
            weights: vec![vec![]],
            version_keys: vec![codec::Compact(0u64)],
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::batch_commit_weights {
            netuids: vec![codec::Compact(netuid)],
            commit_hashes: vec![[1u8; 32].into()],
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::batch_reveal_weights {
            netuid,
            uids_list: vec![vec![0]],
            values_list: vec![vec![1]],
            salts_list: vec![vec![1]],
            version_keys: vec![0],
        }),
    ]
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

/// The call itself and the call inside each wrapper a signer could use.
fn wrapped(call: &RuntimeCall) -> Vec<RuntimeCall> {
    let b = |c: &RuntimeCall| Box::new(c.clone());
    vec![
        call.clone(),
        RuntimeCall::Utility(pallet_subtensor_utility::Call::batch { calls: vec![call.clone()] }),
        RuntimeCall::Utility(pallet_subtensor_utility::Call::batch_all {
            calls: vec![call.clone()],
        }),
        RuntimeCall::Utility(pallet_subtensor_utility::Call::force_batch {
            calls: vec![call.clone()],
        }),
        RuntimeCall::Utility(pallet_subtensor_utility::Call::as_derivative {
            index: 0,
            call: b(call),
        }),
        RuntimeCall::Proxy(pallet_subtensor_proxy::Call::proxy {
            real: sp_runtime::MultiAddress::Id(acct(9)),
            force_proxy_type: None,
            call: b(call),
        }),
        RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: b(call) }),
    ]
}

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

// C1-3: on the Silt runtime a year-old subnet's owner does not change to the conviction
// leader, however large its lock.
#[test]
fn rc13_conviction_ownership_change_is_switched_off() {
    use pallet_subtensor::staking::lock::{LockState, ONE_YEAR};
    use substrate_fixed::types::U64F64;
    ext().execute_with(|| {
        let netuid = NetUid::from(1u16);
        pallet_subtensor::Pallet::<Runtime>::init_new_network(netuid, 13);
        let (old_ck, old_hk, new_ck, king) = (acct(1), acct(2), acct(5), acct(6));
        pallet_subtensor::SubnetOwner::<Runtime>::insert(netuid, old_ck.clone());
        pallet_subtensor::SubnetOwnerHotkey::<Runtime>::insert(netuid, old_hk.clone());
        pallet_subtensor::Owner::<Runtime>::insert(king.clone(), new_ck.clone());
        let now = ONE_YEAR + 1;
        frame_system::Pallet::<Runtime>::set_block_number(now.try_into().unwrap());
        pallet_subtensor::NetworkRegisteredAt::<Runtime>::insert(netuid, 1);
        pallet_subtensor::SubnetAlphaOut::<Runtime>::insert(netuid, AlphaBalance::from(8_000u64));
        let big = LockState {
            locked_mass: AlphaBalance::from(7_000u64),
            conviction: U64F64::from_num(7_000),
            last_update: now,
        };
        pallet_subtensor::Lock::<Runtime>::insert((new_ck.clone(), netuid, king.clone()), big.clone());
        pallet_subtensor::HotkeyLock::<Runtime>::insert(netuid, king.clone(), big);

        pallet_subtensor::Pallet::<Runtime>::change_subnet_owner_if_needed(netuid);
        assert_eq!(pallet_subtensor::SubnetOwner::<Runtime>::get(netuid), old_ck);
        assert_eq!(pallet_subtensor::SubnetOwnerHotkey::<Runtime>::get(netuid), old_hk);
    });
}

// C1-5: a sell offer funded from stake walks the seller's staking hotkeys (lock availability),
// so it declares that walk's bound; offers from free alpha don't.
#[test]
fn rc13_place_offer_from_stake_declares_the_staking_hotkeys_walk() {
    use frame_support::dispatch::GetDispatchInfo;
    let offer = |from_hotkey: Option<AccountId32>| {
        RuntimeCall::OrderBook(pallet_silt_orderbook::Call::place_offer {
            netuid: NetUid::from(1u16),
            side: silt_market_interface::Side::Sell,
            amount: 1,
            price: silt_market_interface::Price { n: 1, d: 1 },
            stake_to: None,
            from_hotkey,
            on_limit: pallet_silt_orderbook::OnLimit::Rest,
        })
        .get_dispatch_info()
        .call_weight
    };
    let walk = pallet_subtensor::Pallet::<Runtime>::staking_hotkeys_walk_bound();
    assert!(walk.ref_time() > 0);
    assert_eq!(offer(Some(acct(2))), offer(None).saturating_add(walk));
}

// C1-5 (W7): a failed sell offer from stake reports the walk of the seller's actual list, not
// the declared 256-hotkey bound.
#[test]
fn rc13_failed_place_offer_from_stake_reports_the_small_weight() {
    use frame_support::dispatch::GetDispatchInfo;
    ext().execute_with(|| {
        let who = acct(9);
        let call = RuntimeCall::OrderBook(pallet_silt_orderbook::Call::place_offer {
            netuid: NetUid::from(1u16),
            side: silt_market_interface::Side::Sell,
            amount: 1_000_000,
            price: silt_market_interface::Price { n: 1, d: 1 },
            stake_to: None,
            from_hotkey: Some(acct(2)),
            on_limit: pallet_silt_orderbook::OnLimit::Rest,
        });
        let declared = call.get_dispatch_info().call_weight;
        let bound = pallet_subtensor::Pallet::<Runtime>::staking_hotkeys_walk_bound();
        let walk = pallet_subtensor::Pallet::<Runtime>::staking_hotkeys_walk_actual(&who);
        let failed = call.dispatch(RuntimeOrigin::signed(who)).unwrap_err();
        type OB = <Runtime as pallet_silt_orderbook::Config>::WeightInfo;
        let base = <OB as pallet_silt_orderbook::WeightInfo>::place_offer(
            <<Runtime as pallet_silt_orderbook::Config>::MaxCrossingsPerCall as frame_support::traits::Get<u32>>::get(),
        );
        assert_eq!(failed.post_info.actual_weight, Some(base.saturating_add(walk)));
        assert!(base.saturating_add(walk).ref_time() < declared.ref_time());
        assert!(walk.ref_time() * 10 < bound.ref_time());
    });
}
