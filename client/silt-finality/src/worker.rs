//! The finality worker: runs the voters of the current committee set, hands off to the
//! next set, routes commits and catch-ups, and submits check-ins for local seats.

use crate::{
    COMMIT_GOSSIP_EVERY_ROUNDS, Error, LOG_TARGET, Number,
    chain::ClientChain,
    environment::{Environment, SetInfo, Shared},
    gossip::{GossipNetwork, Inbound},
    keystore::SeatKeystore,
};
use finality_grandpa::{
    CompactCommit, Precommit,
    voter::{Callback, CommunicationIn, Voter},
};
use futures::{
    FutureExt, StreamExt,
    channel::mpsc,
    future::{self, BoxFuture},
    stream::FuturesUnordered,
};
use sc_client_api::{AuxStore, Backend, BlockBackend, Finalizer, HeaderBackend};
use sp_api::{ApiExt, ProvideRuntimeApi};
use sp_blockchain::HeaderMetadata;
use sp_core::H256;
use sp_runtime::traits::{Block as BlockT, Header as HeaderT};
use sp_silt_consensus::{
    FinalityCertificate, KeyGen, KeyHash, SeatId, SeatState, SiltConsensusApi, Signer, check_in_payload, context,
};
use std::{collections::HashSet, sync::Arc, time::Duration};

/// Everything the worker needs.
pub struct FinalityParams<B: BlockT, BE, C> {
    pub chain: Arc<ClientChain<B, BE, C>>,
    pub net: Arc<GossipNetwork<B>>,
    pub inbound: mpsc::UnboundedReceiver<Inbound>,
    pub shared: Arc<Shared>,
    pub keystore: Arc<SeatKeystore>,
    /// Vote with local seats (`--silt-voter=false` makes the node an observer).
    pub voter_enabled: bool,
    /// The node's sync status: voters wait while it is far behind its peers.
    pub sync: Arc<dyn sp_consensus::SyncOracle + Send + Sync>,
}

type GlobalIn = mpsc::UnboundedReceiver<Result<CommunicationIn<H256, Number, sp_silt_consensus::Signature, SeatId>, Error>>;
type GlobalInTx = mpsc::UnboundedSender<Result<CommunicationIn<H256, Number, sp_silt_consensus::Signature, SeatId>, Error>>;

/// The voter's incoming stream, re-woken after every item it hands over.
///
/// finality-grandpa 0.16.3 `Voter::process_incoming` (voter/mod.rs 709-719) returns
/// `Ok(())` when `validate_catch_up` refuses a catch-up (a stale round, for one), right after
/// `poll_next` returned `Ready`. No waker is then registered on the stream, so the items
/// behind it, and all later ones, are read only when something else wakes the voter. A
/// voting node is woken all the time by its own timers and votes; an observer is not, and
/// val8 sat on unread commits until it restarted (rc9b). Upstream sc-consensus-grandpa
/// avoids this by filtering stale catch-ups before they reach the voter; we do that too
/// ([`CatchUpGate`]), and this wrapper makes the voter read on whatever it refuses.
pub struct Rewake<S>(pub S);

impl<S: futures::Stream + Unpin> futures::Stream for Rewake<S> {
    type Item = S::Item;

    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<S::Item>> {
        let r = std::pin::Pin::new(&mut self.0).poll_next(cx);
        // Only for an item: a closed stream must not spin the voter.
        if matches!(r, std::task::Poll::Ready(Some(_))) {
            cx.waker().wake_by_ref();
        }
        r
    }
}

/// Forwards a catch-up to the voters only if its round is above every round a voter has
/// accepted, above the voters' best round (which moves on by itself too, W7), and not the
/// round already on its way to them. Peers answer the same request, and re-answer it, so most
/// copies are stale; the voter refuses those (see [`Rewake`]).
///
/// R9c-L1 (W7): a round counts as done only when a voter reports the catch-up `Good`
/// (through its callback). Recording it at forwarding let a peer burn round R with real
/// round-R votes and a bad base, which the voter refuses, so the honest round-R catch-up was
/// then dropped. One gate per set of voters: new voters start a new gate.
#[derive(Clone, Default)]
pub struct CatchUpGate {
    inner: Arc<parking_lot::Mutex<GateState>>,
}

#[derive(Default)]
struct GateState {
    /// The highest round a voter accepted.
    accepted: Option<u64>,
    /// A round forwarded and not yet answered by every voter it went to: (round, answers left).
    in_flight: Option<(u64, usize)>,
}

type CatchUpCallback = Callback<finality_grandpa::voter::CatchUpProcessingOutcome>;

impl CatchUpGate {
    /// Would the voters use a catch-up of `round`? `voter_best` is the lowest best round of
    /// the local voters.
    pub fn fresh(&self, round: u64, voter_best: Option<u64>) -> bool {
        let st = self.inner.lock();
        !st.accepted.is_some_and(|h| round <= h)
            && !voter_best.is_some_and(|b| round <= b)
            && !st.in_flight.is_some_and(|(r, _)| r == round)
    }

    /// If `fresh`, mark `round` on its way to `voters` voters and return one callback for each;
    /// each reports that voter's decision back here.
    pub fn admit(&self, round: u64, voter_best: Option<u64>, voters: usize) -> Option<Vec<CatchUpCallback>> {
        if !self.fresh(round, voter_best) {
            return None;
        }
        self.inner.lock().in_flight = Some((round, voters));
        Some((0..voters).map(|_| self.callback(round)).collect())
    }

    fn callback(&self, round: u64) -> CatchUpCallback {
        let gate = self.clone();
        Callback::Work(Box::new(move |outcome| {
            gate.answered(round, matches!(outcome, finality_grandpa::voter::CatchUpProcessingOutcome::Good(_)));
        }))
    }

    /// One voter's decision on a forwarded catch-up of `round`.
    fn answered(&self, round: u64, good: bool) {
        let mut st = self.inner.lock();
        if good {
            st.accepted = Some(st.accepted.map_or(round, |a| a.max(round)));
        }
        if let Some((r, left)) = st.in_flight {
            if r == round {
                st.in_flight = (left > 1).then_some((r, left - 1));
            }
        }
    }
}

/// The local seats that are members of `set` with the same key generation: the seats that
/// can vote (and so need catch-ups) in it.
pub fn seats_in_set<T>(mine: &[(SeatId, KeyGen, T, SeatState)], set: &SetInfo) -> HashSet<SeatId> {
    mine.iter()
        .filter(|(s, kg, _, _)| set.members.iter().any(|(ms, mkg, _)| ms == s && mkg == kg))
        .map(|(s, _, _, _)| *s)
        .collect()
}

/// W7 KR-1/KR-2: the local keys that are members of `set`, matched by **key hash**, each
/// tagged with that member's key generation. `seats_for_keys` reports a seat's *current*
/// generation for every key the node holds, so after a key change the old key (still a member
/// of the old committee, which must finalize the change block) looked like the new
/// generation and never voted; with both key files present, both looked like it and the seat
/// voted twice. Here a key belongs to a member only if it is that member's key, so each
/// member has at most one local signer.
pub fn members_by_key<K: Clone>(
    mine: &[(SeatId, KeyGen, K, SeatState)],
    set: &SetInfo,
    key_hash: impl Fn(&K) -> KeyHash,
) -> Vec<(SeatId, KeyGen, K, SeatState)> {
    set.members
        .iter()
        .filter_map(|(ms, mkg, mkey)| {
            let want = mkey.key_hash();
            mine.iter()
                .find(|(s, _, k, _)| s == ms && key_hash(k) == want)
                .map(|(s, _, k, st)| (*s, *mkg, k.clone(), *st))
        })
        .collect()
}

