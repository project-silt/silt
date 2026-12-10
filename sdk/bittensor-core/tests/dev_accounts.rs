//! The built-in chains' dev accounts (node/src/chain_spec/dev_accounts.json) are the fixed
//! ML-DSA-65 keys of their dev URIs (`keys::dev_uri_seed`, silt/NPOS.md 6.6). TEST KEYS ONLY.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use bittensor_core::keys::{dev_uri_seed, Keypair, CRYPTO_MLDSA65_FIXED};

#[test]
fn dev_uri_seed_is_blake2_256_of_domain_and_uri() {
    // Same as Python: hashlib.blake2b(b"silt/dev-uri/v1" + b"//Alice", digest_size=32).
    assert_eq!(
        dev_uri_seed("//Alice"),
        sp_core::hashing::blake2_256(b"silt/dev-uri/v1//Alice")
    );
}

#[test]
fn dev_accounts_table_matches_the_derivation() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../node/src/chain_spec/dev_accounts.json");
    let table: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(table["crypto"], "mldsa65-fixed");
    let accounts = table["accounts"].as_array().unwrap();
    assert!(accounts.len() >= 41);
    for a in accounts {
        let uri = a["uri"].as_str().unwrap();
        let key = Keypair::from_dev_uri(uri, CRYPTO_MLDSA65_FIXED).unwrap();
        assert_eq!(key.ss58_address(), a["ss58"].as_str().unwrap(), "{uri}");
        assert_eq!(
            a["seed"].as_str().unwrap(),
            format!("0x{}", hex::encode(dev_uri_seed(uri))),
            "{uri}"
        );
    }
}
