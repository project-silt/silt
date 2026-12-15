//! rc14 (Lee, Dec 15): hard limits on per-block subnet work and hotkey swaps, until their
//! weights are bounded (January):
//! - at most 256 UIDs per subnet and 1 subnet epoch per block: the setters refuse more,
//!   from any origin, and the defaults sit at the limits;
//! - at most one hotkey swap in a block, network-wide.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use frame_support::traits::{Contains, Get};
use node_subtensor_runtime::{
    BuildStorage, Executive, Runtime, RuntimeCall, RuntimeGenesisConfig, System, TxExtension,
    UncheckedExtrinsic, check_mortality, check_nonce, check_nonzero_sender, npos, sudo_wrapper,
    transaction_payment_wrapper,
};
use sp_runtime::generic::Era;
use sp_runtime::transaction_validity::{InvalidTransaction, TransactionSource, TransactionValidityError};
use sp_runtime::ApplyExtrinsicResult;
use subtensor_runtime_common::{NetUid, TaoBalance};

#[path = "support/pq_signer.rs"]
mod pq_signer;
use pq_signer::PqKey;

const SILT: u64 = 1_000_000_000;

fn max_uids(max_allowed_uids: u16) -> RuntimeCall {
    RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_max_allowed_uids {
        netuid: NetUid::from(1),
        max_allowed_uids,
    })
}

fn max_epochs(max_epochs_per_block: u8) -> RuntimeCall {
    RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_max_epochs_per_block { max_epochs_per_block })
}

fn max_mechanisms(n: u8) -> RuntimeCall {
    RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_max_mechanism_count {
        max_mechanism_count: n.into(),
    })
}

fn sudo(call: RuntimeCall) -> RuntimeCall {
    RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(call) })
}

#[test]
fn rc14_no_origin_can_set_more_than_256_uids_or_1_epoch_a_block() {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig::default().build_storage().unwrap().into();
    ext.execute_with(|| {
        System::set_block_number(1);
        // At the limits: allowed (by the filter; the call's own checks still apply).
        for call in [max_uids(256), max_uids(64), max_epochs(1)] {
            assert!(npos::NposCallFilter::contains(&call), "{call:?}");
            assert!(npos::sudo_allowed(Some(&call)), "{call:?}");
        }
        // Above them: refused to subnet owners (signed) and to sudo, also inside a batch.
        for call in [max_uids(257), max_uids(2_500), max_epochs(2), max_epochs(32)] {
            assert!(!npos::NposCallFilter::contains(&call), "{call:?}");
            assert!(!npos::sudo_allowed(Some(&call)), "{call:?}");
            assert!(!npos::NposCallFilter::contains(&sudo(call.clone())), "{call:?}");
            let batch = RuntimeCall::Utility(pallet_subtensor_utility::Call::batch { calls: vec![call.clone()] });
            assert!(!npos::sudo_allowed(Some(&batch)), "{call:?}");
        }
        // The defaults are at the limits.
        assert_eq!(pallet_subtensor::MaxEpochsPerBlock::<Runtime>::get(), 1);
        assert_eq!(pallet_subtensor::Pallet::<Runtime>::get_max_allowed_uids(NetUid::from(7)), 256);
    });
}

fn extra(nonce: u32) -> TxExtension {
    (
        (
            check_nonzero_sender::CheckNonZeroSender::new(),
            frame_system::CheckSpecVersion::new(),
            frame_system::CheckTxVersion::new(),
            frame_system::CheckGenesis::new(),
            check_mortality::CheckMortality::from(Era::Immortal),
            check_nonce::CheckNonce::from(nonce),
            frame_system::CheckWeight::new(),
        ),
        (
            transaction_payment_wrapper::ChargeTransactionPaymentWrapper::new(TaoBalance::new(0)),
            sudo_wrapper::SudoTransactionExtension::new(),
            pallet_shield::CheckShieldedTxValidity::new(),
            pallet_subtensor::SubtensorTransactionExtension::new(),
            pallet_drand::drand_priority::DrandPriority::new(),
        ),
        frame_metadata_hash_extension::CheckMetadataHash::new(false),
    )
}