/// Convert a certificate to a GRANDPA compact commit.
pub fn cert_to_compact(cert: &FinalityCertificate) -> CompactCommit<H256, Number, sp_silt_consensus::Signature, SeatId> {
    CompactCommit {
        target_hash: cert.target_hash,
        target_number: cert.target_number,
        precommits: cert.precommits.iter().map(|p| Precommit::new(p.target_hash, p.target_number)).collect(),
        auth_data: cert.precommits.iter().map(|p| (p.signature.clone(), p.seat)).collect(),
    }
}

/// Local seats: `(seat, key_gen, signer, state)` for every key in the keystore that the
/// chain knows. `key_gen` is the seat's *current* generation, whichever key it is: to vote,
/// match keys to a set with [`members_by_key`] (W7 KR-1).
pub fn local_seats<B, C>(client: &C, at: H256, keystore: &SeatKeystore) -> Vec<(SeatId, KeyGen, Arc<Signer>, SeatState)>
where
    B: BlockT<Hash = H256>,
    C: ProvideRuntimeApi<B>,
    C::Api: SiltConsensusApi<B>,
{
    let keys = keystore.key_hashes();
    if keys.is_empty() {
        return Vec::new();
    }
    let Ok(found) = client.runtime_api().seats_for_keys(at, keys) else { return Vec::new() };
    found
        .into_iter()
        .filter_map(|(kh, info)| Some((info.seat, info.key_gen, keystore.signer(&kh)?, info.state)))
        .collect()
}

/// Warn every minute while this validator node can't sign for its seats (see
/// [`crate::keystore::key_warnings`]). Keys are never loaded live: a restart gives a new key
/// the doppelganger, watermark and first-use checks (silt/NPOS.md 6.3).
pub async fn watch_seat_keys<B, C>(client: Arc<C>, keystore: Arc<SeatKeystore>)
where
    B: BlockT<Hash = H256>,
    C: HeaderBackend<B> + ProvideRuntimeApi<B> + Send + Sync,
    C::Api: SiltConsensusApi<B>,
{
    loop {
        futures_timer::Delay::new(Duration::from_secs(60)).await;
        let best = client.info().best_hash;
        let state = client.runtime_api().finality_state(best).ok();
        let mut sets: Vec<u64> = state.iter().map(|s| s.current_set_id).collect();
        sets.extend(state.iter().flat_map(|s| s.pending_change.map(|p| p.0).into_iter().chain(s.pending_forced.map(|p| p.0))));
        let members: Vec<(SeatId, sp_silt_consensus::KeyHash)> = sets
            .into_iter()
            .filter_map(|set| client.runtime_api().committee(best, set).ok().flatten())
            .flatten()
            .map(|(seat, _, key)| (seat, key.key_hash()))
            .collect();
        for w in crate::keystore::key_warnings(&keystore.key_hashes(), &keystore.not_loaded_on_disk(), &members) {
            log::warn!(target: LOG_TARGET, "⚠️ {w}");
        }
    }
}

