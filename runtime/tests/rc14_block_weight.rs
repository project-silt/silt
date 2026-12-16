//! rc14: the Mandatory weight of ordinary (non-session) blocks at the launch caps, built
//! through `Executive::initialize_block` and the block's inherents, and the Normal
//! transaction weight cap derived from it: a Normal transaction heavier than
//! `NORMAL_TX_WEIGHT_CAP` is refused (ExhaustsResources), and one at the cap goes into the
//! lightest ordinary block.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use frame_support::dispatch::{DispatchClass, GetDispatchInfo};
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
use subtensor_runtime_common::{AccountId, MechId, NetUid, TaoBalance};

#[path = "support/pq_signer.rs"]
mod pq_signer;
use pq_signer::PqKey;

const MS: u64 = 1_000_000_000;

fn key() -> PqKey {
    PqKey::new(1)
}

fn ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig {
        balances: pallet_balances::GenesisConfig {
            balances: vec![(key().account(), TaoBalance::new(1_000_000_000_000_000))],
            dev_accounts: None,
        },
        ..Default::default()
    }
    .build_storage()
    .unwrap()
    .into();
    ext.execute_with(|| {
        // No runtime upgrade in the measured blocks.
        frame_system::LastRuntimeUpgrade::<Runtime>::put(frame_system::LastRuntimeUpgradeInfo::from(VERSION));
        System::set_block_number(1);
    });
    ext
}

