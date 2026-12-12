#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]
//! rc11 (Lee, Dec 11): subnet registration is limited to one per 28,800 blocks network-wide,
//! and its burn decays over 201,600 blocks. Both are fixed runtime constants: no storage item
//! holds them and no sudo or admin call can change them.

use frame_metadata::RuntimeMetadata;
use frame_support::{assert_err, assert_noop, assert_ok, traits::Get};
use node_subtensor_runtime::{BuildStorage, Runtime, RuntimeCall, RuntimeGenesisConfig, RuntimeOrigin};
use scale_info::TypeDef;
use sp_runtime::AccountId32;
use subtensor_runtime_common::{TaoBalance, Token};

type Subtensor = pallet_subtensor::Pallet<Runtime>;
const SILT: u64 = 1_000_000_000;

fn ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig::default()
        .build_storage()
        .expect("runtime genesis builds")
        .into();
    ext.execute_with(|| frame_system::Pallet::<Runtime>::set_block_number(1));
    ext
}

fn cooldown() -> u64 {
    <Runtime as pallet_subtensor::Config>::NetworkRegistrationCooldown::get()
}

fn interval() -> u64 {
    <Runtime as pallet_subtensor::Config>::NetworkBurnDecayInterval::get()
}

fn at(block: u64) {
    frame_system::Pallet::<Runtime>::set_block_number(block.try_into().unwrap());
}

fn funded(seed: u8) -> AccountId32 {
    let who = AccountId32::new([seed; 32]);
    assert_ok!(pallet_balances::Pallet::<Runtime>::force_set_balance(
        RuntimeOrigin::root(),
        who.clone().into(),
        TaoBalance::new(1_000 * SILT),
    ));
    who
}

#[test]
#[cfg(not(feature = "test-fast-limits"))]
fn release_runtime_uses_lees_dec_11_values() {
    assert_eq!(cooldown(), 28_800);
    assert_eq!(interval(), 201_600);
    assert_eq!(pallet_subtensor::NETWORK_REGISTRATION_COOLDOWN, 28_800);
    assert_eq!(pallet_subtensor::NETWORK_BURN_DECAY_BLOCKS, 201_600);
}

#[test]
#[cfg(feature = "test-fast-limits")]
fn test_fast_limits_build_lowers_both_values() {
    assert_eq!(cooldown(), 20);
    assert_eq!(interval(), 100);
}

#[test]
fn a_second_registration_waits_out_the_network_wide_cooldown() {
    ext().execute_with(|| {
        let first = funded(1);
        let second = funded(2);
        assert_eq!(Subtensor::get_next_network_registration_block(), 0);
        at(1_000);
        assert_ok!(Subtensor::register_network(
            RuntimeOrigin::signed(first.clone()),
            AccountId32::new([11; 32])
        ));
        let next = 1_000 + cooldown();
        assert_eq!(Subtensor::get_next_network_registration_block(), next);

        // Network-wide: another coldkey is refused too, up to the last blocked block.
        for (block, who, hot) in [(1_000, &first, 12u8), (next - 1, &second, 13u8)] {
            at(block);
            assert_noop!(
                Subtensor::register_network(
                    RuntimeOrigin::signed(who.clone()),
                    AccountId32::new([hot; 32])
                ),
                pallet_subtensor::Error::<Runtime>::SubnetRegistrationCooldown
            );
        }

        // Exactly `cooldown` blocks later it succeeds, and the window restarts from there.
        at(next);
        assert_ok!(Subtensor::register_network(
            RuntimeOrigin::signed(second),
            AccountId32::new([14; 32])
        ));
        assert_eq!(Subtensor::get_next_network_registration_block(), next + cooldown());
        assert_eq!(pallet_subtensor::TotalNetworks::<Runtime>::get(), 2);
    });
}

#[test]
fn next_registration_block_respects_the_registration_start() {
    ext().execute_with(|| {
        pallet_subtensor::SubnetRegistrationStartBlock::<Runtime>::put(5_000);
        assert_eq!(Subtensor::get_next_network_registration_block(), 5_000);
        Subtensor::set_network_last_registered_block(10);
        assert_eq!(
            Subtensor::get_next_network_registration_block(),
            (10 + cooldown()).max(5_000)
        );
    });
}

