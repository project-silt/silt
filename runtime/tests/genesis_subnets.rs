#![allow(clippy::expect_used)]
//! I-4 (Lee, Dec 11): a new Silt chain starts with no subnet. Netuid 0 (root) is never used,
//! and the first registered subnet gets netuid 1.

use node_subtensor_runtime::{BuildStorage, Runtime, RuntimeGenesisConfig};
use subtensor_runtime_common::NetUid;

#[test]
fn genesis_has_no_subnet_and_the_first_registration_gets_netuid_1() {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig::default()
        .build_storage()
        .expect("runtime genesis builds")
        .into();
    ext.execute_with(|| {
        assert!(pallet_subtensor::Pallet::<Runtime>::get_all_subnet_netuids().is_empty());
        assert_eq!(pallet_subtensor::TotalNetworks::<Runtime>::get(), 0);
        assert!(!pallet_subtensor::NetworksAdded::<Runtime>::get(NetUid::from(1)));
        assert!(pallet_subtensor::SubnetOwner::<Runtime>::iter().next().is_none());
        assert!(pallet_subtensor::SubnetAlphaOut::<Runtime>::iter().next().is_none());
        assert!(pallet_subtensor::AlphaV2::<Runtime>::iter().next().is_none());
        assert!(pallet_subtensor::Owner::<Runtime>::iter().next().is_none());
        assert_eq!(pallet_subtensor::Pallet::<Runtime>::get_next_netuid(), NetUid::from(1));
    });
}
