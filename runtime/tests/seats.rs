//! Silt phase 3 (C6): the runtime wiring of `pallet-silt-seats`.
//!
//! - The genesis preset builds one Active seat (Alice, dev key `//One`) and committee set 0.
//! - A block with a Silt pre-digest from the slot leader initialises, sets the slot and
//!   the author; a pre-digest from anyone else fails the block.
//! - Each block's SILT subsidy and every transaction fee go to the seat reward pot, and
//!   the pot account's balance matches what was routed.
//! - The MEV shield and pallet-subtensor see the seat as the block author.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects
)]

use codec::Encode;
use frame_support::genesis_builder_helper::build_state;
use frame_support::traits::fungible::{Inspect, InspectHold};
use node_subtensor_runtime::{
    Address, Balances, Executive, Header, Runtime, RuntimeCall, RuntimeEvent,
    RuntimeGenesisConfig, RuntimeHoldReason, RuntimeOrigin, Seats, SignedPayload, System,
    TxExtension, UncheckedExtrinsic, check_mortality, check_nonce, check_nonzero_sender,
    sudo_wrapper, transaction_payment_wrapper,
};
use pallet_shield::FindAuthors;
use pallet_silt_seats::{
    CurrentAuthor, CurrentSetId, CurrentSlot, EligibleCount, EmergencyKey, EpochPot, GenesisSlot,
    SeatKeys, SeatStatus, TotalRouted,
};
use sp_core::{H256, Pair, sr25519};
use sp_runtime::generic::Era;
use sp_runtime::traits::{Dispatchable, Header as _};
use sp_silt_consensus::{SiltPreDigest, Signer, dev_seed};
use subtensor_runtime_common::{
    AccountId, AuthorshipInfo, Signature, TaoBalance, Token, time::SLOT_DURATION,
};

/// An arbitrary first slot (a wall-clock slot in production).
const S0: u64 = 600_000_000;

fn alice_pair() -> sr25519::Pair {
    sr25519::Pair::from_string("//Alice", None).unwrap()
}

fn alice() -> AccountId {
    AccountId::from(alice_pair().public())
}

/// Test externalities built from the runtime's genesis preset.
fn preset_ext() -> sp_io::TestExternalities {
    let mut ext = sp_io::TestExternalities::new_empty();
    // The preset is a patch over the default config (as the node applies it).
    let mut full = serde_json::to_value(RuntimeGenesisConfig::default()).unwrap();
    let patch: serde_json::Value =
        serde_json::from_slice(&node_subtensor_runtime::generate_genesis_json()).unwrap();
    merge(&mut full, patch);
    ext.execute_with(|| {
        build_state::<RuntimeGenesisConfig>(serde_json::to_vec(&full).unwrap())
            .expect("the genesis preset builds");
    });
    ext
}

/// JSON merge patch (objects merge key by key; anything else replaces).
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

fn pre_digest(slot: u64, seat: u32) -> sp_runtime::Digest {
    sp_runtime::Digest {
        logs: vec![SiltPreDigest { slot, seat, key_gen: 0 }.to_digest_item()],
    }
}

/// Initialise block `number` through `Executive` with a Silt pre-digest.
fn init_block(number: u32, slot: u64, seat: u32) {
    let parent = if number == 1 { H256::repeat_byte(0x11) } else { System::parent_hash() };
    let header = Header::new(
        number,
        Default::default(),
        Default::default(),
        parent,
        pre_digest(slot, seat),
    );
    Executive::initialize_block(&header);
}

fn pot_balance() -> u64 {
    Balances::balance(&Seats::pot_account()).to_u64()
}

fn ed() -> u64 {
    Balances::minimum_balance().to_u64()
}

fn pot_total() -> u64 {
    EpochPot::<Runtime>::iter_values().map(|b| b.to_u64()).sum()
}

