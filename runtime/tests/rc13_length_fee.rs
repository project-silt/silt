//! rc13 large-transaction price: the first 16,384 encoded bytes cost half a rao each (as
//! before); every byte above costs 25 rao. Weight fees are unchanged.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use codec::Encode;
use frame_support::dispatch::GetDispatchInfo;
use frame_support::weights::{Weight, WeightToFee};
use node_subtensor_runtime::{BuildStorage, Runtime, RuntimeCall, RuntimeGenesisConfig, System, TransactionPayment};
use subtensor_runtime_common::{AccountId, TaoBalance, Token};
use subtensor_transaction_fee::{LinearLengthToFee, TieredLengthToFee};

const SILT: u64 = 1_000_000_000;

fn length_fee(len: u64) -> u64 {
    TieredLengthToFee::weight_to_fee(&Weight::from_parts(len, 0)).to_u64()
}

fn old_length_fee(len: u64) -> u64 {
    LinearLengthToFee::weight_to_fee(&Weight::from_parts(len, 0)).to_u64()
}

#[test]
fn up_to_16384_bytes_the_length_fee_is_unchanged() {
    for len in [0, 1, 3, 100, 147, 151, 4_000, 16_383, 16_384] {
        assert_eq!(length_fee(len), old_length_fee(len), "{len}");
    }
    assert_eq!(length_fee(16_384), 8_192);
}

#[test]
fn every_byte_above_16384_costs_25_rao() {
    assert_eq!(length_fee(16_385), 8_192 + 25);
    assert_eq!(length_fee(16_386), 8_192 + 50);
    // 4 MiB, the largest block body.
    let mib4 = 4 * 1024 * 1024;
    assert_eq!(length_fee(mib4), 8_192 + (mib4 - 16_384) * 25);
    assert_eq!(length_fee(mib4), 104_456_192);
    assert_eq!(old_length_fee(mib4), 2_097_152);
    // No overflow at the extreme.
    assert_eq!(length_fee(u64::MAX), u64::MAX);
}

#[test]
fn the_runtime_charges_the_tiered_length_fee() {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig::default().build_storage().unwrap().into();
    ext.execute_with(|| {
        System::set_block_number(1);
        let call = RuntimeCall::System(frame_system::Call::remark { remark: vec![] });
        let info = call.get_dispatch_info();
        let at = |len: u32| TransactionPayment::compute_fee(len, &info, TaoBalance::new(0)).to_u64();
        assert_eq!(at(16_385) - at(16_384), 25);
        assert_eq!(at(16_384) - at(16_383), old_length_fee(16_384) - old_length_fee(16_383));
    });
}

/// The steward upgrade route, `as_multi_safe(sudo(set_code))`, at the measured 2,309,238
/// encoded bytes: what it costs under the old and the new length price.
#[test]
fn a_steward_upgrade_stays_affordable() {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig::default().build_storage().unwrap().into();
    ext.execute_with(|| {
        System::set_block_number(1);
        let len: u64 = 2_309_238;
        let set_code = RuntimeCall::System(frame_system::Call::set_code { code: vec![0u8; 2_303_411] });
        let call = RuntimeCall::Multisig(pallet_multisig::Call::as_multi_safe {
            threshold: 2,
            other_signatories: vec![AccountId::new([2; 32]), AccountId::new([3; 32])],
            maybe_timepoint: None,
            call: Box::new(RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(set_code) })),
            max_weight: Weight::from_parts(200_000_000_000, 0),
        });
        let encoded_call = call.encode().len();
        let info = call.get_dispatch_info();
        let new_fee = TransactionPayment::compute_fee(len as u32, &info, TaoBalance::new(0)).to_u64();
        let old_fee = new_fee - length_fee(len) + old_length_fee(len);
        println!(
            "STEWARD_UPGRADE len={len} call_bytes={encoded_call} ref_time={} old_fee_rao={old_fee} new_fee_rao={new_fee} old_length_rao={} new_length_rao={}",
            info.total_weight().ref_time(),
            old_length_fee(len),
            length_fee(len),
        );
        assert_eq!(length_fee(len), 8_192 + (len - 16_384) * 25);
        // A steward holding 1 SILT can still pay for an upgrade.
        assert!(new_fee < SILT, "{new_fee} rao");
    });
}
