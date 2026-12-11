//! Gossip messages of the `/{genesis}/silt/finality/1` notification protocol (SCALE).

use codec::{Decode, Encode};
use sp_core::H256;
use sp_silt_consensus::{CertPrecommit, FinalityCertificate, SeatId, SetId, Signature, VoteMessage};

/// A prevote inside a catch-up.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct CatchUpPrevote {
    pub seat: SeatId,
    pub target_hash: H256,
    pub target_number: u32,
    pub signature: Signature,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub enum GossipMessage {
    /// A signed prevote, precommit or primary proposal.
    #[codec(index = 0)]
    Vote { set_id: SetId, round: u64, message: VoteMessage, signature: Signature, id: SeatId },
    /// A commit (also the justification format).
    #[codec(index = 1)]
    Commit(FinalityCertificate),
    /// A peer's view.
    #[codec(index = 2)]
    Neighbor { set_id: SetId, round: u64, last_finalized: u32 },
    /// Ask a peer for the votes of its last completed round.
    #[codec(index = 3)]
    CatchUpRequest { set_id: SetId, round: u64 },
    /// The votes of a completed round.
    #[codec(index = 4)]
    CatchUp {
        set_id: SetId,
        round: u64,
        prevotes: Vec<CatchUpPrevote>,
        precommits: Vec<CertPrecommit>,
        base_hash: H256,
        base_number: u32,
    },
    /// R-M1: "this network peer holds `seat` in set `set_id`", signed with the seat's key.
    /// Sent directly to each peer (never gossiped on). A peer that proves a seat of the
    /// current set gets votes and is never put in, or refused by, the untrusted authority
    /// pool, so strangers that claim the role cannot crowd real validators out.
    #[codec(index = 5)]
    Hello { set_id: SetId, seat: SeatId, peer: Vec<u8>, signature: Signature },
}

/// Signing context of [`GossipMessage::Hello`].
pub const HELLO_CONTEXT: &[u8] = b"silt/finality-hello/v1";

/// What a [`GossipMessage::Hello`] signs: the chain, the set, the seat and the sender's
/// network identity, so a hello cannot be replayed by another peer or on another chain.
pub fn hello_payload(genesis: &H256, set_id: SetId, seat: SeatId, peer: &[u8]) -> Vec<u8> {
    (HELLO_CONTEXT, genesis, set_id, seat, peer).encode()
}

impl GossipMessage {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Vote { .. } => "vote",
            Self::Commit(_) => "commit",
            Self::Neighbor { .. } => "neighbor",
            Self::CatchUpRequest { .. } | Self::CatchUp { .. } => "catch_up",
            Self::Hello { .. } => "hello",
        }
    }
}

fn topic(tag: &[u8], parts: &[u64]) -> H256 {
    let mut buf = tag.to_vec();
    for p in parts {
        buf.extend_from_slice(&p.to_le_bytes());
    }
    H256(sp_core::hashing::blake2_256(&buf))
}

/// Topic of the votes of `(set_id, round)`.
pub fn round_topic(set_id: SetId, round: u64) -> H256 {
    topic(b"silt/finality/round", &[set_id, round])
}

/// Topic of the commits of `set_id`.
pub fn global_topic(set_id: SetId) -> H256 {
    topic(b"silt/finality/global", &[set_id])
}
