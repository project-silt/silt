//! A self-contained, network-independent `silt_` address for hashed and post-quantum
//! accounts (every v2 account; Silt v1 accounts keep only their `5…` address).
//! Only the 104-character post-quantum form exists on Silt (SA-H1, Dec 11).
//!
//! The descriptor reveals only the initial commitment, never a signing key.
//! The checksum detects transcription errors; it does not authenticate a sender.
//! The payload contains only the descriptor; registration is independent per chain.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use codec::Decode;
use sp_core::hashing::blake2_256;
use subtensor_hashed::Descriptor;

#[cfg(test)]
use super::CRYPTO_MLDSA65_FIXED;
use super::{crypto_err, is_fixed_pq_crypto, Keypair};
use crate::error::CoreError;

/// Silt receiving prefix (was Bittensor's `tao_`). Not part of the checksum input.
const PREFIX: &str = "silt_";
const CHECKSUM_LEN: usize = 8;
const MLDSA_ENCODED_BODY_LEN: usize = 99;

/// Every `silt_` address is the 104-character post-quantum form (profiles 4-9).
///
/// SA-H1 (Dec 11): Bittensor's 61-character classical form (a 34-byte sr25519/ed25519
/// hashed descriptor, checksum domain `silt/hashed/v1/receiving`) names an account that
/// only a classical key can authorize, and Silt accepts no classical signers, so funds
/// sent there are lost. It is neither encoded nor accepted.
const NOT_A_SILT_ADDRESS: &str =
    "That's an address on another network. Ask for their Silt address instead.";

/// Encode a public post-quantum descriptor without a network field; addresses work on
/// every chain and do not change the account's identity. Classical hashed descriptors
/// (sr25519/ed25519) are refused: those accounts can never spend on Silt.
pub fn encode_hashed_receiving_address(descriptor: &[u8]) -> Result<String, CoreError> {
    if descriptor.first() == Some(&subtensor_hashed::mldsa::VERSION) {
        return encode_mldsa_receiving_address(descriptor);
    }
    let mut input = descriptor;
    if Descriptor::decode(&mut input).is_ok() {
        return Err(crypto_err(
            "classical hashed accounts can't spend on Silt and have no silt_ address",
        ));
    }
    Err(crypto_err("invalid post-quantum receiving descriptor"))
}

/// Decode a `silt_` address into its public descriptor. Only the 104-character form is
/// accepted; the 61-character classical form is not a Silt address.
pub fn decode_hashed_receiving_address(address: &str) -> Result<Vec<u8>, CoreError> {
    if address.starts_with(PREFIX) && address.len() == PREFIX.len() + MLDSA_ENCODED_BODY_LEN {
        return decode_mldsa_receiving_address(address);
    }
    if address.starts_with(PREFIX) && address.len() == CLASSICAL_ADDRESS_LEN {
        return Err(crypto_err(NOT_A_SILT_ADDRESS));
    }
    decode_mldsa_receiving_address(address)
}

/// Length of the refused 61-character classical form (kept only to name it in errors).
const CLASSICAL_ADDRESS_LEN: usize = 61;

impl Keypair {
    /// The account's `silt_` address (Lee, Dec 11: every v2 account has one), without
    /// exposing a signing key. Fixed profiles use the same encoding as rotating ones.
    ///
    /// A fixed key restored from its `5…` address alone (watch-only, no descriptor) cannot
    /// rebuild its descriptor, so it keeps the `5…` address; both forms are the same
    /// account and both are accepted everywhere.
    pub fn hashed_receiving_address(&self) -> Result<String, CoreError> {
        if !super::is_pq_crypto(self.crypto_type()) {
            return Err(crypto_err(
                "only post-quantum accounts have a silt_ address on Silt",
            ));
        }
        if is_fixed_pq_crypto(self.crypto_type()) {
            return match self.authorization_descriptor() {
                Ok(descriptor) => encode_mldsa_receiving_address(&descriptor),
                Err(_) => Ok(self.ss58_address()),
            };
        }
        encode_hashed_receiving_address(&self.authorization_descriptor()?)
    }
}

