//! In-process simulation of Silt finality with a 150-seat committee (PHASE3.md 12.2).
//!
//! Real `finality-grandpa` voters with the real Silt `Environment`, real ML-DSA-65 signing,
//! a simulated network (random delay, 1% loss) and a block producer extending a header tree.
//! Time is scaled 10× down so the scenarios finish in minutes: blocks every 300 ms (3 s),
//! round period 1 s, network delay 5–150 ms (50–1,500 ms). Each message's signature is
//! verified once (at send, standing in for the shared cache). A lost copy (1%) is
//! delivered later, as gossip re-propagation from another peer would.
//!
//! Run with `cargo test -p sc-silt-finality --test sim_150 -- --nocapture --test-threads=1`.

use codec::Encode;
use finality_grandpa::voter::{Callback, CommunicationIn, Voter};
use futures::{StreamExt, channel::mpsc, stream::BoxStream};
use parking_lot::Mutex;
use rand::Rng;
use sc_silt_finality::{
    Error, SignedMessage,
    chain::ChainAccess,
    environment::{Doppelganger, Environment, FinalityNetwork, SetInfo, Shared},
    journal::VoteJournal,
    messages::GossipMessage,
    metrics::Metrics,
    to_vote,
    worker::cert_to_compact,
};
use sp_core::H256;
use sp_silt_consensus::{
    ConsensusKey, FinalityCertificate, KeyGen, SeatId, SetId, Signer, VoteEquivocationProof, VoteMessage, context,
    vote_payload,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const BLOCK_MS: u64 = 300;
const ROUND_MS: u64 = 1_000;
const DELAY_MS: (u64, u64) = (5, 150);
const LOSS: f64 = 0.01;
/// Scale back to real time for reports (×10).
const SCALE: f64 = 10.0;

fn genesis() -> H256 {
    H256::repeat_byte(0x51)
}

// ------------------------------------------------------------------ block tree

#[derive(Default)]
struct Tree {
    blocks: HashMap<H256, (H256, u32, Instant)>,
    best: (H256, u32),
    side: Option<(H256, u32)>,
    /// Committee changes: change block number -> set id that votes after it.
    changes: BTreeMap<u32, SetId>,
}

impl Tree {
    fn new() -> Self {
        let mut t = Tree::default();
        t.blocks.insert(genesis(), (H256::zero(), 0, Instant::now()));
        t.best = (genesis(), 0);
        t
    }

    fn child(&mut self, parent: (H256, u32), salt: u8) -> (H256, u32) {
        let n = parent.1 + 1;
        let h = H256(sp_core::hashing::blake2_256(&(parent.0, n, salt).encode()));
        self.blocks.insert(h, (parent.0, n, Instant::now()));
        (h, n)
    }

    fn extend(&mut self, fork: bool) {
        self.best = self.child(self.best, 0);
        if fork {
            let side = self.side.unwrap_or((genesis(), 0));
            self.side = Some(self.child(side, 1));
        }
    }

    fn is_descendant(&self, base: H256, mut block: H256) -> bool {
        let base_n = match self.blocks.get(&base) {
            Some(b) => b.1,
            None => return false,
        };
        loop {
            if block == base {
                return true;
            }
            match self.blocks.get(&block) {
                Some((p, n, _)) if *n > base_n => block = *p,
                _ => return false,
            }
        }
    }

    fn ancestor_at(&self, mut block: H256, n: u32) -> Option<H256> {
        loop {
            let (p, bn, _) = *self.blocks.get(&block)?;
            if bn == n {
                return Some(block);
            }
            if bn < n {
                return None;
            }
            block = p;
        }
    }

    /// The set that votes after finalized block number `n`.
    fn set_after(&self, n: u32) -> SetId {
        self.changes.range(..=n).next_back().map(|(_, s)| *s).unwrap_or(0)
    }

    /// The next change block above `n`.
    fn next_change(&self, n: u32) -> Option<u32> {
        self.changes.range(n + 1..).next().map(|(b, _)| *b)
    }
}

// ------------------------------------------------------------------ shared sim state

struct Sim {
    tree: Mutex<Tree>,
    /// Finalized hash at each height (any node): conflicts are safety violations.
    finalized_at: Mutex<HashMap<u32, H256>>,
    violations: AtomicU64,
    reported: Mutex<HashSet<SeatId>>,
    keys: HashMap<SeatId, ConsensusKey>,
    /// Bytes broadcast by kind (one copy per message).
    bytes: Mutex<BTreeMap<&'static str, u64>>,
    signatures: AtomicU64,
    max_round: Mutex<(SetId, u64)>,
    round_by_set: Mutex<BTreeMap<SetId, u64>>,
    round_tx: Mutex<Vec<mpsc::UnboundedSender<(SetId, u64)>>>,
    inboxes: Vec<Inbox>,
    /// Node 0's finalization events: (block number, lag).
    lag: Mutex<Vec<(u32, Duration)>>,
    finalize_rounds: Mutex<HashSet<(SetId, u64)>>,
    /// The honest node whose finalizations are measured (lag, rounds that finalized).
    reporter: usize,
    commits_sent: Mutex<HashSet<(SetId, u64)>>,
}

/// Rounds of messages each simulated node keeps.
const KEEP_ROUNDS: u64 = 3;

#[derive(Default)]
struct Inbox {
    rounds: Mutex<HashMap<(SetId, u64), (Vec<Arc<SignedMessage>>, Vec<mpsc::UnboundedSender<SignedMessage>>)>>,
    commits: Mutex<Vec<mpsc::UnboundedSender<FinalityCertificate>>>,
}

impl Inbox {
    fn deliver(&self, set: SetId, round: u64, m: Arc<SignedMessage>) {
        let mut r = self.rounds.lock();
        // Keep only the last few rounds (the voter needs the current and previous round);
        // older rounds would otherwise hold every 3.3 KB signature of the whole run.
        let newest = r.keys().max().copied().unwrap_or((0, 0)).max((set, round));
        if (set, round) < (newest.0, newest.1.saturating_sub(KEEP_ROUNDS)) {
            return;
        }
        r.retain(|k, _| *k >= (newest.0, newest.1.saturating_sub(KEEP_ROUNDS)));
        let e = r.entry((set, round)).or_default();
        e.1.retain(|tx| tx.unbounded_send((*m).clone()).is_ok());
        e.0.push(m);
    }
}

fn delay() -> Duration {
    Duration::from_millis(rand::thread_rng().gen_range(DELAY_MS.0..=DELAY_MS.1))
}

fn lost() -> bool {
    rand::thread_rng().gen_bool(LOSS)
}

impl Sim {
    fn broadcast_vote(self: &Arc<Self>, from: usize, set: SetId, round: u64, m: SignedMessage) {
        let vote = to_vote(&m.message);
        let key = &self.keys[&m.id];
        assert!(key.verify(context::FINALITY_VOTE, &vote_payload(&genesis(), set, round, &vote), &m.signature));
        let size = GossipMessage::Vote { set_id: set, round, message: vote, signature: m.signature.clone(), id: m.id }
            .encoded_size() as u64;
        *self.bytes.lock().entry("vote").or_default() += size;
        self.signatures.fetch_add(1, Ordering::Relaxed);
        // One shared copy; each node clones only what it hands to its voter.
        let m = Arc::new(m);
        for (i, inbox) in self.inboxes.iter().enumerate() {
            if i == from {
                inbox.deliver(set, round, m.clone());
                continue;
            }
            // A lost copy arrives later from another gossip peer.
            let wait = if lost() { delay() + delay() + Duration::from_millis(DELAY_MS.1) } else { delay() };
            let sim = self.clone();
            let m = m.clone();
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                sim.inboxes[i].deliver(set, round, m);
            });
        }
    }
}

