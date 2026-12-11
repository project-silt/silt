//! Gossip: the message validator and the network used by the voters.
//!
//! The validator (modelled on `sc-consensus-grandpa`'s) drops messages for other sets,
//! rounds more than one behind or ahead, non-members, bad signatures and (through the gossip
//! engine's known-message cache) duplicates. Each vote's signature is checked once.
//!
//! Who gets what (Dec 10, W6: full nodes got no finality unless they were reserved peers):
//! - Any connected peer (bounded slots, see `node/src/service.rs`) gets commits, neighbor
//!   packets and catch-ups, so every full node, RPC node and explorer follows finality.
//! - Votes go only to trusted peers (the node's reserved peers), peers that prove a seat of the
//!   current set (a seat-key-signed hello, R-M1), and a small pool of peers that only say they
//!   are validators. Observers need only commits.
//! - Untrusted peers are rate-limited (messages and bytes per second) before anything is
//!   decoded or verified, their catch-up requests are served at most once per
//!   `CATCH_UP_SERVE_EVERY`, and their votes are dropped unverified unless they are validators.
//!   Trusted peers have no limits, so a flood from strangers cannot crowd out the validators'
//!   own vote exchange.
//! - Undecodable messages, bad signatures, bad commits and bad catch-ups cost reputation, so
//!   the network layer disconnects and bans persistent offenders.

use crate::{
    LOG_TARGET, SignedMessage,
    environment::{FinalityNetwork, SetInfo, Shared},
    from_vote,
    messages::{CatchUpPrevote, GossipMessage, HELLO_CONTEXT, global_topic, round_topic, hello_payload},
    to_vote,
};
use codec::{Decode, Encode};
use futures::{
    StreamExt,
    channel::mpsc,
    stream::{self, BoxStream},
};
use parking_lot::{Mutex, RwLock};
use sc_network::ReputationChange;
use sc_network_gossip::{GossipEngine, MessageIntent, ValidationResult, Validator, ValidatorContext};
use sc_network_types::PeerId;
use sp_core::H256;
use sp_runtime::traits::Block as BlockT;
use sp_silt_consensus::{CertPrecommit, FinalityCertificate, SeatId, SetId, VoteMessage, context, vote_payload};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

/// Validator view: the current set and the round the local voters are in.
#[derive(Default)]
pub struct View {
    pub set: Option<Arc<SetInfo>>,
    /// The next set (drawn on chain, not yet in force locally), to accept its commits.
    pub next_set: Option<Arc<SetInfo>>,
    pub round: u64,
    pub last_finalized: u32,
}

/// Something the worker must handle.
pub enum Inbound {
    CatchUp { set_id: SetId, catch_up: finality_grandpa::CatchUp<H256, u32, sp_silt_consensus::Signature, SeatId> },
    NextSetCommit(FinalityCertificate),
}

pub struct GossipValidator {
    pub view: RwLock<View>,
    shared: Arc<Shared>,
    own_seats: RwLock<HashSet<SeatId>>,
    peers: RwLock<HashMap<PeerId, (SetId, u64)>>,
    /// Catch-up requests this node sent and is waiting on: peer -> when (N-M2, N-L1). Only an
    /// answer to one of these is accepted, and each peer has its own timer.
    catch_up_asked: Mutex<HashMap<PeerId, Instant>>,
    inbound: mpsc::UnboundedSender<Inbound>,
    /// Highest commit target accepted per set: a commit that finalizes nothing newer is
    /// dropped (not verified, not forwarded).
    best_commit: Mutex<(SetId, u32)>,
    /// First round heard per set by this process (see the vote doppelganger rule).
    first_vote_round: Mutex<HashMap<SetId, u64>>,
    /// When the gossip engine may next resend live messages to peers that already have them.
    next_rebroadcast: Mutex<Instant>,
    /// The node's reserved peers: never rate-limited, always sent votes.
    trusted: RwLock<HashSet<PeerId>>,
    /// Connected untrusted peers that say they are validators (they get votes). The role is
    /// self-declared, so at most [`MAX_UNTRUSTED_AUTHORITIES`] are kept; more are treated as
    /// observers (never disconnected: a real validator may be among them, R-M1).
    authorities: RwLock<HashSet<PeerId>>,
    /// Peers that proved a seat of a set with a signed hello (R-M1): peer -> (set, seat).
    /// They get votes and are not limited by the authority pool.
    proven: RwLock<HashMap<PeerId, (SetId, SeatId)>>,
    /// (peer, set) whose hello was already verified once: one ML-DSA verify per peer per set.
    hello_checked: Mutex<HashSet<(PeerId, SetId)>>,
    /// This node's network identity, and its signed hellos for the current set.
    local_peer: RwLock<Option<PeerId>>,
    hellos: RwLock<Vec<Vec<u8>>>,
    /// Per untrusted authority-role peer: (window start, vote verifies) for the verify budget.
    verifies: Mutex<HashMap<PeerId, (Instant, u32)>>,
    /// Per untrusted peer: (window start, messages, bytes) for the inbound rate limit.
    rates: Mutex<HashMap<PeerId, (Instant, u32, usize)>>,
    /// Per peer: when its last catch-up request was served.
    catch_up_served: Mutex<HashMap<PeerId, Instant>>,
    /// Reputation changes waiting for the gossip engine (applied each time it is polled).
    reports: Mutex<Vec<(PeerId, ReputationChange)>>,
}

/// Inbound limit per untrusted peer, per second. A live round is a few votes and one commit
/// per validator; neighbor packets come every few seconds. This is ~10x what an honest peer
/// sends with a full committee.
pub const UNTRUSTED_MSGS_PER_SEC: u32 = 200;
pub const UNTRUSTED_BYTES_PER_SEC: usize = 2 * 1024 * 1024;
/// An untrusted peer's catch-up request is answered at most this often.
pub const CATCH_UP_SERVE_EVERY: Duration = Duration::from_secs(5);
/// How long a catch-up request waits for its answer; after that the answer is refused and
/// another peer may be asked.
pub const CATCH_UP_TIMEOUT: Duration = Duration::from_secs(10);
/// Catch-up requests in flight at once (to reserved or validator-role peers; a stranger is
/// asked only when none is in flight).
pub const MAX_CATCH_UP_IN_FLIGHT: usize = 3;
/// Untrusted peers that may hold the (self-declared) authority role at once. Real validators
/// reserve each other (silt/NPOS.md 6.5) and do not count. Without a cap, strangers claiming
/// the role could fill a validator's inbound slots and each get votes and a verify budget.
pub const MAX_UNTRUSTED_AUTHORITIES: usize = 4;
/// Vote signature checks per second for an untrusted authority-role peer. A real validator
/// sends ~4 votes a round per seat it holds; this caps a liar's cost to us.
pub const UNTRUSTED_VERIFIES_PER_SEC: u32 = 20;

const COST_UNDECODABLE: ReputationChange = ReputationChange::new(-(1 << 10), "silt-finality: undecodable");
const COST_BAD_SIGNATURE: ReputationChange = ReputationChange::new(-(1 << 13), "silt-finality: bad vote signature");
const COST_BAD_COMMIT: ReputationChange = ReputationChange::new(-(1 << 13), "silt-finality: bad commit");
const COST_BAD_CATCH_UP: ReputationChange = ReputationChange::new(-(1 << 12), "silt-finality: bad catch-up");
const COST_RATE: ReputationChange = ReputationChange::new(-(1 << 10), "silt-finality: over rate limit");
const COST_UNSOLICITED_VOTE: ReputationChange = ReputationChange::new(-(1 << 8), "silt-finality: vote from non-validator");
const COST_CATCH_UP_SPAM: ReputationChange = ReputationChange::new(-(1 << 8), "silt-finality: catch-up request too soon");
const COST_UNSOLICITED_CATCH_UP: ReputationChange = ReputationChange::new(-(1 << 10), "silt-finality: catch-up not asked for");
/// A bad signature from an untrusted peer. R-M1: this was -(1 << 28), so six bad signatures
/// banned a peer, and an honest validator that relayed stale votes around a set change could
/// be banned that way. The verify budget already caps what a liar costs us (20 verifies a
/// second), so the penalty only needs to make a persistent liar drop off over minutes.
const COST_STRANGER_BAD_SIGNATURE: ReputationChange =
    ReputationChange::new(-(1 << 20), "silt-finality: bad vote signature from untrusted peer");
