// Copyright 2026 Silt contributors. MIT, like the rest of litep2p.

//! Unit tests for Silt N1 certificates, bindings, pins and seed files.

use super::*;

const GENESIS_A: [u8; 32] = [0xa1; 32];
const GENESIS_B: [u8; 32] = [0xb2; 32];

fn ml_dsa_key() -> PKey<Private> {
    let mut seed = [0u8; 32];
    rand_bytes(&mut seed).unwrap();
    key_from_seed(&seed).unwrap()
}

fn spki(key: &PKey<Private>) -> Vec<u8> {
    key.public_key_to_der().unwrap()
}

fn peer_of(keypair: &Keypair) -> PeerId {
    PeerId::from_public_key(&PublicKey::Ed25519(keypair.public()))
}

fn cert_der(key: &PKey<Private>, keypair: &Keypair, genesis: &[u8; 32]) -> Vec<u8> {
    build_certificate(key, keypair, genesis, now_unix()).unwrap().to_der().unwrap()
}

#[test]
fn binding_round_trip_and_strict_decode() {
    let keypair = Keypair::generate();
    let binding = Binding {
        genesis: GENESIS_A,
        ed25519_protobuf: PublicKey::Ed25519(keypair.public()).to_protobuf_encoding(),
        signature: vec![7u8; 64],
    };
    let bytes = binding.encode();
    assert_eq!(Binding::decode(&bytes), Some(binding.clone()));

    // trailing byte, short, wrong version, empty, zero key length
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(Binding::decode(&trailing), None);
    assert_eq!(Binding::decode(&bytes[..bytes.len() - 1]), None);
    let mut version = bytes.clone();
    version[0] = 2;
    assert_eq!(Binding::decode(&version), None);
    assert_eq!(Binding::decode(&[]), None);
    let mut zero = vec![BINDING_VERSION];
    zero.extend_from_slice(&GENESIS_A);
    zero.extend_from_slice(&[0, 0]);
    zero.extend_from_slice(&[0u8; 64]);
    assert_eq!(Binding::decode(&zero), None);
}

#[test]
fn certificate_carries_binding_under_oid() {
    let key = ml_dsa_key();
    let keypair = Keypair::generate();
    let der = cert_der(&key, &keypair, &GENESIS_A);
    // OpenSSL's encoding of BINDING_OID equals the constant the parser looks for.
    let oid = Asn1Object::from_str(BINDING_OID).unwrap();
    assert_eq!(oid.to_string(), BINDING_OID);
    let binding = extract_binding(&der).expect("binding found by DER OID");
    assert_eq!(binding.genesis, GENESIS_A);
    // ML-DSA-65 certificate stays well under the size cap.
    assert!(der.len() < MAX_CERT_LEN / 2, "cert is {} bytes", der.len());
}

#[test]
fn valid_certificate_verifies_to_bound_peer_and_pin() {
    let key = ml_dsa_key();
    let keypair = Keypair::generate();
    let der = cert_der(&key, &keypair, &GENESIS_A);
    let verified = verify_peer_certificate(&der, &GENESIS_A, &HashMap::new()).unwrap();
    assert_eq!(verified.peer, peer_of(&keypair));
    assert_eq!(verified.pin, sha256(&spki(&key)));
}

#[test]
fn wrong_genesis_is_refused() {
    let key = ml_dsa_key();
    let keypair = Keypair::generate();
    let der = cert_der(&key, &keypair, &GENESIS_A);
    assert_eq!(
        verify_peer_certificate(&der, &GENESIS_B, &HashMap::new()),
        Err(Refusal::WrongGenesis)
    );
}

#[test]
fn genesis_field_changed_without_resigning_is_refused() {
    // Attacker rewrites the cleartext genesis in the binding to ours: the Ed25519 signature
    // covers the genesis, so it no longer verifies.
    let key = ml_dsa_key();
    let keypair = Keypair::generate();
    let der = cert_der(&key, &keypair, &GENESIS_A);
    let mut binding = extract_binding(&der).unwrap();
    binding.genesis = GENESIS_B;
    let forged = build_certificate_with_binding(&key, &binding.encode(), now_unix())
        .unwrap()
        .to_der()
        .unwrap();
    assert_eq!(
        verify_peer_certificate(&forged, &GENESIS_B, &HashMap::new()),
        Err(Refusal::HandshakeFailure)
    );
}