#[test]
#[cfg(not(feature = "test-fast-limits"))]
fn price_after_0_100800_and_201600_blocks() {
    ext().execute_with(|| {
        // The last registration burned 4 SILT at block 1_000.
        Subtensor::set_network_last_burn(TaoBalance::new(4 * SILT));
        Subtensor::set_network_last_registered_block(1_000);
        let price = |elapsed: u64| {
            at(1_000 + elapsed);
            Subtensor::get_network_burn_cost().to_u64()
        };
        // max(2 * paid - paid * elapsed / 201_600, 1 SILT)
        assert_eq!(price(0), 8 * SILT);
        assert_eq!(price(100_800), 6 * SILT);
        assert_eq!(price(201_600), 4 * SILT);
        assert_eq!(price(1), 8 * SILT - 4 * SILT / 201_600);
    });
}

#[test]
#[cfg(not(feature = "test-fast-limits"))]
fn price_never_falls_below_the_1_silt_floor() {
    ext().execute_with(|| {
        // Before any registration: the floor.
        assert_eq!(Subtensor::get_network_burn_cost().to_u64(), SILT);
        Subtensor::set_network_last_burn(TaoBalance::new(4 * SILT));
        Subtensor::set_network_last_registered_block(1_000);
        // 8 SILT falls by 4 SILT per 201,600 blocks: 2 SILT after 302,400, the floor from
        // 352,800 on, and never below it.
        at(1_000 + 302_400);
        assert_eq!(Subtensor::get_network_burn_cost().to_u64(), 2 * SILT);
        for elapsed in [352_800, 403_200, 806_400, 100_000_000] {
            at(1_000 + elapsed);
            assert_eq!(Subtensor::get_network_burn_cost().to_u64(), SILT);
        }
        // A 1 SILT registration doubles to 2, then decays back to exactly 1.
        Subtensor::set_network_last_burn(TaoBalance::new(SILT));
        Subtensor::set_network_last_registered_block(2_000_000);
        at(2_000_000);
        assert_eq!(Subtensor::get_network_burn_cost().to_u64(), 2 * SILT);
        at(2_000_000 + 201_600);
        assert_eq!(Subtensor::get_network_burn_cost().to_u64(), SILT);
        at(2_000_000 + 10 * 201_600);
        assert_eq!(Subtensor::get_network_burn_cost().to_u64(), SILT);
    });
}

#[test]
fn sudo_cannot_change_the_decay_interval() {
    ext().execute_with(|| {
        let before = Subtensor::get_network_burn_decay_interval();
        assert_err!(
            pallet_admin_utils::Pallet::<Runtime>::sudo_set_lock_reduction_interval(
                RuntimeOrigin::root(),
                1
            ),
            pallet_admin_utils::Error::<Runtime>::Deprecated
        );
        assert_eq!(Subtensor::get_network_burn_decay_interval(), before);
        assert_eq!(before, interval());
    });
}

/// Neither value lives in storage, and no admin call sets the cooldown.
#[test]
fn no_storage_item_or_setter_holds_either_value() {
    let RuntimeMetadata::V14(meta) = Runtime::metadata().1 else {
        panic!("metadata v14")
    };
    let pallet = |name: &str| {
        meta.pallets
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("pallet {name}"))
    };
    let storage: Vec<String> = pallet("SubtensorModule")
        .storage
        .as_ref()
        .expect("subtensor storage")
        .entries
        .iter()
        .map(|e| e.name.clone())
        .collect();
    for gone in ["NetworkRateLimit", "NetworkBurnDecayInterval"] {
        assert!(!storage.iter().any(|n| n == gone), "{gone} still in storage");
    }

    let calls_ty = pallet("AdminUtils").calls.as_ref().expect("admin calls").ty.id;
    let TypeDef::Variant(calls) = &meta.types.types[calls_ty as usize].ty.type_def else {
        panic!("call enum")
    };
    let names: Vec<&str> = calls.variants.iter().map(|v| v.name.as_str()).collect();
    assert!(!names.contains(&"sudo_set_network_rate_limit"));
    // The decay setter is kept only as a refusal (see `sudo_cannot_change_the_decay_interval`).
    assert!(names.contains(&"sudo_set_lock_reduction_interval"));
    // Both are still published as pallet constants, so clients can read them.
    let constants: Vec<String> = pallet("SubtensorModule")
        .constants
        .iter()
        .map(|c| c.name.clone())
        .collect();
    for c in ["NetworkRegistrationCooldown", "NetworkBurnDecayInterval"] {
        assert!(constants.iter().any(|n| n == c), "{c} not a constant");
    }
}

// ----- the per-chain registration floor (Lee, Dec 11) -----

