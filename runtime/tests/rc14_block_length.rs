//! rc14 (Lee, Dec 15): blocks are at most 4 MiB (was 10 MiB), and the steward upgrade still
//! fits the Normal-class share.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use frame_support::dispatch::{DispatchClass, GetDispatchInfo};
use frame_support::traits::Get;
use frame_support::weights::Weight;
use node_subtensor_runtime::{Runtime, RuntimeCall};
use subtensor_runtime_common::AccountId;

const MIB: u32 = 1024 * 1024;

#[test]
fn rc14_a_block_is_at_most_4_mib() {
    let length = <Runtime as frame_system::Config>::BlockLength::get();
    for class in [DispatchClass::Normal, DispatchClass::Operational, DispatchClass::Mandatory] {
        assert!(*length.max.get(class) <= 4 * MIB, "{class:?}: {}", length.max.get(class));
    }
    assert_eq!(*length.max.get(DispatchClass::Normal), 3 * MIB);
}

/// The steward upgrade as sent for rc13: as_multi_safe(sudo(set_code)), 2,309,238 encoded
/// bytes with its ML-DSA-65 signature. It is a Normal-class transaction, so it must fit the
/// Normal share, with room for the runtime to grow.
#[test]
fn rc14_the_steward_upgrade_fits_a_block() {
    let set_code = RuntimeCall::System(frame_system::Call::set_code { code: vec![0u8; 2_303_411] });
    let call = RuntimeCall::Multisig(pallet_multisig::Call::as_multi_safe {
        threshold: 2,
        other_signatories: vec![AccountId::new([2; 32]), AccountId::new([3; 32])],
        maybe_timepoint: None,
        call: Box::new(RuntimeCall::Sudo(pallet_sudo::Call::sudo { call: Box::new(set_code) })),
        max_weight: Weight::from_parts(200_000_000_000, 0),
    });
    let info = call.get_dispatch_info();
    assert_eq!(info.class, DispatchClass::Normal);
    let max = *<Runtime as frame_system::Config>::BlockLength::get().max.get(info.class);
    let sent: u32 = 2_309_238;
    assert!(sent <= max, "{sent} > {max}");
    // Room for a runtime about 30% larger than rc13's.
    assert!(sent + 700_000 <= max, "headroom {}", max - sent);
}