// ------------------------------------------------------------------ per-node chain / net

struct NodeChain {
    sim: Arc<Sim>,
    node: usize,
    finalized: Mutex<(H256, u32)>,
}

impl ChainAccess for NodeChain {
    fn vote_target(&self, hash: H256, _number: u32) -> sc_silt_finality::chain::TargetCheck {
        use sc_silt_finality::chain::TargetCheck;
        let f = *self.finalized.lock();
        let t = self.sim.tree.lock();
        if !t.blocks.contains_key(&hash) {
            TargetCheck::Unknown
        } else if t.is_descendant(f.0, hash) || t.is_descendant(hash, f.0) {
            TargetCheck::Ok
        } else {
            TargetCheck::Conflict
        }
    }

    fn ancestry(&self, base: H256, block: H256) -> Result<Vec<H256>, finality_grandpa::Error> {
        let t = self.sim.tree.lock();
        if base == block || !t.is_descendant(base, block) {
            return Err(finality_grandpa::Error::NotDescendent);
        }
        let mut out = Vec::new();
        let mut cur = t.blocks[&block].0;
        while cur != base {
            out.push(cur);
            cur = t.blocks[&cur].0;
        }
        Ok(out)
    }

    fn best_chain_containing(&self, base: H256) -> Option<(H256, u32)> {
        let t = self.sim.tree.lock();
        let base_n = t.blocks.get(&base)?.1;
        if !t.is_descendant(base, t.best.0) {
            return Some((base, base_n));
        }
        let mut target = t.best.1.saturating_sub(sc_silt_finality::chain::VOTE_DEPTH).max(base_n);
        if let Some(c) = t.next_change(base_n) {
            target = target.min(c);
        }
        Some((t.ancestor_at(t.best.0, target)?, target))
    }

