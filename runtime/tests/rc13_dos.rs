//! rc13: chain-halt and free-work paths found in the inherited runtime (internal review, Dec 14).
//!
//! - FB-1: an empty `Utility` batch was `Pays::No`, so an account with no SILT could fill
//!   blocks with it for free.
//! - CT-1: anyone could upload and instantiate contracts, and three chain-extension getters
//!   read storage without charging. Contracts are now Root-only.
//! - SM-1: `SafeMode.force_enter` filtered the mandatory `Seats.note_finality` inherent, so
//!   entering safe mode would stop the chain. Every consensus call is whitelisted, and
//!   `force_enter`/`force_extend` are always closed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use codec::Encode;
use frame_support::dispatch::{GetDispatchInfo, Pays};
use frame_support::traits::Contains;
use node_subtensor_runtime::{
    BuildStorage, Executive, Runtime, RuntimeCall, RuntimeGenesisConfig, RuntimeOrigin, System,
    TxExtension, check_mortality, check_nonce, check_nonzero_sender, npos, sudo_wrapper,
    transaction_payment_wrapper,
};
use sp_runtime::DispatchError;
use sp_runtime::generic::Era;
use sp_runtime::traits::Dispatchable;
use sp_runtime::transaction_validity::{
    InvalidTransaction, TransactionSource, TransactionValidity, TransactionValidityError,
};
use subtensor_runtime_common::TaoBalance;

#[path = "support/pq_signer.rs"]
mod pq_signer;
use pq_signer::PqKey;

const BALANCE: TaoBalance = TaoBalance::new(1_000_000_000_000_u64);

fn funded() -> PqKey {
    PqKey::new(1)
}

/// An account that holds no SILT at all.
fn unfunded() -> PqKey {
    PqKey::new(3)
}

fn new_test_ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig {
        balances: pallet_balances::GenesisConfig {
            balances: vec![(funded().account(), BALANCE)],
            dev_accounts: None,
        },
        sudo: pallet_sudo::GenesisConfig { key: Some(funded().account()) },
        ..Default::default()
    }
    .build_storage()
    .unwrap()
    .into();
    ext.execute_with(|| System::set_block_number(1));
    ext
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

fn validate_signed(pair: &PqKey, call: RuntimeCall) -> TransactionValidity {
    let who = pair.account();
    let xt = pair.sign(call, extra(System::account_nonce(&who)));
    Executive::validate_transaction(TransactionSource::External, xt, System::parent_hash())
}

fn empty_batches() -> [RuntimeCall; 3] {
    use pallet_subtensor_utility::Call;
    [
        RuntimeCall::Utility(Call::batch { calls: vec![] }),
        RuntimeCall::Utility(Call::batch_all { calls: vec![] }),
        RuntimeCall::Utility(Call::force_batch { calls: vec![] }),
    ]
}

// ------------------------------------------------------------------------------- FB-1

#[test]
fn fb1_an_empty_batch_pays_a_normal_fee() {
    new_test_ext().execute_with(|| {
        for call in empty_batches() {
            assert_eq!(call.get_dispatch_info().pays_fee, Pays::Yes, "{call:?}");
        }
    });
}

// PROTECTED_REGRESSION: FB-1 an account with no SILT can fill blocks with free empty batches; changes require explicit human approval.
#[test]
fn fb1_an_account_with_no_silt_cannot_submit_an_empty_batch() {
    new_test_ext().execute_with(|| {
        for call in empty_batches() {
            assert_eq!(
                validate_signed(&unfunded(), call.clone()),
                Err(TransactionValidityError::Invalid(InvalidTransaction::Payment)),
                "{call:?}"
            );
            // A funded account can still send one, and pays for it.
            assert!(validate_signed(&funded(), call).is_ok());
        }
    });
}

/// What the fee wrapper bills for `call` at 100 bytes (as fee_baseline.rs quotes it).
fn quoted_fee_rao(call: &RuntimeCall) -> u64 {
    use node_subtensor_runtime::TransactionPayment;
    use node_subtensor_runtime::transaction_payment_wrapper::{FeeWeightDiscount, fee_dispatch_info};
    use subtensor_runtime_common::Token;
    let info = call.get_dispatch_info();
    let fee_info = fee_dispatch_info(&info, Runtime::fee_weight_discount(call, &info));
    TransactionPayment::compute_fee(100, &fee_info, TaoBalance::new(0)).to_u64()
}

/// Fees of `one_remark_batches()` at 100 bytes on a420d3731, before FB-1.
const FEES_BEFORE: [u64; 3] = [75704, 74168, 79128];

fn one_remark_batches() -> [RuntimeCall; 3] {
    use pallet_subtensor_utility::Call;
    let remark = || vec![RuntimeCall::System(frame_system::Call::remark { remark: vec![1] })];
    [
        RuntimeCall::Utility(Call::batch { calls: remark() }),
        RuntimeCall::Utility(Call::batch_all { calls: remark() }),
        RuntimeCall::Utility(Call::force_batch { calls: remark() }),
    ]
}

