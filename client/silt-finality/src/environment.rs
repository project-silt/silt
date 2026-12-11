//! The `finality_grandpa::voter::Environment` for Silt finality.

use crate::{
    Commit, Error, LOG_TARGET, Number, SignedMessage,
    chain::{ChainAccess, TargetCheck},
    journal::{Recorded, VoteJournal},
    metrics::Metrics,
    to_vote,
};
use finality_grandpa::{
    Chain, Equivocation, HistoricalVotes, Message, Precommit, Prevote, PrimaryPropose,
    round::State as RoundState,
    voter::{self, RoundData},
    voter_set::VoterSet,
};
use futures::{Future, Sink, Stream, StreamExt, stream::BoxStream};
use parking_lot::{Mutex, RwLock};
use sp_core::H256;
use sp_silt_consensus::{
    CertPrecommit, ConsensusKey, FinalityCertificate, KeyGen, SeatId, SetId, Signature, Signer,
    VoteEquivocationProof, VoteMessage, context, threshold, vote_payload,
};
use std::{
    collections::{BTreeMap, HashSet},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Duration, Instant},
};

/// A committee set as the node uses it.
#[derive(Debug)]
pub struct SetInfo {
    pub set_id: SetId,
    pub members: Vec<(SeatId, KeyGen, ConsensusKey)>,
    pub voters: VoterSet<SeatId>,
    pub threshold: u32,
}

impl SetInfo {
    pub fn new(set_id: SetId, members: Vec<(SeatId, KeyGen, ConsensusKey)>) -> Option<Self> {
        let voters = VoterSet::new(members.iter().map(|(s, _, _)| (*s, 1u64)))?;
        let threshold = threshold(members.len() as u32);
        Some(Self { set_id, members, voters, threshold })
    }

    /// Whether `seat` is one of the (at most 3) members that gossip the commit of `round`.
    /// Every member finalizes at about the same moment; if all of them gossiped their own
    /// commit, a 150-seat committee would send 150 certificates of ~340 KB each. Three
    /// members spread a third of the committee apart send it; the gossip validator
    /// forwards only the first commit that finalizes something new.
    pub fn is_commit_sender(&self, seat: SeatId, round: u64) -> bool {
        let k = self.members.len() as u64;
        if k == 0 {
            return false;
        }
        let Some(pos) = self.members.iter().position(|(s, _, _)| *s == seat) else { return false };
        let pos = pos as u64;
        // R-L2 (W7): rotate over the rounds that actually send. With `round % k`, a cadence
        // of every 5th round at k=150 made only seats 0 mod 5 (30 of 150) ever send, so 30
        // withholding members could stall observers.
        let start = (round / crate::commit_every(self.members.len())) % k;
        (0..3u64).any(|i| (start + i * k.div_ceil(3)) % k == pos)
    }

    pub fn key(&self, seat: SeatId) -> Option<&ConsensusKey> {
        self.members.iter().find(|(s, _, _)| *s == seat).map(|(_, _, k)| k)
    }

    pub fn keyed(&self) -> Vec<(SeatId, ConsensusKey)> {
        self.members.iter().map(|(s, _, k)| (*s, k.clone())).collect()
    }

    /// Verify a signed vote of this set.
    pub fn verify_vote(&self, genesis: &H256, round: u64, seat: SeatId, msg: &VoteMessage, sig: &Signature) -> bool {
        self.key(seat).is_some_and(|k| {
            k.verify(context::FINALITY_VOTE, &vote_payload(genesis, self.set_id, round, msg), sig)
        })
    }
}

/// The doppelganger check (after Ethereum consensus clients): for a short window after
/// start, the node only listens; if it sees a seal or vote by one of its own seats that it
/// did not make, it never signs for that seat.
pub struct Doppelganger {
    started: parking_lot::Mutex<Instant>,
    window: Duration,
    skip: bool,
    disabled: RwLock<HashSet<SeatId>>,
    probed: RwLock<HashSet<SeatId>>,
}