/// Run Silt finality until the node stops.
pub async fn run_finality<B, BE, C>(params: FinalityParams<B, BE, C>)
where
    B: BlockT<Hash = H256>,
    B::Header: HeaderT<Number = Number>,
    BE: Backend<B> + 'static,
    C: HeaderBackend<B>
        + HeaderMetadata<B, Error = sp_blockchain::Error>
        + Finalizer<B, BE>
        + AuxStore
        + BlockBackend<B>
        + ProvideRuntimeApi<B>
        + Send
        + Sync
        + 'static,
    C::Api: SiltConsensusApi<B>,
{
    let FinalityParams { chain, net, mut inbound, shared, keystore, voter_enabled, sync: _ } = params;
    let engine = net.engine.clone();
    let reporter = net.validator.clone();
    let mut engine_fut = future::poll_fn(move |cx| {
        let mut engine = engine.lock();
        // Reputation changes decided by the gossip validator (bad votes, floods, ...).
        for (who, change) in reporter.take_reports() {
            engine.report(who, change);
        }
        engine.poll_unpin(cx)
    })
    .fuse();
    let mut check_ins = Box::pin(run_check_ins(chain.clone(), keystore.clone(), shared.clone())).fuse();

    // Wait `$d` while still serving gossip and check-ins; stop if the gossip engine stops.
    macro_rules! wait {
        ($d:expr) => {{
            let mut delay = Box::pin(futures_timer::Delay::new($d)).fuse();
            loop {
                futures::select! {
                    _ = delay => break,
                    _ = engine_fut => return,
                    _ = check_ins => {}
                }
            }
        }};
    }

    let mut behind = false;
    let mut progress = Progress::default();
    let mut missing_state_warned: Option<std::time::Instant> = None;
    loop {
        let client = chain.client.clone();
        let info = client.info();
        // rc8 (W6): a missing finality state must never end finality. It happened on a node
        // syncing from genesis: an imported justification finalized ~2,700 blocks at once
        // between `info()` and this read, the database pruned the state of the old finalized
        // block, and the essential task exited, taking the node down. Read again from a
        // fresh `info()` until it answers.
        // R8-L2: warn again about once a minute while it lasts, and show it as a metric.
        shared.metrics.lag(info.best_number.saturating_sub(info.finalized_number));
        let Some(set_id) = chain.derived_set(info.finalized_hash, info.finalized_number) else {
            if missing_state_warned.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
                log::warn!(target: LOG_TARGET, "no finality state at #{} yet; retrying", info.finalized_number);
                missing_state_warned = Some(std::time::Instant::now());
            }
            shared.metrics.stalled(true);
            wait!(Duration::from_secs(1));
            continue;
        };
        missing_state_warned = None;
        shared.metrics.stalled(false);

        // Behind the chain (R8-M1): a commit this node verified targets a block well past its
        // best. Then local seats do not vote; the node observes (finalizing what it has
        // imported) until it catches up. Peers' claimed best numbers are not used: sync's
        // "major syncing" takes the median of what peers claim, so with one or two peers one
        // liar decided it, and switching voting or observing off on it let a liar stall
        // finality. Votes heard while behind are for older rounds, so the listen-only window
        // starts again once the node has caught up: a node restarted on an empty database
        // must not vote in the current round before hearing its own earlier votes there
        // (the key's signing watermark also refuses that).
        let now_behind = voters_wait(behind, info.best_number, net.validator.verified_target());
        if now_behind != behind {
            if now_behind {
                log::info!(target: LOG_TARGET, "⏳ Catching up with the chain (verified commits reach #{}); observing only until then", net.validator.verified_target());
            } else if voter_enabled {
                shared.doppelganger.restart();
            }
            behind = now_behind;
        }
        // A fresh `ApiRef` for each block: sp_api refuses calls at a second block on the
        // same handle (that once hid the pending change and restarted voters every second).
        let members = client
            .runtime_api()
            .committee(info.finalized_hash, set_id)
            .ok()
            .flatten()
            .or_else(|| client.runtime_api().committee(info.best_hash, set_id).ok().flatten());
        let api = client.runtime_api();
        let Some(set) = members.and_then(|m| SetInfo::new(set_id, m)).map(Arc::new) else {
            log::warn!(target: LOG_TARGET, "committee of set {set_id} not known yet; waiting");
            futures_timer::Delay::new(Duration::from_secs(1)).await;
            continue;
        };
        // With a standard change and a force both pending (W7 SR-12), the standard change is
        // the next set; once this node votes in it, a pending force is not shown as next. That
        // only hides the forced set's commits until its enactment block is imported, which
        // restarts the voters in it (`derived_set` reads `last_forced` at the best block).
        let next_set = api.finality_state(info.best_hash).ok().and_then(|st| {
            let next = st.pending_change.map(|p| p.0).or(st.pending_forced.map(|p| p.0))?;
            (next != set_id).then_some(next)
        });
        let next_info = next_set.and_then(|n| {
            api.committee(info.best_hash, n).ok().flatten().and_then(|m| SetInfo::new(n, m)).map(Arc::new)
        });

        // W7 KR-1/KR-2: by key hash, with each member's own key generation (see
        // `members_by_key`); the generation filters below then match exactly these.
        let mine = members_by_key(&local_seats(&*client, info.best_hash, &keystore), &set, |s| s.key_hash());
        // Only seats of this set: a node with keys but no seat here only observes, and an
        // observer asks for no catch-ups (val8 asked every peer, every few seconds).
        net.validator.set_own_seats(seats_in_set(&mine, &set));
        // R-M1: prove each local seat of this set to every peer, so validators that are not
        // each other's reserved peers still exchange votes. A hello is not a vote: it signs
        // only (genesis, set, seat, our network identity), so it cannot equivocate.
        if let Some(me) = net.validator.local_peer() {
            let peer = me.to_bytes();
            let hellos = mine
                .iter()
                .filter(|(s, kg, _, _)| set.members.iter().any(|(ms, mkg, _)| ms == s && mkg == kg))
                .map(|(seat, _, signer, _)| {
                    let payload = crate::messages::hello_payload(&shared.genesis, set_id, *seat, &peer);
                    codec::Encode::encode(&crate::messages::GossipMessage::Hello {
                        set_id,
                        seat: *seat,
                        peer: peer.clone(),
                        signature: signer.sign(crate::messages::HELLO_CONTEXT, &payload),
                    })
                })
                .collect();
            net.validator.set_hellos(hellos);
        }
        let voting: Vec<(SeatId, Arc<Signer>)> = if voter_enabled && !behind {
            mine.iter()
                .filter(|(s, kg, _, _)| set.members.iter().any(|(ms, mkg, _)| ms == s && mkg == kg))
                .map(|(s, _, signer, _)| (*s, signer.clone()))
                .collect()
        } else {
            Vec::new()
        };

        // The voter starts after `last_round`, which it treats as completed. Re-enter the
        // round before the last one a local seat voted in: either may not have completed
        // (members can be one round apart), and skipping it left the others short of the
        // threshold there for ever. Votes already cast are re-sent unchanged (see
        // `Outgoing`). If those rounds completed elsewhere, catch-up moves the voter on. A
        // round this process saw complete counts as completed.
        let completed = {
            let mut st = shared.state.lock();
            if st.completed.as_ref().is_none_or(|c| c.set_id != set_id) {
                if let Some(c) = shared
                    .journal
                    .load_completed(set_id)
                    .and_then(|b| <crate::environment::CompletedRound as codec::Decode>::decode(&mut &b[..]).ok())
                    .filter(|c| c.set_id == set_id)
                {
                    st.completed = Some(c);
                }
            }
            st.completed.clone().filter(|c| c.set_id == set_id)
        };
        let completed_round = completed.as_ref().map_or(0, |c| c.round);
        let journal_round = shared.journal.last_round(set_id);
        crate::watermark::observe_set(set_id);
        crate::watermark::observe_round(set_id, completed_round);
        // Silt: the signing watermark (silt/NPOS.md 6.3). A key whose watermark is past this
        // node's vote journal (empty database, standby, first use) cannot vote in rounds up
        // to the watermark, so the voter starts above it: as the only voter, waiting in a
        // round it can never vote in would stall finality for the rest of the set.
        let (voting, watermark_wait, watermark_round) = plan_voting(voting, set_id, journal_round, |signer: &Arc<Signer>| {
            crate::watermark::vote_floor(&signer.key_hash(), set_id)
        });
        let last_round = start_after(completed_round, journal_round, watermark_round);
        // Hand the voter the stored votes of its starting round when it is the completed one.
        let (last_votes, last_base) = match completed {
            Some(c) if c.round == last_round => (c.votes, c.base),
            _ => (Vec::new(), (info.finalized_hash, info.finalized_number)),
        };
        {
            let mut view = net.validator.view.write();
            view.set = Some(set.clone());
            view.next_set = next_info.clone();
            view.round = last_round.saturating_add(1);
            view.last_finalized = info.finalized_number;
        }
        net.send_neighbor();
        net.send_hellos();

        // Doppelganger check: listen (gossip only) before any local voter may sign. A voter
        // that skipped its votes would otherwise sit in an incomplete round.
        let wait = shared.doppelganger.remaining();
        if !wait.is_zero() {
            log::info!(target: LOG_TARGET, "👀 Doppelganger check: listening for {}s before voting", wait.as_secs());
            let mut delay = Box::pin(futures_timer::Delay::new(wait)).fuse();
            loop {
                futures::select! {
                    _ = delay => break,
                    _ = engine_fut => return,
                    _ = check_ins => {}
                }
            }
            continue;
        }
        // A first-use key still listening (watermark.rs): no voter yet.
        if watermark_wait {
            let mut delay = Box::pin(futures_timer::Delay::new(Duration::from_secs(1))).fuse();
            loop {
                futures::select! {
                    _ = delay => break,
                    _ = engine_fut => return,
                    _ = check_ins => {}
                }
            }
            continue;
        }
        log::info!(
            target: LOG_TARGET,
            "🗳️ Silt finality: set {set_id}, {} members, threshold {}, local voting seats {:?}, from round {}",
            set.members.len(),
            set.threshold,
            voting.iter().map(|v| v.0).collect::<Vec<_>>(),
            last_round + 1
        );

        // One voter per local committee seat, or one observer.
        let locals: Vec<Option<(SeatId, Arc<Signer>)>> =
            if voting.is_empty() { vec![None] } else { voting.into_iter().map(Some).collect() };
        let mut senders: Vec<GlobalInTx> = Vec::new();
        let mut states = Vec::new();
        let mut voters: FuturesUnordered<BoxFuture<'static, Result<(), Error>>> = FuturesUnordered::new();
        for local in locals {
            let env = Arc::new(Environment {
                chain: chain.clone(),
                net: net.clone(),
                set: set.clone(),
                local,
                shared: shared.clone(),
            });
            let (tx, rx): (GlobalInTx, GlobalIn) = mpsc::unbounded();
            senders.push(tx);
            let voter = Voter::new(
                env,
                set.voters.clone(),
                (Rewake(rx), crate::NullSink),
                last_round,
                last_votes.clone(),
                last_base,
                (info.finalized_hash, info.finalized_number),
            );
            states.push(voter.voter_state());
            voters.push(voter.boxed());
        }

        // rc9 fix (val8): verified commits and catch-ups whose blocks are not imported yet wait
        // here and reach the voter once they are, instead of being dropped (see `Pending`).
        let mut pending = Pending::default();
        let gate = CatchUpGate::default();
        let voter_best = |states: &Vec<Box<dyn finality_grandpa::voter::VoterState<SeatId> + Send + Sync>>| {
            states.iter().map(|s| s.get().best_round.0).min()
        };
        let mut commits = net.commits(set_id).fuse();
        let mut tick = Box::pin(futures_timer::Delay::new(Duration::from_secs(1))).fuse();
        let mut ticks = 0u64;
        let restart = loop {
            futures::select! {
                r = voters.select_next_some() => {
                    match r {
                        Err(Error::SetChange) => {
                            log::info!(target: LOG_TARGET, "set change after finalizing; restarting voters");
                            break true;
                        }
                        Err(e) => {
                            log::warn!(target: LOG_TARGET, "voter stopped: {e}; restarting");
                            futures_timer::Delay::new(Duration::from_secs(1)).await;
                            break true;
                        }
                        Ok(()) => {
                            log::info!(target: LOG_TARGET, "voter ended; restarting");
                            break true;
                        }
                    }
                }
                cert = commits.select_next_some() => {
                    // A commit for a block not imported yet waits in `pending` (the voter can
                    // only fail on it). Gossip delivers each commit once, so dropping it lost
                    // it for good: on a node where the commit outruns the block, every commit
                    // (rc8c/rc9, val8).
                    let imported = |h: H256| crate::chain::ChainAccess::has_block(&*chain, h);
                    let (n, r) = (cert.target_number, cert.round);
                    if let Some(cert) = pending.offer_commit(cert, imported) {
                        log::debug!(target: LOG_TARGET, "commit round {r} for #{n}: to the voter");
                        for tx in &senders {
                            let _ = tx.unbounded_send(Ok(CommunicationIn::Commit(cert.round, cert_to_compact(&cert), Callback::Blank)));
                        }
                    } else {
                        log::debug!(target: LOG_TARGET, "commit round {r} for #{n}: block not imported yet; held");
                    }
                }
                msg = inbound.select_next_some() => match msg {
                    Inbound::CatchUp { set_id: s, catch_up } if s == set_id => {
                        // The voter rejects a catch-up whose vote targets it has not imported
                        // (no ancestry for them), and a node that is many rounds behind gets no
                        // other way back into the current round: hold it like a commit.
                        let imported = |h: H256| crate::chain::ChainAccess::has_block(&*chain, h);
                        let r = catch_up.round_number;
                        let best = voter_best(&states);
                        if !gate.fresh(r, best) {
                            log::debug!(target: LOG_TARGET, "catch-up round {r}: not above the voter's round {best:?} or the last one forwarded; dropped");
                        } else if let Some(catch_up) = pending.offer_catch_up(catch_up, imported) {
                            let callbacks = gate.admit(r, best, senders.len()).unwrap_or_default();
                            log::debug!(target: LOG_TARGET, "catch-up round {r}: to the voter");
                            for (tx, cb) in senders.iter().zip(callbacks) {
                                let _ = tx.unbounded_send(Ok(CommunicationIn::CatchUp(catch_up.clone(), cb)));
                            }
                        } else {
                            log::debug!(target: LOG_TARGET, "catch-up round {r}: blocks not imported yet; held");
                        }
                    }
                    Inbound::CatchUp { .. } => {}
                    Inbound::NextSetCommit(cert) => {
                        // A commit by the next set proves its change block final (we missed
                        // the old set's commit). Import it like a justification.
                        if let Ok(c) = crate::import::verify_justification(&chain, cert.target_hash, cert.target_number, &codec::Encode::encode(&cert)) {
                            let _ = chain.apply_finality(c.target_hash, c.target_number, &c);
                        }
                    }
                },
                _ = tick => {
                    ticks += 1;
                    tick = Box::pin(futures_timer::Delay::new(Duration::from_secs(1))).fuse();
                    let info = chain.client.info();
                    net.validator.view.write().last_finalized = info.finalized_number;
                    let derived = chain.derived_set(info.finalized_hash, info.finalized_number);
                    if derived != Some(set_id) {
                        log::info!(target: LOG_TARGET, "finalized #{} is in set {derived:?}, voting set {set_id}; restarting voters", info.finalized_number);
                        break true;
                    }
                    // A new next set or new local seats also restart the voters.
                    let st = chain.client.runtime_api().finality_state(info.best_hash).ok();
                    let nxt = st.and_then(|st| st.pending_change.map(|p| p.0).or(st.pending_forced.map(|p| p.0))).filter(|n| *n != set_id);
                    if nxt != next_set {
                        log::info!(target: LOG_TARGET, "next set now {nxt:?} (was {next_set:?}); restarting voters");
                        break true;
                    }
                    // Falling behind, or catching up, changes who votes.
                    if voter_enabled && voters_wait(behind, info.best_number, net.validator.verified_target()) != behind {
                        break true;
                    }
                    shared.metrics.lag(info.best_number.saturating_sub(info.finalized_number));
                    shared.metrics.stalled(progress.stalled(info.best_number, info.finalized_number, std::time::Instant::now()));
                    // Held commits and catch-ups whose blocks have arrived go to the voter;
                    // still missing ones are asked of peers, as for votes.
                    {
                        let imported = |h: H256| crate::chain::ChainAccess::has_block(&*chain, h);
                        let (cert, catch_up, missing) = pending.ready(info.finalized_number, imported);
                        if let Some(c) = &cert {
                            log::debug!(target: LOG_TARGET, "held commit for #{}: block imported; to the voter", c.target_number);
                        }
                        let catch_up = catch_up.and_then(|c| {
                            let cbs = gate.admit(c.round_number, voter_best(&states), senders.len())?;
                            Some((c, cbs))
                        });
                        if let Some((c, _)) = &catch_up {
                            log::debug!(target: LOG_TARGET, "held catch-up round {}: blocks imported; to the voter", c.round_number);
                        }
                        if !missing.is_empty() {
                            log::debug!(target: LOG_TARGET, "asking peers for {} blocks of held commits or catch-ups", missing.len());
                        }
                        let (catch_up, mut callbacks) = match catch_up {
                            Some((c, cbs)) => (Some(c), cbs.into_iter()),
                            None => (None, Vec::new().into_iter()),
                        };
                        for tx in &senders {
                            if let Some(cert) = &cert {
                                let _ = tx.unbounded_send(Ok(CommunicationIn::Commit(cert.round, cert_to_compact(cert), Callback::Blank)));
                            }
                            if let (Some(c), Some(cb)) = (&catch_up, callbacks.next()) {
                                let _ = tx.unbounded_send(Ok(CommunicationIn::CatchUp(c.clone(), cb)));
                            }
                        }
                        for (h, n) in missing {
                            crate::chain::ChainAccess::request_fork(&*chain, h, n);
                        }
                    }
                    // A block the voter finalized before it was imported (the environment's
                    // backstop) is finalized here once it is.
                    let held = shared.state.lock().pending_finality.take();
                    if let Some(cert) = held {
                        if cert.target_number <= info.finalized_number {
                        } else if crate::chain::ChainAccess::has_block(&*chain, cert.target_hash) {
                            if let Err(e) = chain.apply_finality(cert.target_hash, cert.target_number, &cert) {
                                log::warn!(target: LOG_TARGET, "cannot finalize held #{}: {e}", cert.target_number);
                            }
                        } else {
                            shared.state.lock().pending_finality.get_or_insert(cert);
                        }
                    }
                    if ticks % COMMIT_GOSSIP_EVERY_ROUNDS == 0 {
                        net.send_neighbor();
                    }
                }
                _ = engine_fut => {
                    log::info!(target: LOG_TARGET, "gossip engine stopped; finality stops");
                    return;
                }
                _ = check_ins => {}
            }
        };
        if !restart {
            return;
        }
    }
}

