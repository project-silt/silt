//! Silt accepts only post-quantum signers (silt/NPOS.md 6.6). Plain sr25519, ed25519 and ecdsa
//! signers and the classical hashed profiles are refused with `InvalidTransaction::Custom(28)`
//! before any signature is checked; the ML-DSA-65, Falcon and v1 legacy profiles keep working
//! (their own tests in this folder run with classical signers refused, the default).
use super::*;
use sp_core::{ecdsa, ed25519};
use sp_runtime::traits::IdentifyAccount;
use sp_runtime::transaction_validity::TransactionValidityError;
use subtensor_hashed::mldsa;

const REFUSED: TransactionValidityError =
    TransactionValidityError::Invalid(InvalidTransaction::Custom(28));

fn transfer(to: &AccountId) -> RuntimeCall {
    RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
        dest: to.clone().into(),
        value: TaoBalance::new(1_000_000_000),
    })
}

fn fund(who: &AccountId) {
    let _ = Balances::make_free_balance_be(who, TaoBalance::new(1_000_000_000_000));
}

fn check(xt: UncheckedExtrinsic) -> Result<(), TransactionValidityError> {
    xt.check(&frame_system::ChainContext::<Runtime>::default()).map(|_| ())
}

/// An ordinary `MultiAddress::Id` transaction, correctly signed by the classical key.
fn classical(who: AccountId, sign: impl Fn(&[u8]) -> Signature) -> UncheckedExtrinsic {
    let call = transfer(&AccountId::new([7; 32]));
    let extra = extra(System::account_nonce(&who));
    let signature = SignedPayload::new(call.clone(), extra.clone())
        .unwrap()
        .using_encoded(|m| sign(m));
    UncheckedExtrinsic::new_signed(call, Address::Id(who), signature, extra)
}

fn carrier() -> Signature {
    Signature::Ed25519(ed25519::Signature::from_raw(mldsa::CARRIER_SIGNATURE))
}

#[test]
fn the_rule_is_a_constant_in_metadata() {
    assert!(!hashed_extrinsic::CLASSICAL_SIGNERS_ALLOWED);
    assert!(!pallet_hashed_accounts::Pallet::<Runtime>::classical_signers_allowed());
    let error: TransactionValidityError =
        subtensor_runtime_common::CustomTransactionError::ClassicalSignerRefused.into();
    assert_eq!(error, REFUSED);
}

#[test]
fn funded_sr25519_ed25519_and_ecdsa_transfers_are_refused() {
    ext().execute_with(|| {
        let sr = sr25519::Pair::from_seed(&[1; 32]);
        let ed = ed25519::Pair::from_seed(&[2; 32]);
        let ec = ecdsa::Pair::from_seed(&[3; 32]);
        let sr_who = AccountId::from(sr.public());
        let ed_who = AccountId::from(ed.public());
        let ec_who: AccountId = sp_runtime::MultiSigner::from(ec.public()).into_account();
        for who in [&sr_who, &ed_who, &ec_who] {
            fund(who);
        }
        let xts = [
            classical(sr_who, |m| Signature::Sr25519(sr.sign(m))),
            classical(ed_who, |m| Signature::Ed25519(ed.sign(m))),
            classical(ec_who, |m| Signature::Ecdsa(ec.sign(m))),
        ];
        for xt in xts {
            assert_eq!(check(xt.clone()), Err(REFUSED));
            assert_eq!(
                Executive::validate_transaction(
                    TransactionSource::External,
                    xt.clone(),
                    System::parent_hash()
                ),
                Err(REFUSED)
            );
            assert_eq!(Executive::apply_extrinsic(xt), Err(REFUSED));
        }
    });
}

/// W6's case: an ordinary account id with the post-quantum carrier marker in the signature
/// slot. The carrier path is reachable only through `MultiAddress::Raw` with a valid proof.
#[test]
fn the_carrier_marker_never_works_with_an_ordinary_account_id() {
    ext().execute_with(|| {
        let alice = AccountId::from(sr25519::Pair::from_seed(&[1; 32]).public());
        fund(&alice);
        assert_eq!(check(classical(alice, |_| carrier())), Err(REFUSED));
        // Nor with the id of a real post-quantum (here v1 legacy ML-DSA-65) account, without
        // its proof.
        let seed = [42; 32];
        let public_key = mldsa::public_key_from_seed(&seed).unwrap();
        let pq_account = AccountId::new(mldsa::legacy_account_id(&public_key));
        fund(&pq_account);
        assert_eq!(check(classical(pq_account, |_| carrier())), Err(REFUSED));
    });
}