#[test]
fn fb1_a_non_empty_batch_costs_the_same_as_before() {
    // Measured on a420d3731 (before the fix) with this same function.
    new_test_ext().execute_with(|| {
        let fees = one_remark_batches().map(|c| quoted_fee_rao(&c));
        println!("FB1-FEES {fees:?}");
        assert_eq!(fees, FEES_BEFORE);
    });
}

// ------------------------------------------------------------------------------- CT-1

fn contract_entry_calls() -> Vec<RuntimeCall> {
    use frame_support::weights::Weight;
    use pallet_contracts::{Call, Determinism};
    let gas = Weight::from_parts(1_000_000_000, 100_000);
    vec![
        RuntimeCall::Contracts(Call::upload_code {
            code: vec![0, 97, 115, 109],
            storage_deposit_limit: None,
            determinism: Determinism::Enforced,
        }),
        RuntimeCall::Contracts(Call::instantiate_with_code {
            value: TaoBalance::new(0),
            gas_limit: gas,
            storage_deposit_limit: None,
            code: vec![0, 97, 115, 109],
            data: vec![],
            salt: vec![],
        }),
        RuntimeCall::Contracts(Call::instantiate {
            value: TaoBalance::new(0),
            gas_limit: gas,
            storage_deposit_limit: None,
            code_hash: [1u8; 32].into(),
            data: vec![],
            salt: vec![],
        }),
        RuntimeCall::Contracts(Call::instantiate_with_code_old_weight {
            value: TaoBalance::new(0),
            gas_limit: 1_000_000_000,
            storage_deposit_limit: None,
            code: vec![0, 97, 115, 109],
            data: vec![],
            salt: vec![],
        }),
        RuntimeCall::Contracts(Call::instantiate_old_weight {
            value: TaoBalance::new(0),
            gas_limit: 1_000_000_000,
            storage_deposit_limit: None,
            code_hash: [1u8; 32].into(),
            data: vec![],
            salt: vec![],
        }),
    ]
}

// PROTECTED_REGRESSION: CT-1 any signed account can upload or instantiate contracts whose getters do unpaid work; changes require explicit human approval.
#[test]
fn ct1_signed_accounts_cannot_upload_or_instantiate_contracts() {
    new_test_ext().execute_with(|| {
        for call in contract_entry_calls() {
            let err = call.clone().dispatch(RuntimeOrigin::signed(funded().account())).unwrap_err();
            assert_eq!(err.error, DispatchError::BadOrigin, "{call:?}");
        }
    });
}

/// The repo's ink! test contract (ts-tests/ink), constructor `new` (selector 0x9bae9d5e).
const CONTRACT: &[u8] = include_bytes!("../../ts-tests/ink/bittensor.wasm");
const NEW: [u8; 4] = [0x9b, 0xae, 0x9d, 0x5e];

#[test]
fn ct1_root_can_upload_and_instantiate() {
    use frame_support::weights::Weight;
    use pallet_contracts::{Call, Determinism};
    new_test_ext().execute_with(|| {
        let gas = Weight::from_parts(50_000_000_000, 1_000_000);
        RuntimeCall::Contracts(Call::upload_code {
            code: CONTRACT.to_vec(),
            storage_deposit_limit: None,
            determinism: Determinism::Enforced,
        })
        .dispatch(RuntimeOrigin::root())
        .expect("Root uploads");
        let code_hash = sp_io::hashing::blake2_256(CONTRACT).into();
        RuntimeCall::Contracts(Call::instantiate {
            value: TaoBalance::new(0),
            gas_limit: gas,
            storage_deposit_limit: None,
            code_hash,
            data: NEW.to_vec(),
            salt: vec![1],
        })
        .dispatch(RuntimeOrigin::root())
        .expect("Root instantiates");
        RuntimeCall::Contracts(Call::instantiate_with_code {
            value: TaoBalance::new(0),
            gas_limit: gas,
            storage_deposit_limit: None,
            code: CONTRACT.to_vec(),
            data: NEW.to_vec(),
            salt: vec![2],
        })
        .dispatch(RuntimeOrigin::root())
        .expect("Root instantiates with code");
        // The old-weight variants reach the same origin check.
        for call in contract_entry_calls() {
            if let Err(err) = call.clone().dispatch(RuntimeOrigin::root()) {
                assert_ne!(err.error, DispatchError::BadOrigin, "{call:?}");
            }
        }
    });
}

// ------------------------------------------------------------------------------- SM-1

fn consensus_calls() -> Vec<RuntimeCall> {
    vec![
        RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: 1 }),
        RuntimeCall::Seats(pallet_silt_seats::Call::note_finality {
            cert: sp_silt_consensus::FinalityCertificate {
                set_id: 0,
                round: 1,
                target_hash: Default::default(),
                target_number: 1,
                precommits: vec![],
            },
        }),
        RuntimeCall::Seats(pallet_silt_seats::Call::end_guaranteed_seat {}),
        RuntimeCall::MevShield(pallet_shield::Call::announce_next_key { enc_key: None }),
        RuntimeCall::Drand(pallet_drand::Call::write_pulse {
            pulses_payload: pallet_drand::types::PulsesPayload {
                block_number: 1,
                pulses: vec![],
                public: sp_runtime::MultiSigner::Ed25519([1u8; 32].into()),
            },
            signature: None,
        }),
    ]
}