#[test]
fn preset_genesis_has_one_active_seat_and_committee_set_zero() {
    preset_ext().execute_with(|| {
        assert_eq!(EligibleCount::<Runtime>::get(), 1);
        let seat = pallet_silt_seats::Seats::<Runtime>::get(0).expect("seat 0");
        assert_eq!(seat.owner, alice());
        assert!(matches!(seat.status, SeatStatus::Active { position: 0 }));
        assert_eq!(seat.key_gen, 0);
        // The seat key is the dev key `//One`; the emergency key is `//Emergency`.
        let one = Signer::from_seed(dev_seed("//One")).public();
        assert_eq!(SeatKeys::<Runtime>::get(0, 0), Some(one));
        let emergency = Signer::from_seed(dev_seed("//Emergency")).public();
        assert_eq!(EmergencyKey::<Runtime>::get(), Some(emergency));
        // Committee set 0 is the one seat.
        assert_eq!(CurrentSetId::<Runtime>::get(), 0);
        let committee = Seats::committee(0).expect("set 0");
        assert_eq!(committee.len(), 1);
        assert_eq!((committee[0].0, committee[0].1), (0, 0));
        // Mainnet parameters from the preset.
        let p = Seats::params();
        assert_eq!(
            (p.epoch_length, p.check_in_window, p.probation_windows, p.committee_size),
            (1_200, 300, 4, 150)
        );
        assert_eq!(
            (p.cert_note_interval, p.round_period_ms, p.emergency_stall_slots, p.recent_producer_window),
            (400, 30_000, 28_800, 2_400)
        );
        // Silt v2: seats come from staking, so no seat bond is held (Alice's stake is held
        // by staking instead); the pot holds the existential deposit.
        let held = Balances::balance_on_hold(
            &RuntimeHoldReason::Seats(pallet_silt_seats::HoldReason::SeatBond),
            &alice(),
        );
        assert_eq!(held.to_u64(), 0);
        assert_eq!(pot_balance(), ed());
        // The finality config the node reads.
        let fc = Seats::finality_config();
        assert_eq!((fc.round_period_ms, fc.cert_note_interval, fc.committee_size), (30_000, 400, 150));
    });
}

#[test]
fn block_with_leader_pre_digest_sets_slot_and_author() {
    preset_ext().execute_with(|| {
        assert_eq!(Seats::slot_leader(S0).map(|l| (l.0, l.1)), Some((0, 0)));
        init_block(1, S0, 0);
        assert_eq!(GenesisSlot::<Runtime>::get(), Some(S0));
        assert_eq!(CurrentSlot::<Runtime>::get(), S0);
        assert_eq!(CurrentAuthor::<Runtime>::get(), Some(0));
        // The author is the seat's owner, for pallet-subtensor and the MEV shield.
        assert_eq!(<Runtime as AuthorshipInfo<AccountId>>::author(), Some(alice()));
        assert_eq!(node_subtensor_runtime::FindSeatAuthors::find_current_author(), Some(0));
        assert_eq!(node_subtensor_runtime::FindSeatAuthors::find_next_next_author(), Some(0));
        // The timestamp must fall in the pre-digest's slot (Aura's rule).
        assert!(
            RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: S0 * SLOT_DURATION })
                .dispatch(RuntimeOrigin::none())
                .is_ok()
        );
        Executive::finalize_block();

        // The next block may skip slots; the slot only moves forward.
        init_block(2, S0 + 3, 0);
        assert_eq!(CurrentSlot::<Runtime>::get(), S0 + 3);
        assert_eq!(GenesisSlot::<Runtime>::get(), Some(S0));
    });
}

#[test]
#[should_panic(expected = "block author is not the slot leader")]
fn block_from_a_non_leader_fails() {
    preset_ext().execute_with(|| {
        init_block(1, S0, 7);
    });
}

