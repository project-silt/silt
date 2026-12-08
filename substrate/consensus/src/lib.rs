#![cfg_attr(not(feature = "std"), no_std)]
//! Authentication primitives for the local Silt SDK network.
//! The node's import path verifies the detached certificate and executes the
//! body before committing its separately computed Substrate header hash.
extern crate alloc;
pub mod checkpoint;
#[cfg(feature = "private-scp")]
pub mod scp;
#[cfg(feature = "std")]
pub mod driver;

use alloc::collections::BTreeSet;
use alloc::vec::Vec;
use codec::{Decode, DecodeWithMemTracking, Encode};
use fips204::ml_dsa_65;
use fips204::traits::{SerDes, Verifier};
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha384};

pub type Account = [u8; 32];
pub type Hash = [u8; 32];
pub const MAX_VALIDATORS: usize = 64;
const VOTE_DOMAIN: &[u8] = b"silt-sdk-localnet-v1/vote";
const ACTION_DOMAIN: &[u8] = b"silt-sdk-localnet-v1/action";

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Vote {
    pub public_key: Vec<u8>,
    pub signature: Vec<u8>,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Proposal {
    pub genesis: Hash,
    pub parent: Hash,
    pub height: u64,
    /// Hash of the executed header, excluding the detached certificate.
    pub hash: Hash,
}

pub fn account_id(public_key: &[u8]) -> Account {
    let digest = Sha384::new()
        .chain_update(b"silt-ml-dsa-65-account-v9\0")
        .chain_update(public_key)
        .finalize();
    digest[..32].try_into().expect("32 bytes")
}

fn verify_signature(domain: &[u8], message: &[u8], vote: &Vote) -> Result<Account, &'static str> {
    let pk: [u8; 1952] = vote
        .public_key
        .as_slice()
        .try_into()
        .map_err(|_| "wrong ML-DSA-65 public key length")?;
    let sig: &[u8; 3309] = vote
        .signature
        .as_slice()
        .try_into()
        .map_err(|_| "wrong ML-DSA-65 signature length")?;
    let public_key =
        ml_dsa_65::PublicKey::try_from_bytes(pk).map_err(|_| "invalid ML-DSA-65 public key")?;
    if !public_key.verify(message, sig, domain) {
        return Err("invalid ML-DSA-65 signature");
    }
    Ok(account_id(&pk))
}

/// Private SCP externalization: caller constructs the canonical statement from chain state.
pub fn verify_scp_externalize(message: &[u8], vote: &Vote) -> Result<Account, &'static str> {
    verify_signature(b"silt-scp-prototype/consensus-envelope/v1", message, vote)
}

pub fn verify_scp_voting_key(genesis: &Hash, owner: &Account, height: u32, proof: &Vote) -> Result<Account, &'static str> {
    verify_signature(b"silt-scp/voting-key-possession/v1", &(genesis, owner, height).encode(), proof)
}

pub fn verify_scp_vote_window(message: &[u8], vote: &Vote) -> Result<Account, &'static str> {
    verify_signature(b"silt-scp/v43-vote-window/v1",message,vote)
}

pub fn verify_action(genesis: &Hash, payload: &[u8], vote: &Vote) -> Result<Account, &'static str> {
    verify_signature(ACTION_DOMAIN, &(genesis, payload).encode(), vote)
}

/// Individual attendance authenticates a finalized parent separately from its consensus ballot.
pub fn verify_scp_attendance(genesis: &Hash, height: u32, hash: &Hash, vote: &Vote) -> Result<Account, &'static str> {
    verify_signature(b"silt-scp/parent-attendance/v1", &(genesis, height, hash).encode(), vote)
}

pub fn verify_scp_manifest(genesis: &Hash, height: u32, hash: &Hash, count: u32, root: &Hash, vote: &Vote) -> Result<Account, &'static str> {
    verify_signature(b"silt-scp/attendance-manifest/v1", &(genesis, height, hash, count, root).encode(), vote)
}

pub fn verify_vote(proposal: &Proposal, vote: &Vote) -> Result<Account, &'static str> {
    verify_signature(VOTE_DOMAIN, &proposal.encode(), vote)
}

/// Vote thresholds use only backing assigned to the parent state’s elected
/// validators. Individual nominators do not have to be online.
pub fn check_certificate(
    proposal: &Proposal,
    elected: &[(Account, u64)],
    min_signers: u32,
    min_stake: u64,
    votes: &[Vote],
) -> Result<u64, &'static str> {
    if elected.is_empty()
        || elected.len() > MAX_VALIDATORS
        || votes.len() > elected.len()
        || votes.len() < min_signers as usize
    {
        return Err("certificate signer count outside bounds");
    }
    let mut members = alloc::collections::BTreeMap::new();
    let mut total = 0u64;
    for &(owner, amount) in elected {
        if amount == 0 || members.insert(owner, amount).is_some() {
            return Err("invalid elected set");
        }
        total = total.checked_add(amount).ok_or("elected stake overflow")?;
    }
    let mut signed = 0u64;
    let mut seen = BTreeSet::new();
    for vote in votes {
        let owner = verify_vote(proposal, vote)?;
        if !seen.insert(owner) {
            return Err("duplicate validator vote");
        }
        signed += *members.get(&owner).ok_or("unelected validator vote")?;
    }
    if signed < min_stake || u128::from(signed) * 3 <= u128::from(total) * 2 {
        return Err("insufficient elected signing stake");
    }
    Ok(signed)
}

