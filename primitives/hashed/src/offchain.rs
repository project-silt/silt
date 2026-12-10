//! Off-chain post-quantum signatures: signed messages (`wallet sign`) and signed HTTP requests
//! between neurons and services (docs/design/pq-offchain-signatures.md).
//!
//! Silt accepts only post-quantum signers (silt/NPOS.md 6.6), so hotkeys are fixed ML-DSA-65
//! or fixed Falcon accounts. Their account id is a hash of the public key, so a signature
//! alone cannot be checked against an SS58 address: the signer sends a **proof** that carries
//! the public key, and the verifier recomputes the account id from it.
//!
//! ```text
//! proof = version (1 byte, = 1) ‖ profile (1 byte) ‖ public key ‖ signature
//!   profile 5: fixed ML-DSA-65   public key 1,952  signature 3,309  (proof 5,263 bytes)
//!   profile 7: fixed Falcon-512  public key   897  signature   666  (proof 1,565 bytes)
//!   profile 9: fixed Falcon-1024 public key 1,793  signature 1,280  (proof 3,075 bytes)
//! ```
//!
//! The signature is over `message` with the domain string as the signature context: FIPS 204
//! pure-mode context for ML-DSA, the Falcon profile's message-hash context for Falcon
//! (`mldsa::sign_message`, `falcon::sign_message`). Domains: [`MESSAGE_DOMAIN`] for messages,
//! [`HTTP_DOMAIN`] for HTTP requests. A signature made for one domain never verifies in the
//! other, nor as a transaction (transactions use other contexts).
//!
//! Rotating profiles (4, 6, 8) are refused: their current key lives in chain state and
//! changes with every transaction, so an off-chain verifier could not check it.

use alloc::vec::Vec;

use crate::{falcon, mldsa};

pub const PROOF_VERSION: u8 = 1;
/// Context of signed messages (`wallet sign` / `verify`).
pub const MESSAGE_DOMAIN: &[u8] = b"silt/msg/v1";
/// Context of signed HTTP requests (`http_auth`).
pub const HTTP_DOMAIN: &[u8] = b"silt/http/v1";

/// Public-key and signature lengths of a profile that can sign off-chain.
pub const fn lengths(profile: u8) -> Option<(usize, usize)> {
    match profile {
        mldsa::FIXED_ALGORITHM => Some((mldsa::PUBLIC_KEY_LEN, mldsa::SIGNATURE_LEN)),
        falcon::FIXED_ALGORITHM_512 => Some((falcon::PUBLIC_KEY_LEN_512, falcon::SIGNATURE_LEN_512)),
        falcon::FIXED_ALGORITHM_1024 => {
            Some((falcon::PUBLIC_KEY_LEN_1024, falcon::SIGNATURE_LEN_1024))
        }
        _ => None,
    }
}

fn domain_ok(domain: &[u8]) -> bool {
    domain == MESSAGE_DOMAIN || domain == HTTP_DOMAIN
}

/// The account id a fixed profile's public key controls.
pub fn account_of(profile: u8, public_key: &[u8]) -> Option<[u8; 32]> {
    let initial_commitment = match profile {
        mldsa::FIXED_ALGORITHM => {
            let pk: &mldsa::PublicKeyBytes = public_key.try_into().ok()?;
            mldsa::commitment(pk)
        }
        falcon::FIXED_ALGORITHM_512 | falcon::FIXED_ALGORITHM_1024 => {
            falcon::commitment(profile, public_key).ok()?
        }
        _ => return None,
    };
    let descriptor = mldsa::Descriptor {
        version: mldsa::VERSION,
        algorithm: profile,
        initial_commitment,
    };
    Some(mldsa::account_id(&descriptor))
}

/// Split a proof into (profile, public key, signature), checking its exact length.
pub fn parse(proof: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&version, rest) = proof.split_first()?;
    let (&profile, rest) = rest.split_first()?;
    let (pk_len, sig_len) = lengths(profile)?;
    if version != PROOF_VERSION || rest.len() != pk_len + sig_len {
        return None;
    }
    let (public_key, signature) = rest.split_at(pk_len);
    Some((profile, public_key, signature))
}