#[test]
fn sm1_safe_mode_keeps_every_consensus_call_and_inherent() {
    new_test_ext().execute_with(|| {
        pallet_safe_mode::EnteredUntil::<Runtime>::put(1_000);
        for call in consensus_calls() {
            assert!(
                <Runtime as frame_system::Config>::BaseCallFilter::contains(&call),
                "{call:?} is filtered in safe mode"
            );
        }
    });
}

// PROTECTED_REGRESSION: SM-1 safe mode can be force entered and would halt block production; changes require explicit human approval.
#[test]
fn sm1_safe_mode_cannot_be_force_entered_or_extended() {
    new_test_ext().execute_with(|| {
        for call in [
            pallet_safe_mode::Call::<Runtime>::force_enter {},
            pallet_safe_mode::Call::<Runtime>::force_extend {},
        ] {
            let call = RuntimeCall::SafeMode(call);
            assert!(npos::contains_closed(&call), "{call:?}");
            let sudo = RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(call.clone()) });
            assert!(!npos::NposCallFilter::contains(&sudo), "{call:?}");
        }
        // Leaving safe mode stays possible.
        let exit = RuntimeCall::SafeMode(pallet_safe_mode::Call::force_exit {});
        assert!(!npos::contains_closed(&exit));
    });
}

// ---------------------------------------------------------------------------
// L2-1: only a signed extrinsic comes out of a shielded carrier.
// ---------------------------------------------------------------------------

/// Encrypt `plaintext` the way a wallet does; returns the author's decryption key too.
fn shield(plaintext: &[u8]) -> (Vec<u8>, stp_shield::ShieldedTransaction) {
    use chacha20poly1305::{
        KeyInit, XChaCha20Poly1305, XNonce,
        aead::{Aead, Payload},
    };
    use ml_kem::{EncodedSizeUser, KemCore, MlKem768, kem::Encapsulate};
    use rand_chacha::{ChaCha20Rng, rand_core::SeedableRng};

    let mut rng = ChaCha20Rng::from_seed([7u8; 32]);
    let (dec_key, enc_key) = MlKem768::generate(&mut rng);
    let (kem_ct, shared_secret) = enc_key.encapsulate(&mut rng).unwrap();
    let nonce = [9u8; 24];
    let aead_ct = XChaCha20Poly1305::new(shared_secret.as_slice().into())
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plaintext, aad: &[] })
        .unwrap();
    let tx = stp_shield::ShieldedTransaction {
        key_hash: [0u8; 16],
        kem_ct: kem_ct.as_slice().to_vec(),
        nonce,
        aead_ct,
    };
    (dec_key.as_bytes().to_vec(), tx)
}

// PROTECTED_REGRESSION: L2-1 an unsigned call inside a valid shielded carrier is placed by the author and makes other nodes reject the block; changes require explicit human approval.
#[test]
fn l21_an_unsigned_call_inside_a_shielded_carrier_never_comes_out() {
    new_test_ext().execute_with(|| {
        let inherent = node_subtensor_runtime::UncheckedExtrinsic::new_bare(RuntimeCall::MevShield(
            pallet_shield::Call::announce_next_key { enc_key: None },
        ));
        let (key, tx) = shield(&inherent.encode());
        assert!(node_subtensor_runtime::unshield_signed_tx(key, tx).is_none());

        let remark = node_subtensor_runtime::UncheckedExtrinsic::new_bare(RuntimeCall::System(
            frame_system::Call::remark { remark: vec![1, 2, 3] },
        ));
        let (key, tx) = shield(&remark.encode());
        assert!(node_subtensor_runtime::unshield_signed_tx(key, tx).is_none());
    });
}

#[test]
fn l21_a_signed_transfer_still_comes_out_of_a_shielded_carrier() {
    new_test_ext().execute_with(|| {
        let transfer = funded().sign(
            RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
                dest: unfunded().account().into(),
                value: TaoBalance::new(1_000_000_000),
            }),
            extra(0),
        );
        let (key, tx) = shield(&transfer.encode());
        let out = node_subtensor_runtime::unshield_signed_tx(key, tx).expect("signed comes out");
        assert_eq!(out.encode(), transfer.encode());
    });
}

// ---------------------------------------------------------------------------
// CN-1: contract upload and instantiation are not part of Silt, even through sudo.
// ---------------------------------------------------------------------------

