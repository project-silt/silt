//! rc14: pool validation leaves room in the block for the inherents. `frame_system` counts
//! the inherents in a block's length, so a Normal or Operational transaction must leave
//! `INHERENT_LENGTH_RESERVE` (192 KiB, derived from the largest inherents) of its class's
//! block length limit free, or the pool refuses it (ExhaustsResources). Mandatory calls are
//! not limited by this check.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use codec::Encode;
use frame_support::dispatch::{DispatchClass, DispatchInfo, GetDispatchInfo};
use frame_support::traits::Get;
use frame_support::weights::Weight;
use node_subtensor_runtime::{
    BuildStorage, Executive, Runtime, RuntimeCall, RuntimeGenesisConfig, System, TxExtension,
    UncheckedExtrinsic, check_mortality, check_nonce, check_nonzero_sender, sudo_wrapper,
    transaction_payment_wrapper,
};
use sp_runtime::generic::Era;
use sp_runtime::transaction_validity::{InvalidTransaction, TransactionSource, TransactionValidityError};
use subtensor_runtime_common::{AccountId, TaoBalance};

#[path = "support/pq_signer.rs"]
mod pq_signer;
use pq_signer::PqKey;

const SILT: u64 = 1_000_000_000;
const RESERVE: u32 = 192 * 1024;
/// A Normal transaction length the pool accepted before this check, but no block can hold
/// next to the inherents.
const OLD_BAND: usize = 3_145_151;

fn key() -> PqKey {
    PqKey::new(1)
}

fn new_test_ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig {
        balances: pallet_balances::GenesisConfig {
            balances: vec![(key().account(), TaoBalance::new(1_000 * SILT))],
            dev_accounts: None,
        },
        sudo: pallet_sudo::GenesisConfig { key: Some(key().account()) },
        ..Default::default()
    }
    .build_storage()
    .unwrap()
    .into();
    ext.execute_with(|| new_block(1));
    ext
}

fn new_block(n: u32) {
    System::initialize(&n, &Default::default(), &Default::default());
    frame_system::BlockWeight::<Runtime>::kill();
    frame_system::AllExtrinsicsLen::<Runtime>::kill();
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

fn remark(n: usize) -> RuntimeCall {
    RuntimeCall::System(frame_system::Call::remark { remark: vec![7u8; n] })
}

fn sudo_set_code(n: usize) -> RuntimeCall {
    let set_code = RuntimeCall::System(frame_system::Call::set_code { code: vec![0u8; n] });
    RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(set_code) })
}

fn steward_upgrade(n: usize) -> RuntimeCall {
    let set_code = RuntimeCall::System(frame_system::Call::set_code { code: vec![0u8; n] });
    RuntimeCall::Multisig(pallet_multisig::Call::as_multi_safe {
        threshold: 2,
        other_signatories: vec![AccountId::new([2; 32]), AccountId::new([3; 32])],
        maybe_timepoint: None,
        call: Box::new(RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(set_code) })),
        max_weight: Weight::from_parts(200_000_000_000, 0),
    })
}

/// A signed extrinsic of exactly `len` encoded bytes, built from `make(payload size)`.
fn signed_of_len(make: fn(usize) -> RuntimeCall, len: usize) -> UncheckedExtrinsic {
    let probe = len - 20_000;
    let probe_len = sign(make(probe)).encoded_size();
    let xt = sign(make(probe + (len - probe_len)));
    assert_eq!(xt.encoded_size(), len);
    xt
}

fn validate(xt: UncheckedExtrinsic) -> Result<(), TransactionValidityError> {
    Executive::validate_transaction(TransactionSource::External, xt, System::parent_hash()).map(|_| ())
}

fn exhausted() -> TransactionValidityError {
    TransactionValidityError::Invalid(InvalidTransaction::ExhaustsResources)
}

fn class_max(class: DispatchClass) -> usize {
    *<Runtime as frame_system::Config>::BlockLength::get().max.get(class) as usize
}

fn normal_limit() -> usize {
    class_max(DispatchClass::Normal) - RESERVE as usize
}

fn operational_limit() -> usize {
    class_max(DispatchClass::Operational) - RESERVE as usize
}

