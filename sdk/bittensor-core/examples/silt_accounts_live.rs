//! Silt v2: every account type, live on a dev chain (silt/PR3397-COMPARE.md section 1).
//!
//!     cargo run -p bittensor-core --example silt_accounts_live -- ws://127.0.0.1:9944
//!
//! For each of fixed and rotating ML-DSA-65, Falcon-512 and Falcon-1024 it creates the account
//! from a test seed, registers it if it rotates (Alice sponsors), funds it from Alice, and
//! transfers out of it twice. For rotating accounts it checks that each transfer rotated the
//! key (the on-chain generation and commitment advance). Then the Silt v1 ("legacy")
//! ML-DSA-65 test account from the dev genesis transfers out with its v1 key.
//! Last, classical signers (sr25519, ed25519), funded first, must be refused for their signer
//! (`Custom error: 28`, silt/NPOS.md 6.6), not for fees. Sponsor and funder is the fixed
//! ML-DSA-65 dev key `//Alice`. Test keys only; exits non-zero on any failure.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use bittensor_core::client::{as_u128, field, value_bytes, Client};
use bittensor_core::codec::extrinsic::TxParams;
use bittensor_core::codec::Value;
use bittensor_core::keys::{
    Keypair, CRYPTO_FALCON1024, CRYPTO_FALCON1024_HASHED, CRYPTO_FALCON512,
    CRYPTO_ED25519, CRYPTO_FALCON512_HASHED, CRYPTO_MLDSA65, CRYPTO_MLDSA65_FIXED, CRYPTO_SR25519,
};
use codec::{Compact, Encode};
use sp_core::crypto::{AccountId32, Ss58Codec};
use subtensor_hashed::mldsa;

const SILT: u128 = 1_000_000_000;
const HASHED_ACCOUNTS_PALLET: u8 = 33;

fn transfer(c: &Client, to: &str, value: u128) -> Vec<u8> {
    c.compose_call(
        "Balances",
        "transfer_keep_alive",
        &Value::record(vec![
            ("dest".into(), Value::str(to)),
            ("value".into(), Value::Uint(value)),
        ]),
    )
    .unwrap()
}

fn submit(c: &Client, call: &[u8], signer: &Keypair, what: &str) {
    let out = c.submit(call, signer, None, None, true).unwrap();
    assert!(out.success, "{what}: {} {:?}", out.message, out.error);
    println!("ok    {what} (block {:?})", out.block_number);
}

fn free(c: &Client, who: &str) -> u128 {
    c.balance_rao(who).unwrap()
}

fn generation(c: &Client, who: &str) -> (u64, Vec<u8>) {
    let r = c
        .query("HashedAccounts", "MlDsaAccounts", &[Value::str(who)], None)
        .unwrap();
    let g = field(&r, "generation").and_then(as_u128).expect("registered") as u64;
    let commitment = field(&r, "commitment").and_then(value_bytes).unwrap();
    (g, commitment)
}

fn account_type(c: &Client, name: &str, crypto: u8, seed: u8, bob: &str, alice: &Keypair) {
    let key = Keypair::from_seed(&[seed; 32], crypto).unwrap();
    let who = key.ss58_address();
    let rotating = matches!(
        crypto,
        CRYPTO_MLDSA65 | CRYPTO_FALCON512_HASHED | CRYPTO_FALCON1024_HASHED
    );
    println!("--- {name}: {who}");
    if rotating {
        // HashedAccounts.register(RegistrationDescriptor): MlDsa65 = 1, Falcon = 2.
        let variant = if crypto == CRYPTO_MLDSA65 { 1u8 } else { 2u8 };
        let mut call = vec![HASHED_ACCOUNTS_PALLET, 0, variant];
        call.extend(key.authorization_descriptor().unwrap());
        submit(c, &call, alice, &format!("{name}: registered (sponsor Alice)"));
        assert_eq!(generation(c, &who).0, 0);
    }
    submit(c, &transfer(c, &who, 10 * SILT), alice, &format!("{name}: funded 10 SILT"));
    let before = free(c, &who);
    let mut last = if rotating { Some(generation(c, &who)) } else { None };
    for i in 1..=2u64 {
        submit(c, &transfer(c, bob, SILT), &key, &format!("{name}: transfer {i} of 1 SILT"));
        if let Some((g, commitment)) = &last {
            let (g2, c2) = generation(c, &who);
            assert_eq!(g2, g + 1, "{name}: generation must advance");
            assert_ne!(&c2, commitment, "{name}: commitment must rotate");
            println!("ok    {name}: key rotated, generation {g} -> {g2}");
            last = Some((g2, c2));
        }
    }
    let after = free(c, &who);
    assert!(before - after >= 2 * SILT, "{name}: 2 SILT left the account");
}