const COST_BAD_HELLO: ReputationChange = ReputationChange::new(-(1 << 20), "silt-finality: bad hello");

const NULL_TOPIC: H256 = H256::zero();

/// The gossip engine asks every 750 ms whether to resend each live message to peers that
/// already have it. As in GRANDPA, that is allowed only this often: new peers still get every
/// live message at once, and a resend only helps a peer that lost one, which is rare.
/// Allowing it every time resent all live votes ~80 times a minute.
pub const REBROADCAST_AFTER: Duration = Duration::from_secs(60);

impl GossipValidator {
    /// The highest block number targeted by a commit this node verified (R8-M1): the node's
    /// own signal that it is behind, which a peer cannot fake by claiming a high best block.
    pub fn verified_target(&self) -> u32 {
        self.best_commit.lock().1
    }

    pub fn new(shared: Arc<Shared>, inbound: mpsc::UnboundedSender<Inbound>) -> Self {
        Self {
            view: RwLock::new(View::default()),
            shared,
            own_seats: RwLock::new(HashSet::new()),
            peers: RwLock::new(HashMap::new()),
            catch_up_asked: Mutex::new(HashMap::new()),
            inbound,
            best_commit: Mutex::new((0, 0)),
            first_vote_round: Mutex::new(HashMap::new()),
            next_rebroadcast: Mutex::new(Instant::now() + REBROADCAST_AFTER),
            trusted: RwLock::new(HashSet::new()),
            authorities: RwLock::new(HashSet::new()),
            proven: RwLock::new(HashMap::new()),
            hello_checked: Mutex::new(HashSet::new()),
            local_peer: RwLock::new(None),
            hellos: RwLock::new(Vec::new()),
            verifies: Mutex::new(HashMap::new()),
            rates: Mutex::new(HashMap::new()),
            catch_up_served: Mutex::new(HashMap::new()),
            reports: Mutex::new(Vec::new()),
        }
    }

    /// The node's reserved peers (from `--reserved-nodes`): unlimited, and always sent votes.
    pub fn set_trusted(&self, peers: impl IntoIterator<Item = PeerId>) {
        *self.trusted.write() = peers.into_iter().collect();
    }

    fn is_trusted(&self, who: &PeerId) -> bool {
        self.trusted.read().contains(who)
    }

    fn gets_votes(&self, who: &PeerId) -> bool {
        self.is_trusted(who) || self.authorities.read().contains(who) || self.is_proven(who)
    }

    /// True if `who` proved a seat of the current set with a signed hello (R-M1).
    fn is_proven(&self, who: &PeerId) -> bool {
        let current = self.view.read().set.as_ref().map(|s| s.set_id);
        self.proven.read().get(who).is_some_and(|(set, _)| Some(*set) == current)
    }

    /// This node's network identity (for its hellos).
    pub fn set_local_peer(&self, peer: PeerId) {
        *self.local_peer.write() = Some(peer);
    }

    pub fn local_peer(&self) -> Option<PeerId> {
        *self.local_peer.read()
    }

    /// This node's signed hellos for the current set (one per local seat in it).
    pub fn set_hellos(&self, hellos: Vec<Vec<u8>>) {
        *self.hellos.write() = hellos;
    }

    pub fn hellos(&self) -> Vec<Vec<u8>> {
        self.hellos.read().clone()
    }

    fn report(&self, who: &PeerId, change: ReputationChange) {
        self.reports.lock().push((*who, change));
    }

    /// Reputation changes for the gossip engine to apply.
    pub fn take_reports(&self) -> Vec<(PeerId, ReputationChange)> {
        std::mem::take(&mut *self.reports.lock())
    }

    /// Count one inbound message from an untrusted peer; false if over its limit.
    fn within_rate(&self, who: &PeerId, len: usize) -> bool {
        let now = Instant::now();
        let mut rates = self.rates.lock();
        let entry = rates.entry(*who).or_insert((now, 0, 0));
        if now.duration_since(entry.0) >= Duration::from_secs(1) {
            *entry = (now, 0, 0);
        }
        entry.1 = entry.1.saturating_add(1);
        entry.2 = entry.2.saturating_add(len);
        entry.1 <= UNTRUSTED_MSGS_PER_SEC && entry.2 <= UNTRUSTED_BYTES_PER_SEC
    }

    /// Count one vote verify for an untrusted authority-role peer; false if over its budget.
    fn within_verify_budget(&self, who: &PeerId) -> bool {
        let now = Instant::now();
        let mut v = self.verifies.lock();
        let entry = v.entry(*who).or_insert((now, 0));
        if now.duration_since(entry.0) >= Duration::from_secs(1) {
            *entry = (now, 0);
        }
        entry.1 = entry.1.saturating_add(1);
        entry.1 <= UNTRUSTED_VERIFIES_PER_SEC
    }

    /// Ask `who` for a catch-up if the per-peer timers and the in-flight cap allow it.
    /// Reserved and validator-role peers are preferred: a stranger is asked only when no
    /// request is in flight, so a stranger that never answers holds nothing for long.
    fn maybe_ask_catch_up(&self, who: &PeerId, preferred: bool) -> bool {
        let mut asked = self.catch_up_asked.lock();
        asked.retain(|_, t| t.elapsed() <= CATCH_UP_TIMEOUT);
        if asked.contains_key(who) {
            return false;
        }
        let room = if preferred { asked.len() < MAX_CATCH_UP_IN_FLIGHT } else { asked.is_empty() };
        if room {
            asked.insert(*who, Instant::now());
        }
        room
    }

    pub fn set_own_seats(&self, seats: HashSet<SeatId>) {
        *self.own_seats.write() = seats;
    }

    /// Does this node hold a seat of the current set? Only then does it vote, and so ask for
    /// (and accept) catch-ups; a node with keys for no seat of this set only observes
    /// (rc9c, val8).
    fn holds_current_seat(&self) -> bool {
        let view = self.view.read();
        let Some(set) = view.set.as_ref() else { return false };
        self.own_seats.read().iter().any(|s| set.members.iter().any(|(ms, _, _)| ms == s))
    }

    pub fn peers(&self) -> Vec<PeerId> {
        self.peers.read().keys().copied().collect()
    }