impl Doppelganger {
    pub fn new(window: Duration, skip: bool) -> Self {
        Self { started: parking_lot::Mutex::new(Instant::now()), window, skip, disabled: RwLock::new(HashSet::new()), probed: RwLock::new(HashSet::new()) }
    }

    /// The first slot `seat` leads after this node started is a probe: do not seal it (`true`
    /// once per seat). A short listen-only window can miss a seat that leads no slot in it;
    /// if another node runs the key, its seal for the probe slot reaches the verifier, which
    /// disables the seat here before the next slot it leads. Costs one empty slot per seat
    /// per restart.
    pub fn probe_slot(&self, seat: SeatId) -> bool {
        !self.skip && self.probed.write().insert(seat)
    }

    /// Start the listen-only window again (the node just caught up with the chain: what
    /// it heard while syncing was about old rounds and slots).
    pub fn restart(&self) {
        *self.started.lock() = Instant::now();
    }

    pub fn can_sign(&self, seat: SeatId) -> bool {
        if self.disabled.read().contains(&seat) {
            return false;
        }
        self.skip || self.started.lock().elapsed() >= self.window
    }

    /// A foreign signature by `seat` was seen.
    pub fn seen_foreign(&self, seat: SeatId, what: &str) {
        if self.skip {
            return;
        }
        if self.disabled.write().insert(seat) {
            log::error!(
                target: LOG_TARGET,
                "🛑 Doppelganger: seat {seat} signed a {what} this node did not make. Another node runs this seat's key; this node will never sign for seat {seat}. Stop the other node and restart this one."
            );
        }
    }

    /// Time left in the listen-only window.
    pub fn remaining(&self) -> Duration {
        if self.skip {
            return Duration::ZERO;
        }
        self.window.saturating_sub(self.started.lock().elapsed())
    }

    pub fn is_disabled(&self, seat: SeatId) -> bool {
        self.disabled.read().contains(&seat)
    }

    pub fn skipped(&self) -> bool {
        self.skip
    }
}

/// The last completed round (served to peers that need to catch up; stored in the journal
/// directory so it survives a restart).
#[derive(Clone, codec::Encode, codec::Decode)]
pub struct CompletedRound {
    pub set_id: SetId,
    pub round: u64,
    pub base: (H256, Number),
    pub votes: Vec<SignedMessage>,
}

#[derive(Default)]
pub struct SharedState {
    pub completed: Option<CompletedRound>,
    pub round_starts: BTreeMap<(SetId, u64), Instant>,
    pub reported: HashSet<(SetId, SeatId)>,
    pub equivocators: HashSet<SeatId>,
    pub current: Option<(SetId, u64)>,
    pub latest_cert: Option<FinalityCertificate>,
    pub last_counted_round: Option<(SetId, u64)>,
    /// Per-round counts for the round-state RPC: (prevotes, precommits).
    pub round_votes: BTreeMap<(SetId, u64), (HashSet<SeatId>, HashSet<SeatId>)>,
    /// A block the voter finalized before this node imported it; the worker finalizes it once
    /// it is imported (rc9 fix).
    pub pending_finality: Option<FinalityCertificate>,
}

/// State shared by every voter of this node, across sets.
pub struct Shared {
    pub genesis: H256,
    pub round_period: Duration,
    pub metrics: Metrics,
    pub journal: Arc<VoteJournal>,
    pub doppelganger: Arc<Doppelganger>,
    pub state: Mutex<SharedState>,
}

impl Shared {
    pub fn new(genesis: H256, round_period: Duration, metrics: Metrics, journal: Arc<VoteJournal>, doppelganger: Arc<Doppelganger>) -> Self {
        Self { genesis, round_period, metrics, journal, doppelganger, state: Mutex::new(SharedState::default()) }
    }

    /// Start time of round `round` of `set_id`: `T_r = max(now, T_{r−1} + period)`.
    fn round_start(&self, set_id: SetId, round: u64) -> Instant {
        let mut st = self.state.lock();
        if let Some(t) = st.round_starts.get(&(set_id, round)) {
            return *t;
        }
        let now = Instant::now();
        let prev = st.round_starts.get(&(set_id, round.saturating_sub(1))).copied();
        let t = match prev {
            Some(p) if round > 0 => std::cmp::max(now, p + self.round_period),
            _ => now,
        };
        st.round_starts.insert((set_id, round), t);
        while st.round_starts.len() > 64 {
            st.round_starts.pop_first();
        }
        t
    }