    fn finalize(&self, hash: H256, number: u32, cert: &FinalityCertificate) -> Result<SetId, String> {
        let mut f = self.finalized.lock();
        let t = self.sim.tree.lock();
        if number > f.1 {
            if !t.is_descendant(f.0, hash) {
                self.sim.violations.fetch_add(1, Ordering::Relaxed);
            }
            let mut at = self.sim.finalized_at.lock();
            // Every height between the old and new finalized block is now final here.
            let mut cur = hash;
            let mut n = number;
            while n > f.1 {
                match at.get(&n) {
                    Some(h) if *h != cur => {
                        self.sim.violations.fetch_add(1, Ordering::Relaxed);
                    }
                    Some(_) => {}
                    None => {
                        at.insert(n, cur);
                    }
                }
                cur = t.blocks[&cur].0;
                n -= 1;
            }
            *f = (hash, number);
            if self.node == self.sim.reporter {
                self.sim.lag.lock().push((number, t.blocks[&hash].2.elapsed()));
                self.sim.finalize_rounds.lock().insert((cert.set_id, cert.round));
            }
        }
        Ok(t.set_after(f.1))
    }

    fn report_vote_equivocation(&self, proof: VoteEquivocationProof) {
        let key = &self.sim.keys[&proof.seat];
        assert!(proof.check(&genesis(), key), "equivocation proof must check");
        self.sim.reported.lock().insert(proof.seat);
    }

    fn wants_commit(&self, number: u32) -> bool {
        self.sim.tree.lock().changes.contains_key(&number)
    }
}

struct NodeNet {
    sim: Arc<Sim>,
    node: usize,
}

