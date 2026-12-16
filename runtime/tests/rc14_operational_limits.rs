//! rc14: Operational transactions get the Normal limits (W7): no longer than 2,949,120 bytes
//! (the Normal block length less the inherent reserve; the launch node's block builder stops
//! at 3,211,264) and no heavier than the 1,412.5 ms weight cap. Runtime upgrades, direct
//! (`sudo(set_code)`, Operational) and through the steward multisig (Normal), still pass the
//! pool and go into the lightest ordinary block, at today's size and at a larger one.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use codec::Encode;
use frame_support::dispatch::{DispatchClass, DispatchInfo, GetDispatchInfo};
use frame_support::traits::Get;
use frame_support::weights::Weight;
use node_subtensor_runtime::{
    BuildStorage, Executive, Header, Runtime, RuntimeCall, RuntimeGenesisConfig, System,
    TxExtension, UncheckedExtrinsic, VERSION, check_mortality, check_nonce, check_nonzero_sender,
    sudo_wrapper, transaction_payment_wrapper,
};
use sp_runtime::generic::Era;
use sp_runtime::traits::Header as _;
use sp_runtime::transaction_validity::{InvalidTransaction, TransactionSource, TransactionValidityError};
use subtensor_runtime_common::{AccountId, TaoBalance};

#[path = "support/pq_signer.rs"]
mod pq_signer;
use pq_signer::PqKey;

/// The rc14 runtime (canonical build of 22610839e), compact and compressed.
const RC14_WASM_LEN: usize = 2_305_592;
/// A larger future runtime.
const FUTURE_WASM_LEN: usize = 2_700_000;
const KIB: usize = 1024;

struct NoRuntimeVersion;

impl sp_core::traits::ReadRuntimeVersion for NoRuntimeVersion {
    fn read_runtime_version(
        &self,
        _wasm_code: &[u8],
        _ext: &mut dyn sp_core::traits::Externalities,
    ) -> Result<Vec<u8>, String> {
        Err("not a runtime".into())
    }
}

fn key() -> PqKey {
    PqKey::new(1)
}

fn ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig {
        balances: pallet_balances::GenesisConfig {
            balances: vec![(key().account(), TaoBalance::new(1_000_000_000_000_000))],
            dev_accounts: None,
        },
        sudo: pallet_sudo::GenesisConfig { key: Some(key().account()) },
        ..Default::default()
    }
    .build_storage()
    .unwrap()
    .into();
    // set_code reads the new code's version; this zero-filled code has none.
    ext.register_extension(sp_core::traits::ReadRuntimeVersionExt::new(NoRuntimeVersion));
    ext.execute_with(|| {
        frame_system::LastRuntimeUpgrade::<Runtime>::put(frame_system::LastRuntimeUpgradeInfo::from(VERSION));
        System::set_block_number(1);
    });
    ext
}

/// A full finality certificate: one full-size precommit per possible signer.
fn full_cert() -> RuntimeCall {
    let signers = <node_subtensor_runtime::MaxFinalitySigners as Get<u32>>::get();
    RuntimeCall::Seats(pallet_silt_seats::Call::note_finality {
        cert: sp_silt_consensus::FinalityCertificate {
            set_id: 0,
            round: 1,
            target_hash: Default::default(),
            target_number: 1,
            precommits: (0..signers)
                .map(|seat| sp_silt_consensus::CertPrecommit {
                    seat,
                    target_hash: Default::default(),
                    target_number: 1,
                    signature: sp_silt_consensus::Signature([0; sp_silt_consensus::SIGNATURE_LEN]),
                })
                .collect(),
        },
    })
}

