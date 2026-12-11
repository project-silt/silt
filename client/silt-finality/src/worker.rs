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
    FinalityCertificate, KeyGen, SeatId, SeatState, SiltConsensusApi, Signer, check_in_payload, context,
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
/// chain knows.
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
        let next_set = api.finality_state(info.best_hash).ok().and_then(|st| {
            let next = st.pending_change.map(|p| p.0).or(st.pending_forced.map(|p| p.0))?;
            (next != set_id).then_some(next)
        });
        let next_info = next_set.and_then(|n| {
            api.committee(info.best_hash, n).ok().flatten().and_then(|m| SetInfo::new(n, m)).map(Arc::new)
        });

        let mine = local_seats(&*client, info.best_hash, &keystore);
        net.validator.set_own_seats(mine.iter().map(|m| m.0).collect());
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
        let last_round = completed_round
            .max(journal_round.saturating_sub(2))
            .max(watermark_round);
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
                (rx, crate::NullSink),
                last_round,
                last_votes.clone(),
                last_base,
                (info.finalized_hash, info.finalized_number),
            );
            voters.push(voter.boxed());
        }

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
                    // R8-M1: a commit for a block not imported yet is dropped, not handed to
                    // the voter, which could only fail on it and restart. Sync imports the
                    // block; a later commit or its justification finalizes it.
                    if !crate::chain::ChainAccess::has_block(&*chain, cert.target_hash) {
                        continue;
                    }
                    for tx in &senders {
                        let _ = tx.unbounded_send(Ok(CommunicationIn::Commit(cert.round, cert_to_compact(&cert), Callback::Blank)));
                    }
                }
                msg = inbound.select_next_some() => match msg {
                    Inbound::CatchUp { set_id: s, catch_up } if s == set_id => {
                        for tx in &senders {
                            let _ = tx.unbounded_send(Ok(CommunicationIn::CatchUp(catch_up.clone(), Callback::Blank)));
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
                if r > journal_round {
                    round = round.max(r);
                }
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
}