/// Submit a check-in for every local seat once per check-in window (unsigned extrinsic
/// through the runtime API and the transaction pool).
async fn run_check_ins<B, BE, C>(chain: Arc<ClientChain<B, BE, C>>, keystore: Arc<SeatKeystore>, shared: Arc<Shared>)
where
    B: BlockT<Hash = H256>,
    B::Header: HeaderT<Number = Number>,
    BE: Backend<B> + 'static,
    C: HeaderBackend<B>
        + HeaderMetadata<B, Error = sp_blockchain::Error>
        + Finalizer<B, BE>
        + AuxStore
        + BlockBackend<B>
        + ProvideRuntimeApi<B>
        + Send
        + Sync
        + 'static,
    C::Api: SiltConsensusApi<B>,
{
    let mut sent: HashSet<(SeatId, u32)> = HashSet::new();
    loop {
        futures_timer::Delay::new(Duration::from_secs(3)).await;
        if keystore.is_empty() {
            continue;
        }
        let client = &chain.client;
        let best = client.info().best_hash;
        let api = client.runtime_api();
        let Ok(clock) = api.clock(best) else { continue };
        if clock.genesis_slot == 0 {
            continue; // no block authored yet
        }
        let window = u32::try_from(clock.current_slot.saturating_sub(clock.genesis_slot) / clock.check_in_window.max(1))
            .unwrap_or(u32::MAX);
        let Ok(genesis) = api.genesis_hash(best) else { continue };
        for (seat, kg, signer, state) in local_seats(&**client, best, &keystore) {
            if matches!(state, SeatState::Slashed) || shared.doppelganger.is_disabled(seat) {
                continue;
            }
            // Ready and active seats check in in the current window; seats on probation
            // also need one in each window (it is their streak).
            let done = |w: u32| sent.contains(&(seat, w));
            let target = window;
            if done(target) {
                continue;
            }
            let info_last = api.seats_for_keys(best, vec![signer.key_hash()]).ok().and_then(|v| v.first().and_then(|x| x.1.last_check_in_window));
            if info_last.is_some_and(|l| l >= target) {
                sent.insert((seat, target));
                continue;
            }
            let sig = signer.sign(context::CHECK_IN, &check_in_payload(&genesis, seat, target, kg));
            let mut api = client.runtime_api();
            if let Some(pool) = &chain.pool {
                api.register_extension(pool.offchain_transaction_pool(best));
            }
            match api.submit_check_in(best, seat, target, kg, sig) {
                Ok(true) => {
                    log::debug!(target: LOG_TARGET, "check-in submitted for seat {seat}, window {target}");
                    sent.insert((seat, target));
                }
                other => log::debug!(target: LOG_TARGET, "check-in for seat {seat} not submitted: {other:?}"),
            }
        }
        sent.retain(|(_, w)| w.saturating_add(4) >= window);
    }
}