/// Builds block `n` (hooks, timestamp, shield key, a full certificate) and returns its
/// Mandatory weight. The certificate is charged as the block would charge it (its declared
/// weight plus the per-extrinsic base): a valid 50-signer certificate needs a real
/// committee, and `note_finality` declares its full weight and refunds none.
fn build_block(n: u32) -> Weight {
    let header = Header::new(n, Default::default(), Default::default(), System::parent_hash(), Default::default());
    Executive::initialize_block(&header);
    let ts = RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: u64::from(n) * 3_000 });
    assert!(matches!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(ts)), Ok(Ok(()))));
    pallet_silt_seats::CurrentAuthor::<Runtime>::put(0);
    let enc_key: stp_shield::ShieldEncKey =
        frame_support::BoundedVec::truncate_from(vec![0x42; stp_shield::MLKEM768_ENC_KEY_LEN]);
    let announce = RuntimeCall::MevShield(pallet_shield::Call::announce_next_key { enc_key: Some(enc_key) });
    assert!(matches!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(announce)), Ok(Ok(()))));
    let cert = UncheckedExtrinsic::new_bare(full_cert());
    let info = cert.get_dispatch_info();
    assert_eq!(info.class, DispatchClass::Mandatory);
    let base = <Runtime as frame_system::Config>::BlockWeights::get().get(DispatchClass::Mandatory).base_extrinsic;
    System::register_extra_weight_unchecked(info.total_weight() + base, DispatchClass::Mandatory);
    *frame_system::BlockWeight::<Runtime>::get().get(DispatchClass::Mandatory)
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


fn sign(call: RuntimeCall) -> UncheckedExtrinsic {
    let k = key();
    k.sign(call, extra(System::account_nonce(k.account())))
}

fn set_code(code_len: usize) -> RuntimeCall {
    RuntimeCall::System(frame_system::Call::set_code { code: vec![0u8; code_len] })
}

fn sudo(call: RuntimeCall) -> RuntimeCall {
    RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(call) })
}

/// The steward upgrade: as_multi_safe(sudo(set_code)), as sent for rc13.
fn steward(code_len: usize) -> RuntimeCall {
    RuntimeCall::Multisig(pallet_multisig::Call::as_multi_safe {
        threshold: 2,
        other_signatories: vec![AccountId::new([2; 32]), AccountId::new([3; 32])],
        maybe_timepoint: None,
        call: Box::new(sudo(set_code(code_len))),
        max_weight: Weight::from_parts(200_000_000_000, 0),
    })
}

fn validate(xt: UncheckedExtrinsic) -> Result<(), TransactionValidityError> {
    Executive::validate_transaction(TransactionSource::External, xt, System::parent_hash()).map(|_| ())
}

fn exhausted() -> TransactionValidityError {
    TransactionValidityError::Invalid(InvalidTransaction::ExhaustsResources)
}

fn limit() -> usize {
    let normal = *<Runtime as frame_system::Config>::BlockLength::get().max.get(DispatchClass::Normal) as usize;
    normal - transaction_payment_wrapper::INHERENT_LENGTH_RESERVE as usize
}

#[test]
fn rc14_runtime_upgrades_pass_the_pool_and_go_into_the_lightest_ordinary_block() {
    for code_len in [RC14_WASM_LEN, FUTURE_WASM_LEN] {
        for (name, call, class) in [
            ("sudo(set_code)", sudo(set_code(code_len)), DispatchClass::Operational),
            ("steward as_multi_safe(sudo(set_code))", steward(code_len), DispatchClass::Normal),
        ] {
            ext().execute_with(|| {
                let xt = sign(call);
                let len = xt.encoded_size();
                assert_eq!(xt.get_dispatch_info().class, class, "{name}");
                assert!(len <= limit(), "{name} {code_len}: {len}");
                assert_eq!(validate(xt.clone()), Ok(()), "{name} {code_len}");
                let floor = build_block(2);
                assert!(floor.ref_time() <= transaction_payment_wrapper::MANDATORY_WEIGHT_FLOOR);
                // Included (the zero-filled code itself is no runtime; the block takes it).
                let r = Executive::apply_extrinsic(xt);
                assert!(r.is_ok(), "{name} {code_len}: {r:?}");
                println!("{name}, code {code_len} B: extrinsic {len} B, included");
            });
        }
    }
}