// Difficulty is an expected trial count, scoped to the short fixed-difficulty
// local chain. All four fields plus the seal's nonce contribute to every hash.
fn work_prefix(genesis: &Hash, parent: &Hash, height: u64, payload: &Hash) -> Sha384 {
    Sha384::new()
        .chain_update(b"silt-sdk-localnet-v1/pow\0")
        .chain_update(genesis)
        .chain_update(parent)
        .chain_update(height.to_be_bytes())
        .chain_update(payload)
}

fn sufficient(prefix: &Sha384, difficulty: u32, nonce: u64) -> bool {
    let hash = prefix.clone().chain_update(nonce.to_be_bytes()).finalize();
    let top = u64::from_be_bytes(hash[..8].try_into().expect("8 bytes"));
    u128::from(top) < (1u128 << 64) / u128::from(difficulty)
}

pub fn check_work(
    genesis: &Hash,
    parent: &Hash,
    height: u64,
    payload: &Hash,
    difficulty: u32,
    nonce: u64,
) -> Result<(), &'static str> {
    if difficulty == 0 {
        return Err("zero PoW difficulty");
    }
    if !sufficient(
        &work_prefix(genesis, parent, height, payload),
        difficulty,
        nonce,
    ) {
        return Err("insufficient proof of work");
    }
    Ok(())
}

#[cfg(feature = "std")]
pub fn mine_nonce(
    genesis: &Hash,
    parent: &Hash,
    height: u64,
    payload: &Hash,
    difficulty: u32,
) -> u64 {
    mine_nonce_while(genesis, parent, height, payload, difficulty, || true)
        .expect("nonce range exhausted")
}

#[cfg(feature = "std")]
pub fn mine_nonce_while(
    genesis: &Hash,
    parent: &Hash,
    height: u64,
    payload: &Hash,
    difficulty: u32,
    mut current: impl FnMut() -> bool,
) -> Option<u64> {
    assert!(difficulty > 0, "positive difficulty required");
    let prefix = work_prefix(genesis, parent, height, payload);
    for nonce in 0..=u64::MAX {
        if nonce % 1_024 == 0 && !current() {
            return None;
        }
        if sufficient(&prefix, difficulty, nonce) {
            return Some(nonce);
        }
    }
    None
}

#[cfg(feature = "std")]
mod signing;
#[cfg(feature = "std")]
pub use signing::Signer;

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn deterministic_pow_binds_every_field() {
        let genesis = [1; 32];
        let parent = [2; 32];
        let payload = [3; 32];
        let difficulty = 4096;
        let nonce = mine_nonce(&genesis, &parent, 7, &payload, difficulty);
        assert!(check_work(&genesis, &parent, 7, &payload, difficulty, nonce).is_ok());
        assert!(
            (0..nonce).all(|n| check_work(&genesis, &parent, 7, &payload, difficulty, n).is_err())
        );
        // These inputs are fixed vectors. A changed field gets a new independent hash.
        for (g, p, h, b) in [
            ([0; 32], parent, 7, payload),
            (genesis, [0; 32], 7, payload),
            (genesis, parent, 8, payload),
            (genesis, parent, 7, [0; 32]),
        ] {
            assert!(check_work(&g, &p, h, &b, difficulty, nonce).is_err());
        }
        assert!(check_work(&genesis, &parent, 7, &payload, 0, nonce).is_err());
    }

    #[test]
    fn quorum_offline_recovery_and_durable_locks() {
        let dir = std::env::temp_dir().join(format!(
            "silt-consensus-votes-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let proposal = Proposal {
            genesis: [1; 32],
            parent: [2; 32],
            height: 19,
            hash: [3; 32],
        };
        let signers: Vec<_> = (1..=4).map(|i| Signer::from_seed(&[i; 32])).collect();
        let committee: Vec<_> = signers.iter().map(|s| (s.account(), 100)).collect();
        let mut votes: Vec<_> = signers[..2]
            .iter()
            .map(|s| s.sign_vote(&dir, &proposal).unwrap())
            .collect();
        assert!(check_certificate(&proposal, &committee, 2, 0, &votes).is_err());
        votes.push(signers[2].sign_vote(&dir, &proposal).unwrap());
        assert_eq!(
            check_certificate(&proposal, &committee, 3, 300, &votes),
            Ok(300)
        );
        assert!(check_certificate(&proposal, &committee, 3, 301, &votes).is_err());
        assert!(check_certificate(&proposal, &committee, 4, 300, &votes).is_err());
        votes.reverse();
        assert_eq!(
            check_certificate(&proposal, &committee, 3, 300, &votes),
            Ok(300)
        );
        let mut duplicates = votes.clone();
        duplicates[0] = duplicates[1].clone();
        assert!(check_certificate(&proposal, &committee, 3, 300, &duplicates).is_err());
        let unequal = [(signers[0].account(), 2), (signers[1].account(), 1)];
        let one = &votes[2..];
        assert!(check_certificate(&proposal, &unequal, 1, 0, one).is_err()); // exactly 2/3

        let restarted = Signer::from_seed(&[1; 32]);
        assert_eq!(restarted.sign_vote(&dir, &proposal).unwrap(), one[0]);
        let mut other = proposal.clone();
        other.parent = [5; 32];
        assert!(restarted.sign_vote(&dir, &other).is_err());
        assert!(verify_vote(&other, &one[0]).is_err());
        let action = restarted.sign_action(&proposal.genesis, &proposal.encode());
        assert_eq!(
            verify_action(&proposal.genesis, &proposal.encode(), &action),
            Ok(restarted.account())
        );
        assert!(verify_vote(&proposal, &action).is_err());
        assert!(verify_action(&[9; 32], &proposal.encode(), &action).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
