//! A self-contained, network-independent `silt_` address for hashed and post-quantum
//! accounts (every v2 account; Silt v1 accounts keep only their `5…` address).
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

/// Silt receiving prefix (was Bittensor's `tao_`). Not part of the checksum input, so the
/// checksum math is unchanged; the full string is one character longer (61 classical,
/// 104 ML-DSA/Falcon).
const PREFIX: &str = "silt_";
const DOMAIN: &[u8] = b"silt/hashed/v1/receiving";
const DESCRIPTOR_LEN: usize = 34;
const PAYLOAD_LEN: usize = DESCRIPTOR_LEN;
const CHECKSUM_LEN: usize = 8;
const BODY_LEN: usize = PAYLOAD_LEN + CHECKSUM_LEN;
const ADDRESS_LEN: usize = 61;
const MLDSA_ENCODED_BODY_LEN: usize = 99;

fn validate_descriptor(bytes: &[u8]) -> Result<(), CoreError> {
    if bytes.len() != DESCRIPTOR_LEN {
        return Err(crypto_err(
            "hashed receiving descriptor must be exactly 34 bytes",
        ));
    }
    let mut input = bytes;
    let descriptor = Descriptor::decode(&mut input)
        .map_err(|_| crypto_err("invalid or unsupported hashed receiving descriptor"))?;
    if !input.is_empty() || !descriptor.is_supported() {
        return Err(crypto_err(
            "invalid or unsupported hashed receiving descriptor",
        ));
    }
    Ok(())
}

fn checksum(payload: &[u8]) -> [u8; CHECKSUM_LEN] {
    let mut input = DOMAIN.to_vec();
    input.extend_from_slice(payload);
    let hash = blake2_256(&input);
    let mut checksum = [0; CHECKSUM_LEN];
    checksum.copy_from_slice(&hash[..CHECKSUM_LEN]);
    checksum
}

/// Encode a public descriptor without a network field; addresses work on every chain.
/// This receiving address does not change the account's existing identity.
pub fn encode_hashed_receiving_address(descriptor: &[u8]) -> Result<String, CoreError> {
    if descriptor.first() == Some(&subtensor_hashed::mldsa::VERSION) {
        return encode_mldsa_receiving_address(descriptor);
    }
    validate_descriptor(descriptor)?;
    let mut body = Vec::with_capacity(BODY_LEN);
    body.extend_from_slice(descriptor);
    body.extend_from_slice(&checksum(&body));
    Ok(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(body)))
}

/// Decode a receiving address into its original public descriptor.
pub fn decode_hashed_receiving_address(address: &str) -> Result<Vec<u8>, CoreError> {
    // Both formats share a prefix. Bound the encoded size before decoding, then
    // validate the format-specific descriptor and checksum below.
    if address.starts_with(PREFIX) && address.len() == PREFIX.len() + MLDSA_ENCODED_BODY_LEN {
        return decode_mldsa_receiving_address(address);
    }
    if address.len() != ADDRESS_LEN {
        return Err(crypto_err(
            "hashed receiving address must be exactly 61 characters",
        ));
    }
    let encoded = address
        .strip_prefix(PREFIX)
        .ok_or_else(|| crypto_err("unsupported hashed receiving address prefix"))?;
    let body = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| crypto_err("invalid hashed receiving address encoding"))?;
    if body.len() != BODY_LEN || URL_SAFE_NO_PAD.encode(&body) != encoded {
        return Err(crypto_err("noncanonical hashed receiving address"));
    }
    if body[PAYLOAD_LEN..] != checksum(&body[..PAYLOAD_LEN]) {
        return Err(crypto_err("hashed receiving address checksum mismatch"));
    }
    let descriptor = &body[..PAYLOAD_LEN];
    validate_descriptor(descriptor)?;
    Ok(descriptor.to_vec())
}