/// Convert a `silt_` address to the `5…` (SS58, prefix 42) address of the same account.
///
/// Payments always go to this account; the `silt_` form only carries the public
/// descriptor and a checksum. Accepts the 104-character form only (rotating and fixed
/// ML-DSA-65 and Falcon, profiles 4-9). v1 accounts have no `silt_` form, and the
/// 61-character classical form is refused (SA-H1).
pub fn silt_address_to_ss58(address: &str) -> Result<String, CoreError> {
    if !address.starts_with(PREFIX) {
        return Err(crypto_err("a Silt address in this form starts with silt_"));
    }
    let descriptor = decode_hashed_receiving_address(address)?;
    let public = Keypair::from_hashed_descriptor(&descriptor, super::DEFAULT_SS58_FORMAT)?;
    Ok(public.ss58_address())
}

fn mldsa_checksum(descriptor: &[u8]) -> [u8; CHECKSUM_LEN] {
    let mut bytes = b"silt/ms/v2/receiving".to_vec();
    bytes.extend_from_slice(descriptor);
    let mut checksum = [0; CHECKSUM_LEN];
    checksum.copy_from_slice(&blake2_256(&bytes)[..CHECKSUM_LEN]);
    checksum
}

/// Refusal for a fixed (5/7/9) descriptor whose account an Ed25519 or Sr25519 key could
/// authorize: the descriptor-level form of `Header::is_valid_stateless` (which needs the
/// public key, not carried by a `silt_` address).
const CLASSICAL_POINT_ACCOUNT: &str =
    "fixed post-quantum account could be signed by a classical key; not a Silt address";

/// True for a supported fixed-profile descriptor whose account decompresses as an
/// Edwards or Ristretto point (curve25519-dalek, as the runtime checks it).
fn stateless_account_is_classical_point(descriptor: &[u8]) -> bool {
    if descriptor.len() != subtensor_hashed::mldsa::Descriptor::ENCODED_LEN {
        return false;
    }
    let mut initial_commitment = [0u8; 64];
    initial_commitment.copy_from_slice(&descriptor[2..]);
    let parsed = subtensor_hashed::mldsa::Descriptor {
        version: descriptor[0],
        algorithm: descriptor[1],
        initial_commitment,
    };
    parsed.is_supported()
        && parsed.is_stateless()
        && !subtensor_hashed::mldsa::rejects_legacy_public_keys(
            &subtensor_hashed::mldsa::account_id(&parsed),
        )
}

fn is_legacy_profile(descriptor: &[u8]) -> bool {
    descriptor.len() == subtensor_hashed::mldsa::Descriptor::ENCODED_LEN
        && descriptor[0] == subtensor_hashed::mldsa::VERSION
        && descriptor[1] == subtensor_hashed::mldsa::LEGACY_ALGORITHM
}

/// Every post-quantum account profile has a `silt_` address: the 66-byte descriptor plus
/// its checksum in the `silt/ms/v2/receiving` domain (rotating and fixed ML-DSA-65 and
/// Falcon alike), 104 characters. The Silt v1 profile (11) has none: a v1 account's ID
/// is not derivable from a descriptor, so it keeps its `5…` address.
pub fn encode_mldsa_receiving_address(descriptor: &[u8]) -> Result<String, CoreError> {
    if is_legacy_profile(descriptor) {
        return Err(crypto_err(
            "v1 accounts have no silt_ address; use their address that starts with 5",
        ));
    }
    if stateless_account_is_classical_point(descriptor) {
        return Err(crypto_err(CLASSICAL_POINT_ACCOUNT));
    }
    // Version, profile 4-9 and a non-zero commitment, plus the fixed profiles' curve
    // check again (mldsa::Descriptor::from_bytes, as the runtime does).
    subtensor_hashed::mldsa::Descriptor::from_bytes(descriptor)
        .map_err(|_| crypto_err("invalid post-quantum receiving descriptor"))?;
    let mut body = descriptor.to_vec();
    body.extend_from_slice(&mldsa_checksum(descriptor));
    Ok(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(body)))
}