    pub fn note_vote(&self, set_id: SetId, round: u64, seat: SeatId, phase: u8) {
        let mut st = self.state.lock();
        let e = st.round_votes.entry((set_id, round)).or_default();
        match phase {
            0 => {
                e.0.insert(seat);
            }
            1 => {
                e.1.insert(seat);
            }
            _ => {}
        }
        while st.round_votes.len() > 8 {
            st.round_votes.pop_first();
        }
    }
}

/// How voters reach each other. The node implements it with a gossip engine; the
/// simulation with an in-memory network.
pub trait FinalityNetwork: Send + Sync + 'static {
    /// Verified votes of `(set_id, round)` from peers and from local voters.
    fn round_messages(&self, set_id: SetId, round: u64) -> BoxStream<'static, SignedMessage>;
    /// Broadcast a signed vote (and deliver it to the local voters of the round).
    fn send_vote(&self, set_id: SetId, round: u64, msg: SignedMessage);
    /// Broadcast a commit.
    fn send_commit(&self, cert: FinalityCertificate);
    /// The local voters entered `round`.
    fn note_round(&self, set_id: SetId, round: u64);
}

/// Convert a GRANDPA commit to a certificate.
pub fn commit_to_cert(set_id: SetId, round: u64, commit: &Commit) -> FinalityCertificate {
    FinalityCertificate {
        set_id,
        round,
        target_hash: commit.target_hash,
        target_number: commit.target_number,
        precommits: commit
            .precommits
            .iter()
            .map(|p| CertPrecommit {
                seat: p.id,
                target_hash: p.precommit.target_hash,
                target_number: p.precommit.target_number,
                signature: p.signature.clone(),
            })
            .collect(),
    }
}

/// Environment of one voter (one local seat, or an observer with no seat).
pub struct Environment<C, N> {
    pub chain: Arc<C>,
    pub net: Arc<N>,
    pub set: Arc<SetInfo>,
    pub local: Option<(SeatId, Arc<Signer>)>,
    pub shared: Arc<Shared>,
}

impl<C: ChainAccess, N: FinalityNetwork> Chain<H256, Number> for Environment<C, N> {
    fn ancestry(&self, base: H256, block: H256) -> Result<Vec<H256>, finality_grandpa::Error> {
        self.chain.ancestry(base, block)
    }
}

type BoxTimer = Pin<Box<dyn Future<Output = Result<(), Error>> + Send>>;

fn timer_until(at: Instant) -> BoxTimer {
    let wait = at.saturating_duration_since(Instant::now());
    Box::pin(async move {
        futures_timer::Delay::new(wait).await;
        Ok(())
    })
}

/// How long (in 250 ms polls) an incoming vote waits for its target block: one minute.
const UNKNOWN_TARGET_POLLS: u32 = 240;

/// Outgoing votes of one voter: journal, sign, broadcast.
pub struct Outgoing {
    set: Arc<SetInfo>,
    round: u64,
    local: Option<(SeatId, Arc<Signer>)>,
    shared: Arc<Shared>,
    net: Arc<dyn FinalityNetwork>,
}

impl Sink<Message<H256, Number>> for Outgoing {
    type Error = Error;

    fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Poll::Ready(Ok(()))
    }

    fn start_send(self: Pin<&mut Self>, msg: Message<H256, Number>) -> Result<(), Error> {
        let Some((seat, signer)) = self.local.clone() else { return Ok(()) };
        if !self.shared.doppelganger.can_sign(seat) {
            return Ok(());
        }
        let mut msg = msg;
        let mut vote = to_vote(&msg);
        let phase = vote.phase();
        // Silt: the signing watermark next to the key (silt/NPOS.md 6.3).
        let journal_has_round = (0u8..4)
            .any(|p| self.shared.journal.recorded(self.set.set_id, seat, self.round, p).is_some());
        if !crate::watermark::allow_vote(&signer.key_hash(), self.set.set_id, self.round, journal_has_round) {
            log::warn!(
                target: LOG_TARGET,
                "seat {seat}: not voting in set {} round {}: the key's watermark is at or above it (empty database or another node with this key)",
                self.set.set_id, self.round
            );
            return Ok(());
        }
        match self.shared.journal.record(self.set.set_id, seat, self.round, phase, vote.target()) {
            Recorded::New | Recorded::Same => {}
            Recorded::Conflict => {
                // This seat already voted in this round (before a restart). As GRANDPA does,
                // send that vote again instead: with deterministic signing it is the same
                // signed message, so it is no equivocation, and peers that forgot it (they
                // restarted too) count it again. The local voter imports it the same way.
                let Some(old) = self.shared.journal.recorded(self.set.set_id, seat, self.round, phase) else {
                    return Ok(());
                };
                vote = match vote {
                    VoteMessage::Prevote(..) => VoteMessage::Prevote(old.0, old.1),
                    VoteMessage::Precommit(..) => VoteMessage::Precommit(old.0, old.1),
                    VoteMessage::PrimaryPropose(..) => VoteMessage::PrimaryPropose(old.0, old.1),
                };
                msg = crate::from_vote(&vote);
                log::debug!(target: LOG_TARGET, "seat {seat} re-sends its earlier vote in set {} round {}", self.set.set_id, self.round);
            }
        }
        let payload = vote_payload(&self.shared.genesis, self.set.set_id, self.round, &vote);
        let signature = signer.sign(context::FINALITY_VOTE, &payload);
        self.shared.note_vote(self.set.set_id, self.round, seat, phase);
        self.net.send_vote(self.set.set_id, self.round, SignedMessage { message: msg, signature, id: seat });
        Ok(())
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Poll::Ready(Ok(()))
    }
}

impl<C: ChainAccess, N: FinalityNetwork> voter::Environment<H256, Number> for Environment<C, N> {
    type Timer = BoxTimer;
    type BestChain = Pin<Box<dyn Future<Output = Result<Option<(H256, Number)>, Error>> + Send>>;
    type Id = SeatId;
    type Signature = Signature;
    type In = Pin<Box<dyn Stream<Item = Result<SignedMessage, Error>> + Send>>;
    type Out = Pin<Box<dyn Sink<Message<H256, Number>, Error = Error> + Send>>;
    type Error = Error;

    fn best_chain_containing(&self, base: H256) -> Self::BestChain {
        let r = self.chain.best_chain_containing(base);
        Box::pin(futures::future::ready(Ok(r)))
    }

    fn round_data(&self, round: u64) -> RoundData<SeatId, Self::Timer, Self::In, Self::Out> {
        self.net.note_round(self.set.set_id, round);
        {
            let mut st = self.shared.state.lock();
            st.current = Some((self.set.set_id, round));
        }
        let start = self.shared.round_start(self.set.set_id, round);
        let half = self.shared.round_period / 2;
        let shared = self.shared.clone();
        let set_id = self.set.set_id;
        let chain = self.chain.clone();
        let incoming = self.net.round_messages(set_id, round).map(move |m| {
            let chain = chain.clone();
            let shared = shared.clone();
            async move {
                // Wait for the target block to be imported; drop votes for blocks that
                // conflict with our finalized chain, which the vote graph cannot hold. A
                // target still unknown after a moment is on a fork this node never fetched
                // (after a network split, the other side's blocks): ask peers for it, as
                // GRANDPA does, and wait up to a minute. Dropping such votes stalled the
                // round in which the two sides had voted for their own forks.
                let v = to_vote(&m.message);
                let (hash, number) = v.target();
                for i in 0..UNKNOWN_TARGET_POLLS {
                    match chain.vote_target(hash, number) {
                        TargetCheck::Ok => {
                            shared.note_vote(set_id, round, m.id, v.phase());
                            return Some(Ok(m));
                        }
                        TargetCheck::Conflict => return None,
                        TargetCheck::Unknown => {
                            if i == 4 {
                                chain.request_fork(hash, number);
                            }
                            futures_timer::Delay::new(Duration::from_millis(250)).await
                        }
                    }
                }
                None
            }
        })
        // Checked concurrently, so one vote for an unknown block cannot hold up the rest.
        .buffer_unordered(1024)
        .filter_map(futures::future::ready);
        let net: Arc<dyn FinalityNetwork> = self.net.clone();
        RoundData {
            voter_id: self.local.as_ref().map(|(s, _)| *s),
            prevote_timer: timer_until(start),
            precommit_timer: timer_until(start + half),
            incoming: Box::pin(incoming),
            outgoing: Box::pin(Outgoing {
                set: self.set.clone(),
                round,
                local: self.local.clone(),
                shared: self.shared.clone(),
                net,
            }),
        }
    }