impl Keypair {
    /// The account's `silt_` address (Lee, Dec 11: every v2 account has one), without
    /// exposing a signing key. Fixed profiles use the same encoding as rotating ones.
    ///
    /// A fixed key restored from its `5…` address alone (watch-only, no descriptor) cannot
    /// rebuild its descriptor, so it keeps the `5…` address; both forms are the same
    /// account and both are accepted everywhere.
    pub fn hashed_receiving_address(&self) -> Result<String, CoreError> {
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
/// descriptor and a checksum. Accepts every `silt_` form (classical hashed, rotating and
/// fixed ML-DSA-65 and Falcon). v1 accounts have no `silt_` form.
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

/// The descriptor-level form of the stateless validity check (`Header::is_valid_stateless`
/// needs the public key, which a `silt_` address does not carry): a supported fixed
/// profile whose derived account cannot be authorized by an Ed25519 or Sr25519 key.
fn is_valid_stateless_descriptor(descriptor: &subtensor_hashed::mldsa::Descriptor) -> bool {
    descriptor.is_supported()
        && descriptor.is_stateless()
        && subtensor_hashed::mldsa::rejects_legacy_public_keys(&subtensor_hashed::mldsa::account_id(
            descriptor,
        ))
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
    let parsed = subtensor_hashed::mldsa::Descriptor::from_bytes(descriptor)
        .map_err(|_| crypto_err("invalid post-quantum receiving descriptor"))?;
    if parsed.is_stateless() && !is_valid_stateless_descriptor(&parsed) {
        return Err(crypto_err("invalid post-quantum receiving descriptor"));
    }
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
    let parsed = subtensor_hashed::mldsa::Descriptor::from_bytes(descriptor)
        .map_err(|_| crypto_err("invalid post-quantum receiving descriptor"))?;
    if parsed.is_stateless() && !is_valid_stateless_descriptor(&parsed) {
        return Err(crypto_err("invalid post-quantum receiving descriptor"));
    }
    Ok(descriptor.to_vec())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use codec::Encode;
    use subtensor_hashed::{account_id, Scheme, VERSION};

    use super::*;
    use crate::keys::{CRYPTO_HASHED, CRYPTO_SR25519, DEFAULT_SS58_FORMAT};

    fn descriptor() -> Vec<u8> {
        Descriptor {
            version: VERSION,
            scheme: Scheme::Sr25519,
            initial_commitment: [7; 32],
        }
        .encode()
    }

    /// Construct a checksum-valid envelope independently of descriptor checks.
    /// Tests use this to distinguish rejecting unsupported protocol data from
    /// merely detecting an unchanged checksum after accidental damage.
    fn envelope(payload: &[u8]) -> String {
        let mut body = payload.to_vec();
        body.extend_from_slice(&checksum(payload));
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(body))
    }

    #[test]
    fn fixed_vector_matches_independent_blake2b_and_base64_implementation() {
        // Generated with Python hashlib.blake2b(digest_size=32) and
        // base64.urlsafe_b64encode, rather than this codec.
        const EXPECTED: &str = "silt_AQEHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHB5Pe67H0woWt";
        let descriptor = descriptor();
        let address = encode_hashed_receiving_address(&descriptor).unwrap();
        assert_eq!(address, EXPECTED);
        assert_eq!(address.len(), ADDRESS_LEN);
        let decoded_descriptor = decode_hashed_receiving_address(&address).unwrap();
        assert_eq!(decoded_descriptor, descriptor);
        let public =
            Keypair::from_hashed_descriptor(&decoded_descriptor, DEFAULT_SS58_FORMAT).unwrap();
        let parsed = Descriptor::decode(&mut &descriptor[..]).unwrap();
        assert_eq!(public.public_key_bytes(), account_id(&parsed));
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
            CRYPTO_HASHED,
            crate::keys::CRYPTO_HASHED_ED25519,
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

    /// The shared vectors (tests/vectors/silt_addresses.json) that Silt Wallet and
    /// siltapp copy: every profile, plus v1 (no silt_) and the bad cases.
    #[test]
    fn shared_silt_address_vectors() {
        let raw = include_str!("../../tests/vectors/silt_addresses.json");
        let vectors: serde_json::Value = serde_json::from_str(raw).unwrap();
        for case in vectors["accounts"].as_array().unwrap() {
            let crypto_type = case["crypto_type"].as_u64().unwrap() as u8;
            let seed = hex::decode(case["seed"].as_str().unwrap()).unwrap();
            let key = Keypair::from_seed(&seed, crypto_type).unwrap();
            assert_eq!(key.ss58_address(), case["ss58"].as_str().unwrap(), "{case}");
            let silt = case["silt"].as_str().unwrap();
            assert_eq!(key.hashed_receiving_address().unwrap(), silt, "{case}");
            assert_eq!(silt_address_to_ss58(silt).unwrap(), case["ss58"].as_str().unwrap());
            let descriptor = hex::decode(case["descriptor"].as_str().unwrap()).unwrap();
            assert_eq!(key.authorization_descriptor().unwrap(), descriptor, "{case}");
        }
        for case in vectors["v1_accounts"].as_array().unwrap() {
            let descriptor = hex::decode(case["descriptor"].as_str().unwrap()).unwrap();
            assert!(encode_mldsa_receiving_address(&descriptor).is_err(), "{case}");
            let address = case["checksummed_silt_that_must_be_rejected"].as_str().unwrap();
            assert!(decode_hashed_receiving_address(address).is_err(), "{case}");
        }
        for case in vectors["bad"].as_array().unwrap() {
            let address = case["address"].as_str().unwrap();
            match case["expect"].as_str().unwrap() {
                "reject" => assert!(decode_hashed_receiving_address(address).is_err(), "{case}"),
                "other_account" => assert_ne!(
                    silt_address_to_ss58(address).unwrap(),
                    case["not_ss58"].as_str().unwrap(),
                    "{case}"
                ),
                other => panic!("unknown expectation {other}"),
            }
        }
    }

    #[test]
    fn shared_prefix_preserves_each_rotating_scheme_and_account() {
        for crypto_type in [
            CRYPTO_HASHED,
            crate::keys::CRYPTO_HASHED_ED25519,
            crate::keys::CRYPTO_MLDSA65,
        ] {
            let key = Keypair::from_seed(&[17; 32], crypto_type).unwrap();
            let descriptor = key.authorization_descriptor().unwrap();
            let address = key.hashed_receiving_address().unwrap();
            assert!(address.starts_with(PREFIX));
            assert_eq!(
                decode_hashed_receiving_address(&address).unwrap(),
                descriptor
            );
            let restored =
                Keypair::from_hashed_descriptor(&descriptor, DEFAULT_SS58_FORMAT).unwrap();
            assert_eq!(restored.crypto_type(), crypto_type);
            assert_eq!(restored.ss58_address(), key.ss58_address());
            assert_eq!(restored.hashed_receiving_address().unwrap(), address);
            if crypto_type != crate::keys::CRYPTO_MLDSA65 {
                assert_eq!(address.len(), 61);
                assert!(decode_mldsa_receiving_address(&address).is_err());
            } else {
                assert_eq!(address.len(), 104);
            }
        }
    }

    #[test]
    fn every_payload_and_checksum_byte_is_covered() {
        let address = encode_hashed_receiving_address(&descriptor()).unwrap();
        let body = URL_SAFE_NO_PAD
            .decode(address.strip_prefix(PREFIX).unwrap())
            .unwrap();
        for index in 0..BODY_LEN {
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
    fn addresses_are_stable_across_networks_and_rotation() {
        for crypto_type in [CRYPTO_HASHED, crate::keys::CRYPTO_HASHED_ED25519] {
            let key = Keypair::from_seed(&[17; 32], crypto_type).unwrap();
            let address = key.hashed_receiving_address().unwrap();
            assert_eq!(
                key.at_generation(90_001)
                    .unwrap()
                    .hashed_receiving_address()
                    .unwrap(),
                address
            );
            assert_eq!(
                key.public_only()
                    .unwrap()
                    .hashed_receiving_address()
                    .unwrap(),
                address
            );
            assert_eq!(
                decode_hashed_receiving_address(&address).unwrap(),
                key.hashed_descriptor().unwrap()
            );
        }
        let classical = Keypair::from_seed(&[17; 32], CRYPTO_SR25519).unwrap();
        assert!(classical.hashed_receiving_address().is_err());
    }

    #[test]
    fn unsupported_descriptors_are_rejected_even_with_a_valid_checksum() {
        for (offset, replacement) in [(0, 0), (0, 2), (1, 0), (1, 4), (1, 255)] {
            let mut invalid = descriptor();
            invalid[offset] = replacement;
            assert!(encode_hashed_receiving_address(&invalid).is_err());
            assert!(decode_hashed_receiving_address(&envelope(&invalid)).is_err());
        }
        let empty_commitment = Descriptor {
            version: VERSION,
            scheme: Scheme::Sr25519,
            initial_commitment: [0; 32],
        }
        .encode();
        assert!(encode_hashed_receiving_address(&empty_commitment).is_err());
        assert!(decode_hashed_receiving_address(&envelope(&empty_commitment)).is_err());
        for invalid in [vec![], vec![1; 33], vec![1; 35]] {
            assert!(encode_hashed_receiving_address(&invalid).is_err());
        }
    }

    #[test]
    fn alternate_spellings_padding_and_trailing_data_are_rejected() {
        let address = encode_hashed_receiving_address(&descriptor()).unwrap();
        for invalid in [
            address.replacen("silt_", "bth1_", 1),
            address.replacen("silt_", "bth2_", 1),
            address.replacen("silt_", "SILT_", 1),
            address.replacen("silt_", "tao_", 1),
            address.replacen("silt_", "ss58_", 1),
            format!(" {address}"),
            format!("{address}\n"),
            format!("{address}="),
            address[..ADDRESS_LEN - 1].to_string(),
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

    #[test]
    fn unused_network_field_is_not_accepted() {
        for network in [[0; 32], [17; 32]] {
            let mut payload = network.to_vec();
            payload.extend_from_slice(&descriptor());
            assert!(decode_hashed_receiving_address(&envelope(&payload)).is_err());
        }
    }
}