/// Which local seats may vote in `set_id`, from each key's signing watermark (`floor`):
/// returns the seats, whether a first-use key is still listening (start no voter yet), and
/// the round the voter must start above.
///
/// R9-L2: a seat whose key already voted in a later set (`VoteFloor::LaterSet`) gets no voter
/// in this set. A node syncing through older sets cannot verify the current set's commits,
/// so the behind gate does not stop it; the key's own watermark (local, and not spoofable by
/// peers) keeps it from signing in a set it has left.
/// The round a (re)started voter treats as completed: it starts in the next one. The round
/// this process saw complete, re-entering the two rounds before the journal's last one, and
/// never at or below the key's vote floor (`plan_voting`'s round; FIN-1).
pub fn start_after(completed_round: u64, journal_round: u64, watermark_round: u64) -> u64 {
    completed_round.max(journal_round.saturating_sub(2)).max(watermark_round)
}

pub fn plan_voting<K>(
    seats: Vec<(SeatId, K)>,
    set_id: sp_silt_consensus::SetId,
    journal_round: u64,
    floor: impl Fn(&K) -> crate::watermark::VoteFloor,
) -> (Vec<(SeatId, K)>, bool, u64) {
    use crate::watermark::VoteFloor;
    let mut wait = false;
    let mut round = 0u64;
    let seats = seats
        .into_iter()
        .filter(|(seat, key)| match floor(key) {
            VoteFloor::Wait => {
                wait = true;
                true
            }
            VoteFloor::Round(r) => {
                // FIN-1: the key can vote in no round at or below its floor (watermark.rs
                // `allow_vote`), so the voter always starts above it, whatever the journal
                // holds. This read used to drop a floor at or below `journal_round`, assuming
                // the key had voted there; a first-use floor never was, and a restart before
                // the set's first completed round then re-entered round `floor` for ever.
                let _ = journal_round;
                round = round.max(r);
                true
            }
            VoteFloor::LaterSet => {
                log::warn!(target: LOG_TARGET, "seat {seat}: its key's watermark is in a later set than {set_id}; not voting in this set");
                false
            }
        })
        .collect();
    (seats, wait, round)
}

type CatchUpMsg = finality_grandpa::CatchUp<H256, Number, sp_silt_consensus::Signature, SeatId>;

/// How long a held commit or catch-up waits for its blocks before it is given up.
const PENDING_FOR: Duration = Duration::from_secs(60);
/// How long before a held item's missing blocks are first asked of peers.
const ASK_AFTER: Duration = Duration::from_secs(1);
/// How often they are asked again while the item is held (W7 nit: once was not enough).
const ASK_EVERY: Duration = Duration::from_secs(10);

/// Verified commits and catch-ups whose blocks this node has not imported yet (rc9 fix,
/// W6's val8). A commit is gossiped in one hop, its block needs an announcement, a request
/// and an import, so a node often hears the commit first. Each is delivered by gossip only
/// once; dropping it (rc8c) left such a node unable to finalize at all. Only the highest
/// commit and the latest catch-up are kept: finalizing a later block finalizes the earlier.
#[derive(Default)]
pub struct Pending {
    /// (item, held since, last asked of peers)
    commit: Option<(FinalityCertificate, std::time::Instant, Option<std::time::Instant>)>,
    catch_up: Option<(CatchUpMsg, std::time::Instant, Option<std::time::Instant>)>,
}

/// Ask peers now? First after [`ASK_AFTER`], then every [`ASK_EVERY`].
fn ask_due(since: std::time::Instant, last: Option<std::time::Instant>) -> bool {
    since.elapsed() >= ASK_AFTER && last.is_none_or(|t| t.elapsed() >= ASK_EVERY)
}

/// The blocks a catch-up waits for: its signed vote targets only. The base is signed by
/// nobody (R9b-L1, W7): a peer could name a random base and hold the slot for a minute, so
/// the node neither waits on it nor asks peers for it; the voter checks it.
fn catch_up_blocks(c: &CatchUpMsg) -> Vec<(H256, Number)> {
    let mut v = Vec::new();
    v.extend(c.prevotes.iter().map(|p| (p.prevote.target_hash, p.prevote.target_number)));
    v.extend(c.precommits.iter().map(|p| (p.precommit.target_hash, p.precommit.target_number)));
    v
}