#[test]
#[should_panic(expected = "timestamp slot must match the pre-digest slot")]
fn timestamp_outside_the_slot_fails() {
    preset_ext().execute_with(|| {
        init_block(1, S0, 0);
        let _ = RuntimeCall::Timestamp(pallet_timestamp::Call::set {
            now: (S0 + 1) * SLOT_DURATION,
        })
        .dispatch(RuntimeOrigin::none());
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

/// A fixed ML-DSA-65 payer: Silt accepts only post-quantum signers (silt/NPOS.md 6.6).
fn payer_key() -> ([u8; 32], subtensor_hashed::mldsa::PublicKeyBytes, subtensor_hashed::mldsa::Descriptor) {
    use subtensor_hashed::mldsa;
    for attempt in 0u32..256 {
        let mut seed = [77; 32];
        seed[..4].copy_from_slice(&attempt.to_le_bytes());
        let public_key = mldsa::public_key_from_seed(&seed).expect("public key");
        let descriptor = mldsa::Descriptor {
            version: mldsa::VERSION,
            algorithm: mldsa::FIXED_ALGORITHM,
            initial_commitment: mldsa::commitment(&public_key),
        };
        if mldsa::rejects_legacy_public_keys(&mldsa::account_id(&descriptor)) {
            return (seed, public_key, descriptor);
        }
    }
    panic!("no fixed ML-DSA-65 key")
}

fn payer() -> AccountId {
    AccountId::new(subtensor_hashed::mldsa::account_id(&payer_key().2))
}

fn signed_by_payer(call: RuntimeCall) -> UncheckedExtrinsic {
    use sp_runtime::traits::TransactionExtension;
    use subtensor_hashed::mldsa;
    let (seed, public_key, descriptor) = payer_key();
    let extra = extra(System::account_nonce(payer()));
    let header = mldsa::Header {
        account: mldsa::account_id(&descriptor),
        version: mldsa::VERSION,
        algorithm: mldsa::FIXED_ALGORITHM,
        generation: 0,
        public_key,
        next_commitment: descriptor.initial_commitment,
    };
    let payload = (&call, &extra, extra.implicit().expect("implicit")).encode();
    let address = header.sign(&seed, &payload, &[0; 32]).expect("ML-DSA proof");
    UncheckedExtrinsic::new_signed(
        call,
        Address::Raw(address.encode()),
        Signature::Ed25519(sp_core::ed25519::Signature::from_raw(mldsa::CARRIER_SIGNATURE)),
        extra,
    )
}

#[test]
fn subsidy_and_fees_go_to_the_seat_pot() {
    preset_ext().execute_with(|| {
        let minted_before = pallet_subtensor::SiltMinted::<Runtime>::get();
        init_block(1, S0, 0);
        // This block's SILT subsidy went to the pot of the current epoch, not to anyone.
        let subsidy = pallet_subtensor::SiltMinted::<Runtime>::get() - minted_before;
        assert!(subsidy > 0, "block 1 mints a subsidy");
        // Silt v2: staking pays from the pot; seats no longer splits it per epoch.
        assert_eq!(pot_total(), 0);
        assert_eq!(TotalRouted::<Runtime>::get().to_u64(), subsidy);
        assert_eq!(pot_balance(), ed() + subsidy);

        // A signed transaction's fee joins the same pot.
        let _ = <Balances as frame_support::traits::Currency<AccountId>>::make_free_balance_be(
            &payer(),
            TaoBalance::new(1_000_000_000_000),
        );
        let alice_before = Balances::balance(&payer()).to_u64();
        System::reset_events();
        let outcome = Executive::apply_extrinsic(signed_by_payer(RuntimeCall::System(
            frame_system::Call::remark { remark: vec![1; 32] },
        )))
        .expect("valid");
        assert!(outcome.is_ok());
        let fee = System::events()
            .into_iter()
            .find_map(|r| match r.event {
                RuntimeEvent::TransactionPayment(
                    pallet_transaction_payment::Event::TransactionFeePaid { who, actual_fee, .. },
                ) if who == payer() => Some(actual_fee.to_u64()),
                _ => None,
            })
            .expect("fee paid");
        assert!(fee > 0);
        assert_eq!(Balances::balance(&payer()).to_u64(), alice_before - fee);
        assert_eq!(TotalRouted::<Runtime>::get().to_u64(), subsidy + fee);
        assert_eq!(pot_balance(), ed() + subsidy + fee);
    });
}