    fn kind_of(data: &[u8]) -> &'static str {
        match data.first() {
            Some(0) => "vote",
            Some(1) => "commit",
            Some(2) => "neighbor",
            Some(5) => "hello",
            _ => "catch_up",
        }
    }

    /// Build a catch-up from the last completed round, if newer than `round`.
    pub fn catch_up_for(&self, set_id: SetId, round: u64) -> Option<GossipMessage> {
        let st = self.shared.state.lock();
        let c = st.completed.as_ref()?;
        if c.set_id != set_id || c.round <= round {
            return None;
        }
        let mut prevotes = Vec::new();
        let mut precommits = Vec::new();
        for m in &c.votes {
            match &m.message {
                finality_grandpa::Message::Prevote(p) => prevotes.push(CatchUpPrevote {
                    seat: m.id,
                    target_hash: p.target_hash,
                    target_number: p.target_number,
                    signature: m.signature.clone(),
                }),
                finality_grandpa::Message::Precommit(p) => precommits.push(CertPrecommit {
                    seat: m.id,
                    target_hash: p.target_hash,
                    target_number: p.target_number,
                    signature: m.signature.clone(),
                }),
                _ => {}
            }
        }
        Some(GossipMessage::CatchUp {
            set_id,
            round: c.round,
            prevotes,
            precommits,
            base_hash: c.base.0,
            base_number: c.base.1,
        })
    }

    fn check_catch_up(&self, set: &SetInfo, msg: &GossipMessage) -> Option<Inbound> {
        let GossipMessage::CatchUp { set_id, round, prevotes, precommits, base_hash, base_number } = msg else {
            return None;
        };
        let g = self.shared.genesis;
        // Cheap checks before any signature (N-M2): each list at most one vote per member,
        // every seat a member, and enough distinct precommits for the threshold.
        let members = set.members.len();
        if prevotes.len() > members || precommits.len() > members {
            return None;
        }
        let distinct = |seats: Vec<SeatId>| {
            let mut s = HashSet::new();
            seats.into_iter().all(|seat| set.key(seat).is_some() && s.insert(seat)).then_some(s.len())
        };
        distinct(prevotes.iter().map(|p| p.seat).collect())?;
        if (distinct(precommits.iter().map(|p| p.seat).collect())? as u32) < set.threshold {
            return None;
        }
        // R9b-L1 (W7): the base is signed by nobody. It must at least not be above any vote
        // target; the node never waits on it or asks peers for it (worker.rs `Pending`).
        if prevotes.iter().map(|p| p.target_number).chain(precommits.iter().map(|p| p.target_number)).any(|n| n < *base_number) {
            return None;
        }
        let mut seen = HashSet::new();
        let mut out_pv = Vec::new();
        for p in prevotes {
            let v = VoteMessage::Prevote(p.target_hash, p.target_number);
            if !set.verify_vote(&g, *round, p.seat, &v, &p.signature) {
                return None;
            }
            out_pv.push(finality_grandpa::SignedPrevote {
                prevote: finality_grandpa::Prevote::new(p.target_hash, p.target_number),
                signature: p.signature.clone(),
                id: p.seat,
            });
        }
        let mut out_pc = Vec::new();
        for p in precommits {
            let v = VoteMessage::Precommit(p.target_hash, p.target_number);
            if !set.verify_vote(&g, *round, p.seat, &v, &p.signature) {
                return None;
            }
            seen.insert(p.seat);
            out_pc.push(finality_grandpa::SignedPrecommit {
                precommit: finality_grandpa::Precommit::new(p.target_hash, p.target_number),
                signature: p.signature.clone(),
                id: p.seat,
            });
        }
        if (seen.len() as u32) < set.threshold {
            return None;
        }
        Some(Inbound::CatchUp {
            set_id: *set_id,
            catch_up: finality_grandpa::CatchUp {
                round_number: *round,
                prevotes: out_pv,
                precommits: out_pc,
                base_hash: *base_hash,
                base_number: *base_number,
            },
        })
    }
}

impl<B: BlockT<Hash = H256>> Validator<B> for GossipValidator {
    fn new_peer(&self, context: &mut dyn ValidatorContext<B>, who: &PeerId, role: sc_network::ObservedRole) {
        self.peers.write().insert(*who, (0, 0));
        // Our seats' hellos go to every new peer, so a validator that is not our reserved
        // peer can prove itself to us and we to it (R-M1).
        let hellos = self.hellos();
        for h in hellos {
            self.shared.metrics.bytes("out", "hello", h.len());
            context.send_message(who, h);
        }
        if matches!(role, sc_network::ObservedRole::Authority) && !self.is_trusted(who) {
            let mut auth = self.authorities.write();
            // The role is self-declared. Past a small pool the peer is treated as an observer
            // (commits only) until it proves a seat with a hello. It is not disconnected: a
            // real validator may be among them (R-M1; it used to be a fatal report).
            if auth.len() < MAX_UNTRUSTED_AUTHORITIES {
                auth.insert(*who);
            }
        }
    }

    fn peer_disconnected(&self, _: &mut dyn ValidatorContext<B>, who: &PeerId) {
        self.peers.write().remove(who);
        self.authorities.write().remove(who);
        self.proven.write().remove(who);
        self.hello_checked.lock().retain(|(p, _)| p != who);
        self.verifies.lock().remove(who);
        self.rates.lock().remove(who);
        self.catch_up_served.lock().remove(who);
        self.catch_up_asked.lock().remove(who);
    }