impl Pending {
    /// A verified commit: `Some` to hand to the voter now, or `None` if it is held.
    pub fn offer_commit(&mut self, cert: FinalityCertificate, imported: impl Fn(H256) -> bool) -> Option<FinalityCertificate> {
        if imported(cert.target_hash) {
            return Some(cert);
        }
        if self.commit.as_ref().is_none_or(|(c, _, _)| c.target_number < cert.target_number) {
            self.commit = Some((cert, std::time::Instant::now(), None));
        }
        None
    }

    /// A verified catch-up: `Some` to hand to the voter now, or `None` if it is held.
    pub fn offer_catch_up(&mut self, c: CatchUpMsg, imported: impl Fn(H256) -> bool) -> Option<CatchUpMsg> {
        let missing = |c: &CatchUpMsg| catch_up_blocks(c).iter().filter(|(h, _)| !imported(*h)).count();
        let m = missing(&c);
        if m == 0 {
            return Some(c);
        }
        // A later round replaces the held one; so does the same round with fewer missing
        // blocks (R9b-L1: an honest catch-up displaces one padded with unknown targets).
        let replace = self.catch_up.as_ref().is_none_or(|(old, _, _)| {
            old.round_number < c.round_number || (old.round_number == c.round_number && m < missing(old))
        });
        if replace {
            self.catch_up = Some((c, std::time::Instant::now(), None));
        }
        None
    }

    /// On each tick: the held items whose blocks are now all imported, and the blocks to ask
    /// peers for (once per item, after [`ASK_AFTER`]). Items at or below the finalized block,
    /// or older than [`PENDING_FOR`], are dropped.
    pub fn ready(
        &mut self,
        finalized: Number,
        imported: impl Fn(H256) -> bool,
    ) -> (Option<FinalityCertificate>, Option<CatchUpMsg>, Vec<(H256, Number)>) {
        let mut missing = Vec::new();
        let mut commit = None;
        if let Some((c, since, asked)) = self.commit.take() {
            if c.target_number <= finalized || since.elapsed() > PENDING_FOR {
                log::debug!(target: LOG_TARGET, "held commit for #{} dropped ({})", c.target_number,
                    if c.target_number <= finalized { "already final" } else { "block never arrived" });
            } else if imported(c.target_hash) {
                commit = Some(c);
            } else {
                let ask = ask_due(since, asked);
                if ask {
                    missing.push((c.target_hash, c.target_number));
                }
                self.commit = Some((c, since, if ask { Some(std::time::Instant::now()) } else { asked }));
            }
        }
        let mut catch_up = None;
        if let Some((c, since, asked)) = self.catch_up.take() {
            let blocks = catch_up_blocks(&c);
            if since.elapsed() > PENDING_FOR {
                log::debug!(target: LOG_TARGET, "held catch-up round {} dropped (blocks never arrived)", c.round_number);
            } else if blocks.iter().all(|(h, _)| imported(*h)) {
                catch_up = Some(c);
            } else {
                let ask = ask_due(since, asked);
                if ask {
                    let mut seen = HashSet::new();
                    missing.extend(blocks.into_iter().filter(|(h, _)| !imported(*h) && seen.insert(*h)));
                }
                self.catch_up = Some((c, since, if ask { Some(std::time::Instant::now()) } else { asked }));
            }
        }
        (commit, catch_up, missing)
    }
}

/// How long finality may stand still while the best block advances before
/// `silt_finality_stalled` reports it.
pub const STALL_AFTER: Duration = Duration::from_secs(60);

/// Tracks finality progress for the stall gauge (R8-L2, extended after W6's val8).
#[derive(Default)]
pub struct Progress {
    last: Option<(Number, Number, std::time::Instant)>,
}

impl Progress {
    /// Stalled: the finalized block has not moved for [`STALL_AFTER`] while the best block did.
    pub fn stalled(&mut self, best: Number, finalized: Number, now: std::time::Instant) -> bool {
        match self.last {
            Some((b, f, since)) if f == finalized => best > b && now.duration_since(since) >= STALL_AFTER,
            _ => {
                self.last = Some((best, finalized, now));
                false
            }
        }
    }
}

/// How far a verified commit may target past our best block before local seats stop voting
/// and only observe (R8-M1).
pub const BEHIND_BLOCKS: Number = 32;

/// How close a waiting node must come again before its seats vote (R9-L1). Lower than
/// [`BEHIND_BLOCKS`], so a node importing at about network speed near the threshold does
/// not flip back and forth; each flip to "caught up" restarts the doppelganger listen
/// window, which also holds back sealing.
pub const RESUME_BLOCKS: Number = 4;

/// Do local seats wait (observe only)? `was_waiting` is the last answer (hysteresis: start
/// waiting past [`BEHIND_BLOCKS`], stop at [`RESUME_BLOCKS`] or closer). Only from what this
/// node verified: its best block and the highest target of a commit it checked. A peer's
/// claimed best number is not an input.
pub fn voters_wait(was_waiting: bool, best: Number, verified_target: Number) -> bool {
    let gap = verified_target.saturating_sub(best);
    if was_waiting { gap > RESUME_BLOCKS } else { gap > BEHIND_BLOCKS }
}

#[cfg(test)]
mod behind_tests {
    use super::*;

    #[test]
    fn a_peer_claiming_best_plus_10000_changes_nothing() {
        // R8-M1: a peer claims #10,100 while we and the verified commits are at #100. The
        // claim is not an input, so voters keep voting and the observer keeps finalizing.
        let (best, verified, _claimed) = (100, 100, 10_100);
        assert!(!voters_wait(false, best, verified));
        // Only a verified commit far ahead makes voters wait.
        assert!(!voters_wait(false, 100, 100 + BEHIND_BLOCKS));
        assert!(voters_wait(false, 100, 101 + BEHIND_BLOCKS));
        // The worker never reads sync's peer-claim based "major syncing".
        let src = include_str!("worker.rs");
        let call = ["is_major", "_syncing("].concat();
        assert!(!src.contains(&call), "worker.rs must not gate finality on peers' claimed best numbers");
    }

    #[test]
    fn oscillating_near_the_threshold_does_not_flip_repeatedly() {
        // R9-L1: a node importing at about network speed, its gap swinging around 32.
        let mut waiting = false;
        let mut flips_to_caught_up = 0;
        for gap in [30, 33, 30, 34, 31, 33, 29, 35, 30, 33, 6, 5, 4, 3, 30, 31, 32] {
            let now = voters_wait(waiting, 1_000, 1_000 + gap);
            if waiting && !now {
                flips_to_caught_up += 1;
            }
            waiting = now;
        }
        // Started waiting at 33, stayed waiting through the swings, resumed once at 4, and
        // did not wait again below 33.
        assert_eq!(flips_to_caught_up, 1);
        assert!(!waiting);
    }