/// The v2 genesis writes 1 SILT, and the runtime's own default genesis does too.
#[test]
fn the_mainnet_genesis_floor_is_1_silt() {
    ext().execute_with(|| {
        assert_eq!(pallet_subtensor::NetworkBurnFloor::<Runtime>::get().to_u64(), SILT);
        assert!(frame_support::storage::unhashed::exists(
            &pallet_subtensor::NetworkBurnFloor::<Runtime>::hashed_key()
        ), "written at genesis, not just the default");
        assert_eq!(Subtensor::get_network_burn_cost().to_u64(), SILT);
    });
    assert_eq!(pallet_subtensor::NETWORK_BURN_FLOOR, SILT);
    assert_eq!(pallet_subtensor::TESTNET_NETWORK_BURN_FLOOR, SILT / 100);
}

/// With the testnet's 0.01 SILT floor the cooldown, doubling and decay are unchanged.
#[test]
#[cfg(not(feature = "test-fast-limits"))]
fn a_lower_floor_changes_only_the_floor() {
    ext().execute_with(|| {
        let floor = SILT / 100;
        pallet_subtensor::NetworkBurnFloor::<Runtime>::put(TaoBalance::new(floor));
        assert_eq!(Subtensor::get_network_burn_cost().to_u64(), floor);
        Subtensor::set_network_last_burn(TaoBalance::new(4 * floor));
        Subtensor::set_network_last_registered_block(1_000);
        let price = |elapsed: u64| {
            at(1_000 + elapsed);
            Subtensor::get_network_burn_cost().to_u64()
        };
        assert_eq!(price(0), 8 * floor);
        assert_eq!(price(100_800), 6 * floor);
        assert_eq!(price(201_600), 4 * floor);
        assert_eq!(price(10 * 201_600), floor);
        assert_eq!(cooldown(), 28_800);
    });
}

/// No call in any pallet can set the floor: nothing named after it, and the old setter
/// (`sudo_set_network_min_lock_cost`, call 36) stays removed.
#[test]
fn no_call_sets_the_floor() {
    let RuntimeMetadata::V14(meta) = Runtime::metadata().1 else {
        panic!("metadata v14")
    };
    for pallet in &meta.pallets {
        let Some(calls) = &pallet.calls else { continue };
        let TypeDef::Variant(v) = &meta.types.types[calls.ty.id as usize].ty.type_def else {
            continue;
        };
        for call in &v.variants {
            let name = call.name.to_lowercase();
            assert!(
                !(name.contains("floor") || name.contains("min_lock_cost") || name.contains("burn_floor")),
                "{}::{} looks like a floor setter",
                pallet.name,
                call.name
            );
        }
    }
}

/// Lee (Dec 11): sudo can't lower the floor on mainnet. Raw storage writes are always closed
/// (`npos::always_closed`, A-H1), directly and inside every wrapper (C-L1), so neither
/// set_storage nor kill_storage of the key, nor kill_prefix of SubtensorModule, gets through.
#[test]
fn sudo_cannot_write_or_kill_the_floor_key() {
    use frame_support::traits::Contains;
    use sp_runtime::traits::Dispatchable;
    ext().execute_with(|| {
        let key = pallet_subtensor::NetworkBurnFloor::<Runtime>::hashed_key().to_vec();
        let steward = AccountId32::new([7; 32]);
        pallet_sudo::Key::<Runtime>::put(steward.clone());
        let b = |c: RuntimeCall| Box::new(c);
        let set = RuntimeCall::System(frame_system::Call::set_storage {
            items: vec![(key.clone(), 1u64.to_le_bytes().to_vec())],
        });
        let raw = [
            set.clone(),
            RuntimeCall::System(frame_system::Call::kill_storage { keys: vec![key.clone()] }),
            RuntimeCall::System(frame_system::Call::kill_prefix {
                prefix: key[..16].to_vec(),
                subkeys: u32::MAX,
            }),
        ];
        let wrapped = [
            RuntimeCall::Utility(pallet_subtensor_utility::Call::batch_all { calls: vec![set.clone()] }),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::dispatch_as {
                as_origin: Box::new(node_subtensor_runtime::OriginCaller::system(
                    frame_system::RawOrigin::Root,
                )),
                call: b(set.clone()),
            }),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::with_weight {
                call: b(set.clone()),
                weight: Default::default(),
            }),
            RuntimeCall::Scheduler(pallet_scheduler::Call::schedule {
                when: 10,
                maybe_periodic: None,
                priority: 0,
                call: b(set.clone()),
            }),
        ];
        for inner in raw.into_iter().chain(wrapped) {
            let sudo = RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: b(inner.clone()) });
            assert!(!node_subtensor_runtime::npos::NposCallFilter::contains(&sudo), "{inner:?}");
            assert!(sudo.dispatch(RuntimeOrigin::signed(steward.clone())).is_err(), "{inner:?}");
            assert_eq!(pallet_subtensor::NetworkBurnFloor::<Runtime>::get().to_u64(), SILT);
        }
    });
}