/// The wrappers that carry `call`: batches, derivatives, proxies, multisigs, the scheduler.
fn wrappers(call: RuntimeCall) -> Vec<RuntimeCall> {
    use pallet_subtensor_utility::Call as U;
    let b = |c: RuntimeCall| Box::new(c);
    let who = || sp_runtime::MultiAddress::Id(funded().account());
    vec![
        RuntimeCall::Utility(U::batch { calls: vec![call.clone()] }),
        RuntimeCall::Utility(U::batch_all { calls: vec![call.clone()] }),
        RuntimeCall::Utility(U::force_batch { calls: vec![call.clone()] }),
        RuntimeCall::Utility(U::as_derivative { index: 0, call: b(call.clone()) }),
        RuntimeCall::Utility(U::as_protected_derivative { index: 0, call: b(call.clone()) }),
        RuntimeCall::Utility(U::as_safe_derivative { index: 0, call: b(call.clone()) }),
        RuntimeCall::Proxy(pallet_subtensor_proxy::Call::proxy { real: who(), force_proxy_type: None, call: b(call.clone()) }),
        RuntimeCall::Proxy(pallet_subtensor_proxy::Call::proxy_announced {
            delegate: who(),
            real: who(),
            force_proxy_type: None,
            call: b(call.clone()),
        }),
        RuntimeCall::Multisig(pallet_multisig::Call::as_multi_threshold_1 {
            other_signatories: vec![unfunded().account()],
            call: b(call.clone()),
        }),
        RuntimeCall::Multisig(pallet_multisig::Call::as_multi {
            threshold: 2,
            other_signatories: vec![unfunded().account()],
            maybe_timepoint: None,
            call: b(call.clone()),
            max_weight: frame_support::weights::Weight::zero(),
        }),
        RuntimeCall::Scheduler(pallet_scheduler::Call::schedule { when: 10, maybe_periodic: None, priority: 0, call: b(call.clone()) }),
        RuntimeCall::Scheduler(pallet_scheduler::Call::schedule_named {
            id: [7u8; 32],
            when: 10,
            maybe_periodic: None,
            priority: 0,
            call: b(call.clone()),
        }),
        RuntimeCall::Scheduler(pallet_scheduler::Call::schedule_after { after: 10, maybe_periodic: None, priority: 0, call: b(call) }),
    ]
}

/// Every way sudo can carry `call`: sudo, sudo_unchecked_weight, sudo_as and nested sudo,
/// each around the call itself and around every wrapper of it, plus a depth-2 case.
fn sudo_routes(call: RuntimeCall) -> Vec<RuntimeCall> {
    use pallet_sudo::Call as Sudo;
    let b = |c: RuntimeCall| Box::new(c);
    let mut carried = vec![call.clone()];
    carried.extend(wrappers(call.clone()));
    // Depth 2: sudo > batch > proxy > call.
    carried.push(RuntimeCall::Utility(pallet_subtensor_utility::Call::batch {
        calls: vec![RuntimeCall::Proxy(pallet_subtensor_proxy::Call::proxy {
            real: sp_runtime::MultiAddress::Id(funded().account()),
            force_proxy_type: None,
            call: b(call),
        })],
    }));
    let mut out = Vec::new();
    for c in carried {
        out.push(RuntimeCall::Sudo(Sudo::sudo { call: b(c.clone()) }));
        out.push(RuntimeCall::Sudo(Sudo::sudo_unchecked_weight { call: b(c.clone()), weight: frame_support::weights::Weight::zero() }));
        out.push(RuntimeCall::Sudo(Sudo::sudo_as { who: sp_runtime::MultiAddress::Id(unfunded().account()), call: b(c.clone()) }));
        out.push(RuntimeCall::Sudo(Sudo::sudo { call: b(RuntimeCall::Sudo(Sudo::sudo { call: b(c) })) }));
    }
    out
}

// PROTECTED_REGRESSION: CN-1 sudo could upload or instantiate a contract, directly or inside a wrapper; changes require explicit human approval.
#[test]
fn cn1_sudo_cannot_upload_or_instantiate_contracts_by_any_route() {
    new_test_ext().execute_with(|| {
        assert_eq!(contract_entry_calls().len(), 5);
        for call in contract_entry_calls() {
            assert!(npos::not_part_of_silt(&call), "{call:?}");
            for route in sudo_routes(call) {
                assert!(!npos::NposCallFilter::contains(&route), "{route:?}");
                let err = route.clone().dispatch(RuntimeOrigin::signed(funded().account())).unwrap_err();
                assert_eq!(err.error, frame_system::Error::<Runtime>::CallFiltered.into(), "{route:?}");
            }
        }
    });
}

#[test]
fn cn1_ordinary_sudo_calls_stay_open() {
    new_test_ext().execute_with(|| {
        let remark = RuntimeCall::System(frame_system::Call::remark { remark: vec![] });
        let b = |c: RuntimeCall| Box::new(c);
        assert!(npos::NposCallFilter::contains(&RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: b(remark.clone()) })));
        assert!(npos::NposCallFilter::contains(&RuntimeCall::Sudo(pallet_sudo::Call::sudo {
            call: b(RuntimeCall::Utility(pallet_subtensor_utility::Call::batch { calls: vec![remark] })),
        })));
    });
}

// ---------------------------------------------------------------------------
// rc13 call table (Lee, Dec 14). M1, SH-1: sealed transactions are not part of Silt.
// ---------------------------------------------------------------------------

fn shield_root_setters() -> Vec<RuntimeCall> {
    use pallet_shield::Call;
    vec![
        RuntimeCall::MevShield(Call::store_encrypted { encrypted_call: vec![1].try_into().unwrap() }),
        RuntimeCall::MevShield(Call::set_max_pending_extrinsics_number { value: 1 }),
        RuntimeCall::MevShield(Call::set_on_initialize_weight { value: 1 }),
        RuntimeCall::MevShield(Call::set_stored_extrinsic_lifetime { value: 1 }),
        RuntimeCall::MevShield(Call::set_max_extrinsic_weight { value: 1 }),
    ]
}