#[test]
fn pins_are_enforced_and_allow_two_keys() {
    let key = ml_dsa_key();
    let keypair = Keypair::generate();
    let peer = peer_of(&keypair);
    let der = cert_der(&key, &keypair, &GENESIS_A);
    let right = sha256(&spki(&key));
    let wrong = [9u8; 32];

    let mut pins = HashMap::new();
    pins.insert(peer, vec![wrong]);
    assert_eq!(
        verify_peer_certificate(&der, &GENESIS_A, &pins),
        Err(Refusal::PinMismatch)
    );
    pins.insert(peer, vec![wrong, right]);
    assert!(verify_peer_certificate(&der, &GENESIS_A, &pins).is_ok());
    // pins of other peers don't matter
    let mut other_pins = HashMap::new();
    other_pins.insert(PeerId::random(), vec![wrong]);
    assert!(verify_peer_certificate(&der, &GENESIS_A, &other_pins).is_ok());
}

#[test]
fn forged_binding_on_attacker_key_is_refused() {
    // The attacker copies a victim's binding (valid Ed25519 signature over the victim's SPKI)
    // into a certificate for its own ML-DSA key.
    let victim_key = ml_dsa_key();
    let victim = Keypair::generate();
    let victim_der = cert_der(&victim_key, &victim, &GENESIS_A);
    let binding = extract_binding(&victim_der).unwrap();

    let attacker_key = ml_dsa_key();
    let forged = build_certificate_with_binding(&attacker_key, &binding.encode(), now_unix())
        .unwrap()
        .to_der()
        .unwrap();
    assert_eq!(
        verify_peer_certificate(&forged, &GENESIS_A, &HashMap::new()),
        Err(Refusal::HandshakeFailure)
    );

    // Same with a pin for the victim: still refused (no fallback to pin-only checks).
    let mut pins = HashMap::new();
    pins.insert(peer_of(&victim), vec![sha256(&spki(&attacker_key))]);
    assert_eq!(
        verify_peer_certificate(&forged, &GENESIS_A, &pins),
        Err(Refusal::HandshakeFailure)
    );
}

#[test]
fn binding_signed_by_other_ed25519_key_names_that_key() {
    // A binding can only ever name the Ed25519 key that signed it.
    let key = ml_dsa_key();
    let signer = Keypair::generate();
    let victim = Keypair::generate();
    let spki = spki(&key);
    let victim_pk = PublicKey::Ed25519(victim.public()).to_protobuf_encoding();
    let binding = Binding {
        genesis: GENESIS_A,
        ed25519_protobuf: victim_pk.clone(),
        signature: signer.sign(&binding_message(&GENESIS_A, &victim_pk, &spki)),
    };
    let der = build_certificate_with_binding(&key, &binding.encode(), now_unix())
        .unwrap()
        .to_der()
        .unwrap();
    assert_eq!(
        verify_peer_certificate(&der, &GENESIS_A, &HashMap::new()),
        Err(Refusal::HandshakeFailure)
    );
}

#[test]
fn certificate_without_binding_or_with_two_bindings_is_refused() {
    let key = ml_dsa_key();
    let keypair = Keypair::generate();

    // no binding: plain v1-style self-signed certificate
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text("CN", "Silt peer").unwrap();
    let name = name.build();
    let mut leaf = X509::builder().unwrap();
    leaf.set_version(2).unwrap();
    leaf.set_subject_name(&name).unwrap();
    leaf.set_issuer_name(&name).unwrap();
    leaf.set_pubkey(&key).unwrap();
    leaf.set_not_before(&Asn1Time::days_from_now(0).unwrap()).unwrap();
    leaf.set_not_after(&Asn1Time::days_from_now(1).unwrap()).unwrap();
    leaf.sign(&key, MessageDigest::null()).unwrap();
    let der = leaf.build().to_der().unwrap();
    assert_eq!(
        verify_peer_certificate(&der, &GENESIS_A, &HashMap::new()),
        Err(Refusal::HandshakeFailure)
    );

    // two binding extensions
    let good = extract_binding(&cert_der(&key, &keypair, &GENESIS_A)).unwrap().encode();
    let mut leaf = X509::builder().unwrap();
    leaf.set_version(2).unwrap();
    leaf.set_subject_name(&name).unwrap();
    leaf.set_issuer_name(&name).unwrap();
    leaf.set_pubkey(&key).unwrap();
    leaf.set_not_before(&Asn1Time::days_from_now(0).unwrap()).unwrap();
    leaf.set_not_after(&Asn1Time::days_from_now(1).unwrap()).unwrap();
    for _ in 0..2 {
        let oid = Asn1Object::from_str(BINDING_OID).unwrap();
        let contents = Asn1OctetString::new_from_bytes(&good).unwrap();
        leaf.append_extension(X509Extension::new_from_der(&oid, false, &contents).unwrap())
            .unwrap();
    }
    leaf.sign(&key, MessageDigest::null()).unwrap();
    let der = leaf.build().to_der().unwrap();
    assert_eq!(extract_binding(&der), None);
    assert_eq!(
        verify_peer_certificate(&der, &GENESIS_A, &HashMap::new()),
        Err(Refusal::HandshakeFailure)
    );
}

