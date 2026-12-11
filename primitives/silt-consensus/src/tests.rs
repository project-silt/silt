#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use super::*;
use sp_runtime::{generic, traits::BlakeTwo256};

type Header = generic::Header<u32, BlakeTwo256>;

fn hx(b: &[u8]) -> String {
    hex::encode(b)
}

fn g() -> H256 {
    H256::repeat_byte(0x11)
}

#[test]
fn threshold_values() {
    assert_eq!(threshold(0), 0);
    assert_eq!(threshold(1), 1);
    assert_eq!(threshold(3), 3);
    assert_eq!(threshold(4), 3);
    assert_eq!(threshold(16), 11);
    assert_eq!(threshold(150), 101);
}

#[test]
fn known_answer_payloads() {
    let h = H256::repeat_byte(0x22);
    assert_eq!(
        hx(&seal_payload(&g(), &h)),
        format!("{}{}", "11".repeat(32), "22".repeat(32))
    );
    // genesis ‖ seat u32 LE ‖ window u32 LE ‖ key_gen u16 LE
    assert_eq!(
        hx(&check_in_payload(&g(), 7, 3, 1)),
        format!("{}0700000003000000{}", "11".repeat(32), "0100")
    );
    // genesis ‖ set u64 ‖ round u64 ‖ variant 1 ‖ hash ‖ number u32
    assert_eq!(
        hx(&vote_payload(&g(), 2, 9, &VoteMessage::Precommit(h, 5))),
        format!(
            "{}02000000000000000900000000000000 01{}05000000",
            "11".repeat(32),
            "22".repeat(32)
        )
        .replace(' ', "")
    );
    assert_eq!(
        hx(&emergency_payload(&g(), 1, 4, &h)),
        format!("{}0100000004000000{}", "11".repeat(32), "22".repeat(32))
    );
    let pre = SiltPreDigest { slot: 0x0102, seat: 3, key_gen: 4 };
    assert_eq!(hx(&pre.encode()), "0201000000000000030000000400");
    assert_eq!(pre.encode().len(), 14);
}

#[test]
fn known_answer_keys_and_signatures() {
    let s = Signer::from_seed(dev_seed("//One"));
    let pk = s.public();
    assert!(pk.is_well_formed());
    assert_eq!(pk.public.len(), PUBLIC_KEY_LEN);
    let kh = pk.key_hash();
    let sig = s.sign(context::SEAL, b"silt");
    // Deterministic: the same message signs to the same bytes.
    assert_eq!(sig, s.sign(context::SEAL, b"silt"));
    assert!(pk.verify(context::SEAL, b"silt", &sig));
    assert!(!pk.verify(context::FINALITY_VOTE, b"silt", &sig));
    assert!(!pk.verify(context::SEAL, b"silu", &sig));
    let sig_hash = sp_core::hashing::blake2_256(&sig.0);
    // Pinned vectors (computed with the vendored FIPS 204 ML-DSA-65).
    assert_eq!(hx(&dev_seed("//One")), KAT_SEED_ONE);
    assert_eq!(hx(kh.as_bytes()), KAT_KEYHASH_ONE);
    assert_eq!(hx(&sig_hash), KAT_SIGHASH_ONE);
}

const KAT_SEED_ONE: &str = "3850ccffbbcda83dd36443b52fa0df5cc24e5359c24bb0dadcbb28d5d0b15a4f";
const KAT_KEYHASH_ONE: &str = "a0451f46058f16a706ac6f74e6a2a14d54583e2f436ba6024fe6dced7a1b3166";
const KAT_SIGHASH_ONE: &str = "2b7283ace532ed901ed0007c9de23fd9941e143a54c56931bb6bc19b2fbe905b";

#[test]
fn bad_key_never_verifies() {
    let s = Signer::from_seed([1; 32]);
    let sig = s.sign(context::SEAL, b"m");
    let mut k = s.public();
    k.scheme = 1;
    assert!(!k.verify(context::SEAL, b"m", &sig));
    let short = ConsensusKey { scheme: 0, public: BoundedVec::truncate_from(vec![0u8; 10]) };
    assert!(!short.is_well_formed());
    assert!(!short.verify(context::SEAL, b"m", &sig));
}