/// A sealed transfer from `funded()` (nonce 1), as a wallet builds it.
fn carrier_call() -> RuntimeCall {
    let inner = funded().sign(
        RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
            dest: unfunded().account().into(),
            value: TaoBalance::new(1_000_000_000),
        }),
        extra(1),
    );
    let (_, tx) = shield(&inner.encode());
    let mut wire = tx.key_hash.to_vec();
    wire.extend_from_slice(&(tx.kem_ct.len() as u16).to_le_bytes());
    wire.extend_from_slice(&tx.kem_ct);
    wire.extend_from_slice(&tx.nonce);
    wire.extend_from_slice(&tx.aead_ct);
    RuntimeCall::MevShield(pallet_shield::Call::submit_encrypted { ciphertext: wire.try_into().unwrap() })
}

/// A well-formed carrier, signed with a valid short era (8 blocks), so nothing but SH-1 could
/// refuse it.
fn well_formed_carrier() -> node_subtensor_runtime::UncheckedExtrinsic {
    let mut e = extra(0);
    e.0.4 = check_mortality::CheckMortality::from(Era::mortal(8, 0));
    funded().sign(carrier_call(), e)
}

// PROTECTED_REGRESSION: SH-1 sealed transactions or MEV Shield Root setters reachable through sudo, or the stored queue signed; changes require explicit human approval.
#[test]
fn sh1_shield_calls_are_refused_by_every_sudo_route_and_the_queue_is_closed() {
    new_test_ext().execute_with(|| {
        let mut all = shield_root_setters();
        all.push(carrier_call());
        for call in all {
            for route in sudo_routes(call) {
                assert!(!npos::NposCallFilter::contains(&route), "{route:?}");
            }
        }
        for call in shield_root_setters() {
            assert!(!npos::NposCallFilter::contains(&call), "{call:?}");
            let err = call.clone().dispatch(RuntimeOrigin::signed(funded().account())).unwrap_err();
            assert_eq!(err.error, frame_system::Error::<Runtime>::CallFiltered.into(), "{call:?}");
        }
    });
}

#[test]
fn sh1_the_pool_refuses_a_carrier_bare_or_wrapped_and_charges_nothing() {
    new_test_ext().execute_with(|| {
        let before = pallet_balances::Pallet::<Runtime>::free_balance(funded().account());
        for source in [TransactionSource::External, TransactionSource::Local] {
            assert_eq!(
                Executive::validate_transaction(source, well_formed_carrier(), System::parent_hash()),
                Err(InvalidTransaction::Custom(213).into()),
                "{source:?}"
            );
        }
        let b = |c: RuntimeCall| Box::new(c);
        let wrapped = [
            RuntimeCall::Utility(pallet_subtensor_utility::Call::batch { calls: vec![carrier_call()] }),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::batch_all { calls: vec![carrier_call()] }),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::force_batch { calls: vec![carrier_call()] }),
            RuntimeCall::Utility(pallet_subtensor_utility::Call::as_derivative { index: 0, call: b(carrier_call()) }),
        ];
        for call in wrapped {
            assert_eq!(validate_signed(&funded(), call.clone()), Err(InvalidTransaction::Custom(213).into()), "{call:?}");
        }
        assert_eq!(pallet_balances::Pallet::<Runtime>::free_balance(funded().account()), before);
        // An ordinary transfer still goes in.
        let transfer = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
            dest: unfunded().account().into(),
            value: TaoBalance::new(1_000_000_000),
        });
        assert!(validate_signed(&funded(), transfer).is_ok());
    });
}

#[test]
fn sh1_in_a_block_the_carrier_is_inert_and_announce_next_key_stays() {
    new_test_ext().execute_with(|| {
        let announce = RuntimeCall::MevShield(pallet_shield::Call::announce_next_key { enc_key: None });
        assert!(npos::NposCallFilter::contains(&announce));
        assert!(!npos::contains_closed(&announce));
        // Not refused in a block (other nodes accept the block), but never unshielded.
        assert!(Executive::validate_transaction(TransactionSource::InBlock, well_formed_carrier(), System::parent_hash()).is_ok());
        assert!(node_subtensor_runtime::decode_shielded_tx(well_formed_carrier()).is_none());
    });
}

// ---------------------------------------------------------------------------
// rc13 call table: calls that are not part of Silt.
// ---------------------------------------------------------------------------

/// `call` is refused bare (a signed dispatch is filtered, and the pool refuses it), inside
/// every wrapper, and by every route in `routes` (sudo around the call and its wrappers).
fn assert_closed(call: RuntimeCall, routes: fn(RuntimeCall) -> Vec<RuntimeCall>) {
    assert!(!npos::NposCallFilter::contains(&call), "bare {call:?}");
    assert!(npos::contains_closed(&call), "{call:?}");
    let err = call.clone().dispatch(RuntimeOrigin::signed(funded().account())).unwrap_err();
    assert_eq!(err.error, frame_system::Error::<Runtime>::CallFiltered.into(), "{call:?}");
    assert!(validate_signed(&funded(), call.clone()).is_err(), "pool {call:?}");
    for w in wrappers(call.clone()) {
        assert!(npos::contains_closed(&w), "{w:?}");
    }
    for route in routes(call.clone()) {
        assert!(!npos::NposCallFilter::contains(&route), "{route:?}");
    }
    let sudo = RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(call.clone()) });
    let err = sudo.dispatch(RuntimeOrigin::signed(funded().account())).unwrap_err();
    assert_eq!(err.error, frame_system::Error::<Runtime>::CallFiltered.into(), "sudo {call:?}");
}

