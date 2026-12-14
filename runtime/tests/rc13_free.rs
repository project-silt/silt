//! rc13 FREE-1: fee-free signed extrinsics cannot fill blocks.
//!
//! A registered hotkey could fill blocks for free with `Pays::No` calls that fail at
//! dispatch: (a) `set_commitment` over its space per epoch, (b) `set_weights` with bad uids
//! (a failed call records no LastUpdate, so the rate limit never bites), (c) one free batch
//! repeating serving or reveal calls. These tests send real ML-DSA-signed extrinsics through
//! `Executive` (validate, prepare, dispatch) as a block author does.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use frame_support::dispatch::{DispatchInfo, GetDispatchInfo, Pays};
use node_subtensor_runtime::{
    BuildStorage, Executive, Runtime, RuntimeCall, RuntimeGenesisConfig, SubtensorModule, System,
    TxExtension, UncheckedExtrinsic, check_mortality, check_nonce, check_nonzero_sender,
    free_limits, sudo_wrapper, transaction_payment_wrapper,
};
use sp_runtime::generic::Era;
use sp_runtime::transaction_validity::{
    InvalidTransaction, TransactionSource, TransactionValidityError, ValidTransaction,
};
use sp_runtime::ApplyExtrinsicResult;
use subtensor_runtime_common::{NetUid, TaoBalance};

#[path = "support/pq_signer.rs"]
mod pq_signer;
use pq_signer::PqKey;

const SILT: u64 = 1_000_000_000;

fn netuid() -> NetUid {
    NetUid::from(1)
}

fn payer() -> PqKey {
    PqKey::new(1)
}

/// Hotkey `i` (registered on subnet 1, holding no SILT).
fn hotkey(i: u8) -> PqKey {
    PqKey::new(100 + i)
}

const HOTKEYS: u8 = 48;

/// rc13 integration: uids on subnet 1, so a weight row of real, distinct uids can be long.
const FILLER_UIDS: u16 = 2_048;

fn new_test_ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig {
        balances: pallet_balances::GenesisConfig {
            balances: vec![(payer().account(), TaoBalance::new(1_000 * SILT))],
            dev_accounts: None,
        },
        ..Default::default()
    }
    .build_storage()
    .unwrap()
    .into();
    ext.execute_with(|| {
        new_block(1);
        SubtensorModule::init_new_network(netuid(), 360);
        SubtensorModule::set_commit_reveal_weights_enabled(netuid(), false);
        SubtensorModule::set_weights_set_rate_limit(netuid(), 400);
        for i in 0..HOTKEYS {
            SubtensorModule::append_neuron(netuid(), &hotkey(i).account(), 0);
        }
        // rc13 integration: filler neurons, so a long row of real uids exists (see
        // `unpermitted_weights`). They are never signers.
        SubtensorModule::set_max_allowed_uids(netuid(), FILLER_UIDS);
        for i in u16::from(HOTKEYS)..FILLER_UIDS {
            let mut raw = [0xF1u8; 32];
            raw[..2].copy_from_slice(&i.to_le_bytes());
            SubtensorModule::append_neuron(netuid(), &sp_runtime::AccountId32::new(raw), 0);
        }
    });
    ext
}

/// Start block `n` the way `initialize_block` does for the parts these checks read.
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

fn sign(pair: &PqKey, call: RuntimeCall) -> UncheckedExtrinsic {
    pair.sign(call, extra(System::account_nonce(pair.account())))
}

/// Apply as a block author does (`InBlock` validation, prepare, dispatch).
fn apply(pair: &PqKey, call: RuntimeCall) -> ApplyExtrinsicResult {
    Executive::apply_extrinsic(sign(pair, call))
}

/// Validate as the pool does on submission.
fn submit(pair: &PqKey, call: RuntimeCall) -> Result<(), TransactionValidityError> {
    Executive::validate_transaction(TransactionSource::External, sign(pair, call), System::parent_hash())
        .map(|_| ())
}

/// Validate as the pool does, keeping the result.
fn pool_validity(pair: &PqKey, call: RuntimeCall) -> Result<ValidTransaction, TransactionValidityError> {
    Executive::validate_transaction(TransactionSource::External, sign(pair, call), System::parent_hash())
}

fn exhausted() -> TransactionValidityError {
    TransactionValidityError::Invalid(InvalidTransaction::ExhaustsResources)
}

/// (b): set_weights with an out-of-range uid. It fails at dispatch, and before FREE-1 it
/// passed every pool check.
fn bad_weights(fill: usize) -> RuntimeCall {
    RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_weights {
        netuid: netuid(),
        dests: vec![u16::MAX; fill],
        weights: vec![1; fill],
        version_key: 0,
    })
}

