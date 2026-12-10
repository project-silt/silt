//! Gossip: the message validator and the network used by the voters.
//!
//! The validator (modelled on `sc-consensus-grandpa`'s) drops messages for other sets,
//! rounds more than one behind or ahead, non-members, bad signatures and (through the gossip
//! engine's known-message cache) duplicates. Each vote's signature is checked once.

use crate::{
    LOG_TARGET, SignedMessage,
    environment::{FinalityNetwork, SetInfo, Shared},
    from_vote,
    messages::{CatchUpPrevote, GossipMessage, global_topic, round_topic},
    to_vote,
};
use codec::{Decode, Encode};
use futures::{
    StreamExt,
    channel::mpsc,
    stream::{self, BoxStream},
};
use parking_lot::{Mutex, RwLock};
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
    last_catch_up_request: Mutex<Option<Instant>>,
    inbound: mpsc::UnboundedSender<Inbound>,
    /// Highest commit target accepted per set: a commit that finalizes nothing newer is
    /// dropped (not verified, not forwarded).
    best_commit: Mutex<(SetId, u32)>,
    /// First round heard per set by this process (see the vote doppelganger rule).
    first_vote_round: Mutex<HashMap<SetId, u64>>,
    /// When the gossip engine may next resend live messages to peers that already have them.
    next_rebroadcast: Mutex<Instant>,
}

const NULL_TOPIC: H256 = H256::zero();

/// The gossip engine asks every 750 ms whether to resend each live message to peers that
/// already have it. As in GRANDPA, that is allowed only this often: new peers still get every
/// live message at once, and a resend only helps a peer that lost one, which is rare.
/// Allowing it every time resent all live votes ~80 times a minute.
pub const REBROADCAST_AFTER: Duration = Duration::from_secs(60);

impl GossipValidator {
    pub fn new(shared: Arc<Shared>, inbound: mpsc::UnboundedSender<Inbound>) -> Self {
        Self {
            view: RwLock::new(View::default()),
            shared,
            own_seats: RwLock::new(HashSet::new()),
            peers: RwLock::new(HashMap::new()),
            last_catch_up_request: Mutex::new(None),
            inbound,
            best_commit: Mutex::new((0, 0)),
            first_vote_round: Mutex::new(HashMap::new()),
            next_rebroadcast: Mutex::new(Instant::now() + REBROADCAST_AFTER),
        }
    }

    pub fn set_own_seats(&self, seats: HashSet<SeatId>) {
        *self.own_seats.write() = seats;
    }

    pub fn peers(&self) -> Vec<PeerId> {
        self.peers.read().keys().copied().collect()
    }

    fn kind_of(data: &[u8]) -> &'static str {
        match data.first() {
            Some(0) => "vote",
            Some(1) => "commit",
            Some(2) => "neighbor",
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
    fn new_peer(&self, _: &mut dyn ValidatorContext<B>, who: &PeerId, _: sc_network::ObservedRole) {
        self.peers.write().insert(*who, (0, 0));
    }

    fn peer_disconnected(&self, _: &mut dyn ValidatorContext<B>, who: &PeerId) {
        self.peers.write().remove(who);
    }

    fn validate(&self, context: &mut dyn ValidatorContext<B>, sender: &PeerId, data: &[u8]) -> ValidationResult<H256> {
        self.shared.metrics.bytes("in", Self::kind_of(data), data.len());
        let Ok(msg) = GossipMessage::decode(&mut &data[..]) else {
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
                if !set.verify_vote(&g, *round, *id, message, signature) {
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
                }
                ValidationResult::Discard
            }
            GossipMessage::Neighbor { set_id, round, .. } => {
                self.peers.write().insert(*sender, (*set_id, *round));
                crate::watermark::observe_neighbor_round(*set_id, *round);
                if *set_id == set.set_id && *round > view.round.saturating_add(1) {
                    let mut last = self.last_catch_up_request.lock();
                    if last.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
                        *last = Some(Instant::now());
                        let req = GossipMessage::CatchUpRequest { set_id: set.set_id, round: view.round }.encode();
                        self.shared.metrics.bytes("out", "catch_up", req.len());
                        context.send_message(sender, req);
                    }
                }
                ValidationResult::ProcessAndDiscard(NULL_TOPIC)
            }
            GossipMessage::CatchUpRequest { set_id, round } => {
                if let Some(reply) = self.catch_up_for(*set_id, *round) {
                    let bytes = reply.encode();
                    self.shared.metrics.bytes("out", "catch_up", bytes.len());
                    context.send_message(sender, bytes);
                }
                ValidationResult::ProcessAndDiscard(NULL_TOPIC)
            }
            GossipMessage::CatchUp { set_id, round, .. } => {
                if *set_id == set.set_id && *round > view.round {
                    if let Some(inb) = self.check_catch_up(&set, &msg) {
                        let _ = self.inbound.unbounded_send(inb);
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
        Box::new(move |_who, intent, _topic, data| {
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
        let data = [0u8; 8];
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
}
