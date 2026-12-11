//! `silt_pq`: post-quantum dev signer for scripts on Silt test chains (TEST KEYS ONLY).
//!
//! Silt accepts only post-quantum signers (silt/NPOS.md 6.6), so test scripts can no longer
//! sign with substrateinterface's sr25519 `Keypair`. They compose the call as before, then hand
//! its bytes to this tool, which signs as a fixed ML-DSA-65 dev key and submits.
//!
//!     silt_pq address <uri>                      -> {"uri", "ss58", "crypto"}
//!     silt_pq seed <uri>                         -> {"uri", "seed"}   (the 32-byte master seed)
//!     silt_pq submit <ws> <uri> <call-hex | @file> [--finalized]
//!                                                -> {"success", "block_number", "message", ...}
//!     silt_pq sign-offchain <uri> <domain> <msg-hex>
//!                                                -> {"ss58", "proof", "proof_b64"}
//!     silt_pq verify-offchain <ss58> <domain> <msg-hex> <proof hex or base64>
//!                                                -> {"valid"}   (exit 0 only if valid)
//!
//! `<domain>` is `silt/msg/v1` or `silt/http/v1` (docs/design/pq-offchain-signatures.md). The
//! btauth/1 `X-Bittensor-Signature` header is `proof_b64`. Only fixed keys sign off-chain.
//!
//! `<uri>` is a dev URI (`//Alice`, `//A13-3`, `//silt-tn//role//7`): master seed
//! `blake2_256("silt/dev-uri/v1" ‖ uri)` (`keys::dev_uri_seed`), then the wallet's own
//! derivation. Or `0x<64 hex>`, a master seed. Env `SILT_PQ_CRYPTO` picks the account type:
//! `mldsa65-fixed` (default), `mldsa65`, `falcon512`, `falcon512-hashed`, `falcon1024`,
//! `falcon1024-hashed`. Rotating ones must be registered first (HashedAccounts.register).
//! Exit status 0 only if the transaction was included and succeeded.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use bittensor_core::client::Client;
use bittensor_core::keys::{
    dev_uri_seed, Keypair, CRYPTO_FALCON1024, CRYPTO_FALCON1024_HASHED, CRYPTO_FALCON512,
    CRYPTO_FALCON512_HASHED, CRYPTO_MLDSA65, CRYPTO_MLDSA65_FIXED,
};
use base64::Engine as _;
use serde_json::json;

fn hex_arg(arg: &str, what: &str) -> Vec<u8> {
    hex::decode(arg.trim_start_matches("0x")).unwrap_or_else(|_| fail(&format!("bad {what} hex")))
}

fn crypto() -> (u8, String) {
    let name = std::env::var("SILT_PQ_CRYPTO").unwrap_or_else(|_| "mldsa65-fixed".into());
    let c = match name.as_str() {
        "mldsa65-fixed" => CRYPTO_MLDSA65_FIXED,
        "mldsa65" => CRYPTO_MLDSA65,
        "falcon512" => CRYPTO_FALCON512,
        "falcon512-hashed" => CRYPTO_FALCON512_HASHED,
        "falcon1024" => CRYPTO_FALCON1024,
        "falcon1024-hashed" => CRYPTO_FALCON1024_HASHED,
        other => fail(&format!("unknown SILT_PQ_CRYPTO {other}")),
    };
    (c, name)
}

fn seed(uri: &str) -> [u8; 32] {
    if let Some(h) = uri.strip_prefix("0x") {
        let bytes = hex::decode(h).unwrap_or_else(|_| fail("bad seed hex"));
        return bytes.try_into().unwrap_or_else(|_| fail("a seed is 32 bytes"));
    }
    if !uri.starts_with("//") {
        fail("a dev URI starts with // (or give a 0x master seed)");
    }
    dev_uri_seed(uri)
}