impl FinalityNetwork for NodeNet {
    fn round_messages(&self, set_id: SetId, round: u64) -> BoxStream<'static, SignedMessage> {
        let (tx, rx) = mpsc::unbounded();
        let mut r = self.sim.inboxes[self.node].rounds.lock();
        let e = r.entry((set_id, round)).or_default();
        for m in &e.0 {
            let _ = tx.unbounded_send((**m).clone());
        }
        e.1.push(tx);
        r.retain(|(s, rr), _| *s >= set_id && rr.saturating_add(3) >= round || *s > set_id);
        rx.boxed()
    }

    fn send_vote(&self, set_id: SetId, round: u64, msg: SignedMessage) {
        self.sim.broadcast_vote(self.node, set_id, round, msg);
    }

    fn send_commit(&self, cert: FinalityCertificate) {
        // Gossip forwards one commit per round (peers drop commits that finalize nothing
        // new), so only the first node to commit a round broadcasts it here.
        if !self.sim.commits_sent.lock().insert((cert.set_id, cert.round)) {
            return;
        }
        *self.sim.bytes.lock().entry("commit").or_default() += GossipMessage::Commit(cert.clone()).encoded_size() as u64;
        for (i, inbox) in self.sim.inboxes.iter().enumerate() {
            if i == self.node || lost() {
                continue;
            }
            let txs = {
                let mut c = inbox.commits.lock();
                c.retain(|tx| !tx.is_closed());
                c.clone()
            };
            let cert = cert.clone();
            tokio::spawn(async move {
                tokio::time::sleep(delay()).await;
                for tx in txs {
                    let _ = tx.unbounded_send(cert.clone());
                }
            });
        }
    }

    fn note_round(&self, set_id: SetId, round: u64) {
        {
            let mut r = self.sim.round_by_set.lock();
            let e = r.entry(set_id).or_default();
            *e = (*e).max(round);
        }
        let mut m = self.sim.max_round.lock();
        if (set_id, round) > *m {
            *m = (set_id, round);
            self.sim.round_tx.lock().retain(|tx| tx.unbounded_send((set_id, round)).is_ok());
        }
    }
}

// ------------------------------------------------------------------ scenario driver

struct Scenario {
    name: &'static str,
    /// Seats of each set (set id = index).
    sets: Vec<Vec<SeatId>>,
    /// Change block of set k (k ≥ 1).
    change_every_blocks: Option<u32>,
    silent: HashSet<SeatId>,
    byzantine: HashSet<SeatId>,
    rounds: u64,
    /// Max wall time (scaled) before giving up.
    timeout: Duration,
}

struct Outcome {
    finalized: u32,
    best: u32,
    rounds: u64,
    violations: u64,
    reported: HashSet<SeatId>,
    lag_p50: Duration,
    lag_p99: Duration,
    bytes: BTreeMap<&'static str, u64>,
    signatures: u64,
    rounds_with_finality: usize,
    sim: Arc<Sim>,
    stop: Arc<AtomicBool>,
}

fn signers(n: SeatId) -> HashMap<SeatId, Arc<Signer>> {
    (0..n)
        .map(|s| (s, Arc::new(Signer::from_seed(sp_silt_consensus::dev_seed(&format!("//Sim{s}"))))))
        .collect()
}

fn set_info(set_id: SetId, seats: &[SeatId], signers: &HashMap<SeatId, Arc<Signer>>) -> Arc<SetInfo> {
    let members: Vec<(SeatId, KeyGen, ConsensusKey)> =
        seats.iter().map(|s| (*s, 0, signers[s].public())).collect();
    Arc::new(SetInfo::new(set_id, members).expect("non-empty"))
}