/// The inherents a block carries: the timestamp and the author's ML-KEM-768 key
/// announcement (the finality certificate is covered by the reserve check below).
fn apply_inherents() {
    pallet_silt_seats::CurrentAuthor::<Runtime>::put(0);
    let ts = RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: 12_000 });
    assert!(matches!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(ts)), Ok(Ok(()))));
    let enc_key: stp_shield::ShieldEncKey =
        frame_support::BoundedVec::truncate_from(vec![0x42; stp_shield::MLKEM768_ENC_KEY_LEN]);
    let announce = RuntimeCall::MevShield(pallet_shield::Call::announce_next_key { enc_key: Some(enc_key) });
    assert!(matches!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(announce)), Ok(Ok(()))));
}

#[test]
fn rc14_the_reserve_is_192_kib_and_the_limits_follow_block_length() {
    assert_eq!(transaction_payment_wrapper::INHERENT_LENGTH_RESERVE, RESERVE);
    assert_eq!(normal_limit(), 2_949_120);
    assert_eq!(operational_limit(), 3_997_696);
    // The reserve covers the largest inherents (168,844 bytes) plus 16 KiB.
    assert_eq!(transaction_payment_wrapper::MAX_INHERENTS_LEN, 168_844);
    assert!(RESERVE >= transaction_payment_wrapper::MAX_INHERENTS_LEN + 16 * 1024);
    let check = |class, len| {
        let info = DispatchInfo { class, ..Default::default() };
        transaction_payment_wrapper::ensure_room_for_inherents::<Runtime>(&info, len)
    };
    assert_eq!(check(DispatchClass::Normal, normal_limit()), Ok(()));
    assert_eq!(check(DispatchClass::Normal, normal_limit() + 1), Err(exhausted()));
    assert_eq!(check(DispatchClass::Operational, operational_limit()), Ok(()));
    assert_eq!(check(DispatchClass::Operational, operational_limit() + 1), Err(exhausted()));
    // Mandatory (inherents) is not limited here.
    assert_eq!(check(DispatchClass::Mandatory, class_max(DispatchClass::Mandatory)), Ok(()));
}

#[test]
fn rc14_a_normal_transaction_at_the_limit_is_valid_and_one_byte_more_is_refused() {
    new_test_ext().execute_with(|| {
        let at = signed_of_len(remark, normal_limit());
        assert_eq!(at.get_dispatch_info().class, DispatchClass::Normal);
        assert_eq!(validate(at), Ok(()));
        assert_eq!(validate(signed_of_len(remark, normal_limit() + 1)), Err(exhausted()));
    });
}

#[test]
fn rc14_a_normal_transaction_in_the_old_band_is_refused() {
    new_test_ext().execute_with(|| {
        let xt = signed_of_len(remark, OLD_BAND);
        assert!(OLD_BAND <= class_max(DispatchClass::Normal));
        assert_eq!(validate(xt), Err(exhausted()));
    });
}

/// Whatever the pool does, a transaction in the old band never fits a block with its
/// inherents (this held before the pool check too).
#[test]
fn rc14_the_old_band_never_fits_a_block_with_inherents() {
    new_test_ext().execute_with(|| {
        let xt = signed_of_len(remark, OLD_BAND);
        apply_inherents();
        assert_eq!(Executive::apply_extrinsic(xt), Err(exhausted()));
    });
}

#[test]
fn rc14_the_largest_valid_normal_transaction_fits_a_block_with_its_inherents() {
    new_test_ext().execute_with(|| {
        // Real inherents.
        let xt = signed_of_len(remark, normal_limit());
        apply_inherents();
        let inherents_len = frame_system::AllExtrinsicsLen::<Runtime>::get().unwrap_or_default();
        assert!(inherents_len > 1_000 && inherents_len < RESERVE, "inherents: {inherents_len}");
        assert!(matches!(Executive::apply_extrinsic(xt), Ok(Ok(()))));
        assert_eq!(
            frame_system::AllExtrinsicsLen::<Runtime>::get().unwrap_or_default() as usize,
            inherents_len as usize + normal_limit()
        );
    });
    new_test_ext().execute_with(|| {
        // Inherents that fill the whole reserve (a large finality certificate).
        let xt = signed_of_len(remark, normal_limit());
        frame_system::AllExtrinsicsLen::<Runtime>::put(RESERVE);
        assert!(matches!(Executive::apply_extrinsic(xt), Ok(Ok(()))));
        assert_eq!(
            frame_system::AllExtrinsicsLen::<Runtime>::get().unwrap_or_default() as usize,
            class_max(DispatchClass::Normal)
        );
    });
}