    #[test]
    fn no_voter_for_a_set_older_than_the_keys_watermark() {
        use crate::watermark::VoteFloor;
        // R9-L2: syncing through set 3; the key's watermark is in set 7.
        let mark_set = 7u64;
        let floor = |set: sp_silt_consensus::SetId| move |_: &()| match mark_set.cmp(&set) {
            core::cmp::Ordering::Greater => VoteFloor::LaterSet,
            core::cmp::Ordering::Equal => VoteFloor::Round(12),
            core::cmp::Ordering::Less => VoteFloor::Round(0),
        };
        let (seats, wait, _) = plan_voting(vec![(1, ())], 3, 0, floor(3));
        assert!(seats.is_empty() && !wait, "an old set gets no voter (observer only)");
        // In the watermark's own set the voter starts above its round; later sets vote.
        let (seats, _, round) = plan_voting(vec![(1, ())], 7, 0, floor(7));
        assert_eq!((seats.len(), round), (1, 12));
        let (seats, _, round) = plan_voting(vec![(1, ())], 8, 0, floor(8));
        assert_eq!((seats.len(), round), (1, 0));
    }

    fn cert(n: Number) -> FinalityCertificate {
        FinalityCertificate { set_id: 2, round: n as u64, target_hash: H256::repeat_byte(n as u8), target_number: n, precommits: vec![] }
    }

    #[test]
    fn a_commit_that_outruns_its_block_is_held_not_dropped() {
        // rc9 (W6's val8): the commit arrives before its block, every time.
        let mut p = Pending::default();
        let none = |_: H256| false;
        assert!(p.offer_commit(cert(10), none).is_none());
        // A lower commit does not replace the held one; a higher one does.
        assert!(p.offer_commit(cert(9), none).is_none());
        assert!(p.offer_commit(cert(12), none).is_none());
        let (c, _, _) = p.ready(5, none);
        assert!(c.is_none(), "still waiting for the block");
        // The block arrives: the held commit goes to the voter.
        let twelve = H256::repeat_byte(12);
        let (c, _, _) = p.ready(5, |h| h == twelve);
        assert_eq!(c.map(|c| c.target_number), Some(12));
        let (c, _, _) = p.ready(5, |_| true);
        assert!(c.is_none(), "delivered once");
        // An imported target goes straight through; a held one at or below finality is dropped.
        assert!(p.offer_commit(cert(20), |_| true).is_some());
        assert!(p.offer_commit(cert(21), none).is_none());
        assert!(p.ready(21, |_| true).0.is_none());
    }

    #[test]
    fn finality_standing_still_while_blocks_arrive_is_a_stall() {
        let t0 = std::time::Instant::now();
        let mut p = Progress::default();
        assert!(!p.stalled(100, 90, t0));
        assert!(!p.stalled(110, 90, t0 + Duration::from_secs(30)));
        assert!(p.stalled(130, 90, t0 + STALL_AFTER), "best moved, finalized did not, for a minute");
        assert!(!p.stalled(131, 91, t0 + STALL_AFTER + Duration::from_secs(1)), "finality moved");
        // No new blocks at all is not a finality stall.
        let mut q = Progress::default();
        assert!(!q.stalled(100, 100, t0));
        assert!(!q.stalled(100, 100, t0 + STALL_AFTER * 2));
    }

    fn catch_up(round: u64, targets: &[u8], base: H256) -> CatchUpMsg {
        let sig = sp_silt_consensus::Signature([0u8; sp_silt_consensus::SIGNATURE_LEN]);
        finality_grandpa::CatchUp {
            round_number: round,
            prevotes: targets
                .iter()
                .map(|t| finality_grandpa::SignedPrevote {
                    prevote: finality_grandpa::Prevote::new(H256::repeat_byte(*t), *t as Number),
                    signature: sig.clone(),
                    id: 0,
                })
                .collect(),
            precommits: targets
                .iter()
                .map(|t| finality_grandpa::SignedPrecommit {
                    precommit: finality_grandpa::Precommit::new(H256::repeat_byte(*t), *t as Number),
                    signature: sig.clone(),
                    id: 0,
                })
                .collect(),
            base_hash: base,
            base_number: 1,
        }
    }

    #[test]
    fn a_random_catch_up_base_cannot_hold_the_slot() {
        // R9b-L1: real votes with a random (unsigned) base. Only the vote targets count, so
        // with them imported it goes straight to the voter (which checks the base).
        let mut p = Pending::default();
        let have = |h: H256| h == H256::repeat_byte(5) || h == H256::repeat_byte(6);
        assert!(p.offer_catch_up(catch_up(9, &[5], H256::random()), have).is_some());
        // A same-round catch-up with fewer missing targets replaces a held one.
        assert!(p.offer_catch_up(catch_up(9, &[7, 8], H256::random()), have).is_none());
        assert!(p.offer_catch_up(catch_up(9, &[6, 8], H256::random()), have).is_none());
        let eight = |h: H256| have(h) || h == H256::repeat_byte(8);
        let (_, c, _) = p.ready(0, eight);
        assert_eq!(c.map(|c| c.prevotes.len()), Some(2), "the one missing only #8 was kept");
        // The base is never asked of peers, only vote targets.
        let mut q = Pending::default();
        let base = H256::random();
        assert!(q.offer_catch_up(catch_up(9, &[7], base), |_| false).is_none());
        q.catch_up.as_mut().unwrap().1 -= Duration::from_secs(2);
        let (_, _, asked) = q.ready(0, |_| false);
        assert!(!asked.is_empty() && asked.iter().all(|(h, _)| *h != base));
    }

    #[test]
    fn missing_blocks_are_asked_again_every_ten_seconds() {
        let t = std::time::Instant::now();
        assert!(!ask_due(t, None), "not before ASK_AFTER");
        let held = t - Duration::from_secs(2);
        assert!(ask_due(held, None));
        assert!(!ask_due(held, Some(std::time::Instant::now())));
        assert!(ask_due(held, Some(std::time::Instant::now() - ASK_EVERY)));
    }

    /// Each voter answers (finality-grandpa's outcome types cannot be built outside it, so
    /// this stands in for running the callbacks; the callback only maps Good to `true`).
    fn answer(gate: &CatchUpGate, round: u64, cbs: Option<Vec<CatchUpCallback>>, good: bool) {
        for cb in cbs.expect("forwarded") {
            assert!(matches!(cb, Callback::Work(_)), "a callback for every voter");
            gate.answered(round, good);
        }
    }

    #[test]
    fn duplicate_catch_ups_are_forwarded_once() {
        // rc9c (val8): peers answered the same catch-up over and over, and every copy reached
        // the voter, which refuses all but the first (and then stopped reading, see Rewake).
        let gate = CatchUpGate::default();
        let first = gate.admit(246, Some(244), 2);
        assert!(gate.admit(246, Some(244), 2).is_none(), "the same round while on its way");
        answer(&gate, 246, first, true);
        assert!(gate.admit(246, Some(244), 2).is_none(), "the same round once accepted");
        assert!(gate.admit(245, Some(244), 2).is_none(), "an older round");
        assert!(gate.admit(247, Some(247), 2).is_none(), "not above the voter's own best round");
        assert!(!gate.fresh(240, None));
        assert!(gate.admit(248, Some(247), 2).is_some());
        // New voters start a new gate.
        assert!(CatchUpGate::default().admit(246, None, 1).is_some());
    }