    fn round_commit_timer(&self) -> Self::Timer {
        use rand::Rng;
        let ms = rand::thread_rng().gen_range(0..1_000u64);
        timer_until(Instant::now() + Duration::from_millis(ms))
    }

    fn proposed(&self, _: u64, _: PrimaryPropose<H256, Number>) -> Result<(), Error> {
        Ok(())
    }

    fn prevoted(&self, _: u64, _: Prevote<H256, Number>) -> Result<(), Error> {
        Ok(())
    }

    fn precommitted(&self, _: u64, _: Precommit<H256, Number>) -> Result<(), Error> {
        Ok(())
    }

    fn completed(
        &self,
        round: u64,
        _state: RoundState<H256, Number>,
        base: (H256, Number),
        votes: &HistoricalVotes<H256, Number, Signature, SeatId>,
    ) -> Result<(), Error> {
        let mut st = self.shared.state.lock();
        let newer = st.completed.as_ref().is_none_or(|c| (c.set_id, c.round) < (self.set.set_id, round));
        if newer {
            let c = CompletedRound { set_id: self.set.set_id, round, base, votes: votes.seen().to_vec() };
            self.shared.journal.save_completed(c.set_id, &codec::Encode::encode(&c));
            st.completed = Some(c);
        }
        if st.last_counted_round.is_none_or(|c| c < (self.set.set_id, round)) {
            st.last_counted_round = Some((self.set.set_id, round));
            drop(st);
            self.shared.metrics.round_completed();
        }
        Ok(())
    }