fn members(n: u32) -> (Vec<Signer>, Vec<(SeatId, ConsensusKey)>) {
    let signers: Vec<Signer> = (0..n).map(|i| Signer::from_seed([i as u8 + 1; 32])).collect();
    let m = signers.iter().enumerate().map(|(i, s)| (i as u32, s.public())).collect();
    (signers, m)
}

fn precommit(s: &Signer, seat: SeatId, set: SetId, round: u64, h: H256, n: u32) -> CertPrecommit {
    let msg = VoteMessage::Precommit(h, n);
    CertPrecommit {
        seat,
        target_hash: h,
        target_number: n,
        signature: s.sign(context::FINALITY_VOTE, &vote_payload(&g(), set, round, &msg)),
    }
}

#[test]
fn cert_threshold_and_errors() {
    let (signers, m) = members(4); // threshold 3
    let t = H256::repeat_byte(5);
    let desc = H256::repeat_byte(6);
    let other = H256::repeat_byte(7);
    let on_chain = |h: &H256, _n: u32| *h == t || *h == desc;
    let mut cert = FinalityCertificate {
        set_id: 0,
        round: 1,
        target_hash: t,
        target_number: 10,
        precommits: vec![
            precommit(&signers[0], 0, 0, 1, t, 10),
            precommit(&signers[1], 1, 0, 1, desc, 11), // descendant counts
        ],
    };
    assert_eq!(cert.check(&g(), &m, on_chain), Err(CertError::BelowThreshold));
    cert.precommits.push(precommit(&signers[2], 2, 0, 1, other, 11)); // other fork: ignored
    assert_eq!(cert.check(&g(), &m, on_chain), Err(CertError::BelowThreshold));
    cert.precommits.push(precommit(&signers[3], 3, 0, 1, t, 10));
    assert_eq!(cert.check(&g(), &m, on_chain), Ok(vec![0, 1, 3]));
    // duplicate
    let mut dup = cert.clone();
    dup.precommits.push(precommit(&signers[3], 3, 0, 1, t, 10));
    assert_eq!(dup.check(&g(), &m, on_chain), Err(CertError::DuplicateSigner));
    // non-member
    let mut nm = cert.clone();
    nm.precommits.push(precommit(&signers[3], 9, 0, 1, t, 10));
    assert_eq!(nm.check(&g(), &m, on_chain), Err(CertError::NonMember));
    // wrong set id in the signature
    let mut ws = cert.clone();
    ws.set_id = 1;
    assert_eq!(ws.check(&g(), &m, on_chain), Err(CertError::BadSignature));
}

fn sealed_header(s: &Signer, parent: H256, pre: SiltPreDigest, extra: u8) -> Header {
    let mut h = Header::new(
        5,
        H256::repeat_byte(extra),
        H256::zero(),
        parent,
        Default::default(),
    );
    h.digest_mut().push(pre.to_digest_item());
    let sig = s.sign(context::SEAL, &seal_payload(&g(), &h.hash()));
    h.digest_mut().push(seal_item(&sig));
    h
}

#[test]
fn block_equivocation_proof() {
    let s = Signer::from_seed([9; 32]);
    let pre = SiltPreDigest { slot: 100, seat: 4, key_gen: 0 };
    let a = sealed_header(&s, H256::zero(), pre, 1);
    let b = sealed_header(&s, H256::zero(), pre, 2);
    assert_eq!(check_header_seal(&a, &g(), &s.public()), Some(pre));
    let proof = BlockEquivocationProof { slot: 100, seat: 4, key_gen: 0, first: a.clone(), second: b };
    assert!(proof.check(&g(), &s.public()));
    let same = BlockEquivocationProof { slot: 100, seat: 4, key_gen: 0, first: a.clone(), second: a.clone() };
    assert!(!same.check(&g(), &s.public()));
    let other = Signer::from_seed([8; 32]);
    assert!(!proof.check(&g(), &other.public()));
    let wrong_slot = BlockEquivocationProof { slot: 101, ..proof.clone() };
    assert!(!wrong_slot.check(&g(), &s.public()));
}