fn sign(pair: &PqKey, call: RuntimeCall) -> UncheckedExtrinsic {
    pair.sign(call, extra(System::account_nonce(pair.account())))
}

fn apply(pair: &PqKey, call: RuntimeCall) -> ApplyExtrinsicResult {
    Executive::apply_extrinsic(sign(pair, call))
}

fn submit(pair: &PqKey, call: RuntimeCall) -> Result<(), TransactionValidityError> {
    Executive::validate_transaction(TransactionSource::External, sign(pair, call), System::parent_hash()).map(|_| ())
}

fn new_block(n: u32) {
    System::initialize(&n, &Default::default(), &Default::default());
    frame_system::BlockWeight::<Runtime>::kill();
    frame_system::AllExtrinsicsLen::<Runtime>::kill();
}

/// A one-subnet swap that keeps the stake: it declares about 0.28 s, so several fit a
/// block's Normal weight and only the swap limit stops a second one.
fn swap(from: u8, to: u8) -> RuntimeCall {
    RuntimeCall::SubtensorModule(pallet_subtensor::Call::swap_hotkey_v2 {
        hotkey: PqKey::new(from).account(),
        new_hotkey: PqKey::new(to).account(),
        netuid: Some(NetUid::from(1)),
        keep_stake: true,
    })
}

fn signers() -> [PqKey; 3] {
    [PqKey::new(1), PqKey::new(2), PqKey::new(3)]
}

fn swap_ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig {
        balances: pallet_balances::GenesisConfig {
            balances: signers().iter().map(|k| (k.account(), TaoBalance::new(1_000 * SILT))).collect(),
            dev_accounts: None,
        },
        ..Default::default()
    }
    .build_storage()
    .unwrap()
    .into();
    ext.execute_with(|| new_block(1));
    ext
}

fn exhausted() -> TransactionValidityError {
    TransactionValidityError::Invalid(InvalidTransaction::ExhaustsResources)
}

#[test]
fn rc14_one_hotkey_swap_a_block_the_second_waits_for_the_next() {
    swap_ext().execute_with(|| {
        let [a, b, c] = signers();
        // Three such swaps fit the Normal weight of one block: weight alone would allow them.
        let w = frame_support::dispatch::GetDispatchInfo::get_dispatch_info(&swap(10, 11)).total_weight();
        let normal = <Runtime as frame_system::Config>::BlockWeights::get()
            .get(frame_support::dispatch::DispatchClass::Normal)
            .max_total
            .unwrap();
        assert!(w.ref_time() * 3 < normal.ref_time(), "{w:?} x 3 vs {normal:?}");
        // The first swap of the block is included (whether it then succeeds does not matter).
        assert!(apply(&a, swap(10, 11)).is_ok());
        // A second, from anyone, waits: the author skips it and keeps it.
        assert_eq!(apply(&b, swap(20, 21)), Err(exhausted()));
        // Also wrapped in a proxy or a batch, and as the deprecated `swap_hotkey`.
        let old = RuntimeCall::SubtensorModule(pallet_subtensor::Call::swap_hotkey {
            hotkey: PqKey::new(30).account(),
            new_hotkey: PqKey::new(31).account(),
            netuid: Some(NetUid::from(1)),
        });
        assert_eq!(apply(&c, old.clone()), Err(exhausted()));
        let batch = RuntimeCall::Utility(pallet_subtensor_utility::Call::batch { calls: vec![old] });
        assert_eq!(apply(&c, batch), Err(exhausted()));
        // The pool still accepts it (it is never banned).
        assert!(submit(&b, swap(20, 21)).is_ok());
        // Other calls are not affected.
        let transfer = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
            dest: c.account().into(),
            value: TaoBalance::new(SILT),
        });
        assert!(matches!(apply(&b, transfer), Ok(Ok(()))));
        // Next block: the waiting swap goes in.
        new_block(2);
        assert!(apply(&b, swap(20, 21)).is_ok());
        assert_eq!(apply(&c, swap(30, 31)), Err(exhausted()));
    });
}