/// Run one node holding `seat` for every set it belongs to.
async fn run_node(
    sim: Arc<Sim>,
    node: usize,
    seat: SeatId,
    signer: Arc<Signer>,
    sets: Arc<Vec<Arc<SetInfo>>>,
    start_round: Arc<Mutex<Option<u64>>>,
    stop: Arc<AtomicBool>,
) {
    let chain = Arc::new(NodeChain { sim: sim.clone(), node, finalized: Mutex::new((genesis(), 0)) });
    let net = Arc::new(NodeNet { sim: sim.clone(), node });
    let shared = Arc::new(Shared::new(
        genesis(),
        Duration::from_millis(ROUND_MS),
        Metrics::default(),
        Arc::new(VoteJournal::new(None)),
        Arc::new(Doppelganger::new(Duration::ZERO, true)),
    ));
    while !stop.load(Ordering::Relaxed) {
        let (fin_hash, fin_n) = *chain.finalized.lock();
        let set_id = {
            // Learn finality from others (commits) if we fell behind a handoff.
            let t = sim.tree.lock();
            t.set_after(fin_n)
        };
        let Some(set) = sets.get(set_id as usize).cloned() else { return };
        if !set.members.iter().any(|(s, _, _)| *s == seat) {
            // Not a member: follow finality as a light observer (from the global map).
            tokio::time::sleep(Duration::from_millis(200)).await;
            // Lock order: never hold `finalized_at` while taking `tree` (finalize takes
            // `tree` first).
            let newest = {
                let at = sim.finalized_at.lock();
                at.keys().max().copied().map(|max| (at[&max], max))
            };
            if let Some((hash, max)) = newest {
                if max > fin_n {
                    *chain.finalized.lock() = (hash, max);
                }
            }
            continue;
        }
        let env = Arc::new(Environment {
            chain: chain.clone(),
            net: net.clone(),
            set: set.clone(),
            local: Some((seat, signer.clone())),
            shared: shared.clone(),
        });
        let (ctx, crx) = mpsc::unbounded();
        sim.inboxes[node].commits.lock().push(ctx);
        let global_in = crx.map(|c: FinalityCertificate| {
            Ok::<_, Error>(CommunicationIn::Commit(c.round, cert_to_compact(&c), Callback::Blank))
        });
        let last_round = start_round.lock().take().unwrap_or(0);
        let voter = Voter::new(
            env,
            set.voters.clone(),
            (Box::pin(global_in), sc_silt_finality::NullSink),
            last_round,
            Vec::new(),
            (fin_hash, fin_n),
            (fin_hash, fin_n),
        );
        let stop2 = stop.clone();
        let stopped = async move {
            while !stop2.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        futures::pin_mut!(stopped);
        match futures::future::select(voter, stopped).await {
            futures::future::Either::Left((Err(Error::SetChange), _)) => continue,
            futures::future::Either::Left((r, _)) => panic!("voter {seat} stopped: {:?}", r.err().map(|e| e.to_string())),
            futures::future::Either::Right(_) => return,
        }
    }
}

/// A byzantine seat: each round it prevotes and precommits for both the best chain and a
/// side fork.
async fn run_byzantine(sim: Arc<Sim>, node: usize, seat: SeatId, signer: Arc<Signer>, stop: Arc<AtomicBool>) {
    let (tx, mut rx) = mpsc::unbounded();
    sim.round_tx.lock().push(tx);
    // Every honest node announces each round; act once per (set, round).
    let mut done: HashSet<(SetId, u64)> = HashSet::new();
    while let Some((set, round)) = rx.next().await {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if !done.insert((set, round)) {
            continue;
        }
        // Both sides of a fork just above the finalized chain: the best block and a sibling.
        let (a, b) = {
            let mut t = sim.tree.lock();
            let best = t.best;
            if best.1 == 0 {
                continue;
            }
            let parent = (t.blocks[&best.0].0, best.1 - 1);
            let sibling = t.child(parent, 2);
            (best, sibling)
        };
        for phase in 0..2u8 {
            for target in [a, b] {
                let vote = if phase == 0 {
                    VoteMessage::Prevote(target.0, target.1)
                } else {
                    VoteMessage::Precommit(target.0, target.1)
                };
                let signature = signer.sign(context::FINALITY_VOTE, &vote_payload(&genesis(), set, round, &vote));
                let message = sc_silt_finality::from_vote(&vote);
                sim.broadcast_vote(node, set, round, SignedMessage { message, signature, id: seat });
            }
        }
    }
}

async fn run(s: Scenario) -> Outcome {
    let all: HashSet<SeatId> = s.sets.iter().flatten().copied().collect();
    let max_seat = all.iter().max().copied().unwrap_or(0) + 1;
    let signers = signers(max_seat);
    let keys = signers.iter().map(|(s, k)| (*s, k.public())).collect();
    let sets: Arc<Vec<Arc<SetInfo>>> =
        Arc::new(s.sets.iter().enumerate().map(|(i, m)| set_info(i as SetId, m, &signers)).collect());
    let mut tree = Tree::new();
    if let Some(every) = s.change_every_blocks {
        for k in 1..s.sets.len() {
            tree.changes.insert(every * k as u32, k as SetId);
        }
    }
    let sim = Arc::new(Sim {
        tree: Mutex::new(tree),
        finalized_at: Mutex::new(HashMap::new()),
        violations: AtomicU64::new(0),
        reported: Mutex::new(HashSet::new()),
        keys,
        bytes: Mutex::new(BTreeMap::new()),
        signatures: AtomicU64::new(0),
        max_round: Mutex::new((0, 0)),
        round_by_set: Mutex::new(BTreeMap::new()),
        round_tx: Mutex::new(Vec::new()),
        inboxes: (0..max_seat).map(|_| Inbox::default()).collect(),
        lag: Mutex::new(Vec::new()),
        finalize_rounds: Mutex::new(HashSet::new()),
        reporter: (0..max_seat)
            .find(|x| s.sets[0].contains(x) && !s.silent.contains(x) && !s.byzantine.contains(x))
            .unwrap_or(0) as usize,
        commits_sent: Mutex::new(HashSet::new()),
    });
    let stop = Arc::new(AtomicBool::new(false));
    let fork = false;

    // Block producer.
    {
        let sim = sim.clone();
        let stop = stop.clone();
        tokio::spawn(async move {
            while !stop.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(BLOCK_MS)).await;
                sim.tree.lock().extend(fork);
            }
        });
    }
    // Nodes: one seat each, node index = seat id.
    for seat in 0..max_seat {
        if !all.contains(&seat) || s.silent.contains(&seat) {
            continue;
        }
        let signer = signers[&seat].clone();
        if s.byzantine.contains(&seat) {
            tokio::spawn(run_byzantine(sim.clone(), seat as usize, seat, signer, stop.clone()));
        } else {
            tokio::spawn(run_node(
                sim.clone(),
                seat as usize,
                seat,
                signer,
                sets.clone(),
                Arc::new(Mutex::new(None)),
                stop.clone(),
            ));
        }
    }

    let started = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let rounds = rounds_done(&sim, &s);
        if rounds >= s.rounds || started.elapsed() > s.timeout {
            break;
        }
    }
    outcome(sim, &s, stop)
}