    fn validate(&self, context: &mut dyn ValidatorContext<B>, sender: &PeerId, data: &[u8]) -> ValidationResult<H256> {
        self.shared.metrics.bytes("in", Self::kind_of(data), data.len());
        let trusted = self.is_trusted(sender);
        if !trusted && !self.within_rate(sender, data.len()) {
            self.report(sender, COST_RATE);
            return ValidationResult::Discard;
        }
        let Ok(msg) = GossipMessage::decode(&mut &data[..]) else {
            self.report(sender, COST_UNDECODABLE);
            return ValidationResult::Discard;
        };
        let view = self.view.read();
        let Some(set) = view.set.clone() else { return ValidationResult::Discard };
        let g = self.shared.genesis;
        match &msg {
            GossipMessage::Vote { set_id, round, message, signature, id } => {
                if *set_id != set.set_id || round.saturating_add(1) < view.round || *round > view.round.saturating_add(1) {
                    return ValidationResult::Discard;
                }
                // Votes travel between validators only; a non-validator stranger has no reason
                // to send one, and checking its signature would cost us an ML-DSA verify.
                let proven = self.proven.read().get(sender).is_some_and(|(s, _)| *s == set.set_id);
                if !trusted && !proven && !self.authorities.read().contains(sender) {
                    self.report(sender, COST_UNSOLICITED_VOTE);
                    return ValidationResult::Discard;
                }
                // Cheap rejections before the verify: the seat must be in the set, and an
                // untrusted (self-declared) validator has a small verify budget.
                if set.key(*id).is_none() {
                    self.report(sender, COST_BAD_SIGNATURE);
                    return ValidationResult::Discard;
                }
                // R-L1 (W7): a peer that proved a seat of this set with a signed hello relays
                // the whole committee's votes (about 2n a round, in bursts), so it gets the
                // trusted budget. Proven entries are capped at 2n per set, and a bad signature
                // from one costs the full penalty.
                if !trusted && !proven && !self.within_verify_budget(sender) {
                    self.report(sender, COST_RATE);
                    return ValidationResult::Discard;
                }
                if !set.verify_vote(&g, *round, *id, message, signature) {
                    self.report(sender, if trusted || proven { COST_BAD_SIGNATURE } else { COST_STRANGER_BAD_SIGNATURE });
                    return ValidationResult::Discard;
                }
                crate::watermark::observe_round(*set_id, *round);
                // A vote by one of our seats that this process did not sign: adopt it into
                // the journal, so this node never signs a different vote in that round. It
                // is usually our own vote from before a restart that lost the journal, and
                // it still counts. Only a vote that conflicts with one we did sign proves
                // another live node runs the key.
                //
                // A vote from before our restart can only be for a round that was already
                // under way when this process first heard the set; a later round (more
                // than one past the first heard) began after we started, so an unsigned
                // vote there comes from another live node.
                let first = *self.first_vote_round.lock().entry(*set_id).or_insert(*round);
                if self.own_seats.read().contains(id) {
                    use crate::journal::Recorded;
                    match self.shared.journal.record(*set_id, *id, *round, message.phase(), message.target()) {
                        Recorded::Conflict => self.shared.doppelganger.seen_foreign(*id, "conflicting finality vote"),
                        Recorded::New if *round > first.saturating_add(1) => {
                            self.shared.doppelganger.seen_foreign(*id, "finality vote")
                        }
                        _ => {}
                    }
                }
                ValidationResult::ProcessAndKeep(round_topic(*set_id, *round))
            }
            GossipMessage::Commit(cert) => {
                {
                    let best = *self.best_commit.lock();
                    if (cert.set_id, cert.target_number) <= best
                        || (cert.set_id == set.set_id && cert.target_number <= view.last_finalized)
                    {
                        return ValidationResult::Discard;
                    }
                }
                let accept = |this: &Self| {
                    *this.best_commit.lock() = (cert.set_id, cert.target_number);
                    crate::watermark::observe_round(cert.set_id, cert.round);
                };
                if cert.set_id == set.set_id {
                    if cert.check(&g, &set.keyed(), |_, _| true).is_ok() {
                        accept(self);
                        return ValidationResult::ProcessAndKeep(global_topic(cert.set_id));
                    }
                } else if let Some(next) = view.next_set.as_ref().filter(|n| n.set_id == cert.set_id) {
                    if cert.check(&g, &next.keyed(), |_, _| true).is_ok() {
                        accept(self);
                        let _ = self.inbound.unbounded_send(Inbound::NextSetCommit(cert.clone()));
                        return ValidationResult::ProcessAndKeep(global_topic(cert.set_id));
                    }
                } else {
                    // A commit for a set we don't know (yet): not provably bad.
                    return ValidationResult::Discard;
                }
                self.report(sender, COST_BAD_COMMIT);
                ValidationResult::Discard
            }
            GossipMessage::Neighbor { set_id, round, .. } => {
                self.peers.write().insert(*sender, (*set_id, *round));
                // A neighbor packet is unsigned: only a reserved peer's may raise a first-use
                // key's vote floor (N-M1; the watermark also caps it a few rounds past what
                // was verified, and ignores it once the listen period is over).
                if trusted {
                    crate::watermark::observe_neighbor_round(*set_id, *round);
                }
                // Only voters catch up on rounds; an observer finalizes from commits alone, and
                // its catch-up requests were most of a validator's upload to observers.
                if *set_id == set.set_id
                    && *round > view.round.saturating_add(1)
                    && self.holds_current_seat()
                    && self.maybe_ask_catch_up(sender, trusted || self.authorities.read().contains(sender))
                {
                    let req = GossipMessage::CatchUpRequest { set_id: set.set_id, round: view.round }.encode();
                    self.shared.metrics.bytes("out", "catch_up", req.len());
                    context.send_message(sender, req);
                }
                ValidationResult::ProcessAndDiscard(NULL_TOPIC)
            }
            GossipMessage::CatchUpRequest { set_id, round } => {
                if !trusted {
                    let mut served = self.catch_up_served.lock();
                    let now = Instant::now();
                    if served.get(sender).is_some_and(|t| now.duration_since(*t) < CATCH_UP_SERVE_EVERY) {
                        drop(served);
                        self.report(sender, COST_CATCH_UP_SPAM);
                        return ValidationResult::Discard;
                    }
                    served.insert(*sender, now);
                }
                if let Some(reply) = self.catch_up_for(*set_id, *round) {
                    let bytes = reply.encode();
                    self.shared.metrics.bytes("out", "catch_up", bytes.len());
                    context.send_message(sender, bytes);
                }
                ValidationResult::ProcessAndDiscard(NULL_TOPIC)
            }
            GossipMessage::Hello { set_id, seat, peer, signature } => {
                // A hello for another set (one side has not enacted a change yet) is ignored
                // at no cost; the sender resends it (see `GossipNetwork::note_round`).
                if *set_id != set.set_id || self.proven.read().get(sender) == Some(&(*set_id, *seat)) {
                    return ValidationResult::Discard;
                }
                // Bound to the sender's identity, so a hello cannot be replayed by another peer.
                if peer.as_slice() != sender.to_bytes().as_slice() {
                    self.report(sender, COST_BAD_HELLO);
                    return ValidationResult::Discard;
                }
                // One verify per peer per set.
                if !self.hello_checked.lock().insert((*sender, *set_id)) {
                    return ValidationResult::Discard;
                }
                let ok = set
                    .key(*seat)
                    .is_some_and(|k| k.verify(HELLO_CONTEXT, &hello_payload(&g, *set_id, *seat, peer), signature));
                if !ok {
                    self.report(sender, COST_BAD_HELLO);
                    return ValidationResult::Discard;
                }
                let mut proven = self.proven.write();
                proven.retain(|_, (s, _)| *s == set.set_id);
                // At most two nodes per seat (a validator and its standby), so the map stays
                // bounded by the set size.
                if proven.len() < set.members.len().saturating_mul(2) {
                    proven.insert(*sender, (*set_id, *seat));
                    drop(proven);
                    // A proven validator does not hold one of the pool's few slots.
                    self.authorities.write().remove(sender);
                }
                ValidationResult::Discard
            }
            GossipMessage::CatchUp { set_id, round, .. } => {
                // Only an answer to a request this node sent, within the timeout (N-M2). An
                // observer never asks (it has no seats), so it never verifies a catch-up.
                let asked = self.catch_up_asked.lock().remove(sender).is_some_and(|t| t.elapsed() <= CATCH_UP_TIMEOUT);
                if !asked || !self.holds_current_seat() {
                    self.report(sender, COST_UNSOLICITED_CATCH_UP);
                    return ValidationResult::Discard;
                }
                if *set_id == set.set_id && *round > view.round {
                    match self.check_catch_up(&set, &msg) {
                        Some(inb) => {
                            let _ = self.inbound.unbounded_send(inb);
                        }
                        None => self.report(sender, COST_BAD_CATCH_UP),
                    }
                }
                ValidationResult::ProcessAndDiscard(NULL_TOPIC)
            }
        }
    }

    fn message_expired<'a>(&'a self) -> Box<dyn FnMut(H256, &[u8]) -> bool + 'a> {
        let view = self.view.read();
        let set_id = view.set.as_ref().map(|s| s.set_id);
        let next_id = view.next_set.as_ref().map(|s| s.set_id);
        let round = view.round;
        let last_finalized = view.last_finalized;
        let best_commit = *self.best_commit.lock();
        // Only the newest commit stays live: none older than the best one accepted or sent,
        // and, in the current set, none below what this node has finalized (a voter finalizes
        // by its own votes and discards most incoming commits, so the best accepted one alone
        // goes stale). Every live message is resent to all peers each minute; keeping a whole
        // epoch of commits made that traffic grow all epoch (GB an hour on the long run).
        Box::new(move |_topic, data| match GossipMessage::decode(&mut &data[..]) {
            Ok(GossipMessage::Vote { set_id: s, round: r, .. }) => Some(s) != set_id || r.saturating_add(1) < round,
            Ok(GossipMessage::Commit(c)) => {
                (Some(c.set_id) != set_id && Some(c.set_id) != next_id)
                    || (c.set_id, c.target_number) < best_commit
                    || (Some(c.set_id) == set_id && c.target_number < last_finalized)
            }
            _ => true,
        })
    }

    fn message_allowed<'a>(&'a self) -> Box<dyn FnMut(&PeerId, MessageIntent, &H256, &[u8]) -> bool + 'a> {
        // Decided at the first periodic resend of this pass, so a pass that only sends new
        // messages does not use up the allowance (an earlier version did, and messages lost
        // during a network split were then never resent).
        let mut rebroadcast: Option<bool> = None;
        Box::new(move |who, intent, _topic, data| {
            // Votes only to validators and reserved peers; everyone gets commits.
            if data.first() == Some(&0) && !self.gets_votes(who) {
                return false;
            }
            if matches!(intent, MessageIntent::PeriodicRebroadcast) {
                let allowed = *rebroadcast.get_or_insert_with(|| {
                    let mut next = self.next_rebroadcast.lock();
                    let now = Instant::now();
                    if now >= *next {
                        *next = now + REBROADCAST_AFTER;
                        true
                    } else {
                        false
                    }
                });
                if !allowed {
                    return false;
                }
            }
            self.shared.metrics.bytes("out", Self::kind_of(data), data.len());
            true
        })
    }
}