#[test]
fn rc14_block_building_refuses_a_normal_transaction_over_the_limit() {
    new_test_ext().execute_with(|| {
        // An empty block: the class limit alone would admit it; the reserve does not.
        let xt = signed_of_len(remark, normal_limit() + 1);
        assert_eq!(Executive::apply_extrinsic(xt), Err(exhausted()));
    });
}

#[test]
fn rc14_sudo_set_code_stays_valid_and_operational_over_the_limit_is_refused() {
    new_test_ext().execute_with(|| {
        // About the size of the rc14 runtime upgrade (2.31 MB), Operational.
        let xt = signed_of_len(sudo_set_code, 2_310_000);
        assert_eq!(xt.get_dispatch_info().class, DispatchClass::Operational);
        assert_eq!(validate(xt), Ok(()));
        assert_eq!(validate(signed_of_len(sudo_set_code, operational_limit())), Ok(()));
        assert_eq!(validate(signed_of_len(sudo_set_code, operational_limit() + 1)), Err(exhausted()));
    });
}

#[test]
fn rc14_the_steward_upgrade_stays_valid() {
    new_test_ext().execute_with(|| {
        // as_multi_safe(sudo(set_code)) as sent for rc13: Normal, 2,309,238 bytes.
        let xt = signed_of_len(steward_upgrade, 2_309_238);
        assert_eq!(xt.get_dispatch_info().class, DispatchClass::Normal);
        assert_eq!(validate(xt), Ok(()));
    });
}

/// The worst block's inherents, from the real inherent set at its largest: the timestamp,
/// the ML-KEM-768 key announcement, and a finality certificate with one full-size ML-DSA-65
/// precommit from every member of the largest committee (the elected set, at most
/// `MaxValidatorSet`). Computed from the encodings, not measured on a chain.
fn worst_inherents() -> Vec<UncheckedExtrinsic> {
    let committee = <node_subtensor_runtime::npos::MaxValidatorSet as Get<u32>>::get();
    let precommit = |seat: u32| sp_silt_consensus::CertPrecommit {
        seat,
        target_hash: sp_core::H256::repeat_byte(0xff),
        target_number: u32::MAX,
        signature: sp_silt_consensus::Signature([0xff; sp_silt_consensus::SIGNATURE_LEN]),
    };
    let cert = sp_silt_consensus::FinalityCertificate {
        set_id: u64::MAX,
        round: u64::MAX,
        target_hash: sp_core::H256::repeat_byte(0xff),
        target_number: u32::MAX,
        precommits: (0..committee).map(precommit).collect(),
    };
    let enc_key: stp_shield::ShieldEncKey =
        frame_support::BoundedVec::truncate_from(vec![0xff; stp_shield::MLKEM768_ENC_KEY_LEN]);
    vec![
        RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: u64::MAX }),
        RuntimeCall::MevShield(pallet_shield::Call::announce_next_key { enc_key: Some(enc_key) }),
        RuntimeCall::Seats(pallet_silt_seats::Call::note_finality { cert }),
    ]
    .into_iter()
    .map(UncheckedExtrinsic::new_bare)
    .collect()
}

#[test]
fn rc14_the_reserve_covers_the_worst_blocks_inherents() {
    let xts = worst_inherents();
    for xt in &xts {
        assert_eq!(xt.get_dispatch_info().class, DispatchClass::Mandatory);
    }
    let worst: usize = xts.iter().map(|xt| xt.encoded_size()).sum();
    println!("worst-case inherents: {worst} bytes; reserve {RESERVE}");
    assert!(worst <= transaction_payment_wrapper::MAX_INHERENTS_LEN as usize, "{worst}");
    assert!(worst <= RESERVE as usize, "worst-case inherents {worst} B > reserve {RESERVE} B");
    new_test_ext().execute_with(|| {
        // The largest valid Normal transaction still fits after them (their length is
        // counted as the block would count it).
        let xt = signed_of_len(remark, normal_limit());
        frame_system::AllExtrinsicsLen::<Runtime>::put(worst as u32);
        assert!(matches!(Executive::apply_extrinsic(xt), Ok(Ok(()))));
    });
}