fn netuid1() -> subtensor_runtime_common::NetUid {
    subtensor_runtime_common::NetUid::from(1u16)
}

fn m2_child_key_setters() -> Vec<RuntimeCall> {
    use sp_runtime::PerU16;
    vec![
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::sudo_set_tx_childkey_take_rate_limit { tx_rate_limit: 1 }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::sudo_set_min_childkey_take { take: PerU16::from_parts(1) }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::sudo_set_max_childkey_take { take: PerU16::from_parts(1) }),
        RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_min_childkey_take_per_subnet {
            netuid: netuid1(),
            take: PerU16::from_parts(1),
        }),
        RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_ck_burn { burn: 1 }),
    ]
}

#[test]
fn m2_child_key_setters_are_not_part_of_silt() {
    new_test_ext().execute_with(|| {
        for call in m2_child_key_setters() {
            assert_closed(call, sudo_routes);
        }
    });
}

fn m3_lock_calls() -> Vec<RuntimeCall> {
    vec![
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::lock_stake {
            hotkey: unfunded().account(),
            netuid: netuid1(),
            amount: subtensor_runtime_common::AlphaBalance::new(1),
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::move_lock {
            destination_hotkey: unfunded().account(),
            netuid: netuid1(),
        }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_perpetual_lock { netuid: netuid1(), enabled: true }),
        RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_owner_cut_auto_lock_enabled {
            netuid: netuid1(),
            enabled: true,
        }),
    ]
}

#[test]
fn m3_stake_locks_are_not_part_of_silt() {
    new_test_ext().execute_with(|| {
        for call in m3_lock_calls() {
            assert_closed(call, sudo_routes);
        }
        let keep = RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_reject_locked_alpha { enabled: true });
        assert!(npos::NposCallFilter::contains(&keep));
        assert!(!npos::contains_closed(&keep));
    });
}

fn m4_voting_power_calls() -> Vec<RuntimeCall> {
    vec![
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::enable_voting_power_tracking { netuid: netuid1() }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::disable_voting_power_tracking { netuid: netuid1() }),
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::sudo_set_voting_power_ema_alpha { netuid: netuid1(), alpha: 1 }),
    ]
}

#[test]
fn m4_voting_power_tracking_is_not_part_of_silt() {
    new_test_ext().execute_with(|| {
        for call in m4_voting_power_calls() {
            assert_closed(call, sudo_routes);
        }
    });
}

/// The `_safe` multisig wrappers (C3-L12).
fn safe_wrappers(call: RuntimeCall) -> Vec<RuntimeCall> {
    let b = |c: RuntimeCall| Box::new(c);
    vec![
        RuntimeCall::Multisig(pallet_multisig::Call::as_multi_threshold_1_safe {
            other_signatories: vec![unfunded().account()],
            call: b(call.clone()),
        }),
        RuntimeCall::Multisig(pallet_multisig::Call::as_multi_safe {
            threshold: 2,
            other_signatories: vec![unfunded().account()],
            maybe_timepoint: None,
            call: b(call),
            max_weight: frame_support::weights::Weight::zero(),
        }),
    ]
}

/// Every sudo route: [`sudo_routes`], plus sudo around each `_safe` multisig wrapper.
fn every_sudo_route(call: RuntimeCall) -> Vec<RuntimeCall> {
    let mut out = sudo_routes(call.clone());
    for w in safe_wrappers(call) {
        out.push(RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(w) }));
    }
    out
}

// PROTECTED_REGRESSION: C3-L12 a closed call carried past the filter inside a _safe multisig wrapper; changes require explicit human approval.
#[test]
fn c3l12_the_safe_multisig_wrappers_are_opened() {
    new_test_ext().execute_with(|| {
        let mut closed = vec![
            RuntimeCall::System(frame_system::Call::set_storage { items: vec![] }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::batch_set_weights {
                netuids: vec![],
                weights: vec![],
                version_keys: vec![],
            }),
        ];
        closed.extend(contract_entry_calls());
        closed.extend(shield_root_setters());
        closed.extend(m2_child_key_setters());
        closed.extend(m3_lock_calls());
        closed.extend(m4_voting_power_calls());
        for call in closed {
            for w in safe_wrappers(call.clone()) {
                assert!(npos::contains_closed(&w), "{w:?}");
                assert!(validate_signed(&funded(), w.clone()).is_err(), "pool {w:?}");
                let sudo = RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(w) });
                assert!(!npos::NposCallFilter::contains(&sudo), "{sudo:?}");
            }
        }
        for w in safe_wrappers(carrier_call()) {
            assert_eq!(validate_signed(&funded(), w.clone()), Err(InvalidTransaction::Custom(213).into()), "{w:?}");
        }
        // An ordinary call inside them stays open.
        let remark = RuntimeCall::System(frame_system::Call::remark { remark: vec![] });
        for w in safe_wrappers(remark) {
            assert!(!npos::contains_closed(&w), "{w:?}");
        }
    });
}