/// [`FinalityNetwork`] over a gossip engine, plus a local hub so the node's own voters see
/// each other's votes at once.
pub struct GossipNetwork<B: BlockT> {
    pub engine: Arc<Mutex<GossipEngine<B>>>,
    pub validator: Arc<GossipValidator>,
    hub: Mutex<HashMap<(SetId, u64), (Vec<SignedMessage>, Vec<mpsc::UnboundedSender<SignedMessage>>)>>,
    shared: Arc<Shared>,
}

impl<B: BlockT<Hash = H256>> GossipNetwork<B> {
    pub fn new(engine: Arc<Mutex<GossipEngine<B>>>, validator: Arc<GossipValidator>, shared: Arc<Shared>) -> Self {
        Self { engine, validator, hub: Mutex::new(HashMap::new()), shared }
    }

    pub fn send_neighbor(&self) {
        let view = self.validator.view.read();
        let Some(set) = view.set.as_ref() else { return };
        let msg = GossipMessage::Neighbor { set_id: set.set_id, round: view.round, last_finalized: view.last_finalized }.encode();
        let peers = self.validator.peers();
        drop(view);
        self.shared.metrics.bytes("out", "neighbor", msg.len().saturating_mul(peers.len()));
        self.engine.lock().send_message(peers, msg);
    }

    /// Send this node's hellos to every connected peer (R-M1).
    pub fn send_hellos(&self) {
        let hellos = self.validator.hellos();
        if hellos.is_empty() {
            return;
        }
        let peers = self.validator.peers();
        let mut engine = self.engine.lock();
        for h in hellos {
            self.shared.metrics.bytes("out", "hello", h.len().saturating_mul(peers.len()));
            engine.send_message(peers.clone(), h);
        }
    }

    /// Commits of `set_id` received from peers.
    pub fn commits(&self, set_id: SetId) -> BoxStream<'static, FinalityCertificate> {
        let rx = self.engine.lock().messages_for(global_topic(set_id));
        rx.filter_map(|n| async move {
            match GossipMessage::decode(&mut &n.message[..]) {
                Ok(GossipMessage::Commit(c)) => Some(c),
                _ => None,
            }
        })
        .boxed()
    }
}

impl<B: BlockT<Hash = H256>> FinalityNetwork for GossipNetwork<B> {
    fn round_messages(&self, set_id: SetId, round: u64) -> BoxStream<'static, SignedMessage> {
        let rx = self.engine.lock().messages_for(round_topic(set_id, round));
        let remote = rx.filter_map(move |n| async move {
            match GossipMessage::decode(&mut &n.message[..]) {
                Ok(GossipMessage::Vote { set_id: s, round: r, message, signature, id }) if s == set_id && r == round => {
                    Some(SignedMessage { message: from_vote(&message), signature, id })
                }
                _ => None,
            }
        });
        let (tx, local) = mpsc::unbounded();
        {
            let mut hub = self.hub.lock();
            let entry = hub.entry((set_id, round)).or_default();
            for m in &entry.0 {
                let _ = tx.unbounded_send(m.clone());
            }
            entry.1.push(tx);
            // Forget rounds well behind this one.
            hub.retain(|(s, r), _| *s == set_id && r.saturating_add(3) >= round);
        }
        stream::select(remote, local).boxed()
    }

    fn send_vote(&self, set_id: SetId, round: u64, msg: SignedMessage) {
        let gm = GossipMessage::Vote {
            set_id,
            round,
            message: to_vote(&msg.message),
            signature: msg.signature.clone(),
            id: msg.id,
        };
        self.engine.lock().gossip_message(round_topic(set_id, round), gm.encode(), false);
        let mut hub = self.hub.lock();
        let entry = hub.entry((set_id, round)).or_default();
        entry.0.push(msg.clone());
        entry.1.retain(|tx| tx.unbounded_send(msg.clone()).is_ok());
    }

    fn send_commit(&self, cert: FinalityCertificate) {
        {
            let mut best = self.validator.best_commit.lock();
            *best = (*best).max((cert.set_id, cert.target_number));
        }
        let topic = global_topic(cert.set_id);
        self.engine.lock().gossip_message(topic, GossipMessage::Commit(cert).encode(), false);
    }

    fn note_round(&self, set_id: SetId, round: u64) {
        let changed = {
            let mut view = self.validator.view.write();
            let same_set = view.set.as_ref().is_some_and(|s| s.set_id == set_id);
            if same_set && round > view.round {
                view.round = round;
                true
            } else {
                false
            }
        };
        if changed {
            self.send_neighbor();
            // Resent every 10 rounds for peers that had not enacted the set the first time.
            // A peer that already accepted it discards it without a verify.
            if round % 10 == 0 {
                self.send_hellos();
            }
            log::debug!(target: LOG_TARGET, "set {set_id}: entering round {round}");
        }
    }
}