/// A Null-consensus subnet at the launch caps (256 UIDs, 2 mechanisms) whose epoch is due
/// in block `at`.
fn null_subnet_due(netuid: u16, at: u64) -> NetUid {
    let netuid = NetUid::from(netuid);
    pallet_subtensor::Pallet::<Runtime>::init_new_network(netuid, 360);
    pallet_subtensor::Pallet::<Runtime>::set_epoch_consensus(netuid, pallet_subtensor::EpochConsensus::Null);
    pallet_subtensor::FirstEmissionBlockNumber::<Runtime>::insert(netuid, 1);
    pallet_subtensor::SubtokenEnabled::<Runtime>::insert(netuid, true);
    pallet_subtensor::MechanismCountCurrent::<Runtime>::insert(netuid, MechId::from(2));
    for uid in 0..256u32 {
        let mut raw = [0u8; 32];
        raw[..2].copy_from_slice(&u16::from(netuid).to_le_bytes());
        raw[2..6].copy_from_slice(&uid.to_le_bytes());
        pallet_subtensor::Pallet::<Runtime>::append_neuron(netuid, &AccountId::new(raw), 0);
    }
    pallet_subtensor::PendingEpochAt::<Runtime>::insert(netuid, at);
    netuid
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

fn ms(w: Weight) -> f64 {
    w.ref_time() as f64 / MS as f64
}

#[test]
fn rc14_mandatory_weight_of_ordinary_blocks() {
    let weights = <Runtime as frame_system::Config>::BlockWeights::get();
    let normal = weights.get(DispatchClass::Normal);
    println!(
        "max_block {:.3} ms; normal max_total {:.3} ms; normal max_extrinsic {:.3} ms; base_block {:.3} ms; base_extrinsic {:.3} ms",
        ms(weights.max_block),
        ms(normal.max_total.unwrap()),
        ms(normal.max_extrinsic.unwrap()),
        ms(weights.base_block),
        ms(normal.base_extrinsic)
    );
    let mut quiet = Weight::zero();
    ext().execute_with(|| {
        quiet = build_block(2);
        println!("quiet block (no Null epoch), 50-signer certificate: Mandatory {:.3} ms", ms(quiet));
    });
    ext().execute_with(|| {
        let netuid = null_subnet_due(1, 2);
        let worst = build_block(2);
        assert_eq!(pallet_subtensor::SubnetEpochIndex::<Runtime>::get(netuid), 1, "the Null epoch ran");
        println!("Null epoch block (256 UIDs, M=2), 50-signer certificate: Mandatory {:.3} ms", ms(worst));
        assert!(worst.ref_time() > quiet.ref_time());
    });
    let cert = full_cert().get_dispatch_info();
    println!("note_finality(50) declared {:.3} ms", ms(cert.total_weight()));
    // The cap is derived from a floor at least as high as the measured one.
    assert!(quiet.ref_time() <= transaction_payment_wrapper::MANDATORY_WEIGHT_FLOOR, "floor {:.3} ms", ms(quiet));
    println!(
        "cap = max_block - 1.25 x floor = {:.3} ms",
        ms(weights.max_block) - 1.25 * ms(quiet)
    );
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

/// A Normal transaction whose weight is set by its caller: a multisig approval with
/// `max_weight` (its declared weight grows one for one with it).
fn multisig(max_weight: u64) -> UncheckedExtrinsic {
    let call = RuntimeCall::Multisig(pallet_multisig::Call::as_multi_safe {
        threshold: 2,
        other_signatories: vec![AccountId::new([2; 32])],
        maybe_timepoint: None,
        call: Box::new(RuntimeCall::System(frame_system::Call::remark { remark: vec![] })),
        max_weight: Weight::from_parts(max_weight, 0),
    });
    let k = key();
    k.sign(call, extra(System::account_nonce(k.account())))
}

/// What `frame_system` adds to the block for `xt`: its weight plus the base extrinsic weight.
fn charged(xt: &UncheckedExtrinsic) -> u64 {
    let base = <Runtime as frame_system::Config>::BlockWeights::get().get(DispatchClass::Normal).base_extrinsic;
    (xt.get_dispatch_info().total_weight() + base).ref_time()
}

/// The multisig that weighs `target` exactly.
fn multisig_weighing(target: u64) -> UncheckedExtrinsic {
    // Linear in max_weight apart from small terms that follow its size; converge on it.
    let mut w = target - charged(&multisig(0));
    for _ in 0..8 {
        let xt = multisig(w);
        let c = charged(&xt);
        if c == target {
            assert_eq!(xt.get_dispatch_info().class, DispatchClass::Normal);
            return xt;
        }
        w = if c > target { w - (c - target) } else { w + (target - c) };
    }
    panic!("no multisig weighs exactly {target}")
}

fn validate(xt: UncheckedExtrinsic) -> Result<(), TransactionValidityError> {
    Executive::validate_transaction(TransactionSource::External, xt, System::parent_hash()).map(|_| ())
}

#[test]
fn rc14_the_normal_weight_cap_is_1412_5_ms() {
    assert_eq!(transaction_payment_wrapper::MANDATORY_WEIGHT_FLOOR, 870 * MS);
    assert_eq!(transaction_payment_wrapper::NORMAL_TX_WEIGHT_CAP, 1_412_500_000_000);
}

#[test]
fn rc14_a_normal_transaction_at_the_weight_cap_is_valid_and_one_more_is_refused() {
    ext().execute_with(|| {
        let cap = transaction_payment_wrapper::NORMAL_TX_WEIGHT_CAP;
        assert_eq!(validate(multisig_weighing(cap)), Ok(()));
        assert_eq!(
            validate(multisig_weighing(cap + 1)),
            Err(TransactionValidityError::Invalid(InvalidTransaction::ExhaustsResources))
        );
        // A hotkey swap (about 1.07 s) is still valid.
        let swap = RuntimeCall::SubtensorModule(pallet_subtensor::Call::swap_hotkey {
            hotkey: AccountId::new([5; 32]),
            new_hotkey: AccountId::new([6; 32]),
            netuid: None,
        });
        let k = key();
        let swap = k.sign(swap, extra(System::account_nonce(k.account())));
        assert!(charged(&swap) <= cap, "swap_hotkey {} ms", charged(&swap) / MS);
    });
}

#[test]
fn rc14_a_transaction_at_the_weight_cap_goes_into_the_lightest_ordinary_block() {
    ext().execute_with(|| {
        let xt = multisig_weighing(transaction_payment_wrapper::NORMAL_TX_WEIGHT_CAP);
        let floor = build_block(2);
        assert!(floor.ref_time() <= transaction_payment_wrapper::MANDATORY_WEIGHT_FLOOR);
        // Included (the multisig itself may or may not succeed; the block takes it).
        assert!(Executive::apply_extrinsic(xt).is_ok());
    });
}