fn other_contract_calls() -> Vec<RuntimeCall> {
    use pallet_contracts::Call;
    let dest = || sp_runtime::MultiAddress::Id(unfunded().account());
    vec![
        RuntimeCall::Contracts(Call::call {
            dest: dest(),
            value: TaoBalance::new(0),
            gas_limit: frame_support::weights::Weight::from_parts(1_000_000_000, 100_000),
            storage_deposit_limit: None,
            data: vec![],
        }),
        RuntimeCall::Contracts(Call::call_old_weight {
            dest: dest(),
            value: TaoBalance::new(0),
            gas_limit: 1_000_000_000,
            storage_deposit_limit: None,
            data: vec![],
        }),
        RuntimeCall::Contracts(Call::set_code { dest: dest(), code_hash: [1u8; 32].into() }),
        RuntimeCall::Contracts(Call::remove_code { code_hash: [1u8; 32].into() }),
        RuntimeCall::Contracts(Call::migrate { weight_limit: frame_support::weights::Weight::from_parts(1_000_000, 0) }),
    ]
}

// PROTECTED_REGRESSION: R1 a contract call reachable through sudo or the pool; changes require explicit human approval.
#[test]
fn r1_every_other_contract_call_is_refused_by_every_sudo_route_and_the_pool() {
    new_test_ext().execute_with(|| {
        for call in other_contract_calls() {
            assert!(npos::not_part_of_silt(&call), "{call:?}");
            assert!(npos::contains_closed(&call), "{call:?}");
            assert!(validate_signed(&funded(), call.clone()).is_err(), "pool {call:?}");
            for route in every_sudo_route(call) {
                assert!(!npos::NposCallFilter::contains(&route), "{route:?}");
            }
        }
    });
}

#[test]
fn r3_r6_dead_stubs_and_the_unread_emission_switch_are_not_part_of_silt() {
    new_test_ext().execute_with(|| {
        let calls = [
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_tempo { netuid: netuid1(), tempo: 1 }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_activity_cutoff_factor { netuid: netuid1(), factor_milli: 1 }),
            RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_subnet_emission_enabled { netuid: netuid1(), enabled: false }),
        ];
        for call in calls {
            assert_closed(call, every_sudo_route);
        }
        let tempo = RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_tempo { netuid: netuid1(), tempo: 1_440 });
        assert!(npos::NposCallFilter::contains(&tempo));
        assert!(!npos::contains_closed(&tempo));
    });
}

#[test]
fn r4_preimages_and_scheduling_are_not_part_of_silt() {
    new_test_ext().execute_with(|| {
        use pallet_preimage::Call as P;
        use pallet_scheduler::Call as S;
        let remark = || Box::new(RuntimeCall::System(frame_system::Call::remark { remark: vec![1] }));
        let calls = [
            RuntimeCall::Preimage(P::note_preimage { bytes: vec![1] }),
            RuntimeCall::Preimage(P::unnote_preimage { hash: [1u8; 32].into() }),
            RuntimeCall::Preimage(P::request_preimage { hash: [1u8; 32].into() }),
            RuntimeCall::Preimage(P::unrequest_preimage { hash: [1u8; 32].into() }),
            RuntimeCall::Preimage(P::ensure_updated { hashes: vec![[1u8; 32].into()] }),
            RuntimeCall::Scheduler(S::schedule { when: 10, maybe_periodic: None, priority: 0, call: remark() }),
            RuntimeCall::Scheduler(S::schedule_named { id: [1u8; 32], when: 10, maybe_periodic: None, priority: 0, call: remark() }),
            RuntimeCall::Scheduler(S::schedule_after { after: 10, maybe_periodic: None, priority: 0, call: remark() }),
            RuntimeCall::Scheduler(S::schedule_named_after { id: [1u8; 32], after: 10, maybe_periodic: None, priority: 0, call: remark() }),
        ];
        for call in calls {
            assert_closed(call, every_sudo_route);
        }
        let cancel = RuntimeCall::Scheduler(S::cancel { when: 10, index: 0 });
        assert!(npos::NposCallFilter::contains(&cancel));
        assert!(!npos::contains_closed(&cancel));
    });
}

#[test]
fn r5_root_trust_holes_are_not_part_of_silt() {
    new_test_ext().execute_with(|| {
        use pallet_balances::Call as B;
        let who = || sp_runtime::MultiAddress::Id(unfunded().account());
        let calls = [
            RuntimeCall::Balances(B::force_transfer { source: who(), dest: who(), value: TaoBalance::new(1) }),
            RuntimeCall::Balances(B::force_set_balance { who: who(), new_free: TaoBalance::new(1) }),
            RuntimeCall::Balances(B::force_adjust_total_issuance {
                direction: pallet_balances::AdjustmentDirection::Increase,
                delta: TaoBalance::new(1),
            }),
        ];
        for call in calls {
            assert_closed(call, every_sudo_route);
        }
    });
}