#[test]
fn rc14_a_transaction_with_two_hotkey_swaps_is_never_valid() {
    swap_ext().execute_with(|| {
        let [a, _, _] = signers();
        let two = RuntimeCall::Utility(pallet_subtensor_utility::Call::batch_all { calls: vec![swap(10, 11), swap(12, 13)] });
        // swap_limit::TWO_SWAPS_CODE
        let code = TransactionValidityError::Invalid(InvalidTransaction::Custom(214));
        assert_eq!(submit(&a, two.clone()), Err(code));
        assert_eq!(apply(&a, two), Err(code));
        // One swap alone is fine.
        assert!(submit(&a, swap(10, 11)).is_ok());
    });
}

// rc14 (W7): each mechanism runs its own epoch, so the mechanism count is capped too: at most
// 2 (the default `MaxMechanismCount`), from any origin.
#[test]
fn rc14_no_origin_can_allow_more_than_2_mechanisms() {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig::default().build_storage().unwrap().into();
    ext.execute_with(|| {
        System::set_block_number(1);
        for n in [1u8, 2] {
            assert!(npos::sudo_allowed(Some(&max_mechanisms(n))), "{n}");
        }
        for n in [3u8, 16] {
            assert!(!npos::NposCallFilter::contains(&max_mechanisms(n)), "{n}");
            assert!(!npos::sudo_allowed(Some(&max_mechanisms(n))), "{n}");
        }
        assert_eq!(u8::from(pallet_subtensor::MaxMechanismCount::<Runtime>::get()), 2);
    });
}

// rc14 (W7): the swap limit applies to post-quantum (hashed ML-DSA-65) signers, the only
// signers Silt accepts: the signer's account is its descriptor's commitment, not a key.
#[test]
fn rc14_the_swap_limit_applies_to_ml_dsa_signers() {
    swap_ext().execute_with(|| {
        let [a, b, _] = signers();
        // Both signers are fixed ML-DSA-65 hashed accounts: the account id is the hash of a
        // post-quantum descriptor, and the runtime refuses it as a classical public key.
        for k in [&a, &b] {
            let id: [u8; 32] = k.account().into();
            assert!(subtensor_hashed::mldsa::rejects_legacy_public_keys(&id));
        }
        assert!(apply(&a, swap(40, 41)).is_ok());
        assert_eq!(apply(&b, swap(42, 43)), Err(exhausted()));
        // b's other transactions go in; its swap still waits for the next block.
        let transfer = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
            dest: a.account().into(),
            value: TaoBalance::new(SILT),
        });
        assert!(matches!(apply(&b, transfer), Ok(Ok(()))));
        assert_eq!(apply(&b, swap(42, 43)), Err(exhausted()));
        new_block(2);
        assert!(apply(&b, swap(42, 43)).is_ok());
    });
}