#[test]
fn vote_equivocation_proof() {
    let s = Signer::from_seed([3; 32]);
    let sign = |m: VoteMessage| s.sign(context::FINALITY_VOTE, &vote_payload(&g(), 1, 2, &m));
    let a = VoteMessage::Prevote(H256::repeat_byte(1), 3);
    let b = VoteMessage::Prevote(H256::repeat_byte(2), 3);
    let p = VoteEquivocationProof { set_id: 1, round: 2, seat: 0, first: (a, sign(a)), second: (b, sign(b)) };
    assert!(p.check(&g(), &s.public()));
    let same = VoteEquivocationProof { second: (a, sign(a)), ..p.clone() };
    assert!(!same.check(&g(), &s.public()));
    let c = VoteMessage::Precommit(H256::repeat_byte(2), 3);
    let mixed = VoteEquivocationProof { second: (c, sign(c)), ..p.clone() };
    assert!(!mixed.check(&g(), &s.public()));
    let other_round = VoteEquivocationProof { round: 3, ..p.clone() };
    assert!(!other_round.check(&g(), &s.public()));
}

#[test]
fn digests_roundtrip() {
    let pre = SiltPreDigest { slot: 1, seat: 2, key_gen: 3 };
    let log = ConsensusLog::ScheduledChange { set_id: 1, committee_root: H256::zero(), size: 4 };
    let items = vec![pre.to_digest_item(), log.to_digest_item()];
    assert_eq!(find_pre_digest(items.iter()), Some(pre));
    assert_eq!(find_consensus_log(items.iter()), Some(log));
}

#[test]
fn sizes() {
    let s = Signer::from_seed([1; 32]);
    let sig = s.sign(context::SEAL, b"x");
    assert_eq!(seal_item(&sig).encode().len(), 1 + 4 + 2 + 3_309);
    let pc = precommit(&s, 0, 0, 0, H256::zero(), 0);
    assert_eq!(pc.encode().len(), 4 + 32 + 4 + 3_309);
}

#[test]
fn signature_metadata_splits_into_short_arrays_with_the_same_encoding() {
    use scale_info::{TypeDef, TypeInfo};
    let ty = Signature::type_info();
    let TypeDef::Composite(c) = ty.type_def else { panic!("composite") };
    assert_eq!(c.fields.len(), 2);
    // Two fixed arrays, 2,048 + 1,261 = 3,309 bytes: the same bytes as the raw encoding.
    let sig = Signature([7u8; SIGNATURE_LEN]);
    let mut split = [7u8; SIGNATURE_HEAD_LEN].encode();
    split.extend([7u8; SIGNATURE_LEN - SIGNATURE_HEAD_LEN].encode());
    assert_eq!(sig.encode(), split);
    assert_eq!(sig.encode().len(), 3_309);
}

#[test]
fn dev_seat_key_hashes_are_every_dev_name_sorted() {
    let mut computed: Vec<[u8; 32]> =
        dev_keys::dev_seat_names().iter().map(|n| Signer::from_seed(dev_seed(n)).key_hash().0).collect();
    computed.sort();
    computed.dedup();
    // W7 nit: a stale list fails the test; it is rewritten only on request, so a test run
    // never edits the source it checks.
    if computed.as_slice() != dev_keys::DEV_SEAT_KEY_HASHES {
        assert!(
            std::env::var("SILT_REGENERATE_DEV_KEY_HASHES").as_deref() == Ok("1"),
            "dev_key_hashes.rs is stale ({} hashes computed, {} listed). Regenerate it with \
             SILT_REGENERATE_DEV_KEY_HASHES=1 cargo test -p sp-silt-consensus dev_seat_key_hashes",
            computed.len(),
            dev_keys::DEV_SEAT_KEY_HASHES.len()
        );
        let body: String = computed
            .iter()
            .map(|k| format!("    {:?},\n", k).replace(", ", ",").replace(",\n", ",\n"))
            .collect();
        std::fs::write(
            concat!(env!("CARGO_MANIFEST_DIR"), "/src/dev_key_hashes.rs"),
            format!("/// Sorted key hashes of the keys of [`dev_seat_names`] (generated; see the test).\npub const DEV_SEAT_KEY_HASHES: &[[u8; 32]] = &[\n{body}];\n"),
        )
        .unwrap();
        panic!("dev_key_hashes.rs has been regenerated; review the diff and run the test again");
    }
    assert!(dev_keys::is_dev_seat_key(&Signer::from_seed(dev_seed("//One")).key_hash()));
    assert!(!dev_keys::is_dev_seat_key(&Signer::from_seed([7u8; 32]).key_hash()));
}