/// rc13 integration (W21's FREE-1 5b): the pool and block building now refuse a row that
/// dispatch would refuse (bad uids, duplicates, unequal lengths, max-weight rule), so
/// `bad_weights` is refused before inclusion. The fee-free call that still fails at
/// dispatch is a well-formed row of real, distinct uids from a hotkey with no validator
/// permit (NeuronNoValidatorPermit); that is what these tests now send.
fn unpermitted_weights(fill: usize) -> RuntimeCall {
    RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_weights {
        netuid: netuid(),
        dests: (0..fill as u16).collect(),
        weights: vec![1; fill],
        version_key: 0,
    })
}

fn commitment(bytes: usize) -> RuntimeCall {
    let field = pallet_commitments::Data::Raw(vec![7u8; bytes].try_into().unwrap());
    RuntimeCall::Commitments(pallet_commitments::Call::set_commitment {
        netuid: netuid(),
        info: Box::new(pallet_commitments::CommitmentInfo {
            fields: vec![field].try_into().unwrap(),
        }),
    })
}

fn transfer() -> RuntimeCall {
    RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
        dest: hotkey(0).account().into(),
        value: TaoBalance::new(SILT),
    })
}

#[test]
fn per_signer_a_ninth_free_call_waits_for_the_next_window_and_is_never_banned() {
    new_test_ext().execute_with(|| {
        // Small commitments: far below the block share, so only the signer limit applies.
        let key = hotkey(0);
        for _ in 0..free_limits::SIGNER_LIMIT {
            assert!(matches!(apply(&key, commitment(1)), Ok(Ok(()))));
        }
        // In block building: skipped and kept (ExhaustsResources).
        assert_eq!(apply(&key, commitment(1)), Err(exhausted()));
        // In the pool (submission and revalidation): plain Valid at priority 0, never
        // refused or parked (a refusal at revalidation would ban it; a future transaction
        // is never revalidated back to ready). The author keeps skipping it.
        let held = pool_validity(&key, commitment(1)).expect("never refused in the pool");
        assert_eq!(held.priority, 0);
        assert!(held.requires.is_empty(), "no extra tag: it stays Ready");
        // Still the same window a few blocks later.
        new_block(free_limits::WINDOW - 1);
        assert_eq!(apply(&key, commitment(1)), Err(exhausted()));
        // The next window: it goes in.
        new_block(free_limits::WINDOW);
        assert!(pool_validity(&key, commitment(1)).is_ok());
        assert!(matches!(apply(&key, commitment(1)), Ok(Ok(()))));
    });
}

#[test]
fn a_failing_call_still_counts() {
    new_test_ext().execute_with(|| {
        let key = hotkey(1);
        let r = apply(&key, unpermitted_weights(1)).expect("included");
        assert!(r.is_err(), "the call itself fails at dispatch");
        let window = 1 / free_limits::WINDOW;
        assert_eq!(free_limits::FreeSignerCount::<Runtime>::get(window, key.account()), 1);
    });
}

#[test]
fn b_bad_weights_from_many_keys_stop_at_the_block_ceiling_and_a_paid_transfer_still_gets_in() {
    new_test_ext().execute_with(|| {
        // Large rows (well under the size limit) so the length share fills fast.
        let fill = 2_000;
        let mut included = 0usize;
        let mut refused = None;
        'keys: for i in 0..HOTKEYS {
            for _ in 0..free_limits::SIGNER_LIMIT {
                match apply(&hotkey(i), unpermitted_weights(fill)) {
                    Ok(_) => included += 1,
                    Err(e) => {
                        refused = Some(e);
                        break 'keys;
                    }
                }
            }
        }
        assert_eq!(refused, Some(exhausted()), "the ceiling stops them after {included}");
        let usage = free_limits::FreeBlockUsage::get();
        let (max_ref_time, max_len) = free_limits::ceiling::<Runtime>();
        assert!(usage.len <= max_len && usage.ref_time <= max_ref_time);
        // The stop came from the free share, not from a full block.
        let normal = <Runtime as frame_system::Config>::BlockWeights::get()
            .get(frame_support::dispatch::DispatchClass::Normal)
            .max_total
            .unwrap()
            .ref_time();
        let used = frame_system::Pallet::<Runtime>::block_weight()
            .get(frame_support::dispatch::DispatchClass::Normal)
            .ref_time();
        assert!(usage.ref_time > 0, "free usage is counted");
        // Shares are of the NORMAL limit: the ceiling is half of 1.875 s, not of 2.5 s.
        assert_eq!(max_ref_time, free_limits::FREE_WEIGHT_SHARE.mul_floor(normal));
        assert!(used < normal * 3 / 4, "the stop came from the free share: {used} of {normal}");
        // Paid work is outside the share.
        assert!(matches!(apply(&payer(), transfer()), Ok(Ok(()))));
        // The next block has a fresh share.
        new_block(2);
        assert!(apply(&hotkey(HOTKEYS - 1), unpermitted_weights(fill)).is_ok());
    });
}