// rc14 (W7): the setters are capped, so genesis must start within the limits too: no subnet
// with more than 256 UIDs or 2 mechanisms, MaxMechanismCount at most 2 and at most 1 epoch a
// block. Checked on the runtime's own genesis and on the benchmark preset the tests use (the
// mainnet genesis is the runtime default plus silt/migration's patch, which sets none of these;
// test_rc14_genesis_sets_no_hard_limited_item).
#[test]
fn rc14_genesis_starts_within_the_hard_limits() {
    let default: sp_io::TestExternalities = RuntimeGenesisConfig::default().build_storage().unwrap().into();
    let mut preset = sp_io::TestExternalities::new_empty();
    preset.execute_with(|| {
        let mut full = serde_json::to_value(RuntimeGenesisConfig::default()).unwrap();
        let patch: serde_json::Value =
            serde_json::from_slice(&node_subtensor_runtime::generate_genesis_json()).unwrap();
        merge(&mut full, patch);
        frame_support::genesis_builder_helper::build_state::<RuntimeGenesisConfig>(serde_json::to_vec(&full).unwrap())
            .expect("genesis builds");
    });
    for mut ext in [default, preset] {
        ext.execute_with(|| {
            assert!(u8::from(pallet_subtensor::MaxMechanismCount::<Runtime>::get()) <= 2);
            assert!(pallet_subtensor::MaxEpochsPerBlock::<Runtime>::get() <= 1);
            for (netuid, _) in pallet_subtensor::NetworksAdded::<Runtime>::iter() {
                let uids = pallet_subtensor::Pallet::<Runtime>::get_max_allowed_uids(netuid);
                let n = pallet_subtensor::Pallet::<Runtime>::get_subnetwork_n(netuid);
                let m = u8::from(pallet_subtensor::Pallet::<Runtime>::get_current_mechanism_count(netuid));
                assert!(uids <= 256 && n <= uids, "subnet {netuid:?}: {uids} {n}");
                assert!(m <= 2, "subnet {netuid:?}: {m} mechanisms");
            }
        });
    }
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

// ----- rc14 (Lee, Dec 15): proof-of-work registration is not part of Silt -----

fn pow_register() -> RuntimeCall {
    RuntimeCall::SubtensorModule(pallet_subtensor::Call::pow_register {
        netuid: NetUid::from(1u16),
        work_block: 1,
        nonce: 1,
        work: [1u8; 32],
        hotkey: PqKey::new(9).account(),
    })
}

// A post-quantum (ML-DSA-65) signer's pow_register is refused by the closed-call check, bare and
// inside a batch, a proxy and a multisig. Before rc14 the bare call reached the PoW check and the
// wrapped ones validated.
#[test]
fn rc14_pow_register_is_refused_from_an_ml_dsa_signer_in_every_wrapper() {
    swap_ext().execute_with(|| {
        let [a, b, _] = signers();
        let id: [u8; 32] = a.account().into();
        assert!(subtensor_hashed::mldsa::rejects_legacy_public_keys(&id));
        let call = pow_register();
        let closed = TransactionValidityError::Invalid(InvalidTransaction::Call);
        for outer in [
            call.clone(),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::batch { calls: vec![call.clone()] }),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::force_batch { calls: vec![call.clone()] }),
            RuntimeCall::Proxy(pallet_subtensor_proxy::Call::proxy {
                real: sp_runtime::MultiAddress::Id(b.account()),
                force_proxy_type: None,
                call: Box::new(call.clone()),
            }),
            RuntimeCall::Multisig(pallet_multisig::Call::as_multi_threshold_1 {
                other_signatories: vec![b.account()],
                call: Box::new(call.clone()),
            }),
        ] {
            assert_eq!(submit(&a, outer.clone()), Err(closed), "{outer:?}");
            assert_eq!(apply(&a, outer.clone()).map(|_| ()), Err(closed), "{outer:?}");
        }
    });
}

// No genesis turns PoW registration on: neither the runtime's default genesis nor the preset
// (silt/migration's patch sets none either: test_rc14_genesis_sets_no_pow_registration).
#[test]
fn rc14_genesis_allows_no_pow_registration() {
    let default: sp_io::TestExternalities = RuntimeGenesisConfig::default().build_storage().unwrap().into();
    let mut preset = sp_io::TestExternalities::new_empty();
    preset.execute_with(|| {
        let mut full = serde_json::to_value(RuntimeGenesisConfig::default()).unwrap();
        let patch: serde_json::Value =
            serde_json::from_slice(&node_subtensor_runtime::generate_genesis_json()).unwrap();
        merge(&mut full, patch);
        frame_support::genesis_builder_helper::build_state::<RuntimeGenesisConfig>(serde_json::to_vec(&full).unwrap())
            .expect("genesis builds");
    });
    for mut ext in [default, preset] {
        ext.execute_with(|| {
            assert_eq!(pallet_subtensor::NetworkPowRegistrationAllowed::<Runtime>::iter().count(), 0);
        });
    }
}
