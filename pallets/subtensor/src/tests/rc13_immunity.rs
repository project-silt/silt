//! rc13: the new-subnet immunity period.
//! Each test failed on rc12 (a420d3731) before its fix.
#![allow(clippy::indexing_slicing)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::arithmetic_side_effects)]
use super::mock::*;
use crate::*;
use subtensor_runtime_common::NetUid;

// A new subnet's neurons are immune from pruning for 20,000 blocks (16.7 h at 3 s).
#[test]
fn new_subnet_immunity_period_is_20000_blocks() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        SubtensorModule::init_new_network(netuid, 5);
        assert_eq!(SubtensorModule::get_immunity_period(netuid), 20_000);
    });
}