pub fn decode_mldsa_receiving_address(address: &str) -> Result<Vec<u8>, CoreError> {
    let encoded = address
        .strip_prefix(PREFIX)
        .ok_or_else(|| crypto_err("unsupported post-quantum receiving prefix"))?;
    if encoded.len() != MLDSA_ENCODED_BODY_LEN {
        return Err(crypto_err(
            "post-quantum receiving payload must be exactly 99 characters",
        ));
    }
    let body = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| crypto_err("invalid post-quantum receiving encoding"))?;
    if body.len() != 74 || URL_SAFE_NO_PAD.encode(&body) != encoded {
        return Err(crypto_err("noncanonical post-quantum receiving address"));
    }
    let descriptor = &body[..66];
    if body[66..] != mldsa_checksum(descriptor) {
        return Err(crypto_err("post-quantum receiving checksum mismatch"));
    }
    if is_legacy_profile(descriptor) {
        return Err(crypto_err("v1 accounts have no silt_ address"));
    }
    if stateless_account_is_classical_point(descriptor) {
        return Err(crypto_err(CLASSICAL_POINT_ACCOUNT));
    }
    // Version, profile 4-9 and a non-zero commitment, plus the fixed profiles' curve
    // check again (mldsa::Descriptor::from_bytes, as the runtime does).
    subtensor_hashed::mldsa::Descriptor::from_bytes(descriptor)
        .map_err(|_| crypto_err("invalid post-quantum receiving descriptor"))?;
    Ok(descriptor.to_vec())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use codec::Encode;
    use subtensor_hashed::{Scheme, VERSION};

    use super::*;
    use crate::keys::{CRYPTO_HASHED, CRYPTO_SR25519, DEFAULT_SS58_FORMAT};

    /// A classical sr25519 hashed descriptor (scheme 1), as Bittensor encodes it.
    fn classical_descriptor() -> Vec<u8> {
        Descriptor {
            version: VERSION,
            scheme: Scheme::Sr25519,
            initial_commitment: [7; 32],
        }
        .encode()
    }

    /// Bittensor's 61-character form, built independently (checksum domain
    /// `silt/hashed/v1/receiving`), so tests can prove Silt refuses it.
    fn classical_envelope(payload: &[u8]) -> String {
        let mut input = b"silt/hashed/v1/receiving".to_vec();
        input.extend_from_slice(payload);
        let mut body = payload.to_vec();
        body.extend_from_slice(&blake2_256(&input)[..CHECKSUM_LEN]);
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(body))
    }

    #[test]
    fn fixed_mldsa_has_a_silt_address_with_the_rotating_encoding() {
        // Lee, Dec 11 (option A): every v2 account has a silt_ address.
        let key = Keypair::from_seed(&[7; 32], CRYPTO_MLDSA65_FIXED).unwrap();
        let descriptor = key.mldsa_descriptor().unwrap();
        let address = encode_mldsa_receiving_address(&descriptor).unwrap();
        let mut body = descriptor.clone();
        body.extend_from_slice(&mldsa_checksum(&descriptor));
        assert_eq!(address, format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(&body)));
        assert_eq!(address.len(), 104);
        assert_eq!(key.hashed_receiving_address().unwrap(), address);
        assert_eq!(decode_mldsa_receiving_address(&address).unwrap(), descriptor);
        assert_eq!(decode_hashed_receiving_address(&address).unwrap(), descriptor);
        // Payments go to the 5… account.
        assert_eq!(silt_address_to_ss58(&address).unwrap(), key.ss58_address());
        for prefix in ["tao_", "bth2_"] {
            let raw = format!("{prefix}{}", URL_SAFE_NO_PAD.encode(&body));
            assert!(decode_mldsa_receiving_address(&raw).is_err());
        }
        let public = Keypair::from_mldsa_descriptor(&descriptor, 0).unwrap();
        assert_eq!(public.hashed_receiving_address().unwrap(), address);
        // A watch-only key from the 5… address alone has no descriptor: it keeps 5….
        let watch =
            Keypair::new(Some(&key.ss58_address()), None, CRYPTO_MLDSA65_FIXED, 42).unwrap();
        assert_eq!(watch.hashed_receiving_address().unwrap(), key.ss58_address());
    }

    #[test]
    fn legacy_v1_profile_has_no_silt_address() {
        let key = Keypair::from_seed(&[7; 32], CRYPTO_MLDSA65_FIXED).unwrap();
        let mut descriptor = key.mldsa_descriptor().unwrap();
        descriptor[1] = subtensor_hashed::mldsa::LEGACY_ALGORITHM;
        assert!(encode_mldsa_receiving_address(&descriptor).is_err());
        assert!(encode_hashed_receiving_address(&descriptor).is_err());
        let mut body = descriptor.clone();
        body.extend_from_slice(&mldsa_checksum(&descriptor));
        let address = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(&body));
        assert!(decode_mldsa_receiving_address(&address).is_err());
        assert!(decode_hashed_receiving_address(&address).is_err());
        assert!(silt_address_to_ss58(&address).is_err());
    }

    #[test]
    fn invalid_stateless_descriptor_is_rejected_with_a_valid_checksum() {
        // A fixed descriptor whose derived account decodes as an Ed25519/Ristretto point
        // could be authorized by a classical key: never encode or accept it.
        let mut found = false;
        for value in 0u8..=255 {
            let descriptor = subtensor_hashed::mldsa::Descriptor {
                version: subtensor_hashed::mldsa::VERSION,
                algorithm: subtensor_hashed::mldsa::FIXED_ALGORITHM,
                initial_commitment: [value; 64],
            };
            if subtensor_hashed::mldsa::rejects_legacy_public_keys(
                &subtensor_hashed::mldsa::account_id(&descriptor),
            ) {
                continue;
            }
            found = true;
            let bytes = descriptor.encode();
            assert!(encode_mldsa_receiving_address(&bytes).is_err());
            let mut body = bytes.clone();
            body.extend_from_slice(&mldsa_checksum(&bytes));
            let address = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(&body));
            assert!(decode_mldsa_receiving_address(&address).is_err());
        }
        assert!(found);
    }

    #[test]
    fn silt_address_to_ss58_matches_every_profile_and_refuses_other_input() {
        for crypto_type in [
            crate::keys::CRYPTO_MLDSA65,
            CRYPTO_MLDSA65_FIXED,
            crate::keys::CRYPTO_FALCON512,
            crate::keys::CRYPTO_FALCON512_HASHED,
            crate::keys::CRYPTO_FALCON1024,
            crate::keys::CRYPTO_FALCON1024_HASHED,
        ] {
            let key = Keypair::from_seed(&[23; 32], crypto_type).unwrap();
            let address = key.hashed_receiving_address().unwrap();
            assert!(address.starts_with(PREFIX), "{crypto_type}");
            assert_eq!(silt_address_to_ss58(&address).unwrap(), key.ss58_address());
        }
        let key = Keypair::from_seed(&[23; 32], CRYPTO_MLDSA65_FIXED).unwrap();
        assert!(silt_address_to_ss58(&key.ss58_address()).is_err());
        let address = key.hashed_receiving_address().unwrap();
        assert!(silt_address_to_ss58(&address.replacen("silt_", "tao_", 1)).is_err());
    }

    // ---- Shared vectors: sdk/bittensor-core/tests/vectors/silt_addresses.json ----
    //
    // Silt Wallet and siltapp copy this file to pin their ports. It is generated here, in
    // Rust, with this crate and curve25519-dalek (the crate the runtime uses):
    //   cargo test -p bittensor-core --lib write_shared_silt_address_vectors -- --ignored
    // and checked by `shared_silt_address_vectors` on every run.

    const VECTORS_PATH: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/vectors/silt_addresses.json"
    );

    const VECTOR_PROFILES: [(u8, u8, &str); 6] = [
        (4, crate::keys::CRYPTO_MLDSA65, "ML-DSA-65 rotating"),
        (5, CRYPTO_MLDSA65_FIXED, "ML-DSA-65 fixed"),
        (6, crate::keys::CRYPTO_FALCON512_HASHED, "Falcon-512 rotating"),
        (7, crate::keys::CRYPTO_FALCON512, "Falcon-512 fixed"),
        (8, crate::keys::CRYPTO_FALCON1024_HASHED, "Falcon-1024 rotating"),
        (9, crate::keys::CRYPTO_FALCON1024, "Falcon-1024 fixed"),
    ];

    /// The expected decode result, by name: "accept" or the refusal.
    fn decode_result(address: &str) -> &'static str {
        let error = match decode_hashed_receiving_address(address) {
            Ok(_) => return "accept",
            Err(error) => error.to_string(),
        };
        if error.contains("another network") {
            "refuse:not_a_silt_address"
        } else if error.contains("classical key") {
            "refuse:fixed_account_is_curve_point"
        } else if error.contains("v1 accounts") {
            "refuse:v1_account"
        } else if error.contains("checksum") {
            "refuse:checksum"
        } else if error.contains("invalid post-quantum receiving descriptor") {
            "refuse:invalid_descriptor"
        } else if error.contains("99 characters") {
            "refuse:length"
        } else if error.contains("prefix") {
            "refuse:prefix"
        } else if error.contains("noncanonical") || error.contains("encoding") {
            "refuse:encoding"
        } else {
            "refuse:other"
        }
    }

    fn silt_from(descriptor: &[u8]) -> String {
        let mut body = descriptor.to_vec();
        body.extend_from_slice(&mldsa_checksum(descriptor));
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(body))
    }

    fn flip(address: &str, index: usize) -> String {
        let mut bytes = address.as_bytes().to_vec();
        bytes[index] = if bytes[index] == b'A' { b'B' } else { b'A' };
        String::from_utf8(bytes).unwrap()
    }

    fn edwards(account: &[u8; 32]) -> bool {
        curve25519_dalek::edwards::CompressedEdwardsY(*account)
            .decompress()
            .is_some()
    }

    fn ristretto(account: &[u8; 32]) -> bool {
        curve25519_dalek::ristretto::CompressedRistretto(*account)
            .decompress()
            .is_some()
    }

    /// 2^255 - 19, little-endian.
    fn field_p() -> [u8; 32] {
        let mut p = [0xff; 32];
        p[0] = 0xed;
        p[31] = 0x7f;
        p
    }

    fn add_le(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
        let mut out = [0; 32];
        let mut carry = 0u16;
        for i in 0..32 {
            let sum = a[i] as u16 + b[i] as u16 + carry;
            out[i] = sum as u8;
            carry = sum >> 8;
        }
        assert_eq!(carry, 0);
        out
    }

    fn le_u64(value: u64) -> [u8; 32] {
        let mut out = [0; 32];
        out[..8].copy_from_slice(&value.to_le_bytes());
        out
    }

    fn build_shared_vectors() -> serde_json::Value {
        use serde_json::json;
        let mut accounts = vec![];
        for (profile, crypto_type, name) in VECTOR_PROFILES {
            let mut ordered = [0u8; 32];
            for (i, byte) in ordered.iter_mut().enumerate() {
                *byte = i as u8;
            }
            for seed in [[7u8; 32], ordered] {
                let key = Keypair::from_seed(&seed, crypto_type).unwrap();
                let descriptor = key.authorization_descriptor().unwrap();
                assert_eq!(descriptor[1], profile, "{name}");
                accounts.push(json!({
                    "profile": profile,
                    "name": name,
                    "crypto_type": crypto_type,
                    "seed": hex::encode(seed),
                    "descriptor": hex::encode(&descriptor),
                    "account": hex::encode(key.public_key_bytes()),
                    "ss58": key.ss58_address(),
                    "silt": key.hashed_receiving_address().unwrap(),
                }));
            }
        }
        let fixed = Keypair::from_seed(&[7; 32], CRYPTO_MLDSA65_FIXED).unwrap();
        let fixed_descriptor = fixed.authorization_descriptor().unwrap();
        let fixed_silt = fixed.hashed_receiving_address().unwrap();

        let mut v1 = fixed_descriptor.clone();
        v1[1] = subtensor_hashed::mldsa::LEGACY_ALGORITHM;
        let v1_silt = silt_from(&v1);
        let v1_accounts = vec![json!({
            "profile": 11,
            "name": "Silt v1 (legacy ML-DSA-65)",
            "note": "v1 accounts keep their 5… address; no silt_ form is ever made or accepted",
            "descriptor": hex::encode(&v1),
            "silt_that_must_be_refused": v1_silt,
            "expect": decode_result(&v1_silt),
        })];

        let mut bad = vec![];
        let mut push = |case: String, address: String| {
            let expect = decode_result(&address);
            bad.push(json!({ "case": case, "address": address, "expect": expect }));
        };
        push("typo in a fixed ML-DSA silt_ address".into(), flip(&fixed_silt, 40));
        push(
            "typo in the checksum".into(),
            flip(&fixed_silt, fixed_silt.len() - 3),
        );
        let mut relabeled = fixed_descriptor.clone();
        relabeled[1] = subtensor_hashed::mldsa::ALGORITHM;
        let mut body = relabeled.clone();
        body.extend_from_slice(&mldsa_checksum(&fixed_descriptor));
        push(
            "fixed descriptor relabeled rotating (5->4), checksum not updated".into(),
            format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(body)),
        );
        let mut classical_domain = b"silt/hashed/v1/receiving".to_vec();
        classical_domain.extend_from_slice(&fixed_descriptor);
        let mut body = fixed_descriptor.clone();
        body.extend_from_slice(&blake2_256(&classical_domain)[..CHECKSUM_LEN]);
        push(
            "fixed descriptor with the classical checksum domain (silt/hashed/v1/receiving)".into(),
            format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(body)),
        );
        push("tao_ spelling".into(), fixed_silt.replacen("silt_", "tao_", 1));
        push("upper-case prefix".into(), fixed_silt.replacen("silt_", "SILT_", 1));
        push(
            "one character short".into(),
            fixed_silt[..fixed_silt.len() - 1].to_string(),
        );
        push("leading space".into(), format!(" {fixed_silt}"));
        for profile in [
            subtensor_hashed::mldsa::FIXED_ALGORITHM,
            subtensor_hashed::falcon::FIXED_ALGORITHM_512,
            subtensor_hashed::falcon::FIXED_ALGORITHM_1024,
        ] {
            let (value, descriptor) = (1u8..=255)
                .map(|value| {
                    let mut descriptor = vec![subtensor_hashed::mldsa::VERSION, profile];
                    descriptor.extend_from_slice(&[value; 64]);
                    (value, descriptor)
                })
                .find(|(_, descriptor)| stateless_account_is_classical_point(descriptor))
                .unwrap();
            push(
                format!(
                    "fixed profile {profile} descriptor whose account is a curve point \
                     (commitment [{value}; 64]), valid checksum"
                ),
                silt_from(&descriptor),
            );
        }
        for (scheme, label) in [(1u8, "sr25519"), (3, "ed25519")] {
            let mut descriptor = vec![1u8, scheme];
            descriptor.extend_from_slice(&[7; 32]);
            let mut input = b"silt/hashed/v1/receiving".to_vec();
            input.extend_from_slice(&descriptor);
            let mut body = descriptor.clone();
            body.extend_from_slice(&blake2_256(&input)[..CHECKSUM_LEN]);
            push(
                format!("61-character classical {label} hashed form: not a Silt address"),
                format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(body)),
            );
        }
        let mut zero = vec![
            subtensor_hashed::mldsa::VERSION,
            subtensor_hashed::mldsa::FIXED_ALGORITHM,
        ];
        zero.extend_from_slice(&[0; 64]);
        push("zero commitment (fixed ML-DSA)".into(), silt_from(&zero));
        // A valid checksum on another account: accepted, but it is a different account.
        let relabeled_silt = silt_from(&relabeled);
        bad.push(json!({
            "case": "fixed descriptor relabeled rotating (5->4) with a valid checksum: a different account",
            "address": relabeled_silt,
            "expect": decode_result(&relabeled_silt),
            "ss58": silt_address_to_ss58(&relabeled_silt).unwrap(),
            "not_ss58": fixed.ss58_address(),
        }));

        let p = field_p();
        let basepoint =
            curve25519_dalek::constants::RISTRETTO_BASEPOINT_COMPRESSED.to_bytes();
        let mut x0_sign = le_u64(1);
        x0_sign[31] |= 0x80;
        let ristretto_only = (0u64..)
            .step_by(2)
            .map(le_u64)
            .find(|s| ristretto(s) && !edwards(s))
            .unwrap();
        let neither = (0u8..=255)
            .map(|v| [v; 32])
            .find(|a| !edwards(a) && !ristretto(a))
            .unwrap();
        let curve_cases: Vec<(String, [u8; 32])> = vec![
            ("identity (y = 1)".into(), le_u64(1)),
            ("x = 0 with the sign bit set (y = 1, top bit 1)".into(), x0_sign),
            ("non-canonical y = p + 1 (reduces to 1)".into(), add_le(&p, &le_u64(1))),
            ("non-canonical y = p, also a non-canonical Ristretto s = p".into(), p),
            ("y = p - 1 (x = 0, y = -1)".into(), {
                let mut v = p;
                v[0] -= 1;
                v
            }),
            ("all 0xff (non-canonical y >= p)".into(), [0xff; 32]),
            ("Ristretto basepoint".into(), basepoint),
            (
                "non-canonical Ristretto s = basepoint s + p".into(),
                add_le(&basepoint, &p),
            ),
            (
                "Ristretto only: first even s that is a Ristretto point but not Edwards".into(),
                ristretto_only,
            ),
            ("on neither curve: first [v; 32]".into(), neither),
            (
                "a real fixed ML-DSA-65 account (not a point)".into(),
                fixed.public_key_bytes(),
            ),
        ];
        let curve_check: Vec<_> = curve_cases
            .into_iter()
            .map(|(case, account)| {
                json!({
                    "case": case,
                    "account": hex::encode(account),
                    "edwards": edwards(&account),
                    "ristretto": ristretto(&account),
                    "classical_point":
                        !subtensor_hashed::mldsa::rejects_legacy_public_keys(&account),
                })
            })
            .collect();

        json!({
            "about": "Silt address vectors (Lee, Dec 11: every v2 account has a silt_ address). \
                seed -> 5… (SS58 prefix 42) -> silt_ for every post-quantum profile 4-9. \
                silt_ = 'silt_' + base64url-no-pad(66-byte descriptor || \
                blake2b-256('silt/ms/v2/receiving' || descriptor)[:8]), 104 characters, the same \
                for rotating and fixed profiles; it is the only silt_ form (the 61-character \
                classical form is not a Silt address, SA-H1). A fixed profile (5/7/9) is refused \
                when its account decompresses as an Edwards or Ristretto point (curve_check, as \
                curve25519-dalek 4.1.3 decides it). Payments go to the 5… account; both forms are \
                accepted. Profile 11 (Silt v1) has no silt_ form. expect: 'accept' or \
                'refuse:<reason>'.",
            "generated_by": "bittensor-core receiving.rs write_shared_silt_address_vectors \
                (Rust, curve25519-dalek); checked by shared_silt_address_vectors",
            "accounts": accounts,
            "v1_accounts": v1_accounts,
            "bad": bad,
            "curve_check": curve_check,
        })
    }

    #[test]
    #[ignore = "regenerates tests/vectors/silt_addresses.json"]
    fn write_shared_silt_address_vectors() {
        let mut text = serde_json::to_string_pretty(&build_shared_vectors()).unwrap();
        text.push('\n');
        std::fs::write(VECTORS_PATH, text).unwrap();
    }

    #[test]
    fn shared_silt_address_vectors() {
        let raw = include_str!("../../tests/vectors/silt_addresses.json");
        let stored: serde_json::Value = serde_json::from_str(raw).unwrap();
        assert_eq!(
            stored,
            build_shared_vectors(),
            "regenerate: cargo test -p bittensor-core --lib write_shared_silt_address_vectors -- --ignored"
        );
        for case in stored["accounts"].as_array().unwrap() {
            let silt = case["silt"].as_str().unwrap();
            assert_eq!(decode_result(silt), "accept", "{case}");
            assert_eq!(silt.len(), 104);
            assert_eq!(silt_address_to_ss58(silt).unwrap(), case["ss58"].as_str().unwrap());
        }
        let expected = [
            "refuse:checksum",
            "refuse:checksum",
            "refuse:checksum",
            "refuse:checksum",
            "refuse:prefix",
            "refuse:prefix",
            "refuse:length",
            "refuse:prefix",
            "refuse:fixed_account_is_curve_point",
            "refuse:fixed_account_is_curve_point",
            "refuse:fixed_account_is_curve_point",
            "refuse:not_a_silt_address",
            "refuse:not_a_silt_address",
            "refuse:invalid_descriptor",
            "accept",
        ];
        let bad = stored["bad"].as_array().unwrap();
        assert_eq!(bad.len(), expected.len());
        for (case, expect) in bad.iter().zip(expected) {
            assert_eq!(case["expect"], expect, "{case}");
        }
        assert_eq!(stored["v1_accounts"][0]["expect"], "refuse:v1_account");
        let curve = stored["curve_check"].as_array().unwrap();
        // dalek accepts x = 0 with the sign bit set and a non-canonical y; Ristretto
        // refuses every s >= p. Ports must match these exactly.
        for index in [0, 1, 2, 3, 4, 5] {
            assert_eq!(curve[index]["edwards"], true, "{}", curve[index]);
        }
        for index in [3, 5, 7] {
            assert_eq!(curve[index]["ristretto"], false, "{}", curve[index]);
        }
        assert_eq!(curve[6]["ristretto"], true);
        assert_eq!(curve[8]["edwards"], false);
        assert_eq!(curve[8]["ristretto"], true);
        assert_eq!(curve[9]["classical_point"], false);
        assert_eq!(curve[10]["classical_point"], false);
    }

    #[test]
    fn rotating_profiles_keep_their_scheme_and_account() {
        for crypto_type in [
            crate::keys::CRYPTO_MLDSA65,
            crate::keys::CRYPTO_FALCON512_HASHED,
            crate::keys::CRYPTO_FALCON1024_HASHED,
        ] {
            let key = Keypair::from_seed(&[17; 32], crypto_type).unwrap();
            let descriptor = key.authorization_descriptor().unwrap();
            let address = key.hashed_receiving_address().unwrap();
            assert!(address.starts_with(PREFIX));
            assert_eq!(address.len(), 104);
            assert_eq!(decode_hashed_receiving_address(&address).unwrap(), descriptor);
            let restored =
                Keypair::from_hashed_descriptor(&descriptor, DEFAULT_SS58_FORMAT).unwrap();
            assert_eq!(restored.crypto_type(), crypto_type);
            assert_eq!(restored.ss58_address(), key.ss58_address());
            assert_eq!(restored.hashed_receiving_address().unwrap(), address);
        }
    }

    /// SA-H1: the 61-character classical form names an account only a classical key can
    /// authorize; Silt has no classical signers, so it is never made nor accepted.
    #[test]
    fn classical_hashed_form_is_neither_encoded_nor_accepted() {
        let address = classical_envelope(&classical_descriptor());
        assert_eq!(
            address,
            "silt_AQEHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHB5Pe67H0woWt"
        );
        assert_eq!(address.len(), CLASSICAL_ADDRESS_LEN);
        let error = decode_hashed_receiving_address(&address).unwrap_err();
        assert!(error.to_string().contains("another network"), "{error}");
        assert!(decode_mldsa_receiving_address(&address).is_err());
        assert!(silt_address_to_ss58(&address).is_err());
        assert!(encode_hashed_receiving_address(&classical_descriptor()).is_err());
        for crypto_type in [CRYPTO_HASHED, crate::keys::CRYPTO_HASHED_ED25519] {
            let key = Keypair::from_seed(&[17; 32], crypto_type).unwrap();
            assert!(key.hashed_receiving_address().is_err());
            assert!(key.public_only().unwrap().hashed_receiving_address().is_err());
        }
        let classical = Keypair::from_seed(&[17; 32], CRYPTO_SR25519).unwrap();
        assert!(classical.hashed_receiving_address().is_err());
    }

    #[test]
    fn every_payload_and_checksum_byte_is_covered() {
        let key = Keypair::from_seed(&[17; 32], CRYPTO_MLDSA65_FIXED).unwrap();
        let address = key.hashed_receiving_address().unwrap();
        let body = URL_SAFE_NO_PAD
            .decode(address.strip_prefix(PREFIX).unwrap())
            .unwrap();
        for index in 0..body.len() {
            let mut damaged = body.clone();
            damaged[index] ^= 1;
            let encoded = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(damaged));
            assert!(
                decode_hashed_receiving_address(&encoded).is_err(),
                "byte {index} was not protected"
            );
        }
    }

    #[test]
    fn alternate_spellings_padding_and_trailing_data_are_rejected() {
        let key = Keypair::from_seed(&[17; 32], CRYPTO_MLDSA65_FIXED).unwrap();
        let address = key.hashed_receiving_address().unwrap();
        for invalid in [
            address.replacen("silt_", "bth1_", 1),
            address.replacen("silt_", "bth2_", 1),
            address.replacen("silt_", "SILT_", 1),
            address.replacen("silt_", "tao_", 1),
            address.replacen("silt_", "ss58_", 1),
            format!(" {address}"),
            format!("{address}\n"),
            format!("{address}="),
            address[..address.len() - 1].to_string(),
        ] {
            assert!(decode_hashed_receiving_address(&invalid).is_err());
        }
        for replacement in [b' ', b'\n', b'=', b'+', b'/'] {
            let mut invalid = address.as_bytes().to_vec();
            invalid[20] = replacement;
            assert!(
                decode_hashed_receiving_address(std::str::from_utf8(&invalid).unwrap()).is_err()
            );
        }
    }
}