#[test]
fn non_ml_dsa_certificate_is_refused() {
    let key = PKey::generate_ed25519().unwrap();
    let keypair = Keypair::generate();
    let der = build_certificate(&key, &keypair, &GENESIS_A, now_unix())
        .unwrap()
        .to_der()
        .unwrap();
    assert_eq!(
        verify_peer_certificate(&der, &GENESIS_A, &HashMap::new()),
        Err(Refusal::HandshakeFailure)
    );
}

#[test]
fn oversized_or_garbage_certificate_is_refused() {
    assert_eq!(
        verify_peer_certificate(&vec![0x30; MAX_CERT_LEN + 1], &GENESIS_A, &HashMap::new()),
        Err(Refusal::HandshakeFailure)
    );
    assert_eq!(
        verify_peer_certificate(&[0x30, 0x03, 1, 2, 3], &GENESIS_A, &HashMap::new()),
        Err(Refusal::HandshakeFailure)
    );
    assert_eq!(extract_binding(&[]), None);
}

#[test]
fn replayed_certificate_cannot_be_served_without_its_key() {
    // A copy of a peer's certificate is useless without the ML-DSA private key: OpenSSL
    // refuses to pair it with another key, and TLS 1.3 CertificateVerify needs the key.
    let victim_key = ml_dsa_key();
    let victim = Keypair::generate();
    let cert = build_certificate(&victim_key, &victim, &GENESIS_A, now_unix()).unwrap();
    let attacker_key = ml_dsa_key();
    assert!(build_context(&attacker_key, &cert).is_err());
}

#[test]
fn certificate_not_before_is_backdated() {
    let key = ml_dsa_key();
    let keypair = Keypair::generate();
    let now = now_unix();
    let cert = build_certificate(&key, &keypair, &GENESIS_A, now).unwrap();
    let limit = Asn1Time::from_unix((now - 24 * 60 * 60) as _).unwrap();
    // not_before is at least one day before now (PQN-1): limit - not_before >= 0
    let diff = cert.not_before().diff(&limit).unwrap();
    assert!(diff.days as i64 * 86_400 + diff.secs as i64 >= 0, "{diff:?}");
}

#[test]
fn pin_parsing() {
    let pin = parse_pin(&"ab".repeat(32)).unwrap();
    assert_eq!(pin, [0xab; 32]);
    assert_eq!(hex(&pin), "ab".repeat(32));
    assert!(parse_pin("abc").is_err());
    assert!(parse_pin(&"zz".repeat(32)).is_err());
    assert!(parse_pin(&"ab".repeat(33)).is_err());
}

#[test]
fn at_most_two_pins_per_peer() {
    let mut config = PqConfig::new(PqMode::Hybrid, GENESIS_A, None);
    let peer = PeerId::random();
    config.add_pin(peer, [1; 32]).unwrap();
    config.add_pin(peer, [1; 32]).unwrap(); // duplicate is a no-op
    config.add_pin(peer, [2; 32]).unwrap();
    assert!(config.add_pin(peer, [3; 32]).is_err());
}