/// A classical hashed (sr25519) address in the `Raw` slot is refused even with a correct
/// classical signature, and so is the carrier with it.
#[test]
fn classical_hashed_addresses_are_refused_in_the_raw_slot() {
    ext().execute_with(|| {
        setup();
        let xt = signed(call(), 0, &pair(10));
        assert_eq!(check(xt), Err(REFUSED));
        let address = subtensor_hashed::SignerAddress {
            version: 1,
            account: *account().as_ref(),
            scheme: Scheme::Sr25519,
            generation: 0,
            next_commitment: subtensor_hashed::key_commitment(Scheme::Sr25519, &pair(11).public().0),
            public_key: pair(10).public().0,
        };
        let with_carrier =
            UncheckedExtrinsic::new_signed(call(), Address::Raw(address.encode()), carrier(), extra(0));
        assert_eq!(check(with_carrier), Err(REFUSED));
        // Registering a classical hashed account is refused too (its deposit would be stuck).
        let descriptor = pallet_hashed_accounts::RegistrationDescriptor::Classical(descriptor());
        let register = RuntimeCall::HashedAccounts(pallet_hashed_accounts::Call::register {
            descriptor,
        });
        assert!(!<Runtime as frame_system::Config>::BaseCallFilter::contains(&register));
    });
}

/// Raw bytes that are not a post-quantum signer are a bad proof, not a classical signer.
#[test]
fn garbage_raw_addresses_are_a_bad_proof() {
    ext().execute_with(|| {
        let xt = UncheckedExtrinsic::new_signed(
            transfer(&AccountId::new([7; 32])),
            Address::Raw(vec![9; 40]),
            carrier(),
            extra(0),
        );
        assert_eq!(
            check(xt),
            Err(TransactionValidityError::Invalid(InvalidTransaction::BadProof))
        );
    });
}

/// Unsigned and inherent extrinsics are unaffected.
#[test]
fn unsigned_extrinsics_still_check() {
    ext().execute_with(|| {
        let xt = UncheckedExtrinsic::new_bare(RuntimeCall::Timestamp(
            pallet_timestamp::Call::set { now: 1 },
        ));
        assert!(check(xt).is_ok());
    });
}

/// Genesis writes `AdminUtils::HashedAccountsEnabled = true` as a real key: clients that read
/// raw storage treat an absent key as off (Dec 10, found by the wallet in W3's rc4 rehearsal).
#[test]
fn genesis_writes_hashed_accounts_enabled_explicitly() {
    use frame_support::storage::generator::StorageValue as _;
    use sp_runtime::BuildStorage;
    let storage = RuntimeGenesisConfig::default().build_storage().expect("genesis builds");
    let key = pallet_admin_utils::HashedAccountsEnabled::<Runtime>::storage_value_final_key();
    assert_eq!(storage.top.get(key.as_slice()), Some(&vec![1u8]));
}

/// Wallets sign with CheckMetadataHash mode 1 (RFC-78, symbol "SILT", 9 decimals). A runtime
/// built without the metadata hash refuses those transactions, so a release build must embed it
/// (`metadata-hash` is a default feature; the wasm builder sets `RUNTIME_METADATA_HASH`).
#[test]
fn the_runtime_embeds_its_metadata_hash() {
    if std::env::var("SKIP_WASM_BUILD").is_ok() {
        return; // no wasm built, so no hash: nothing to check
    }
    assert!(cfg!(feature = "metadata-hash"), "build the runtime with the metadata-hash feature");
    let hash = option_env!("RUNTIME_METADATA_HASH").expect("metadata hash compiled in");
    assert_eq!(hash.len(), 66, "0x + 32 bytes: {hash}");
}