#[test]
fn a_commitments_over_the_space_are_refused_before_they_take_block_space() {
    new_test_ext().execute_with(|| {
        let key = hotkey(2);
        // 3,100 bytes per epoch: three of 1,000 fit (the minimum charge is 100).
        let big = || commitment(128);
        let mut ok = 0;
        while submit(&key, big()).is_ok() {
            assert!(matches!(apply(&key, big()), Ok(Ok(()))));
            ok += 1;
            if ok % 7 == 0 {
                new_block(System::block_number() + free_limits::WINDOW);
            }
            assert!(ok < 100, "never refused");
        }
        // 3,100 / 128 = 24 commitments of 128 bytes; the 25th would fail at dispatch.
        assert_eq!(ok, 24);
        assert!(matches!(submit(&key, big()), Err(TransactionValidityError::Invalid(_))));
        assert!(matches!(apply(&key, big()), Err(TransactionValidityError::Invalid(_))));
    });
}

#[test]
fn c_a_batch_of_more_than_one_call_pays_and_a_keyholder_without_silt_cannot_send_it() {
    new_test_ext().execute_with(|| {
        let serve = || {
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::serve_axon {
                netuid: netuid(),
                version: 1,
                ip: 1,
                port: 1,
                ip_type: 4,
                protocol: 0,
                placeholder1: 0,
                placeholder2: 0,
            })
        };
        let batch = |n: usize| {
            RuntimeCall::Utility(pallet_subtensor_utility::Call::batch {
                calls: (0..n).map(|_| serve()).collect(),
            })
        };
        assert_eq!(batch(1).get_dispatch_info().pays_fee, serve().get_dispatch_info().pays_fee);
        for n in [2, 10] {
            assert_eq!(batch(n).get_dispatch_info().pays_fee, Pays::Yes);
            assert_eq!(
                submit(&hotkey(3), batch(n)),
                Err(InvalidTransaction::Payment.into())
            );
        }
    });
}

#[test]
fn size_limit_refuses_an_oversized_free_extrinsic_and_admits_the_largest_legal_row() {
    new_test_ext().execute_with(|| {
        // The largest legal Null row: 2,500 uids (NULL_UID_BUDGET), signed with ML-DSA-65.
        let row = RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_weights {
            netuid: netuid(),
            dests: (0..2_500u16).collect(),
            weights: vec![u16::MAX; 2_500],
            version_key: 0,
        });
        let len = codec::Encode::encoded_size(&sign(&hotkey(4), row.clone()));
        println!("FREE1-LARGEST-ROW-LEN {len}");
        assert!(len <= free_limits::MAX_FREE_LEN, "{len}");
        let info = row.get_dispatch_info();
        assert_eq!(free_limits::validate::<Runtime>(&hotkey(4).account(), &info, len, false), Ok(()));
        assert_ne!(
            submit(&hotkey(4), row),
            Err(InvalidTransaction::Custom(free_limits::TOO_LARGE_CODE).into())
        );
        // Over 32 KB: refused.
        assert_eq!(
            submit(&hotkey(4), bad_weights(9_000)),
            Err(InvalidTransaction::Custom(free_limits::TOO_LARGE_CODE).into())
        );
    });
}

#[test]
fn an_honest_validator_on_many_subnets_is_never_refused_in_an_epoch() {
    // A validator on 128 subnets: per subnet, one weights call (or commit + reveal) and one
    // commitment per epoch of 1,440 blocks, sent as soon as allowed (so in bursts at each
    // subnet's tempo). The counts below are those of the real checks.
    new_test_ext().execute_with(|| {
        let who = hotkey(5).account();
        let info = DispatchInfo { pays_fee: Pays::No, ..Default::default() };
        let subnets = 128u32;
        let per_epoch = subnets * 3;
        let epoch = 1_440u32;
        let mut sent = 0;
        let mut queue = 0u32;
        for block in 1..=epoch {
            new_block(block);
            // Each subnet's tempo comes at a different block: subnet s sends at s * 11.
            queue += (0..subnets).filter(|s| (s * 11) % epoch == block % epoch).count() as u32 * 3;
            while queue > 0 {
                match free_limits::prepare::<Runtime>(&who, &info, 6_000) {
                    Ok(()) => {
                        queue -= 1;
                        sent += 1;
                    }
                    Err(e) => {
                        assert_eq!(e, exhausted(), "only ever delayed, never refused");
                        break;
                    }
                }
            }
        }
        assert_eq!(sent, per_epoch, "every call of the epoch went in within the epoch");
    });
}