#[test]
fn config_validation() {
    assert!(PqConfig::new(PqMode::Hybrid, [0; 32], None).validate().is_err());
    let mut config = PqConfig::new(PqMode::Hybrid, GENESIS_A, None);
    config.max_pending_handshakes_per_ip = 0;
    assert!(config.validate().is_err());
    let mut config = PqConfig::new(PqMode::Hybrid, GENESIS_A, None);
    config.pins.insert(PeerId::random(), vec![]);
    assert!(config.validate().is_err());
    assert_eq!(PqMode::parse("hybrid"), Some(PqMode::Hybrid));
    assert_eq!(PqMode::parse("pq-only"), Some(PqMode::PqOnly));
    assert_eq!(PqMode::parse("noise"), None);
}

/// Shared test vector (also in silt/PQNET-N1.md): the pin of the ML-DSA-65 key from the seed
/// 0x00, 0x01, …, 0x1f is the SHA-256 of its DER SubjectPublicKeyInfo.
#[test]
fn pin_test_vector() {
    let seed: [u8; 32] = core::array::from_fn(|i| i as u8);
    let key = key_from_seed(&seed).unwrap();
    let spki = key.public_key_to_der().unwrap();
    // DER SPKI = SEQUENCE { AlgorithmIdentifier { id-ml-dsa-65 }, BIT STRING (1952 bytes) }
    assert_eq!(spki.len(), 1974);
    assert_eq!(&spki[..22], &PIN_VECTOR_SPKI_PREFIX[..]);
    assert_eq!(hex(&pin_of_spki(&spki)), PIN_VECTOR_HEX);
}

/// Prefix of the DER SPKI of every ML-DSA-65 key (OID 2.16.840.1.101.3.4.3.18).
const PIN_VECTOR_SPKI_PREFIX: [u8; 22] = [
    0x30, 0x82, 0x07, 0xb2, 0x30, 0x0b, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03,
    0x12, 0x03, 0x82, 0x07, 0xa1, 0x00,
];

/// Computed independently with OpenSSL 3.6.3: `openssl genpkey -algorithm ML-DSA-65 -pkeyopt
/// hexseed:000102…1f | openssl pkey -pubout -outform DER | sha256sum`.
const PIN_VECTOR_HEX: &str = "b8b62131bfbe84433efb2273d7f5b87f7a22854a2cfd366fc2aead86d837c52d";