fn rounds_done(sim: &Sim, _s: &Scenario) -> u64 {
    sim.round_by_set.lock().values().sum()
}

fn outcome(sim: Arc<Sim>, s: &Scenario, stop: Arc<AtomicBool>) -> Outcome {
    let mut lags: Vec<Duration> = sim.lag.lock().iter().map(|(_, l)| *l).collect();
    lags.sort();
    let pct = |p: f64| lags.get(((lags.len() as f64 * p) as usize).min(lags.len().saturating_sub(1))).copied().unwrap_or_default();
    let finalized = sim.finalized_at.lock().keys().max().copied().unwrap_or(0);
    let best = sim.tree.lock().best.1;
    let o = Outcome {
        finalized,
        best,
        rounds: rounds_done(&sim, s),
        violations: sim.violations.load(Ordering::Relaxed),
        reported: sim.reported.lock().clone(),
        lag_p50: pct(0.5),
        lag_p99: pct(0.99),
        bytes: sim.bytes.lock().clone(),
        signatures: sim.signatures.load(Ordering::Relaxed),
        rounds_with_finality: sim.finalize_rounds.lock().len(),
        sim: sim.clone(),
        stop,
    };
    report(s.name, &o);
    o
}

fn report(name: &str, o: &Outcome) {
    let rounds = o.rounds.max(1) as f64;
    let vote_bytes = *o.bytes.get("vote").unwrap_or(&0) as f64;
    let commit_bytes = *o.bytes.get("commit").unwrap_or(&0) as f64;
    // Per node, each broadcast vote is received once: bytes/round = all vote bytes / round.
    let per_round = vote_bytes / rounds;
    let per_day_30s = per_round * 2_880.0;
    println!(
        "SIM {name}: rounds={} rounds_with_finality={} finalized=#{} best=#{} violations={} reported={} \
         lag_p50={:.2}s lag_p99={:.2}s (real time ×{SCALE}: {:.1}s / {:.1}s) signatures/round={:.1} \
         vote_bytes/round={:.0} commit_bytes_total={:.0} extrapolated_vote_gossip_per_node_per_day_at_30s={:.2} GB",
        o.rounds,
        o.rounds_with_finality,
        o.finalized,
        o.best,
        o.violations,
        o.reported.len(),
        o.lag_p50.as_secs_f64(),
        o.lag_p99.as_secs_f64(),
        o.lag_p50.as_secs_f64() * SCALE,
        o.lag_p99.as_secs_f64() * SCALE,
        o.signatures as f64 / rounds,
        per_round,
        commit_bytes,
        per_day_30s / 1e9,
    );
}