// PROTECTED_REGRESSION: R5 sudo_as lets the sudo key act as any account; changes require explicit human approval.
#[test]
fn r5_sudo_as_is_refused_by_every_route() {
    new_test_ext().execute_with(|| {
        let remark = RuntimeCall::System(frame_system::Call::remark { remark: vec![] });
        let sudo_as = RuntimeCall::Sudo(pallet_sudo::Call::sudo_as {
            who: sp_runtime::MultiAddress::Id(unfunded().account()),
            call: Box::new(remark.clone()),
        });
        // The filter fix: the sudo call itself is checked, not only what it carries.
        assert!(!npos::NposCallFilter::contains(&sudo_as));
        let err = sudo_as.clone().dispatch(RuntimeOrigin::signed(funded().account())).unwrap_err();
        assert_eq!(err.error, frame_system::Error::<Runtime>::CallFiltered.into());
        assert!(validate_signed(&funded(), sudo_as.clone()).is_err());
        let mut carried = wrappers(sudo_as.clone());
        carried.extend(safe_wrappers(sudo_as.clone()));
        for w in carried {
            assert!(npos::contains_closed(&w), "{w:?}");
        }
        for route in every_sudo_route(sudo_as) {
            assert!(!npos::NposCallFilter::contains(&route), "{route:?}");
        }
        // Sudo itself stays until day 90.
        let b = |c: RuntimeCall| Box::new(c);
        assert!(npos::NposCallFilter::contains(&RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: b(remark.clone()) })));
    });
}

#[test]
fn root_instant_coldkey_swap_is_not_part_of_silt_and_the_announced_swap_stays() {
    new_test_ext().execute_with(|| {
        assert_closed(
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::swap_coldkey {
                old_coldkey: funded().account(),
                new_coldkey: unfunded().account(),
                swap_cost: TaoBalance::new(0),
            }),
            every_sudo_route,
        );
        let announced = [
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::announce_coldkey_swap { new_coldkey_hash: Default::default() }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::swap_coldkey_announced { new_coldkey: unfunded().account() }),
        ];
        for call in announced {
            assert!(npos::NposCallFilter::contains(&call), "{call:?}");
            assert!(!npos::contains_closed(&call), "{call:?}");
        }
    });
}

// PROTECTED_REGRESSION: C2-8 a subnet owner names a miner's hotkey as the owner hotkey and burns its reward; changes require explicit human approval.
#[test]
fn c28_the_owner_hotkey_must_belong_to_the_subnet_owner() {
    new_test_ext().execute_with(|| {
        let owner = funded().account();
        let own_hotkey = PqKey::new(40).account();
        let miner_coldkey = PqKey::new(41).account();
        let miner_hotkey = PqKey::new(42).account();
        let netuid = netuid1();
        pallet_subtensor::Pallet::<Runtime>::init_new_network(netuid, 360);
        pallet_subtensor::SubnetOwner::<Runtime>::insert(netuid, owner.clone());
        pallet_subtensor::Owner::<Runtime>::insert(&own_hotkey, owner.clone());
        pallet_subtensor::Owner::<Runtime>::insert(&miner_hotkey, miner_coldkey);
        let set = |hotkey: &subtensor_runtime_common::AccountId| {
            RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_sn_owner_hotkey { netuid, hotkey: hotkey.clone() })
        };
        // The call is back in Silt: it passes the filter, bare and in the pool.
        assert!(npos::NposCallFilter::contains(&set(&own_hotkey)));
        assert!(!npos::contains_closed(&set(&own_hotkey)));
        assert!(validate_signed(&funded(), set(&own_hotkey)).is_ok());
        // A miner's hotkey is refused at dispatch, and nothing changes.
        let err = set(&miner_hotkey).dispatch(RuntimeOrigin::signed(owner.clone())).unwrap_err();
        assert_eq!(err.error, pallet_subtensor::Error::<Runtime>::NonAssociatedColdKey.into());
        assert_ne!(pallet_subtensor::SubnetOwnerHotkey::<Runtime>::get(netuid), miner_hotkey);
        // The owner's own hotkey goes through.
        assert!(set(&own_hotkey).dispatch(RuntimeOrigin::signed(owner)).is_ok());
        assert_eq!(pallet_subtensor::SubnetOwnerHotkey::<Runtime>::get(netuid), own_hotkey);
    });
}

#[test]
fn r5_sudo_unchecked_weight_is_not_part_of_silt() {
    new_test_ext().execute_with(|| {
        let remark = || Box::new(RuntimeCall::System(frame_system::Call::remark { remark: vec![] }));
        assert_closed(
            RuntimeCall::Sudo(pallet_sudo::Call::sudo_unchecked_weight {
                call: remark(),
                weight: frame_support::weights::Weight::zero(),
            }),
            every_sudo_route,
        );
        // A plain sudo (the upgrade path) stays until day 90.
        let sudo = RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: remark() });
        assert!(npos::NposCallFilter::contains(&sudo));
        assert!(validate_signed(&funded(), sudo).is_ok());
    });
}