/// The Silt v1 test account (seed 0x01..0x20), signing with its v1 key through the legacy
/// profile (algorithm 11). The SDK has no legacy crypto type, so the envelope is built here.
fn legacy(c: &Client, bob: &str) {
    let seed: [u8; 32] = core::array::from_fn(|i| i as u8 + 1);
    let public_key = mldsa::public_key_from_seed(&seed).unwrap();
    let account = mldsa::legacy_account_id(&public_key);
    let who = AccountId32::new(account).to_ss58check();
    println!("--- Silt v1 legacy ML-DSA-65: {who}");
    assert_eq!(who, "5D6FeUcf4HZVV7oJq6FaGoHKwCjjWSPgvoDyu5fUtLXBugsH");
    let before = free(c, &who);
    for i in 1..=2 {
        let runtime = c.runtime().unwrap();
        let nonce = c.account_next_index(&who).unwrap();
        let params = TxParams {
            era: Value::str("00"),
            nonce,
            tip: 0,
            tip_asset_id: None,
            genesis_hash: c.genesis_hash(),
            era_block_hash: c.genesis_hash(),
            metadata_hash: None,
        };
        let call = transfer(c, bob, SILT);
        let (extra, additional) = runtime.signature_payload_parts(&params).unwrap();
        let mut payload = call.clone();
        payload.extend(&extra);
        payload.extend(&additional);
        let header = mldsa::Header {
            account,
            version: mldsa::VERSION,
            algorithm: mldsa::LEGACY_ALGORITHM,
            generation: 0,
            public_key,
            next_commitment: mldsa::commitment(&public_key),
        };
        let address = header.sign(&seed, &payload, &[0; 32]).unwrap().encode();
        let mut body = vec![0x84, 0x02];
        body.extend(Compact(address.len() as u32).encode());
        body.extend(&address);
        body.push(0x00);
        body.extend(mldsa::CARRIER_SIGNATURE);
        body.extend(&extra);
        body.extend(&call);
        let mut xt = Compact(body.len() as u32).encode();
        xt.extend(body);
        let hash = format!("0x{}", hex::encode(sp_core::hashing::blake2_256(&xt)));
        let out = c.submit_encoded(&xt, hash, true).unwrap();
        assert!(out.success, "legacy transfer {i}: {} {:?}", out.message, out.error);
        println!("ok    Silt v1 legacy: transfer {i} of 1 SILT (block {:?})", out.block_number);
    }
    assert!(before - free(c, &who) >= 2 * SILT);
    println!("ok    Silt v1 legacy account spent with its v1 key");
}

/// Fund classical accounts, then try to spend from them: refused for the signer.
fn classical_refused(c: &Client, bob: &str, alice: &Keypair) {
    for (name, key) in [
        ("sr25519", Keypair::from_uri("//Classical", CRYPTO_SR25519).unwrap()),
        ("ed25519", Keypair::from_uri("//Classical", CRYPTO_ED25519).unwrap()),
    ] {
        let who = key.ss58_address();
        submit(c, &transfer(c, &who, 10 * SILT), alice, &format!("{name} {who}: funded 10 SILT"));
        let out = c.submit(&transfer(c, bob, SILT), &key, None, None, false).unwrap();
        assert!(!out.success, "{name}: a classical signer was accepted");
        assert!(out.message.contains("28"), "{name}: refused for another reason: {}", out.message);
        println!("ok    {name}: refused for its signer ({})", out.message);
    }
}

fn main() {
    let url = std::env::args().nth(1).unwrap_or_else(|| "ws://127.0.0.1:9944".into());
    let c = Client::connect(url).unwrap();
    let alice = Keypair::from_dev_uri("//Alice", CRYPTO_MLDSA65_FIXED).unwrap();
    let bob = Keypair::from_dev_uri("//Bob", CRYPTO_MLDSA65_FIXED).unwrap().ss58_address();
    let enabled = c.query("AdminUtils", "HashedAccountsEnabled", &[], None).unwrap();
    assert_eq!(enabled, Value::Bool(true), "accounts must be on from genesis");
    println!("ok    AdminUtils::HashedAccountsEnabled is true at genesis");
    let deposit = c
        .query("HashedAccounts", "HashedAccountRegistrationDeposit", &[], None)
        .unwrap();
    println!("ok    registration deposit: {:?} grains", as_u128(&deposit));
    for (name, crypto, seed) in [
        ("fixed ML-DSA-65", CRYPTO_MLDSA65_FIXED, 11),
        ("rotating ML-DSA-65", CRYPTO_MLDSA65, 12),
        ("fixed Falcon-512", CRYPTO_FALCON512, 13),
        ("rotating Falcon-512", CRYPTO_FALCON512_HASHED, 14),
        ("fixed Falcon-1024", CRYPTO_FALCON1024, 15),
        ("rotating Falcon-1024", CRYPTO_FALCON1024_HASHED, 16),
    ] {
        account_type(&c, name, crypto, seed, &bob, &alice);
    }
    legacy(&c, &bob);
    classical_refused(&c, &bob, &alice);
    println!("all account types passed");
}