#[cfg(unix)]
mod seed_file {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn tempdir() -> PathBuf {
        let mut name = [0u8; 8];
        rand_bytes(&mut name).unwrap();
        let dir = std::env::temp_dir().join(format!("silt-pq-test-{}", hex(&name)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn created_with_mode_0600_and_stable() {
        let dir = tempdir();
        let first = load_or_create_seed(&dir).unwrap();
        let mode = std::fs::metadata(dir.join(SEED_FILE)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let second = load_or_create_seed(&dir).unwrap();
        assert_eq!(*first, *second);
        assert_eq!(local_pin(&dir).unwrap(), local_pin(&dir).unwrap());
        // no staging files left behind
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn loose_mode_is_refused() {
        let dir = tempdir();
        load_or_create_seed(&dir).unwrap();
        let path = dir.join(SEED_FILE);
        for mode in [0o644, 0o640, 0o604, 0o660] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            assert!(load_or_create_seed(&dir).is_err(), "mode {mode:o} accepted");
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
        assert!(load_or_create_seed(&dir).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn wrong_length_and_symlink_are_refused() {
        let dir = tempdir();
        let path = dir.join(SEED_FILE);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&path).unwrap().write_all(&[1u8; 31]).unwrap();
        assert!(load_or_create_seed(&dir).is_err());
        std::fs::remove_file(&path).unwrap();

        let target = dir.join("elsewhere");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&target).unwrap().write_all(&[1u8; 32]).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(load_or_create_seed(&dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

mod noise_flag {
    //! The PQ-capable flag is a new protobuf field: old decoders must skip it.

    use crate::crypto::noise::{NoiseContext, SILT_PQ_CAPABLE_V1};
    use prost::Message;

    /// The Noise payload schema of litep2p 0.9.5 before Silt N1.
    #[derive(Clone, PartialEq, prost::Message)]
    struct OldNoiseHandshakePayload {
        #[prost(bytes = "vec", optional, tag = "1")]
        identity_key: Option<Vec<u8>>,
        #[prost(bytes = "vec", optional, tag = "2")]
        identity_sig: Option<Vec<u8>>,
    }

    #[test]
    fn old_decoder_ignores_flag() {
        let keypair = crate::crypto::ed25519::Keypair::generate();
        let flagged =
            NoiseContext::new_with_pq_flag(&keypair, crate::config::Role::Dialer, true).unwrap();
        let plain = NoiseContext::new(&keypair, crate::config::Role::Dialer).unwrap();

        let old = OldNoiseHandshakePayload::decode(flagged.payload.as_slice())
            .expect("old schema decodes a flagged payload");
        assert!(old.identity_key.is_some() && old.identity_sig.is_some());
        assert!(flagged.payload.len() > plain.payload.len());
        assert_eq!(SILT_PQ_CAPABLE_V1, 1);
    }
}

/// Stable-toolchain stand-in for the cargo-fuzz target (fuzz/fuzz_targets): random byte
/// flips, truncations and extensions of a valid certificate never panic and never verify.
#[test]
fn mutated_certificates_never_verify() {
    let key = ml_dsa_key();
    let keypair = Keypair::generate();
    let der = cert_der(&key, &keypair, &GENESIS_A);
    assert!(verify_peer_certificate(&der, &GENESIS_A, &HashMap::new()).is_ok());
    let mut rng = [0u8; 4096];
    let mut accepted = 0;
    for round in 0..3000usize {
        if round % 1024 == 0 {
            rand_bytes(&mut rng).unwrap();
        }
        let r = |i: usize| rng[(round * 4 + i) % rng.len()] as usize;
        let mut mutated = der.clone();
        match r(0) % 4 {
            0 => {
                let at = (r(1) << 8 | r(2)) % mutated.len();
                mutated[at] ^= 1 << (r(3) % 8);
            }
            1 => mutated.truncate((r(1) << 8 | r(2)) % mutated.len()),
            2 => mutated.extend_from_slice(&rng[..r(1) + 1]),
            _ => {
                let at = (r(1) << 8 | r(2)) % mutated.len();
                mutated[at] = r(3) as u8;
            }
        }
        let _ = extract_binding(&mutated);
        let _ = Binding::decode(&mutated);
        if mutated != der && verify_peer_certificate(&mutated, &GENESIS_A, &HashMap::new()).is_ok() {
            accepted += 1;
        }
    }
    // A flip inside an ignored region (e.g. the unsigned outer signature wrapper bytes that
    // OpenSSL re-normalises) could in theory still verify; anything that changes the signed
    // TBS, the key or the binding must not.
    assert_eq!(accepted, 0);
}

#[test]
fn linked_openssl_is_the_expected_one() {
    let version = check_openssl_version().expect("expected OpenSSL");
    assert!(version.starts_with("OpenSSL 3.5.10 "), "{version}");
}

/// W7 N1-2: the handshake limits.
mod handshake_limits {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn config() -> PqConfig {
        let mut config = PqConfig::new(PqMode::PqOnly, [7; 32], None);
        config.max_pending_handshakes_per_ip = 2;
        config.max_pending_handshakes_total = 5;
        config.handshake_rate_per_prefix = (1, 3);
        config.handshake_rate_total = (100, 100);
        config
    }

    fn v6(last: u16, sub: u16) -> IpAddr {
        IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, sub, 0, 0, 0, last))
    }

    #[test]
    fn ipv6_counts_by_slash_64_and_mapped_ipv4_as_ipv4() {
        assert_eq!(prefix_key(v6(1, 0)), prefix_key(v6(0xffff, 0)));
        assert_ne!(prefix_key(v6(1, 0)), prefix_key(v6(1, 1)));
        let mapped: IpAddr = "::ffff:10.0.0.1".parse().unwrap();
        assert_eq!(prefix_key(mapped), IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)));
    }

    #[test]
    fn one_slash_64_gets_one_cap_however_many_addresses() {
        let config = config();
        let mut limits = HandshakeLimits::new(&config);
        let now = Instant::now();
        let admitted = (1..100u16)
            .filter(|i| limits.admit(&config, prefix_key(v6(*i, 0)), false, now).is_none())
            .count();
        assert_eq!(admitted, 2);
    }

    #[test]
    fn global_cap_across_prefixes_and_release() {
        let config = config();
        let mut limits = HandshakeLimits::new(&config);
        let now = Instant::now();
        let keys: Vec<IpAddr> = (0..20u16).map(|i| prefix_key(v6(1, i))).collect();
        let admitted: Vec<_> =
            keys.iter().filter(|k| limits.admit(&config, **k, false, now).is_none()).collect();
        assert_eq!(admitted.len(), 5);
        assert_eq!(limits.pending(), 5);
        limits.release(*admitted[0], false);
        assert!(limits.admit(&config, keys[19], false, now).is_none());
        assert!(limits.admit(&config, keys[18], false, now).is_some());
    }

    #[test]
    fn per_prefix_rate_refills_over_time() {
        let config = config();
        let mut limits = HandshakeLimits::new(&config);
        let key = prefix_key(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)));
        let t0 = Instant::now();
        // burst 3, one per second; release each so only the rate limits
        for _ in 0..3 {
            assert!(limits.admit(&config, key, false, t0).is_none());
            limits.release(key, false);
        }
        assert_eq!(limits.admit(&config, key, false, t0), Some("per-address handshake rate"));
        assert!(limits.admit(&config, key, false, t0 + Duration::from_millis(1100)).is_none());
    }

    #[test]
    fn global_rate_limits_address_spray() {
        let mut config = config();
        config.max_pending_handshakes_total = 10_000;
        config.handshake_rate_total = (10, 10);
        let mut limits = HandshakeLimits::new(&config);
        let now = Instant::now();
        let admitted = (0..1000u16)
            .filter(|i| {
                let key = prefix_key(v6(1, *i));
                let ok = limits.admit(&config, key, false, now).is_none();
                if ok {
                    limits.release(key, false);
                }
                ok
            })
            .count();
        assert_eq!(admitted, 10);
    }

    #[test]
    fn exempt_addresses_skip_the_flood_limits() {
        let config = config();
        let mut limits = HandshakeLimits::new(&config);
        let now = Instant::now();
        for i in 0..5u16 {
            assert!(limits.admit(&config, prefix_key(v6(1, i)), false, now).is_none());
        }
        let reserved = IpAddr::V4(Ipv4Addr::new(10, 1, 1, 1));
        assert!(limits.admit(&config, reserved, false, now).is_some());
        for _ in 0..EXEMPT_MAX_PENDING_PER_ADDRESS {
            assert!(limits.admit(&config, reserved, true, now).is_none());
        }
        assert!(limits.admit(&config, reserved, true, now).is_some());
    }

    #[test]
    fn tracked_prefixes_stay_bounded() {
        let mut config = config();
        config.max_pending_handshakes_total = 100_000;
        config.handshake_rate_total = (1_000_000, 1_000_000);
        let mut limits = HandshakeLimits::new(&config);
        let now = Instant::now();
        for i in 0..20_000u32 {
            let key = IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + i));
            if limits.admit(&config, key, false, now).is_none() {
                limits.release(key, false);
            }
        }
        assert!(limits.prefixes.len() <= MAX_TRACKED_PREFIXES);
    }

