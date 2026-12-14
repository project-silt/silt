//! rc13 (C2-3): the fee-free serving calls are bounded.
//! Each test failed on rc12 (a420d3731) before its fix.
#![allow(clippy::indexing_slicing)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::arithmetic_side_effects)]
use super::mock::*;
use crate::*;
use sp_core::U256;
use subtensor_runtime_common::NetUid;

// C2-3: serving calls are fee-free and the certificate was unbounded (silently dropped
// above 65 bytes after the whole payload was carried in the block).
#[test]
fn c2_3_serve_axon_tls_refuses_certificate_over_65_bytes() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let hotkey = U256::from(1);
        add_network(netuid, 13, 0);
        register_ok_neuron(netuid, hotkey, U256::from(66), 0);
        let call = |len: usize| Call::<Test>::serve_axon_tls {
            netuid,
            version: 2,
            ip: 1_676_056_785,
            port: 128,
            ip_type: 4,
            protocol: 0,
            placeholder1: 0,
            placeholder2: 0,
            certificate: vec![1u8; len],
        };
        assert!(CheckServingEndpoints::<Test>::check(&hotkey, &call(65)).is_ok());
        assert!(CheckServingEndpoints::<Test>::check(&hotkey, &call(66)).is_err());
        assert!(CheckServingEndpoints::<Test>::check(&hotkey, &call(1_000_000)).is_err());
    });
}
