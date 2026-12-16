//! rc14: every inherent is Mandatory, so a full block (a session change registers the whole
//! block weight as Mandatory) still carries all of them, the shield key included; and a
//! finality certificate is bounded by the largest committee the runtime draws.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use codec::Encode;
use frame_support::dispatch::{DispatchClass, GetDispatchInfo};
use frame_support::traits::Get;
use node_subtensor_runtime::{
    BuildStorage, Executive, Header, Runtime, RuntimeCall, RuntimeGenesisConfig,
    RuntimeOrigin, System, UncheckedExtrinsic, VERSION, transaction_payment_wrapper,
};
use frame_support::inherent::ProvideInherent;
use sp_runtime::traits::{Dispatchable, ExtrinsicCall, Header as _};

/// What block building creates from `data`: every inherent-providing pallet (timestamp,
/// seats, shield) in turn, as construct_runtime's `create_extrinsics` does.
fn create_inherents(data: &sp_inherents::InherentData) -> Vec<UncheckedExtrinsic> {
    let mut out = Vec::new();
    // (Timestamp's create_inherent panics without its data; block building always has it.)
    if data.get_data::<u64>(b"timstap0").ok().flatten().is_some() {
        if let Some(c) = <pallet_timestamp::Pallet<Runtime> as ProvideInherent>::create_inherent(data) {
            out.push(UncheckedExtrinsic::new_bare(RuntimeCall::Timestamp(c)));
        }
    }
    if let Some(c) = <pallet_silt_seats::Pallet<Runtime> as ProvideInherent>::create_inherent(data) {
        out.push(UncheckedExtrinsic::new_bare(RuntimeCall::Seats(c)));
    }
    if let Some(c) = <pallet_shield::Pallet<Runtime> as ProvideInherent>::create_inherent(data) {
        out.push(UncheckedExtrinsic::new_bare(RuntimeCall::MevShield(c)));
    }
    out
}

fn ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities =
        RuntimeGenesisConfig::default().build_storage().unwrap().into();
    ext.execute_with(|| {
        frame_system::LastRuntimeUpgrade::<Runtime>::put(frame_system::LastRuntimeUpgradeInfo::from(VERSION));
        System::set_block_number(1);
    });
    ext
}

fn shield_key(byte: u8) -> stp_shield::ShieldEncKey {
    frame_support::BoundedVec::truncate_from(vec![byte; stp_shield::MLKEM768_ENC_KEY_LEN])
}

fn cert(signers: u32) -> sp_silt_consensus::FinalityCertificate {
    sp_silt_consensus::FinalityCertificate {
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
    }
}

fn header(n: u32) -> Header {
    Header::new(n, Default::default(), Default::default(), System::parent_hash(), Default::default())
}

#[test]
fn rc14_every_inherent_the_runtime_creates_is_mandatory() {
    ext().execute_with(|| {
        Executive::initialize_block(&header(2));
        pallet_silt_seats::CurrentAuthor::<Runtime>::put(0);
        let mut data = sp_inherents::InherentData::new();
        data.put_data(*b"timstap0", &6_000u64).unwrap();
        data.put_data(stp_shield::INHERENT_IDENTIFIER, &Some(shield_key(7))).unwrap();
        let xts = create_inherents(&data);
        assert_eq!(xts.len(), 2, "timestamp and shield key");
        // A certificate is created only when it checks; its call is built here.
        let all = xts.into_iter().chain([UncheckedExtrinsic::new_bare(RuntimeCall::Seats(
            pallet_silt_seats::Call::note_finality { cert: cert(1) },
        ))]);
        for xt in all {
            assert_eq!(xt.get_dispatch_info().class, DispatchClass::Mandatory, "{:?}", xt.call());
        }
    });
}

