//! Off-chain post-quantum signatures (docs/design/pq-offchain-signatures.md): sign and verify
//! for every fixed profile, domain separation, and pinned vectors (deterministic signing,
//! randomness all zero, dev key `//Alice`). TEST KEYS ONLY.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use bittensor_core::keys::{
    verify_offchain, Keypair, CRYPTO_FALCON1024, CRYPTO_FALCON512, CRYPTO_MLDSA65,
    CRYPTO_MLDSA65_FIXED, CRYPTO_SR25519, OFFCHAIN_HTTP_DOMAIN, OFFCHAIN_MESSAGE_DOMAIN,
};
use sha2::{Digest, Sha256};

const PROFILES: [(u8, u8, usize); 3] = [
    (CRYPTO_MLDSA65_FIXED, 5, 5263),
    (CRYPTO_FALCON512, 7, 1565),
    (CRYPTO_FALCON1024, 9, 3075),
];

#[test]
fn every_fixed_profile_signs_messages_and_http_requests() {
    for (crypto, profile, len) in PROFILES {
        let key = Keypair::from_dev_uri("//Alice", crypto).unwrap();
        let who = key.ss58_address();
        for (domain, other) in [
            (OFFCHAIN_MESSAGE_DOMAIN, OFFCHAIN_HTTP_DOMAIN),
            (OFFCHAIN_HTTP_DOMAIN, OFFCHAIN_MESSAGE_DOMAIN),
        ] {
            let proof = key.sign_offchain(domain, b"hello silt").unwrap();
            assert_eq!((proof[0], proof[1], proof.len()), (1, profile, len));
            assert!(verify_offchain(domain, &who, b"hello silt", &proof));
            assert!(!verify_offchain(other, &who, b"hello silt", &proof));
            assert!(!verify_offchain(domain, &who, b"hello silT", &proof));
            let bob = Keypair::from_dev_uri("//Bob", crypto).unwrap().ss58_address();
            assert!(!verify_offchain(domain, &bob, b"hello silt", &proof));
        }
    }
}

#[test]
fn rotating_and_classical_keys_cannot_sign_off_chain() {
    let rotating = Keypair::from_dev_uri("//Alice", CRYPTO_MLDSA65).unwrap();
    assert!(rotating.sign_offchain(OFFCHAIN_MESSAGE_DOMAIN, b"x").is_err());
    let classical = Keypair::from_uri("//Alice", CRYPTO_SR25519).unwrap();
    assert!(classical.sign_offchain(OFFCHAIN_MESSAGE_DOMAIN, b"x").is_err());
}

/// Pinned: SHA-256 of the deterministic proof of "hello silt" by `//Alice`, so other
/// implementations (Python, wasm, a subnet's own verifier) can check byte equality.
#[test]
fn pinned_vectors() {
    let expected = [
        (CRYPTO_MLDSA65_FIXED, OFFCHAIN_MESSAGE_DOMAIN, "MLDSA_MSG"),
        (CRYPTO_MLDSA65_FIXED, OFFCHAIN_HTTP_DOMAIN, "MLDSA_HTTP"),
        (CRYPTO_FALCON512, OFFCHAIN_MESSAGE_DOMAIN, "F512_MSG"),
        (CRYPTO_FALCON1024, OFFCHAIN_MESSAGE_DOMAIN, "F1024_MSG"),
    ];
    for (crypto, domain, want) in expected {
        let key = Keypair::from_dev_uri("//Alice", crypto).unwrap();
        let proof = key
            .sign_offchain_with_randomness(domain, b"hello silt", &[0; 32])
            .unwrap();
        let got = hex::encode(Sha256::digest(&proof));
        println!("{want} {} {got}", key.ss58_address());
        assert!(verify_offchain(domain, &key.ss58_address(), b"hello silt", &proof));
        assert_eq!(got, vector(want), "{want}");
    }
}

fn vector(name: &str) -> &'static str {
    match name {
        "MLDSA_MSG" => "b7e81f02fa9adef5e75bc06e402652820d0e3a3364607a1ece90436db42e47ce",
        "MLDSA_HTTP" => "d79263011cb0258f76343f42958c6211c7f3249b3123f8243539c912590af2bb",
        "F512_MSG" => "fdd6ca0dc4b939b28483ddfdef3253c7377400addb2d1d60b1edcb5bb4cebdbc",
        "F1024_MSG" => "721d84bd75974a4e81c59e09bde39fd31e075fb6111fb5e83d7750d247fb5b5d",
        _ => unreachable!(),
    }
}
