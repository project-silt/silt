//! # Silt finality
//!
//! A GRANDPA-style finality gadget for Silt (DESIGN.md "Consensus"): a committee of seats,
//! drawn each epoch by the runtime (`pallet-silt-seats`), finalizes blocks with more than two
//! thirds of its votes. Block production (Silt slots) never waits for it.
//!
//! Credit: the round logic is the unchanged `finality-grandpa` voter crate (Parity
//! Technologies, Apache-2.0; GRANDPA by Alistair Stewart and Eleftherios Kokoris-Kogia).
//! The environment, gossip, committee handoff and justification handling are new code
//! modelled on the design of `sc-consensus-grandpa` (Parity Technologies); none of its
//! code is copied. The vote journal (record before signing) follows Silt's own
//! `substrate/consensus/src/checkpoint/journal.rs`.
//!
//! Differences from GRANDPA as used by Polkadot:
//! - voter ids are seat ids (`u32`) and signatures are ML-DSA-65 (3,309 bytes);
//! - rounds are paced at `RoundPeriodMs` (genesis parameter, 30 s on mainnet);
//! - a node can hold several seats and runs one voter per committee seat it holds;
//! - commits are gossiped every [`commit_every`] rounds (and for committee changes): every
//!   round up to [`COMMIT_EVERY_ROUND_UP_TO`] members, then one round more per that many
//!   members, so a commit's bytes per round stay about the same and observers lag at most a
//!   few rounds;
//! - committee changes are read from runtime state (`finality_state`) at the finalized block
//!   rather than tracked in a client-side fork tree;
//! - warp sync is not supported in this phase.

pub mod chain;
pub mod environment;
pub mod gossip;
pub mod import;
pub mod journal;
pub mod keystore;
pub mod messages;
pub mod metrics;
pub mod rpc;
pub mod watermark;
pub mod worker;

pub use chain::{ChainAccess, ClientChain};
pub use environment::{Environment, FinalityNetwork, SetInfo, Shared};
pub use import::SiltBlockImport;
pub use journal::VoteJournal;
pub use keystore::SeatKeystore;
pub use worker::{FinalityParams, run_finality};

use sp_core::H256;
use sp_silt_consensus::{SeatId, Signature};

/// Neighbor packets are resent every this many worker ticks.
pub const COMMIT_GOSSIP_EVERY_ROUNDS: u64 = 10;
/// Committees up to this size gossip a commit every round. Full nodes (RPC, explorers,
/// exchanges) finalize only from commits: they no longer catch up on rounds (W7 N-M2). A
/// commit carries about two thirds of the members' signatures (3,309 bytes each): ~75 KB at
/// 32 members.
pub const COMMIT_EVERY_ROUND_UP_TO: usize = 32;

/// Rounds between gossiped commits for a committee of `members` (W7 re-check: scale with the
/// committee, no cliff at 32): 1 up to 32 members, 2 up to 64, ..., 5 for the configured 150.
/// A commit's size grows with the committee, so the bytes per round stay near the 32-member
/// level, and observers lag at most this many rounds (2.5 minutes at 150 on mainnet).
pub fn commit_every(members: usize) -> u64 {
    members.div_ceil(COMMIT_EVERY_ROUND_UP_TO).max(1) as u64
}
/// Most bytes in one finality notification (a catch-up of 150 × 2 votes fits).
pub const MAX_NOTIFICATION_SIZE: u64 = 2 * 1024 * 1024;
/// Log target.
pub const LOG_TARGET: &str = "silt-finality";

/// Block number type.
pub type Number = u32;
/// A finality-grandpa signed message with Silt types.
pub type SignedMessage = finality_grandpa::SignedMessage<H256, Number, Signature, SeatId>;
/// A finality-grandpa commit with Silt types.
pub type Commit = finality_grandpa::Commit<H256, Number, Signature, SeatId>;

/// Protocol name: `/{genesis}/silt/finality/1`.
pub fn protocol_name(genesis: &H256) -> String {
    format!("/{}/silt/finality/1", hex::encode(genesis.as_bytes()))
}

/// Errors of the finality gadget.
#[derive(Debug)]
pub enum Error {
    Grandpa(finality_grandpa::Error),
    Chain(String),
    /// The committee changed: restart the voters.
    SetChange,
    Network(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Grandpa(e) => write!(f, "grandpa: {e:?}"),
            Error::Chain(e) => write!(f, "chain: {e}"),
            Error::SetChange => write!(f, "committee changed"),
            Error::Network(e) => write!(f, "network: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<finality_grandpa::Error> for Error {
    fn from(e: finality_grandpa::Error) -> Self {
        Error::Grandpa(e)
    }
}

/// A sink that drops everything (the voters' global out: commits are gossiped from
/// `finalize_block` instead).
pub struct NullSink;

impl<T> futures::Sink<T> for NullSink {
    type Error = Error;
    fn poll_ready(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Error>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn start_send(self: std::pin::Pin<&mut Self>, _: T) -> Result<(), Error> {
        Ok(())
    }
    fn poll_flush(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Error>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn poll_close(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Error>> {
        std::task::Poll::Ready(Ok(()))
    }
}

/// Convert between `finality_grandpa::Message` and the SCALE-identical [`VoteMessage`].
pub fn to_vote(m: &finality_grandpa::Message<H256, Number>) -> sp_silt_consensus::VoteMessage {
    use finality_grandpa::Message as M;
    use sp_silt_consensus::VoteMessage as V;
    match m {
        M::Prevote(p) => V::Prevote(p.target_hash, p.target_number),
        M::Precommit(p) => V::Precommit(p.target_hash, p.target_number),
        M::PrimaryPropose(p) => V::PrimaryPropose(p.target_hash, p.target_number),
    }
}

/// See [`to_vote`].
pub fn from_vote(v: &sp_silt_consensus::VoteMessage) -> finality_grandpa::Message<H256, Number> {
    use finality_grandpa::{Message as M, Precommit, Prevote, PrimaryPropose};
    use sp_silt_consensus::VoteMessage as V;
    match *v {
        V::Prevote(h, n) => M::Prevote(Prevote::new(h, n)),
        V::Precommit(h, n) => M::Precommit(Precommit::new(h, n)),
        V::PrimaryPropose(h, n) => M::PrimaryPropose(PrimaryPropose { target_hash: h, target_number: n }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codec::Encode;

    #[test]
    fn commits_thin_out_with_the_committee_without_a_cliff() {
        assert_eq!([1, 32, 33, 64, 65, 150, 1_000].map(commit_every), [1, 1, 2, 2, 3, 5, 32]);
        assert_eq!(commit_every(0), 1);
    }

    #[test]
    fn vote_message_is_scale_identical_to_grandpa() {
        let h = H256::repeat_byte(7);
        for m in [
            finality_grandpa::Message::Prevote(finality_grandpa::Prevote::new(h, 5)),
            finality_grandpa::Message::Precommit(finality_grandpa::Precommit::new(h, 6)),
            finality_grandpa::Message::PrimaryPropose(finality_grandpa::PrimaryPropose {
                target_hash: h,
                target_number: 7,
            }),
        ] {
            assert_eq!(m.encode(), to_vote(&m).encode());
            assert_eq!(from_vote(&to_vote(&m)), m);
        }
    }
}