/// A session-change block: `pallet_session` registers the whole block weight as Mandatory.
/// The shield key announcement still goes in, and the key is stored.
#[test]
fn rc14_the_shield_key_is_announced_in_a_session_change_block() {
    ext().execute_with(|| {
        // The next block starts a new seats epoch, so it ends the session.
        pallet_silt_seats::CurrentEpoch::<Runtime>::put(1);
        Executive::initialize_block(&header(2));
        let max_block = <Runtime as frame_system::Config>::BlockWeights::get().max_block;
        let mandatory = *frame_system::BlockWeight::<Runtime>::get().get(DispatchClass::Mandatory);
        assert!(mandatory.ref_time() >= max_block.ref_time(), "a session change: {mandatory:?}");
        let ts = RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: 6_000 });
        assert!(matches!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(ts)), Ok(Ok(()))));
        pallet_silt_seats::CurrentAuthor::<Runtime>::put(0);
        let announce = RuntimeCall::MevShield(pallet_shield::Call::announce_next_key { enc_key: Some(shield_key(9)) });
        assert!(matches!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(announce)), Ok(Ok(()))));
        assert_eq!(pallet_shield::AuthorKeys::<Runtime>::get(0), Some(shield_key(9)));
        // A Normal transaction does not fit this block (it waits for the next one).
        let remark = frame_system::Call::<Runtime>::remark { remark: vec![] };
        let info = RuntimeCall::System(remark).get_dispatch_info();
        assert_eq!(info.class, DispatchClass::Normal);
        let (_, next_len) = frame_system::CheckWeight::<Runtime>::do_validate(&info, 100).unwrap();
        assert!(frame_system::CheckWeight::<Runtime>::do_prepare(&info, 100, next_len).is_err());
    });
}

#[test]
fn rc14_the_shield_inherent_is_created_only_when_it_will_dispatch() {
    ext().execute_with(|| {
        Executive::initialize_block(&header(2));
        let mut data = sp_inherents::InherentData::new();
        data.put_data(stp_shield::INHERENT_IDENTIFIER, &Some(shield_key(7))).unwrap();
        // No author: no inherent (a failing Mandatory call would make the block unbuildable).
        pallet_silt_seats::CurrentAuthor::<Runtime>::kill();
        assert!(create_inherents(&data).is_empty());
        // A key of the wrong length: announced as none.
        pallet_silt_seats::CurrentAuthor::<Runtime>::put(0);
        let mut bad = sp_inherents::InherentData::new();
        let short: stp_shield::ShieldEncKey = frame_support::BoundedVec::truncate_from(vec![1u8; 10]);
        bad.put_data(stp_shield::INHERENT_IDENTIFIER, &Some(short)).unwrap();
        let xts = create_inherents(&bad);
        assert_eq!(xts.len(), 1);
        assert_eq!(
            *xts[0].call(),
            RuntimeCall::MevShield(pallet_shield::Call::announce_next_key { enc_key: None })
        );
        assert!(matches!(Executive::apply_extrinsic(xts[0].clone()), Ok(Ok(()))));
    });
}

#[test]
fn rc14_a_certificate_is_bounded_by_the_elected_set() {
    assert_eq!(<node_subtensor_runtime::MaxFinalitySigners as Get<u32>>::get(), 50);
    assert_eq!(
        <node_subtensor_runtime::MaxFinalitySigners as Get<u32>>::get(),
        <node_subtensor_runtime::npos::MaxValidatorSet as Get<u32>>::get()
    );
    // The encoded precommit is the size the reserve assumes.
    let one = cert(1);
    assert_eq!(one.precommits[0].encoded_size() as u32, transaction_payment_wrapper::MAX_PRECOMMIT_LEN);
    assert_eq!(transaction_payment_wrapper::MAX_PRECOMMIT_LEN, 3_349);
    ext().execute_with(|| {
        // One over the bound: refused before anything else is checked.
        let over = RuntimeCall::Seats(pallet_silt_seats::Call::note_finality { cert: cert(51) });
        let err = over.dispatch(RuntimeOrigin::none()).unwrap_err().error;
        assert_eq!(err, pallet_silt_seats::Error::<Runtime>::CertTooManyPrecommits.into());
        // At the bound it gets past the length check (and fails later on this empty chain).
        let at = RuntimeCall::Seats(pallet_silt_seats::Call::note_finality { cert: cert(50) });
        let err = at.dispatch(RuntimeOrigin::none()).unwrap_err().error;
        assert_ne!(err, pallet_silt_seats::Error::<Runtime>::CertTooManyPrecommits.into());
    });
}
