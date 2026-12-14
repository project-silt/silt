// Copyright 2026 Silt contributors. MIT, like the rest of litep2p.

//! Fuzz the Silt N1 peer-certificate checks: the DER certificate parser, the binding
//! extension lookup and decoder, and the full verification (genesis, Ed25519 binding, pins).
//! None may panic, and only a well-formed binding may ever verify.

#![no_main]

use libfuzzer_sys::fuzz_target;
use litep2p::silt_pq::{extract_binding, verify_peer_certificate, Binding};
use std::collections::HashMap;

fuzz_target!(|data: &[u8]| {
    if let Some(binding) = Binding::decode(data) {
        // the strict decoder round-trips exactly
        assert_eq!(binding.encode(), data);
    }
    let _ = extract_binding(data);
    if let Ok(verified) = verify_peer_certificate(data, &[0x51; 32], &HashMap::new()) {
        // a verified certificate always carries a decodable binding
        assert!(extract_binding(data).is_some());
        let _ = verified.peer;
    }
});