    #[test]
    fn a_refused_catch_up_does_not_burn_its_round() {
        // R9c-L1 (W7): real round-R votes with a bad base are refused by the voter; the honest
        // round-R catch-up after it must still be forwarded.
        let gate = CatchUpGate::default();
        let bad = gate.admit(9, Some(5), 2);
        assert!(gate.admit(9, Some(5), 2).is_none(), "held back while the voters decide");
        answer(&gate, 9, bad, false);
        let honest = gate.admit(9, Some(5), 2);
        assert!(honest.is_some(), "the honest one is forwarded");
        answer(&gate, 9, honest, true);
        assert!(gate.admit(9, Some(5), 2).is_none(), "and then the round is done");
        assert!(gate.admit(10, Some(5), 2).is_some());
    }

    #[test]
    fn a_pure_observer_holds_no_seat_of_the_set() {
        // rc9c: val8 held a seat key but no seat of the current set, yet asked every peer for
        // catch-ups. Only seats of the set, with its key generation, count.
        let signer = Signer::from_seed(sp_silt_consensus::dev_seed("//o"));
        let set = SetInfo::new(2, vec![(0, 0, signer.public())]).unwrap();
        let st = SeatState::Active;
        assert!(seats_in_set(&[(7, 0, (), st)], &set).is_empty(), "a seat outside the set");
        assert!(seats_in_set(&[(0, 1, (), st)], &set).is_empty(), "an old key generation");
        assert_eq!(seats_in_set(&[(0, 0, (), st)], &set), [0].into());
    }

    /// W7 KR-1/KR-2: seat 1 changes its key from generation 0 (`old`) to 1 (`new`). Set 3 is
    /// the old committee (it must still finalize the change block), set 4 the new one.
    /// `seats_for_keys` reports generation 1 for every key of seat 1 the node holds.
    fn key_change_sets() -> (Arc<Signer>, Arc<Signer>, SetInfo, SetInfo) {
        let (s0, s2, old, new) = (kr_key("//kr-0"), kr_key("//kr-2"), kr_key("//kr-1-old"), kr_key("//kr-1-new"));
        let old_set = SetInfo::new(3, vec![(0, 0, s0.public()), (1, 0, old.public()), (2, 0, s2.public())]).unwrap();
        let new_set = SetInfo::new(4, vec![(0, 0, s0.public()), (1, 1, new.public()), (2, 0, s2.public())]).unwrap();
        (Arc::new(old), Arc::new(new), old_set, new_set)
    }

    fn kr_key(tag: &str) -> Signer {
        Signer::from_seed(sp_silt_consensus::dev_seed(tag))
    }

    /// The node's view as the worker builds it: who votes in `set`, and with which key.
    fn voting_in(mine: &[(SeatId, KeyGen, Arc<Signer>, SeatState)], set: &SetInfo) -> Vec<(SeatId, KeyHash)> {
        let in_set = members_by_key(mine, set, |s| s.key_hash());
        assert_eq!(seats_in_set(&in_set, set).len(), in_set.len(), "one entry per seat");
        in_set
            .iter()
            .filter(|(s, kg, _, _)| set.members.iter().any(|(ms, mkg, _)| ms == s && mkg == kg))
            .map(|(s, _, k, _)| (*s, k.key_hash()))
            .collect()
    }

    /// One precommit per voting entry of this node plus seats 0 and 2 (other nodes); the
    /// certificate must pass the runtime's check (no seat twice, every signature by that
    /// member's key).
    fn certificate_checks(set: &SetInfo, voters: &[(SeatId, Arc<Signer>)]) -> Result<Vec<SeatId>, sp_silt_consensus::CertError> {
        use sp_silt_consensus::{CertPrecommit, VoteMessage, vote_payload};
        let (h, n) = (H256::repeat_byte(7), 9u32);
        let others = [(0, Arc::new(kr_key("//kr-0"))), (2, Arc::new(kr_key("//kr-2")))];
        let precommits = others
            .iter()
            .chain(voters.iter())
            .map(|(seat, k)| CertPrecommit {
                seat: *seat,
                target_hash: h,
                target_number: n,
                signature: k.sign(context::FINALITY_VOTE, &vote_payload(&H256::zero(), set.set_id, 1, &VoteMessage::Precommit(h, n))),
            })
            .collect();
        let cert = FinalityCertificate { set_id: set.set_id, round: 1, target_hash: h, target_number: n, precommits };
        cert.check(&H256::zero(), &set.keyed(), |_, _| true)
    }

    fn signers_voting(mine: &[(SeatId, KeyGen, Arc<Signer>, SeatState)], set: &SetInfo) -> Vec<(SeatId, Arc<Signer>)> {
        let v = voting_in(mine, set);
        v.iter()
            .map(|(s, kh)| (*s, mine.iter().find(|(_, _, k, _)| k.key_hash() == *kh).unwrap().2.clone()))
            .collect()
    }

    // PROTECTED_REGRESSION: W7 KR-1, a key rotation must not stop the seat voting in the set that still holds its old key (finality stops); changes require explicit human approval.
    #[test]
    fn kr1_the_old_key_votes_in_the_old_set_after_the_new_key_is_active() {
        let (old, new, old_set, new_set) = key_change_sets();
        let st = SeatState::Active;
        // Only the old key file (the new one is loaded at the next restart).
        let mine = vec![(1, 1, old.clone(), st)];
        assert_eq!(voting_in(&mine, &old_set), vec![(1, old.key_hash())], "the old committee keeps seat 1's vote");
        assert!(voting_in(&mine, &new_set).is_empty(), "the old key never votes in the new set");
        // Only the new key file (the old one removed): it votes in the new set only.
        let mine = vec![(1, 1, new.clone(), st)];
        assert!(voting_in(&mine, &old_set).is_empty(), "the new key never votes in the old set");
        assert_eq!(voting_in(&mine, &new_set), vec![(1, new.key_hash())]);
    }

    // PROTECTED_REGRESSION: W7 KR-2, with both key files a seat signs once per set with the matching key (duplicate signer, invalid certificate); changes require explicit human approval.
    #[test]
    fn kr2_with_both_key_files_each_set_gets_one_vote_from_the_right_key() {
        let (old, new, old_set, new_set) = key_change_sets();
        let st = SeatState::Active;
        for mine in [
            vec![(1, 1, old.clone(), st), (1, 1, new.clone(), st)],
            vec![(1, 1, new.clone(), st), (1, 1, old.clone(), st)],
        ] {
            assert_eq!(voting_in(&mine, &old_set), vec![(1, old.key_hash())], "never [1, 1]");
            assert_eq!(voting_in(&mine, &new_set), vec![(1, new.key_hash())], "never [1, 1]");
            for set in [&old_set, &new_set] {
                assert_eq!(seats_in_set(&members_by_key(&mine, set, |s| s.key_hash()), set), [1].into());
                let mut signed = certificate_checks(set, &signers_voting(&mine, set)).expect("the certificate checks");
                signed.sort_unstable();
                assert_eq!(signed, vec![0, 1, 2], "set {}", set.set_id);
            }
        }
        // The old matching (generation only) put both keys in both sets: two seat-1 signatures,
        // which the certificate check refuses.
        let both = vec![(1, 0, old.clone(), st), (1, 0, new.clone(), st)];
        let by_gen: Vec<(SeatId, Arc<Signer>)> = both.iter().map(|(s, _, k, _)| (*s, k.clone())).collect();
        assert_eq!(certificate_checks(&old_set, &by_gen), Err(sp_silt_consensus::CertError::DuplicateSigner));
    }
}