/// Does `proof` show that `account` signed `message` in `domain`?
pub fn verify(domain: &[u8], account: &[u8; 32], message: &[u8], proof: &[u8]) -> bool {
    if !domain_ok(domain) {
        return false;
    }
    let Some((profile, public_key, signature)) = parse(proof) else {
        return false;
    };
    if account_of(profile, public_key).as_ref() != Some(account) {
        return false;
    }
    match profile {
        mldsa::FIXED_ALGORITHM => {
            let (Ok(pk), Ok(sig)) = (
                <&mldsa::PublicKeyBytes>::try_from(public_key),
                <&mldsa::SignatureBytes>::try_from(signature),
            ) else {
                return false;
            };
            mldsa::verify_message(pk, message, domain, sig)
        }
        _ => falcon::verify_message(profile, public_key, message, domain, signature),
    }
}

/// Sign `message` in `domain` with the signing seed of a fixed profile (the wallet's derived
/// transaction seed, not the master seed). `randomness`: fresh CSPRNG output, or zero.
#[cfg(feature = "signing")]
pub fn sign(
    profile: u8,
    signing_seed: &[u8; 32],
    domain: &[u8],
    message: &[u8],
    randomness: &[u8; 32],
) -> Result<Vec<u8>, &'static str> {
    if !domain_ok(domain) {
        return Err("unknown off-chain signature domain");
    }
    let (public_key, signature) = match profile {
        mldsa::FIXED_ALGORITHM => {
            let pk = mldsa::public_key_from_seed(signing_seed)?;
            let sig = mldsa::sign_message(signing_seed, message, domain, randomness)?;
            (pk.to_vec(), sig.to_vec())
        }
        falcon::FIXED_ALGORITHM_512 | falcon::FIXED_ALGORITHM_1024 => (
            falcon::public_key_from_seed(profile, signing_seed)?,
            falcon::sign_message(profile, signing_seed, message, domain, randomness)?,
        ),
        _ => return Err("only fixed ML-DSA-65 and Falcon accounts sign off-chain"),
    };
    let mut proof = Vec::with_capacity(2 + public_key.len() + signature.len());
    proof.extend_from_slice(&[PROOF_VERSION, profile]);
    proof.extend_from_slice(&public_key);
    proof.extend_from_slice(&signature);
    Ok(proof)
}

#[cfg(all(test, feature = "signing"))]
mod tests {
    use super::*;

    fn fixed(profile: u8) -> ([u8; 32], [u8; 32]) {
        for attempt in 0u32..256 {
            let mut seed = [9; 32];
            seed[..4].copy_from_slice(&attempt.to_le_bytes());
            let pk = match profile {
                mldsa::FIXED_ALGORITHM => mldsa::public_key_from_seed(&seed).unwrap().to_vec(),
                _ => falcon::public_key_from_seed(profile, &seed).unwrap(),
            };
            let account = account_of(profile, &pk).unwrap();
            if mldsa::rejects_legacy_public_keys(&account) {
                return (seed, account);
            }
        }
        panic!("no key")
    }

    #[test]
    fn every_fixed_profile_signs_and_verifies_in_its_domain_only() {
        for profile in [5, 7, 9] {
            let (seed, account) = fixed(profile);
            let proof = sign(profile, &seed, MESSAGE_DOMAIN, b"hello", &[0; 32]).unwrap();
            let (pk_len, sig_len) = lengths(profile).unwrap();
            assert_eq!(proof.len(), 2 + pk_len + sig_len);
            assert!(verify(MESSAGE_DOMAIN, &account, b"hello", &proof));
            assert!(!verify(HTTP_DOMAIN, &account, b"hello", &proof), "cross-domain");
            assert!(!verify(MESSAGE_DOMAIN, &account, b"hellO", &proof), "message");
            assert!(!verify(MESSAGE_DOMAIN, &[1; 32], b"hello", &proof), "account");
            let mut bad = proof.clone();
            *bad.last_mut().unwrap() ^= 1;
            assert!(!verify(MESSAGE_DOMAIN, &account, b"hello", &bad), "signature");
            let mut wrong_version = proof.clone();
            wrong_version[0] = 2;
            assert!(!verify(MESSAGE_DOMAIN, &account, b"hello", &wrong_version));
            assert!(!verify(b"silt/other/v1", &account, b"hello", &proof));
        }
    }

    #[test]
    fn rotating_profiles_and_unknown_domains_are_refused() {
        for profile in [4, 6, 8, 11] {
            assert!(sign(profile, &[1; 32], MESSAGE_DOMAIN, b"x", &[0; 32]).is_err());
            assert!(lengths(profile).is_none());
        }
        assert!(sign(5, &[1; 32], b"bittensor", b"x", &[0; 32]).is_err());
    }
}