// ----- R11-L4: the cooldown holds however the call arrives -----

fn register(hot: u8) -> RuntimeCall {
    RuntimeCall::SubtensorModule(pallet_subtensor::Call::register_network {
        hotkey: AccountId32::new([hot; 32]),
    })
}

fn dispatch(who: &AccountId32, call: RuntimeCall) -> bool {
    use sp_runtime::traits::Dispatchable;
    call.dispatch(RuntimeOrigin::signed(who.clone())).is_ok()
}

#[test]
fn two_signers_in_one_block_register_one_subnet() {
    ext().execute_with(|| {
        let (a, b) = (funded(1), funded(2));
        at(1_000);
        assert!(dispatch(&a, register(11)));
        assert!(!dispatch(&b, register(12)));
        assert_eq!(pallet_subtensor::TotalNetworks::<Runtime>::get(), 1);
    });
}

#[test]
fn batches_register_one_subnet_at_most() {
    ext().execute_with(|| {
        let a = funded(1);
        at(1_000);
        // batch_all is all or nothing: the second registration fails, so neither lands.
        let all = RuntimeCall::Utility(pallet_subtensor_utility::Call::batch_all {
            calls: vec![register(11), register(12)],
        });
        assert!(!dispatch(&a, all));
        assert_eq!(pallet_subtensor::TotalNetworks::<Runtime>::get(), 0);
        // force_batch keeps what succeeded: exactly one.
        let force = RuntimeCall::Utility(pallet_subtensor_utility::Call::force_batch {
            calls: vec![register(13), register(14), register(15)],
        });
        let _ = dispatch(&a, force);
        assert_eq!(pallet_subtensor::TotalNetworks::<Runtime>::get(), 1);
    });
}

#[test]
fn proxy_and_multisig_registrations_obey_the_cooldown() {
    ext().execute_with(|| {
        let (owner, delegate, other) = (funded(1), funded(2), funded(3));
        at(1_000);
        assert!(dispatch(&other, register(10)));
        assert!(dispatch(
            &owner,
            RuntimeCall::Proxy(pallet_subtensor_proxy::Call::add_proxy {
                delegate: delegate.clone().into(),
                proxy_type: subtensor_runtime_common::ProxyType::Any,
                delay: 0,
            })
        ));
        // `proxy` itself succeeds and reports the inner error in its event; nothing registers.
        let _ = dispatch(
            &delegate,
            RuntimeCall::Proxy(pallet_subtensor_proxy::Call::proxy {
                real: owner.clone().into(),
                force_proxy_type: None,
                call: Box::new(register(11)),
            }),
        );
        assert_eq!(pallet_subtensor::TotalNetworks::<Runtime>::get(), 1);
        assert!(!dispatch(
            &owner,
            RuntimeCall::Multisig(pallet_multisig::Call::as_multi_threshold_1 {
                other_signatories: vec![delegate.clone()],
                call: Box::new(register(12)),
            })
        ));
        assert_eq!(pallet_subtensor::TotalNetworks::<Runtime>::get(), 1);
        // After the cooldown the same proxy path works.
        at(1_000 + cooldown());
        let _ = dispatch(
            &delegate,
            RuntimeCall::Proxy(pallet_subtensor_proxy::Call::proxy {
                real: owner.clone().into(),
                force_proxy_type: None,
                call: Box::new(register(13)),
            }),
        );
        assert_eq!(pallet_subtensor::TotalNetworks::<Runtime>::get(), 2);
    });
}

/// Sudo can't reset the cooldown by rewriting `LastRateLimitedBlock` either.
#[test]
fn sudo_cannot_rewrite_the_last_registration_block() {
    use frame_support::traits::Contains;
    ext().execute_with(|| {
        let prefix = frame_support::storage::storage_prefix(b"SubtensorModule", b"LastRateLimitedBlock").to_vec();
        for inner in [
            RuntimeCall::System(frame_system::Call::set_storage { items: vec![(prefix.clone(), vec![0; 8])] }),
            RuntimeCall::System(frame_system::Call::kill_prefix { prefix: prefix.clone(), subkeys: u32::MAX }),
        ] {
            let sudo = RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(inner) });
            assert!(!node_subtensor_runtime::npos::NposCallFilter::contains(&sudo));
        }
    });
}