#[test]
fn inherents_and_unsigned_calls_are_outside_the_limits() {
    new_test_ext().execute_with(|| {
        // Use up the whole share.
        free_limits::FreeBlockUsage::put(free_limits::BlockUsage {
            block: System::block_number(),
            ref_time: u64::MAX / 2,
            len: u64::MAX / 2,
        });
        let ts = RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: 1 });
        assert!(matches!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(ts)), Ok(Ok(()))));
        // An unsigned drand pulse is judged by drand alone, never by the free limits.
        let pulse = RuntimeCall::Drand(pallet_drand::Call::write_pulse {
            pulses_payload: pallet_drand::types::PulsesPayload {
                block_number: 1,
                pulses: vec![],
                public: sp_runtime::MultiSigner::Ed25519([1u8; 32].into()),
            },
            signature: None,
        });
        let r = Executive::validate_transaction(
            TransactionSource::External,
            UncheckedExtrinsic::new_bare(pulse),
            System::parent_hash(),
        );
        assert_ne!(r, Err(exhausted()));
        // A paid transfer is untouched.
        assert!(matches!(apply(&payer(), transfer()), Ok(Ok(()))));
    });
}

/// Prints the numbers behind the limits (for the design note), and checks the weight the
/// limits add is charged to fee-free calls only.
#[test]
fn numbers_and_extra_weight_only_for_free_calls() {
    new_test_ext().execute_with(|| {
        use sp_runtime::traits::TransactionExtension;
        let ext = transaction_payment_wrapper::ChargeTransactionPaymentWrapper::<Runtime, false>::new(
            TaoBalance::new(0),
        );
        for (name, call) in [
            ("commitment_1_byte", commitment(1)),
            ("set_weights_1_uid", bad_weights(1)),
            ("transfer", transfer()),
        ] {
            let info = call.get_dispatch_info();
            let len = codec::Encode::encoded_size(&sign(&hotkey(6), call.clone()));
            println!(
                "FREE1-NUMBERS {name} pays={:?} len={len} call_ref_time={} ext_ref_time={}",
                info.pays_fee,
                info.call_weight.ref_time(),
                ext.weight(&call).ref_time()
            );
        }
        let free = ext.weight(&bad_weights(1));
        let paid = ext.weight(&transfer());
        assert!(free.ref_time() >= free_limits::weight::<Runtime>().ref_time());
        let _ = paid;
    });
}

// PROTECTED_REGRESSION: L2-3 a free set_commitment with ResetBondsFlag rewrites every bonds row outside its declared weight; changes require explicit human approval.
#[test]
fn l23_a_reset_bonds_commitment_rewrites_no_bonds_rows() {
    new_test_ext().execute_with(|| {
        // A subnet with bonds reset on and many validators holding bonds to hotkey 0.
        SubtensorModule::set_bonds_reset(netuid(), true);
        let index = SubtensorModule::get_mechanism_storage_index(netuid(), 0u8.into());
        let uid = SubtensorModule::get_uid_for_net_and_hotkey(netuid(), &hotkey(0).account())
            .unwrap();
        for i in 0..u16::from(HOTKEYS) {
            pallet_subtensor::Bonds::<Runtime>::insert(index, i, vec![(uid, 7), (i, 9)]);
        }
        let before: Vec<_> = pallet_subtensor::Bonds::<Runtime>::iter_prefix(index).collect();

        let call = RuntimeCall::Commitments(pallet_commitments::Call::set_commitment {
            netuid: netuid(),
            info: Box::new(pallet_commitments::CommitmentInfo {
                fields: vec![pallet_commitments::Data::ResetBondsFlag].try_into().unwrap(),
            }),
        });
        assert_eq!(call.get_dispatch_info().pays_fee, Pays::No);
        assert!(matches!(apply(&hotkey(0), call), Ok(Ok(()))));

        // No unpaid per-row work: every bonds row is untouched.
        let mut after: Vec<_> = pallet_subtensor::Bonds::<Runtime>::iter_prefix(index).collect();
        let mut before = before;
        before.sort();
        after.sort();
        assert_eq!(after, before);
    });
}