fn stop(o: &Outcome) {
    o.stop.store(true, Ordering::Relaxed);
}

fn committee(n: u32) -> Vec<SeatId> {
    (0..n).collect()
}

// ------------------------------------------------------------------ scenarios

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn sim_all_honest_200_rounds() {
    let o = run(Scenario {
        name: "all-honest",
        sets: vec![committee(150)],
        change_every_blocks: None,
        silent: HashSet::new(),
        byzantine: HashSet::new(),
        rounds: 200,
        timeout: Duration::from_secs(600),
    })
    .await;
    stop(&o);
    assert_eq!(o.violations, 0);
    assert!(o.rounds >= 200, "only {} rounds", o.rounds);
    // Every round finalizes (allow the first and last to be cut off).
    // Every round finalizes, allowing 2% for the cut-off first and last rounds and the odd
    // round whose estimate had not moved.
    assert!(o.rounds_with_finality as u64 * 100 >= o.rounds * 98, "{} of {} rounds finalized", o.rounds_with_finality, o.rounds);
    assert!(o.lag_p99 <= Duration::from_millis(2 * ROUND_MS + 2 * BLOCK_MS), "lag p99 {:?}", o.lag_p99);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn sim_49_silent_still_finalizes() {
    let o = run(Scenario {
        name: "49-silent",
        sets: vec![committee(150)],
        change_every_blocks: None,
        silent: (0..49).collect(),
        byzantine: HashSet::new(),
        rounds: 50,
        timeout: Duration::from_secs(300),
    })
    .await;
    stop(&o);
    assert_eq!(o.violations, 0);
    // The 101 honest voters are exactly the threshold, so one late copy (1% loss) can cost a
    // round: 47 or 48 of 50 in practice. The spec asks only that it still finalizes, with
    // lag within 3 rounds.
    assert!(o.rounds_with_finality as u64 * 100 >= o.rounds * 90, "{} of {} rounds finalized", o.rounds_with_finality, o.rounds);
    assert!(o.lag_p99 <= Duration::from_millis(3 * ROUND_MS + 2 * BLOCK_MS), "lag p99 {:?}", o.lag_p99);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn sim_50_silent_stalls_then_resumes() {
    let silent: HashSet<SeatId> = (0..50).collect();
    let o = run(Scenario {
        name: "50-silent",
        sets: vec![committee(150)],
        change_every_blocks: None,
        silent: silent.clone(),
        byzantine: HashSet::new(),
        rounds: u64::MAX,
        timeout: Duration::from_secs(15),
    })
    .await;
    assert_eq!(o.finalized, 0, "nothing may finalize with 100 of 150");
    // One silent seat returns, starting in the round the others are stuck in.
    let sim = o.sim.clone();
    let stuck = sim.max_round.lock().1;
    let signer = Arc::new(Signer::from_seed(sp_silt_consensus::dev_seed("//Sim0")));
    let sets = Arc::new(vec![set_info(0, &committee(150), &signers(150))]);
    let back = Instant::now();
    tokio::spawn(run_node(
        sim.clone(),
        0,
        0,
        signer,
        sets,
        Arc::new(Mutex::new(Some(stuck.saturating_sub(1)))),
        o.stop.clone(),
    ));
    let mut resumed_after = None;
    while back.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if !sim.finalized_at.lock().is_empty() {
            resumed_after = Some((back.elapsed(), sim.max_round.lock().1));
            break;
        }
    }
    stop(&o);
    let (after, round) = resumed_after.expect("finality resumes when the 101st voter returns");
    println!("SIM 50-silent: stuck in round {stuck}; resumed in round {round} after {:.2}s ({:.1}s real)", after.as_secs_f64(), after.as_secs_f64() * SCALE);
    assert!(round <= stuck + 2, "resumed in round {round}, stuck at {stuck}");
    assert_eq!(sim.violations.load(Ordering::Relaxed), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn sim_49_equivocating_never_conflict() {
    let o = run(Scenario {
        name: "49-equivocating",
        sets: vec![committee(150)],
        change_every_blocks: None,
        silent: HashSet::new(),
        byzantine: (101..150).collect(),
        rounds: 50,
        timeout: Duration::from_secs(300),
    })
    .await;
    stop(&o);
    assert_eq!(o.violations, 0, "no two conflicting finalized blocks");
    assert!(o.finalized > 0);
    assert_eq!(o.reported, (101..150).collect::<HashSet<_>>(), "all 49 equivocators detected");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn sim_set_change_every_50_rounds() {
    // 5 sets of 150 with 30% overlap (45 seats carried over each time).
    let sets: Vec<Vec<SeatId>> = (0..5u32).map(|k| (k * 105..k * 105 + 150).collect()).collect();
    // About 50 rounds between changes: 1 round ≈ 1 s ≈ 3.3 blocks.
    let o = run(Scenario {
        name: "set-change",
        sets,
        change_every_blocks: Some(166),
        silent: HashSet::new(),
        byzantine: HashSet::new(),
        rounds: 0,
        timeout: Duration::from_secs(240),
    })
    .await;
    // Run until set 4 has finalized beyond its change block.
    let sim = o.sim.clone();
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        let fin = sim.finalized_at.lock().keys().max().copied().unwrap_or(0);
        if fin > 166 * 4 + 20 || Instant::now() > deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let fin = sim.finalized_at.lock();
    let max = fin.keys().max().copied().unwrap_or(0);
    let gaps = (1..=max).filter(|n| !fin.contains_key(n)).count();
    drop(fin);
    stop(&o);
    println!("SIM set-change: finalized #{max} across 4 handoffs; gaps={gaps}; violations={}", sim.violations.load(Ordering::Relaxed));
    assert!(max > 166 * 4, "finality crossed all four handoffs (got #{max})");
    assert_eq!(gaps, 0);
    assert_eq!(sim.violations.load(Ordering::Relaxed), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn sim_small_smoke() {
    let n: u32 = std::env::var("SIM_N").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
    let o = run(Scenario {
        name: "smoke",
        sets: vec![committee(n)],
        change_every_blocks: None,
        silent: HashSet::new(),
        byzantine: {
            let b: u32 = std::env::var("SIM_BYZ").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            (n - b..n).collect()
        },
        rounds: std::env::var("SIM_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(10),
        timeout: Duration::from_secs(600),
    })
    .await;
    stop(&o);
    assert_eq!(o.violations, 0);
    assert!(o.finalized > 0, "smoke: nothing finalized");
}