/// The real runtime upgrade must leave 256 KiB of room under the limit. The runtime under
/// test is not built into these tests (SKIP_WASM_BUILD), so the canonical compact-compressed
/// WASM is read from `SILT_CANONICAL_WASM` (the release build's output, a file whose sha256
/// is recorded); otherwise from the runtime's embedded `WASM_BINARY` when it was built;
/// otherwise the recorded size of the rc14 canonical build is used.
#[test]
fn rc14_the_steward_upgrade_of_the_real_runtime_leaves_256_kib() {
    let (source, code_len) = match std::env::var("SILT_CANONICAL_WASM") {
        Ok(path) => (path.clone(), std::fs::read(&path).expect("SILT_CANONICAL_WASM").len()),
        Err(_) => match node_subtensor_runtime::WASM_BINARY {
            Some(wasm) => ("WASM_BINARY".to_string(), wasm.len()),
            None => ("recorded rc14 size".to_string(), RC14_WASM_LEN),
        },
    };
    ext().execute_with(|| {
        let len = sign(steward(code_len)).encoded_size();
        println!("{source}: code {code_len} B, steward extrinsic {len} B, limit {}", limit());
        assert!(len <= limit() - 256 * KIB, "{len} > {}", limit() - 256 * KIB);
    });
}

#[test]
fn rc14_operational_over_the_limits_is_refused_by_length_and_by_weight() {
    ext().execute_with(|| {
        // Length: an Operational sudo(set_code) one byte over the limit.
        let call = sudo(set_code(limit() - 10_000));
        let probe = sign(call).encoded_size();
        let over = sign(sudo(set_code(limit() - 10_000 + (limit() + 1 - probe))));
        assert_eq!(over.encoded_size(), limit() + 1);
        assert_eq!(over.get_dispatch_info().class, DispatchClass::Operational);
        assert_eq!(validate(over), Err(exhausted()));

        // Weight. Silt's batches are always Normal (they get the Normal cap); the only
        // Operational call with a caller-set weight is sudo_unchecked_weight. Over the cap
        // it is refused here, by weight, before any other check.
        let cap = transaction_payment_wrapper::NORMAL_TX_WEIGHT_CAP;
        let heavy = RuntimeCall::Sudo(pallet_sudo::Call::sudo_unchecked_weight {
            call: Box::new(set_code(1)),
            weight: Weight::from_parts(cap, 0),
        });
        assert_eq!(heavy.get_dispatch_info().class, DispatchClass::Operational);
        assert_eq!(validate(sign(heavy)), Err(exhausted()));
        let batch = RuntimeCall::Utility(pallet_subtensor_utility::Call::batch {
            calls: (0..9).map(|_| sudo(set_code(1))).collect(),
        });
        assert_eq!(batch.get_dispatch_info().class, DispatchClass::Normal);

        // The rule itself, for both classes, at and over the cap.
        let base = <Runtime as frame_system::Config>::BlockWeights::get().get(DispatchClass::Operational).base_extrinsic;
        for class in [DispatchClass::Normal, DispatchClass::Operational] {
            let at = DispatchInfo { call_weight: Weight::from_parts(cap - base.ref_time(), 0), class, ..Default::default() };
            let over = DispatchInfo { call_weight: Weight::from_parts(cap - base.ref_time() + 1, 0), class, ..Default::default() };
            assert_eq!(transaction_payment_wrapper::ensure_room_for_inherents::<Runtime>(&at, 100), Ok(()));
            assert_eq!(transaction_payment_wrapper::ensure_room_for_inherents::<Runtime>(&over, 100), Err(exhausted()));
            assert_eq!(transaction_payment_wrapper::ensure_room_for_inherents::<Runtime>(&at, limit()), Ok(()));
            assert_eq!(transaction_payment_wrapper::ensure_room_for_inherents::<Runtime>(&at, limit() + 1), Err(exhausted()));
        }
    });
}