    #[test]
    fn warnings_are_rate_limited() {
        let config = config();
        let mut limits = HandshakeLimits::new(&config);
        let t0 = Instant::now();
        assert_eq!(limits.note_refusal(t0), Some(1));
        for _ in 0..1000 {
            assert_eq!(limits.note_refusal(t0 + Duration::from_secs(1)), None);
        }
        assert_eq!(limits.note_refusal(t0 + Duration::from_secs(11)), Some(1001));
    }

    #[test]
    fn invalid_limits_are_refused() {
        let mut small = config();
        small.max_pending_handshakes_total = 1;
        assert!(small.validate().is_err());
        let mut config = config();
        config.handshake_rate_total = (0, 10);
        assert!(config.validate().is_err());
    }
}

/// W7 N1-2b: per-/48 cap, eviction from a full slot table.
mod handshake_eviction {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn config() -> PqConfig {
        let mut config = PqConfig::new(PqMode::PqOnly, [7; 32], None);
        config.max_pending_handshakes_per_ip = 2;
        config.max_pending_handshakes_total = 5;
        config.max_pending_handshakes_per_ipv6_48 = 4;
        config
    }

    fn v4(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, last))
    }

    fn aborted(registration: AbortRegistration) -> bool {
        let pending = futures::future::Abortable::new(futures::future::pending::<()>(), registration);
        matches!(
            futures::executor::block_on(futures::future::select(pending, futures::future::ready(()))),
            futures::future::Either::Left(_)
        )
    }

    #[test]
    fn many_slash_64s_in_one_slash_48_share_one_cap() {
        let mut config = config();
        config.max_pending_handshakes_total = 100;
        let mut limits = HandshakeLimits::new(&config);
        let now = Instant::now();
        let in_48 = |net: u16, sub: u16| IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, net, sub, 0, 0, 0, 1));
        let admitted = (0..10u16)
            .flat_map(|sub| [sub, sub])
            .filter(|sub| limits.admit(&config, prefix_key(in_48(1, *sub)), false, now).is_none())
            .count();
        assert_eq!(admitted, 4);
        assert_eq!(
            limits.admit(&config, prefix_key(in_48(1, 99)), false, now),
            Some("per-/48 cap on unfinished handshakes")
        );
        assert!(limits.admit(&config, prefix_key(in_48(2, 0)), false, now).is_none());
        limits.release(prefix_key(in_48(1, 0)), false);
        assert!(limits.admit(&config, prefix_key(in_48(1, 99)), false, now).is_none());
    }

    #[test]
    fn full_table_evicts_the_oldest_slot_of_the_busiest_prefix() {
        let config = config();
        let mut limits = HandshakeLimits::new(&config);
        let t0 = Instant::now();
        // 192.0.2.1 holds two slots, .2 .3 .4 one each: the table (5) is full.
        let mut slots = Vec::new();
        for last in [1, 1, 2, 3, 4] {
            let (id, registration, evicted) =
                limits.admit_evicting(&config, v4(last), false, t0).unwrap();
            assert!(evicted.is_none());
            slots.push((last, id, registration));
        }
        // Too young to evict: refused.
        assert_eq!(
            limits.admit_evicting(&config, v4(9), false, t0 + Duration::from_millis(500)).err(),
            Some(GLOBAL_CAP)
        );
        // Old enough: the oldest slot of .1 goes.
        let later = t0 + EVICT_AFTER + Duration::from_millis(100);
        let (id, _, evicted) = limits.admit_evicting(&config, v4(9), false, later).unwrap();
        assert_eq!(evicted, Some(v4(1)));
        assert_eq!(limits.pending(), 5);
        let (_, first_id, first) = slots.remove(0);
        assert!(aborted(first));
        assert!(slots.into_iter().all(|(_, _, registration)| !aborted(registration)));
        // The evicted handshake's own release later is a no-op.
        limits.finish(v4(1), false, first_id);
        assert_eq!(limits.pending(), 5);
        limits.finish(v4(9), false, id);
        assert_eq!(limits.pending(), 4);
    }

    #[test]
    fn a_newcomer_its_own_limits_refuse_evicts_nothing() {
        let config = config();
        let mut limits = HandshakeLimits::new(&config);
        let t0 = Instant::now();
        let mut registrations = Vec::new();
        for last in [1, 1, 2, 2, 3] {
            registrations.push(limits.admit_evicting(&config, v4(last), false, t0).unwrap().1);
        }
        // .1 is at its per-address cap: no eviction on its behalf.
        let later = t0 + EVICT_AFTER * 2;
        assert_eq!(limits.admit_evicting(&config, v4(1), false, later).err(), Some(GLOBAL_CAP));
        assert!(registrations.into_iter().all(|registration| !aborted(registration)));
        assert_eq!(limits.pending(), 5);
    }

    #[test]
    fn defaults_and_validation() {
        let config = PqConfig::new(PqMode::PqOnly, [7; 32], None);
        assert_eq!(config.max_pending_handshakes_total, 256);
        assert_eq!(config.max_pending_handshakes_per_ipv6_48, 16);
        assert_eq!(config.inbound_handshake_timeout, Duration::from_secs(3));
        assert!(config.validate().is_ok());
        let mut small = config.clone();
        small.max_pending_handshakes_per_ipv6_48 = 4;
        assert!(small.validate().is_err());
        let mut zero = config;
        zero.inbound_handshake_timeout = Duration::ZERO;
        assert!(zero.validate().is_err());
    }
}