/// Verify a vote payload (helper for tests).
pub fn vote_ok(set: &SetInfo, genesis: &H256, round: u64, seat: SeatId, msg: &VoteMessage, sig: &sp_silt_consensus::Signature) -> bool {
    set.key(seat)
        .is_some_and(|k| k.verify(context::FINALITY_VOTE, &vote_payload(genesis, set.set_id, round, msg), sig))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{environment::Doppelganger, journal::VoteJournal, metrics::Metrics};

    type TestBlock = sp_runtime::generic::Block<
        sp_runtime::generic::Header<u32, sp_runtime::traits::BlakeTwo256>,
        sp_runtime::OpaqueExtrinsic,
    >;

    #[test]
    fn only_the_newest_commit_stays_live() {
        let shared = Arc::new(Shared::new(
            H256::zero(),
            Duration::from_secs(6),
            Metrics::default(),
            Arc::new(VoteJournal::new(None)),
            Arc::new(Doppelganger::new(Duration::ZERO, true)),
        ));
        let (tx, _rx) = mpsc::unbounded();
        let v = GossipValidator::new(shared, tx);
        let key = sp_silt_consensus::Signer::from_seed(sp_silt_consensus::dev_seed("//c")).public();
        v.view.write().set = Some(Arc::new(SetInfo::new(4, vec![(0, 0, key)]).unwrap()));
        *v.best_commit.lock() = (4, 100);
        let commit = |set_id, n| {
            GossipMessage::Commit(FinalityCertificate {
                set_id,
                round: 1,
                target_hash: H256::zero(),
                target_number: n,
                precommits: Vec::new(),
            })
            .encode()
        };
        let mut expired = Validator::<TestBlock>::message_expired(&v);
        assert!(expired(NULL_TOPIC, &commit(4, 99)));
        assert!(!expired(NULL_TOPIC, &commit(4, 100)));
        assert!(expired(NULL_TOPIC, &commit(3, 120)), "an old set's commit");
        drop(expired);
        // A voter that finalized further by its own votes drops older commits too.
        v.view.write().last_finalized = 150;
        let mut expired = Validator::<TestBlock>::message_expired(&v);
        assert!(expired(NULL_TOPIC, &commit(4, 120)));
        assert!(!expired(NULL_TOPIC, &commit(4, 150)));
    }

    #[test]
    fn periodic_rebroadcast_is_rate_limited_but_new_sends_are_not() {
        let shared = Arc::new(Shared::new(
            H256::zero(),
            Duration::from_secs(6),
            Metrics::default(),
            Arc::new(VoteJournal::new(None)),
            Arc::new(Doppelganger::new(Duration::ZERO, true)),
        ));
        let (tx, _rx) = mpsc::unbounded();
        let v = GossipValidator::new(shared, tx);
        let peer = PeerId::random();
        let data = [1u8; 8]; // a commit: sent to every peer
        let mut allowed = Validator::<TestBlock>::message_allowed(&v);
        assert!(allowed(&peer, MessageIntent::Broadcast, &NULL_TOPIC, &data));
        assert!(!allowed(&peer, MessageIntent::PeriodicRebroadcast, &NULL_TOPIC, &data));
        drop(allowed);
        *v.next_rebroadcast.lock() = Instant::now();
        // A pass with only new messages leaves the allowance for the next periodic pass.
        let mut allowed = Validator::<TestBlock>::message_allowed(&v);
        assert!(allowed(&peer, MessageIntent::Broadcast, &NULL_TOPIC, &data));
        drop(allowed);
        let mut allowed = Validator::<TestBlock>::message_allowed(&v);
        assert!(allowed(&peer, MessageIntent::PeriodicRebroadcast, &NULL_TOPIC, &data));
        assert!(allowed(&peer, MessageIntent::PeriodicRebroadcast, &NULL_TOPIC, &data), "whole pass resends");
        drop(allowed);
        assert!(*v.next_rebroadcast.lock() > Instant::now() + REBROADCAST_AFTER / 2);
    }

    #[derive(Default)]
    struct Ctx {
        sent: Vec<(PeerId, Vec<u8>)>,
    }
    impl ValidatorContext<TestBlock> for Ctx {
        fn broadcast_topic(&mut self, _: H256, _: bool) {}
        fn broadcast_message(&mut self, _: H256, _: Vec<u8>, _: bool) {}
        fn send_message(&mut self, who: &PeerId, message: Vec<u8>) {
            self.sent.push((*who, message));
        }
        fn send_topic(&mut self, _: &PeerId, _: H256, _: bool) {}
    }

    // Set 1: below the sets the watermark tests use, since votes and neighbor packets feed the
    // process-wide observed-round floor.
    fn validator_with_set() -> (GossipValidator, sp_silt_consensus::Signer) {
        let shared = Arc::new(Shared::new(
            H256::zero(),
            Duration::from_secs(6),
            Metrics::default(),
            Arc::new(VoteJournal::new(None)),
            Arc::new(Doppelganger::new(Duration::ZERO, true)),
        ));
        let (tx, _rx) = mpsc::unbounded();
        let v = GossipValidator::new(shared, tx);
        let signer = sp_silt_consensus::Signer::from_seed(sp_silt_consensus::dev_seed("//c"));
        v.view.write().set = Some(Arc::new(SetInfo::new(1, vec![(0, 0, signer.public())]).unwrap()));
        v.view.write().round = 1;
        (v, signer)
    }

    fn vote_bytes(round: u64, good: bool, signer: &sp_silt_consensus::Signer) -> Vec<u8> {
        let message = VoteMessage::Prevote(H256::repeat_byte(1), 1);
        let mut signature = signer.sign(context::FINALITY_VOTE, &vote_payload(&H256::zero(), 1, round, &message));
        if !good {
            signature = signer.sign(context::FINALITY_VOTE, b"something else");
        }
        GossipMessage::Vote { set_id: 1, round, message, signature, id: 0 }.encode()
    }

    #[test]
    fn votes_go_to_validators_and_reserved_peers_commits_to_everyone() {
        let (v, _) = validator_with_set();
        let mut ctx = Ctx::default();
        let (observer, validator, reserved) = (PeerId::random(), PeerId::random(), PeerId::random());
        Validator::<TestBlock>::new_peer(&v, &mut ctx, &observer, sc_network::ObservedRole::Full);
        Validator::<TestBlock>::new_peer(&v, &mut ctx, &validator, sc_network::ObservedRole::Authority);
        Validator::<TestBlock>::new_peer(&v, &mut ctx, &reserved, sc_network::ObservedRole::Full);
        v.set_trusted([reserved]);
        let (vote, commit) = ([0u8; 8], [1u8; 8]);
        let mut allowed = Validator::<TestBlock>::message_allowed(&v);
        assert!(!allowed(&observer, MessageIntent::Broadcast, &NULL_TOPIC, &vote));
        assert!(allowed(&validator, MessageIntent::Broadcast, &NULL_TOPIC, &vote));
        assert!(allowed(&reserved, MessageIntent::Broadcast, &NULL_TOPIC, &vote));
        for p in [&observer, &validator, &reserved] {
            assert!(allowed(p, MessageIntent::Broadcast, &NULL_TOPIC, &commit));
        }
    }

    #[test]
    fn strangers_votes_are_dropped_unverified_and_bad_signatures_cost_reputation() {
        let (v, signer) = validator_with_set();
        let mut ctx = Ctx::default();
        let (stranger, validator) = (PeerId::random(), PeerId::random());
        Validator::<TestBlock>::new_peer(&v, &mut ctx, &stranger, sc_network::ObservedRole::Full);
        Validator::<TestBlock>::new_peer(&v, &mut ctx, &validator, sc_network::ObservedRole::Authority);
        let good = vote_bytes(1, true, &signer);
        assert!(matches!(Validator::<TestBlock>::validate(&v, &mut ctx, &stranger, &good), ValidationResult::Discard));
        assert!(matches!(
            Validator::<TestBlock>::validate(&v, &mut ctx, &validator, &good),
            ValidationResult::ProcessAndKeep(_)
        ));
        let bad = vote_bytes(1, false, &signer);
        assert!(matches!(Validator::<TestBlock>::validate(&v, &mut ctx, &validator, &bad), ValidationResult::Discard));
        assert!(matches!(Validator::<TestBlock>::validate(&v, &mut ctx, &stranger, &[9, 9, 9]), ValidationResult::Discard));
        let reports: Vec<_> = v.take_reports().into_iter().map(|(p, r)| (p, r.reason)).collect();
        assert_eq!(
            reports,
            vec![
                (stranger, COST_UNSOLICITED_VOTE.reason),
                (validator, COST_STRANGER_BAD_SIGNATURE.reason),
                (stranger, COST_UNDECODABLE.reason),
            ]
        );
    }

    #[test]
    fn untrusted_floods_are_cut_off_but_reserved_peers_are_not() {
        let (v, _) = validator_with_set();
        let mut ctx = Ctx::default();
        let (stranger, reserved) = (PeerId::random(), PeerId::random());
        v.set_trusted([reserved]);
        let neighbor = GossipMessage::Neighbor { set_id: 1, round: 1, last_finalized: 0 }.encode();
        let mut cut = 0;
        for _ in 0..(UNTRUSTED_MSGS_PER_SEC + 50) {
            if matches!(Validator::<TestBlock>::validate(&v, &mut ctx, &stranger, &neighbor), ValidationResult::Discard) {
                cut += 1;
            }
            assert!(!matches!(Validator::<TestBlock>::validate(&v, &mut ctx, &reserved, &neighbor), ValidationResult::Discard));
        }
        assert_eq!(cut, 50, "only messages over the per-second limit are dropped");
        assert!(v.take_reports().iter().all(|(p, r)| *p == stranger && r.reason == COST_RATE.reason));
    }

    #[test]
    fn untrusted_catch_up_requests_are_served_at_most_every_few_seconds() {
        let (v, _) = validator_with_set();
        let mut ctx = Ctx::default();
        let stranger = PeerId::random();
        let req = GossipMessage::CatchUpRequest { set_id: 1, round: 0 }.encode();
        assert!(!matches!(Validator::<TestBlock>::validate(&v, &mut ctx, &stranger, &req), ValidationResult::Discard));
        assert!(matches!(Validator::<TestBlock>::validate(&v, &mut ctx, &stranger, &req), ValidationResult::Discard));
        assert_eq!(v.take_reports().len(), 1);
        *v.catch_up_served.lock().get_mut(&stranger).unwrap() -= CATCH_UP_SERVE_EVERY;
        assert!(!matches!(Validator::<TestBlock>::validate(&v, &mut ctx, &stranger, &req), ValidationResult::Discard));
    }

    fn catch_up_bytes(round: u64, signer: &sp_silt_consensus::Signer, copies: usize) -> Vec<u8> {
        let (h, n) = (H256::repeat_byte(1), 1u32);
        let sig = |m: &VoteMessage| signer.sign(context::FINALITY_VOTE, &vote_payload(&H256::zero(), 1, round, m));
        let pv = CatchUpPrevote { seat: 0, target_hash: h, target_number: n, signature: sig(&VoteMessage::Prevote(h, n)) };
        let pc = CertPrecommit { seat: 0, target_hash: h, target_number: n, signature: sig(&VoteMessage::Precommit(h, n)) };
        GossipMessage::CatchUp {
            set_id: 1,
            round,
            prevotes: vec![pv; copies],
            precommits: vec![pc; copies],
            base_hash: h,
            base_number: n,
        }
        .encode()
    }

    fn reasons(v: &GossipValidator) -> Vec<&'static str> {
        v.take_reports().into_iter().map(|(_, r)| r.reason).collect()
    }

    #[test]
    fn an_observer_drops_catch_ups_unverified() {
        // An observer (no seats) never asks for a catch-up, so every one it gets is refused
        // before any signature check, padded or not (W7 re-check of 0797775f8).
        let (v, signer) = validator_with_set();
        let mut ctx = Ctx::default();
        let peer = PeerId::random();
        for copies in [1, 150] {
            let msg = catch_up_bytes(5, &signer, copies);
            assert!(matches!(Validator::<TestBlock>::validate(&v, &mut ctx, &peer, &msg), ValidationResult::Discard));
        }
        assert_eq!(reasons(&v), vec![COST_UNSOLICITED_CATCH_UP.reason; 2]);
    }

    #[test]
    fn a_pure_observer_does_not_request_catch_ups() {
        // rc9c (val8): keys for a seat outside the current set make no voter, so no requests.
        let (v, _signer) = validator_with_set();
        let mut ctx = Ctx::default();
        let ahead = GossipMessage::Neighbor { set_id: 1, round: 9, last_finalized: 0 }.encode();
        for seats in [HashSet::new(), [7].into()] {
            v.set_own_seats(seats);
            Validator::<TestBlock>::validate(&v, &mut ctx, &PeerId::random(), &ahead);
        }
        assert!(ctx.sent.is_empty());
        // A seat of the set does ask.
        v.set_own_seats([0].into());
        Validator::<TestBlock>::validate(&v, &mut ctx, &PeerId::random(), &ahead);
        assert_eq!(ctx.sent.len(), 1);
    }

    #[test]
    fn a_voter_accepts_only_catch_ups_it_asked_for_and_checks_them_cheaply_first() {
        let (v, signer) = validator_with_set();
        v.set_own_seats([0].into());
        let mut ctx = Ctx::default();
        let (s1, s2, reserved) = (PeerId::random(), PeerId::random(), PeerId::random());
        v.set_trusted([reserved]);
        let ahead = GossipMessage::Neighbor { set_id: 1, round: 9, last_finalized: 0 }.encode();
        // N-L1: a stranger is asked only when nothing is in flight; reserved peers always are
        // (up to the cap), each on its own timer.
        Validator::<TestBlock>::validate(&v, &mut ctx, &s1, &ahead);
        Validator::<TestBlock>::validate(&v, &mut ctx, &s2, &ahead);
        Validator::<TestBlock>::validate(&v, &mut ctx, &reserved, &ahead);
        Validator::<TestBlock>::validate(&v, &mut ctx, &s1, &ahead); // same peer: not again
        let asked: Vec<_> = ctx.sent.iter().map(|(p, _)| *p).collect();
        assert_eq!(asked, vec![s1, reserved]);
        // An answer from a peer we did not ask is refused unverified.
        let good = catch_up_bytes(5, &signer, 1);
        Validator::<TestBlock>::validate(&v, &mut ctx, &s2, &good);
        assert_eq!(reasons(&v), vec![COST_UNSOLICITED_CATCH_UP.reason]);
        // A padded answer (duplicate seats, longer than the set) is refused before verifying.
        Validator::<TestBlock>::validate(&v, &mut ctx, &s1, &catch_up_bytes(5, &signer, 2));
        assert_eq!(reasons(&v), vec![COST_BAD_CATCH_UP.reason]);
        // The request was used up: a second answer is unsolicited.
        Validator::<TestBlock>::validate(&v, &mut ctx, &s1, &good);
        assert_eq!(reasons(&v), vec![COST_UNSOLICITED_CATCH_UP.reason]);
        // The reserved peer's real answer is accepted.
        Validator::<TestBlock>::validate(&v, &mut ctx, &reserved, &good);
        assert!(reasons(&v).is_empty());
        // A request that timed out frees its peer and its slot (retry elsewhere).
        Validator::<TestBlock>::validate(&v, &mut ctx, &s2, &ahead);
        assert_eq!(ctx.sent.last().unwrap().0, s2);
        *v.catch_up_asked.lock().get_mut(&s2).unwrap() -= CATCH_UP_TIMEOUT * 2;
        Validator::<TestBlock>::validate(&v, &mut ctx, &s2, &good);
        assert_eq!(reasons(&v), vec![COST_UNSOLICITED_CATCH_UP.reason]);
    }

    #[test]
    fn check_catch_up_rejects_duplicates_oversize_and_short_lists_before_verifying() {
        let (v, signer) = validator_with_set();
        let set = v.view.read().set.clone().unwrap();
        let decode = |b: Vec<u8>| GossipMessage::decode(&mut &b[..]).unwrap();
        assert!(v.check_catch_up(&set, &decode(catch_up_bytes(5, &signer, 1))).is_some());
        assert!(v.check_catch_up(&set, &decode(catch_up_bytes(5, &signer, 2))).is_none());
        assert!(v.check_catch_up(&set, &decode(catch_up_bytes(5, &signer, 0))).is_none(), "below threshold");
    }

    #[test]
    fn a_catch_up_base_above_its_vote_targets_is_refused() {
        // R9b-L1: the base is unsigned; real precommits with a base above them are refused.
        let (v, signer) = validator_with_set();
        let set = v.view.read().set.clone().unwrap();
        let mut msg = GossipMessage::decode(&mut &catch_up_bytes(5, &signer, 1)[..]).unwrap();
        if let GossipMessage::CatchUp { base_hash, base_number, .. } = &mut msg {
            *base_hash = H256::random();
            *base_number = 2;
        }
        assert!(v.check_catch_up(&set, &msg).is_none());
        // A random base at or below the targets passes here: the voter checks its ancestry,
        // and the node never waits on it (worker.rs).
        if let GossipMessage::CatchUp { base_number, .. } = &mut msg {
            *base_number = 1;
        }
        assert!(v.check_catch_up(&set, &msg).is_some());
    }

    #[test]
    fn only_a_few_strangers_may_claim_the_authority_role() {
        let (v, _) = validator_with_set();
        let mut ctx = Ctx::default();
        let reserved = PeerId::random();
        v.set_trusted([reserved]);
        Validator::<TestBlock>::new_peer(&v, &mut ctx, &reserved, sc_network::ObservedRole::Authority);
        let fakes: Vec<_> = (0..MAX_UNTRUSTED_AUTHORITIES + 2).map(|_| PeerId::random()).collect();
        for f in &fakes {
            Validator::<TestBlock>::new_peer(&v, &mut ctx, f, sc_network::ObservedRole::Authority);
        }
        // R-M1: the extra claimants are observers, not disconnected or penalised.
        assert!(v.take_reports().is_empty());
        let mut allowed = Validator::<TestBlock>::message_allowed(&v);
        assert!(allowed(&reserved, MessageIntent::Broadcast, &NULL_TOPIC, &[0u8; 8]));
        assert!(!allowed(&fakes[MAX_UNTRUSTED_AUTHORITIES], MessageIntent::Broadcast, &NULL_TOPIC, &[0u8; 8]));
    }

    #[test]
    fn a_strangers_neighbor_packet_never_moves_the_vote_floor() {
        let (v, _) = validator_with_set();
        let mut ctx = Ctx::default();
        let forged = GossipMessage::Neighbor { set_id: 1, round: u64::MAX, last_finalized: 0 }.encode();
        Validator::<TestBlock>::validate(&v, &mut ctx, &PeerId::random(), &forged);
        assert_ne!(crate::watermark::neighbor_seen(), (1, u64::MAX));
    }

    #[test]
    fn a_self_declared_validator_has_a_small_verify_budget() {
        let (v, signer) = validator_with_set();
        let mut ctx = Ctx::default();
        let fake = PeerId::random();
        Validator::<TestBlock>::new_peer(&v, &mut ctx, &fake, sc_network::ObservedRole::Authority);
        let bad = vote_bytes(1, false, &signer);
        for _ in 0..UNTRUSTED_VERIFIES_PER_SEC + 5 {
            Validator::<TestBlock>::validate(&v, &mut ctx, &fake, &bad);
        }
        let r = reasons(&v);
        assert_eq!(r.iter().filter(|x| **x == COST_STRANGER_BAD_SIGNATURE.reason).count(), UNTRUSTED_VERIFIES_PER_SEC as usize);
        assert_eq!(r.iter().filter(|x| **x == COST_RATE.reason).count(), 5);
    }

    fn hello(signer: &sp_silt_consensus::Signer, set_id: SetId, seat: SeatId, peer: &PeerId) -> Vec<u8> {
        let bytes = peer.to_bytes();
        let signature = signer.sign(HELLO_CONTEXT, &hello_payload(&H256::zero(), set_id, seat, &bytes));
        GossipMessage::Hello { set_id, seat, peer: bytes, signature }.encode()
    }

    #[test]
    fn a_validator_that_proves_its_seat_gets_votes_even_when_the_pool_is_full() {
        // R-M1: strangers fill the authority pool; the real validator proves seat 0 with a
        // seat-key-signed hello and gets votes. Nobody is disconnected.
        let (v, signer) = validator_with_set();
        let mut ctx = Ctx::default();
        for _ in 0..MAX_UNTRUSTED_AUTHORITIES {
            Validator::<TestBlock>::new_peer(&v, &mut ctx, &PeerId::random(), sc_network::ObservedRole::Authority);
        }
        let real = PeerId::random();
        Validator::<TestBlock>::new_peer(&v, &mut ctx, &real, sc_network::ObservedRole::Authority);
        assert!(v.take_reports().is_empty());
        let vote = [0u8; 8];
        {
            let mut allowed = Validator::<TestBlock>::message_allowed(&v);
            assert!(!allowed(&real, MessageIntent::Broadcast, &NULL_TOPIC, &vote));
        }
        Validator::<TestBlock>::validate(&v, &mut ctx, &real, &hello(&signer, 1, 0, &real));
        assert!(v.take_reports().is_empty());
        let mut allowed = Validator::<TestBlock>::message_allowed(&v);
        assert!(allowed(&real, MessageIntent::Broadcast, &NULL_TOPIC, &vote));
        drop(allowed);
        // Its votes are accepted (verified, not dropped as unsolicited).
        Validator::<TestBlock>::validate(&v, &mut ctx, &real, &vote_bytes(1, true, &signer));
        assert!(v.take_reports().is_empty());
    }

    #[test]
    fn a_proven_validator_relays_more_votes_than_a_strangers_budget() {
        // R-L1: a large committee's relayed votes exceed UNTRUSTED_VERIFIES_PER_SEC; a peer
        // that proved its seat is not rate-limited on verifies.
        let (v, signer) = validator_with_set();
        let mut ctx = Ctx::default();
        let real = PeerId::random();
        Validator::<TestBlock>::new_peer(&v, &mut ctx, &real, sc_network::ObservedRole::Authority);
        Validator::<TestBlock>::validate(&v, &mut ctx, &real, &hello(&signer, 1, 0, &real));
        assert!(v.is_proven(&real));
        let good = vote_bytes(1, true, &signer);
        for _ in 0..UNTRUSTED_VERIFIES_PER_SEC + 5 {
            Validator::<TestBlock>::validate(&v, &mut ctx, &real, &good);
        }
        assert!(!reasons(&v).contains(&COST_RATE.reason));
    }

    #[test]
    fn a_hello_is_bound_to_its_sender_set_and_key() {
        let (v, signer) = validator_with_set();
        let mut ctx = Ctx::default();
        let (owner, thief) = (PeerId::random(), PeerId::random());
        let other = sp_silt_consensus::Signer::from_seed(sp_silt_consensus::dev_seed("//other"));
        // Replayed by another peer: refused.
        Validator::<TestBlock>::validate(&v, &mut ctx, &thief, &hello(&signer, 1, 0, &owner));
        // Signed by a key that does not hold the seat: refused.
        Validator::<TestBlock>::validate(&v, &mut ctx, &owner, &hello(&other, 1, 0, &owner));
        assert_eq!(reasons(&v), vec![COST_BAD_HELLO.reason, COST_BAD_HELLO.reason]);
        // One verify per peer per set: a second (now good) hello from the same peer is not
        // verified again.
        Validator::<TestBlock>::validate(&v, &mut ctx, &owner, &hello(&signer, 1, 0, &owner));
        assert!(!v.is_proven(&owner));
        // Another set: ignored at no cost.
        let fresh = PeerId::random();
        Validator::<TestBlock>::validate(&v, &mut ctx, &fresh, &hello(&signer, 2, 0, &fresh));
        assert!(v.take_reports().is_empty());
        assert!(!v.is_proven(&fresh));
        Validator::<TestBlock>::validate(&v, &mut ctx, &fresh, &hello(&signer, 1, 0, &fresh));
        assert!(v.is_proven(&fresh));
    }

    #[test]
    fn new_peers_get_our_hellos_and_bad_signatures_do_not_ban_quickly() {
        let (v, signer) = validator_with_set();
        let mut ctx = Ctx::default();
        let me = PeerId::random();
        v.set_hellos(vec![hello(&signer, 1, 0, &me)]);
        let peer = PeerId::random();
        Validator::<TestBlock>::new_peer(&v, &mut ctx, &peer, sc_network::ObservedRole::Full);
        assert_eq!(ctx.sent.len(), 1);
        assert_eq!(ctx.sent[0].0, peer);
        // R-M1: a full verify budget of bad signatures costs far less than the ban threshold
        // (about -(1 << 31) * 0.71).
        let budget = i64::from(UNTRUSTED_VERIFIES_PER_SEC);
        assert!(i64::from(COST_STRANGER_BAD_SIGNATURE.value).abs() * budget * 6 < (1i64 << 30));
    }
}