    fn concluded(
        &self,
        _: u64,
        _: RoundState<H256, Number>,
        _: (H256, Number),
        _: &HistoricalVotes<H256, Number, Signature, SeatId>,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn finalize_block(&self, hash: H256, number: Number, round: u64, commit: Commit) -> Result<(), Error> {
        // R8-M1 backstop: a block this node has not imported cannot be finalized yet; skip it
        // rather than stop the voter (which restarted every second while syncing). Sync
        // imports it, and a later commit or its justification finalizes it.
        let cert = commit_to_cert(self.set.set_id, round, &commit);
        if !self.chain.has_block(hash) {
            // The voter already counts this block as finalized (finality-grandpa sets its
            // last-finalized number before calling us), so it would never offer it again:
            // hold it, and the worker finalizes it once it is imported (rc9 fix, val8).
            log::debug!(target: crate::LOG_TARGET, "finalized #{number} ({hash:?}) before importing it; held");
            let mut st = self.shared.state.lock();
            if st.pending_finality.as_ref().is_none_or(|c| c.target_number < number) {
                st.pending_finality = Some(cert);
            }
            return Ok(());
        }
        let next_set = self.chain.finalize(hash, number, &cert).map_err(Error::Chain)?;
        let wants_commit = self.chain.wants_commit(number);
        {
            let mut st = self.shared.state.lock();
            if st.latest_cert.as_ref().is_none_or(|c| c.target_number < number) {
                st.latest_cert = Some(cert.clone());
            }
        }
        self.shared.metrics.finalized(number);
        // A commit that closes a committee change is gossiped at once, so observers and
        // lagging voters can hand off too; voters do not need the others.
        let sender = self.local.as_ref().is_some_and(|(seat, _)| self.set.is_commit_sender(*seat, round));
        let every = crate::commit_every(self.set.members.len());
        if sender && (wants_commit || round % every == 0) {
            self.net.send_commit(cert);
        }
        if next_set != self.set.set_id {
            return Err(Error::SetChange);
        }
        Ok(())
    }

    fn prevote_equivocation(&self, round: u64, e: Equivocation<SeatId, Prevote<H256, Number>, Signature>) {
        let first = (VoteMessage::Prevote(e.first.0.target_hash, e.first.0.target_number), e.first.1);
        let second = (VoteMessage::Prevote(e.second.0.target_hash, e.second.0.target_number), e.second.1);
        self.report(round, e.identity, first, second);
    }

    fn precommit_equivocation(&self, round: u64, e: Equivocation<SeatId, Precommit<H256, Number>, Signature>) {
        let first = (VoteMessage::Precommit(e.first.0.target_hash, e.first.0.target_number), e.first.1);
        let second = (VoteMessage::Precommit(e.second.0.target_hash, e.second.0.target_number), e.second.1);
        self.report(round, e.identity, first, second);
    }
}

impl<C: ChainAccess, N: FinalityNetwork> Environment<C, N> {
    fn report(&self, round: u64, seat: SeatId, first: (VoteMessage, Signature), second: (VoteMessage, Signature)) {
        {
            let mut st = self.shared.state.lock();
            st.equivocators.insert(seat);
            if !st.reported.insert((self.set.set_id, seat)) {
                return;
            }
        }
        log::warn!(target: LOG_TARGET, "⚠️ Vote equivocation by seat {seat} in set {} round {round}; reporting", self.set.set_id);
        self.chain.report_vote_equivocation(VoteEquivocationProof {
            set_id: self.set.set_id,
            round,
            seat,
            first,
            second,
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_seat_skips_only_its_first_led_slot() {
        let d = Doppelganger::new(Duration::ZERO, false);
        assert!(d.probe_slot(3));
        assert!(!d.probe_slot(3));
        assert!(d.probe_slot(4));
        assert!(!Doppelganger::new(Duration::ZERO, true).probe_slot(3), "unsafe skip turns the probe off");
    }

    use super::*;
    use sp_silt_consensus::{Signer, dev_seed};

    fn set(k: u32) -> SetInfo {
        let key = Signer::from_seed(dev_seed("//commit-sender")).public();
        SetInfo::new(0, (0..k).map(|s| (s * 7, 0, key.clone())).collect()).unwrap()
    }

    #[test]
    fn three_commit_senders_per_round_spread_over_the_committee() {
        let s = set(150);
        let mut times = vec![0u32; 150];
        for round in 0..1_500u64 {
            let senders: Vec<usize> =
                (0..150).filter(|i| s.is_commit_sender((*i as u32) * 7, round)).collect();
            assert_eq!(senders.len(), 3, "round {round}");
            for i in senders {
                times[i] += 1;
            }
        }
        // Every member sends equally often (30 times in 1,500 rounds).
        assert!(times.iter().all(|t| *t == 30));
        assert!(!s.is_commit_sender(1, 0), "a non-member never sends");
    }

    #[test]
    fn every_member_sends_commits_on_the_rounds_that_send() {
        // R-L2: count only the rounds the cadence actually gossips.
        for k in [3u32, 32, 33, 64, 150] {
            let s = set(k);
            let every = crate::commit_every(k as usize);
            let mut times = vec![0u32; k as usize];
            for round in (0..(k as u64) * every * 10).filter(|r| r % every == 0) {
                for i in 0..k {
                    if s.is_commit_sender(i * 7, round) {
                        times[i as usize] += 1;
                    }
                }
            }
            assert!(times.iter().all(|t| *t == times[0] && *t > 0), "k {k}: {times:?}");
        }
    }

    #[test]
    fn tiny_committees_always_have_a_sender() {
        for k in 1..=4u32 {
            let s = set(k);
            for round in 0..20u64 {
                assert!((0..k).any(|i| s.is_commit_sender(i * 7, round)), "k {k} round {round}");
            }
        }
    }
}