fn fail(msg: &str) -> ! {
    println!("{}", json!({ "success": false, "message": msg }));
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (crypto, crypto_name) = crypto();
    match args.first().map(String::as_str) {
        Some("address") if args.len() == 2 => {
            let key = Keypair::from_seed(&seed(&args[1]), crypto).unwrap();
            println!("{}", json!({ "uri": args[1], "ss58": key.ss58_address(), "crypto": crypto_name }));
        }
        Some("seed") if args.len() == 2 => {
            println!("{}", json!({ "uri": args[1], "seed": format!("0x{}", hex::encode(seed(&args[1]))) }));
        }
        Some("submit") if args.len() >= 4 => {
            let finalized = args.iter().any(|a| a == "--finalized");
            let key = Keypair::from_seed(&seed(&args[2]), crypto).unwrap();
            // `@<file>` reads the call hex from a file: a set_code call is megabytes, past the
            // kernel's 128 KiB limit on one command-line argument.
            let call_hex = match args[3].strip_prefix('@') {
                Some(path) => std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("{path}: {e}"))),
                None => args[3].clone(),
            };
            let call = hex::decode(call_hex.trim().trim_start_matches("0x"))
                .unwrap_or_else(|_| fail("bad call hex"));
            let client = Client::connect(args[1].clone()).unwrap_or_else(|e| fail(&e.to_string()));
            // CheckMetadataHash mode 1 (W6 T-MH1), the default since W7's re-check: the
            // signature commits to the chain's RFC-78 metadata digest, so a signer can show the
            // call it really signs. SILT_PQ_METADATA_DIGEST=0x<32 bytes> signs with that digest
            // instead (a wrong one must be refused). SILT_PQ_METADATA_HASH=0 signs in mode 0.
            let digest = match std::env::var("SILT_PQ_METADATA_DIGEST") {
                Ok(h) => {
                    let b = hex::decode(h.trim_start_matches("0x")).unwrap_or_else(|_| fail("bad SILT_PQ_METADATA_DIGEST"));
                    Some(<[u8; 32]>::try_from(b.as_slice()).unwrap_or_else(|_| fail("SILT_PQ_METADATA_DIGEST must be 32 bytes")))
                }
                Err(_) if std::env::var("SILT_PQ_METADATA_HASH").as_deref() == Ok("0") => None,
                Err(_) => Some(client.chain_metadata_digest().unwrap_or_else(|e| fail(&e.to_string()))),
            };
            client.set_metadata_hash(digest).unwrap_or_else(|e| fail(&e.to_string()));
            let out = client
                .submit(&call, &key, None, None, finalized)
                .unwrap_or_else(|e| fail(&e.to_string()));
            println!(
                "{}",
                json!({
                    "success": out.success,
                    "signer": key.ss58_address(),
                    "extrinsic_hash": out.extrinsic_hash,
                    "block_hash": out.block_hash,
                    "metadata_hash": digest.map(|d| format!("0x{}", hex::encode(d))),
                    "block_number": out.block_number,
                    "message": out.message,
                    "error": out.error.map(|e| format!("{e:?}")),
                })
            );
            std::process::exit(if out.success { 0 } else { 1 });
        }
        Some("sign-offchain") if args.len() == 4 => {
            let key = Keypair::from_seed(&seed(&args[1]), crypto).unwrap();
            let proof = key
                .sign_offchain(args[2].as_bytes(), &hex_arg(&args[3], "message"))
                .unwrap_or_else(|e| fail(&e.to_string()));
            println!(
                "{}",
                json!({
                    "ss58": key.ss58_address(),
                    "proof": format!("0x{}", hex::encode(&proof)),
                    "proof_b64": base64::engine::general_purpose::STANDARD.encode(&proof),
                })
            );
        }
        Some("verify-offchain") if args.len() == 5 => {
            let proof = if args[4].starts_with("0x") {
                hex_arg(&args[4], "proof")
            } else {
                base64::engine::general_purpose::STANDARD
                    .decode(&args[4])
                    .unwrap_or_else(|_| fail("proof is neither 0x hex nor base64"))
            };
            let valid = bittensor_core::keys::verify_offchain(
                args[2].as_bytes(),
                &args[1],
                &hex_arg(&args[3], "message"),
                &proof,
            );
            println!("{}", json!({ "valid": valid }));
            std::process::exit(if valid { 0 } else { 1 });
        }
        _ => fail(
            "usage: silt_pq address <uri> | seed <uri> | submit <ws> <uri> <call-hex> [--finalized] \
             | sign-offchain <uri> <domain> <msg-hex> | verify-offchain <ss58> <domain> <msg-hex> <proof>",
        ),
    }
}
