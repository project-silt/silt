//! FIN-1 (W9, Dec 16): a voter restarted soon after a key's first use must start above the
//! key's vote floor, or, as the only voter, it waits for ever in a round it may not vote in.
//!
//! The 507 rehearsal on the launch node (a420d3731): first use fixed the floor at set 0
//! round 2, the voter voted in round 3 (the floor rose to 3), and 64 s later, before any round
//! of the set completed, a next-set change restarted the voters. `plan_voting` dropped the
//! floor because it was not above the journal's last round, so the voter restarted "from round
//! 2", was refused there by the watermark, and finality never started.
//!
//! These tests drive the real planning (`plan_voting` + `start_after`, as the worker does on
//! every restart), the real watermark file and vote journal on disk, and the real voter. Each
//! failed on a420d3731. After each, no vote was signed at or below the floor.

use finality_grandpa::voter::{CommunicationIn, Voter};
use futures::{StreamExt, channel::mpsc, stream::BoxStream};
use parking_lot::Mutex;
use sc_silt_finality::{
    Error, SignedMessage,
    chain::{ChainAccess, TargetCheck},
    environment::{Doppelganger, Environment, FinalityNetwork, SetInfo, Shared},
    journal::VoteJournal,
    metrics::Metrics,
    watermark::{self, VoteFloor, Watermark},
    worker::{Rewake, plan_voting, start_after},
};
use sp_core::H256;
use sp_silt_consensus::{FinalityCertificate, SeatId, SetId, Signature, Signer, VoteEquivocationProof, VoteMessage};
use std::{path::Path, sync::Arc, time::Duration};

const TIP: u32 = 20;

fn genesis() -> H256 {
    H256::repeat_byte(0x52)
}

fn hash(n: u32) -> H256 {
    if n == 0 { genesis() } else { H256::from_low_u64_be(n as u64) }
}

/// A straight chain #0..=#20, all imported; records what was finalized.
struct Line {
    set: SetId,
    finalized: Mutex<u32>,
}

impl ChainAccess for Line {
    fn vote_target(&self, _hash: H256, _number: u32) -> TargetCheck {
        TargetCheck::Ok
    }
    fn ancestry(&self, base: H256, block: H256) -> Result<Vec<H256>, finality_grandpa::Error> {
        let num = |h: H256| (0..=TIP).find(|n| hash(*n) == h);
        match (num(base), num(block)) {
            (Some(b), Some(t)) if b < t => Ok((b + 1..t).rev().map(hash).collect()),
            _ => Err(finality_grandpa::Error::NotDescendent),
        }
    }
    fn best_chain_containing(&self, _base: H256) -> Option<(H256, u32)> {
        Some((hash(TIP), TIP))
    }
    fn finalize(&self, _hash: H256, number: u32, _cert: &FinalityCertificate) -> Result<SetId, String> {
        let mut f = self.finalized.lock();
        *f = (*f).max(number);
        Ok(self.set)
    }
    fn report_vote_equivocation(&self, _proof: VoteEquivocationProof) {}
    fn has_block(&self, hash_: H256) -> bool {
        (0..=TIP).any(|n| hash(n) == hash_)
    }
}

/// Delivers every vote to every voter (its own included, as gossip echoes nothing back but
/// the voter imports its own), and records each signed vote for the safety check.
#[derive(Default)]
struct Hub {
    sent: Mutex<Vec<(SetId, u64, SignedMessage)>>,
    subs: Mutex<Vec<(SetId, u64, mpsc::UnboundedSender<SignedMessage>)>>,
}

impl FinalityNetwork for Hub {
    fn round_messages(&self, set_id: SetId, round: u64) -> BoxStream<'static, SignedMessage> {
        let (tx, rx) = mpsc::unbounded();
        for (s, r, m) in self.sent.lock().iter() {
            if (*s, *r) == (set_id, round) {
                let _ = tx.unbounded_send(m.clone());
            }
        }
        self.subs.lock().push((set_id, round, tx));
        rx.boxed()
    }
    fn send_vote(&self, set_id: SetId, round: u64, msg: SignedMessage) {
        self.sent.lock().push((set_id, round, msg.clone()));
        for (s, r, tx) in self.subs.lock().iter() {
            if (*s, *r) == (set_id, round) {
                let _ = tx.unbounded_send(msg.clone());
            }
        }
    }
    fn send_commit(&self, _cert: FinalityCertificate) {}
    fn note_round(&self, _set_id: SetId, _round: u64) {}
}

type Item = Result<CommunicationIn<H256, u32, Signature, SeatId>, Error>;

fn signer(name: &str) -> Arc<Signer> {
    Arc::new(Signer::from_seed(sp_silt_consensus::dev_seed(name)))
}

/// One node's on-disk state: keystore directory (watermarks) and vote journal directory.
struct Node {
    dir: tempfile::TempDir,
}

impl Node {
    fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap() }
    }
    fn journal(&self) -> Arc<VoteJournal> {
        Arc::new(VoteJournal::new(Some(self.dir.path().join("journal"))))
    }
    /// Open (or re-open, after a process restart) the key's watermark and register it.
    fn open(&self, s: &Signer, first_use: bool) {
        let w = Watermark::open_with(self.dir.path(), &s.key_hash(), first_use, Duration::ZERO).unwrap();
        watermark::register(s.key_hash(), w);
    }
}

fn floor_of(s: &Signer, set: SetId) -> u64 {
    match watermark::vote_floor(&s.key_hash(), set) {
        VoteFloor::Round(r) => r,
        other => panic!("no floor: {other:?}"),
    }
}

/// What a first voter run left behind: it voted (prevote, precommit) in `rounds`, recorded in
/// the journal as the environment does, and no round completed.
fn voted_before_restart(journal: &VoteJournal, s: &Signer, set: SetId, seat: SeatId, rounds: std::ops::RangeInclusive<u64>) {
    for r in rounds {
        for phase in [0u8, 1] {
            // As environment.rs does: the watermark first (with whether the journal already
            // holds a vote of this round), then the journal.
            let has = (0u8..4).any(|p| journal.recorded(set, seat, r, p).is_some());
            assert!(watermark::allow_vote(&s.key_hash(), set, r, has), "round {r} phase {phase} refused");
            journal.record(set, seat, r, phase, (hash(1), 1));
        }
    }
}

/// Restart the voters of `locals` in `set` as the worker does (plan, then `start_after`), run
/// them for a while, and return (finalized number, the planned start round).
async fn restart_and_run(
    set: SetId,
    members: &[(SeatId, Arc<Signer>)],
    locals: &[(SeatId, Arc<Signer>, Arc<VoteJournal>)],
    hub: Arc<Hub>,
) -> (u32, u64) {
    let info = Arc::new(SetInfo::new(set, members.iter().map(|(s, k)| (*s, 0, k.public())).collect()).unwrap());
    let chain = Arc::new(Line { set, finalized: Mutex::new(0) });
    let mut tasks = Vec::new();
    let mut start = u64::MAX;
    for (seat, key, journal) in locals {
        let journal_round = journal.last_round(set);
        let (voting, wait, watermark_round) =
            plan_voting(vec![(*seat, key.clone())], set, journal_round, |k: &Arc<Signer>| watermark::vote_floor(&k.key_hash(), set));
        assert!(!wait && voting.len() == 1);
        let last_round = start_after(0, journal_round, watermark_round);
        start = start.min(last_round + 1);
        let shared = Arc::new(Shared::new(
            genesis(),
            Duration::from_millis(40),
            Metrics::default(),
            journal.clone(),
            Arc::new(Doppelganger::new(Duration::ZERO, true)),
        ));
        let env = Arc::new(Environment {
            chain: chain.clone(),
            net: hub.clone(),
            set: info.clone(),
            local: Some((*seat, key.clone())),
            shared,
        });
        let (_tx, rx) = mpsc::unbounded::<Item>();
        let voter = Voter::new(
            env,
            info.voters.clone(),
            (Rewake(rx), sc_silt_finality::NullSink),
            last_round,
            Vec::new(),
            (genesis(), 0),
            (genesis(), 0),
        );
        tasks.push((tokio::spawn(async move {
            let _ = voter.await;
        }), _tx));
    }
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if *chain.finalized.lock() > 0 {
            break;
        }
    }
    for (t, _) in tasks {
        t.abort();
    }
    let f = *chain.finalized.lock();
    (f, start)
}

/// Safety (W7 e): nothing was signed at or below the floor the key had when the voter
/// restarted, and the watermark on disk is at or above every round signed.
fn assert_safe(hub: &Hub, dir: &Path, s: &Signer, set: SetId, seat: SeatId, floor: u64) {
    for (vs, r, m) in hub.sent.lock().iter() {
        if *vs == set && m.id == seat {
            assert!(*r > floor, "seat {seat} signed in round {r}, at or below its floor {floor}");
        }
    }
    let on_disk = Watermark::open_with(dir, &s.key_hash(), false, Duration::ZERO).unwrap().mark().unwrap();
    let top = hub.sent.lock().iter().filter(|(vs, _, m)| *vs == set && m.id == seat).map(|(_, r, _)| *r).max().unwrap_or(0);
    assert!(on_disk.round >= top, "watermark {} below a signed round {top}", on_disk.round);
}

/// W7 (a): first use, votes up to journal round floor+k (k = 0, 1, 2), then a restart (as a
/// next-set or caught-up toggle does, in the same process) before any round completed.
async fn first_use_then_restart(k: u64, name: &str) {
    let set = 0;
    let s = signer(name);
    let node = Node::new();
    node.open(&s, true);
    let journal = node.journal();
    let floor = floor_of(&s, set); // fixes the first-use floor
    // k = 0: no vote yet (a first-use key never votes at its floor: allow_vote refuses it).
    if k > 0 {
        voted_before_restart(&journal, &s, set, 0, floor + 1..=floor + k);
    }
    let floor_now = floor_of(&s, set);
    let hub = Arc::new(Hub::default());
    let (finalized, start) = restart_and_run(set, &[(0, s.clone())], &[(0, s.clone(), journal)], hub.clone()).await;
    assert!(start > floor_now, "k={k}: restart planned round {start}, at or below the floor {floor_now}");
    assert!(finalized > 0, "k={k}: finality did not advance after the restart (start {start}, floor {floor_now})");
    assert_safe(&hub, node.dir.path(), &s, set, 0, floor_now);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fin1_first_use_then_an_early_restart_still_finalizes() {
    first_use_then_restart(0, "//Fin1-a0").await;
    first_use_then_restart(1, "//Fin1-a1").await;
    first_use_then_restart(2, "//Fin1-a2").await;
}

/// W7 (b): the node process restarts straight after first use: watermark and journal are
/// read back from disk (no first-use flag any more), then the voter is planned again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fin1_a_process_restart_straight_after_first_use_still_finalizes() {
    let set = 0;
    let s = signer("//Fin1-b");
    let node = Node::new();
    node.open(&s, true);
    let floor = floor_of(&s, set);
    voted_before_restart(&node.journal(), &s, set, 0, floor + 1..=floor + 1);
    // The process dies; the new one opens the same files.
    node.open(&s, false);
    let journal = node.journal();
    assert_eq!(journal.last_round(set), floor + 1);
    let floor_now = floor_of(&s, set);
    assert_eq!(floor_now, floor + 1, "the watermark on disk holds the round voted");
    let hub = Arc::new(Hub::default());
    let (finalized, start) = restart_and_run(set, &[(0, s.clone())], &[(0, s.clone(), journal)], hub.clone()).await;
    assert!(start > floor_now, "planned round {start}, at or below the floor {floor_now}");
    assert!(finalized > 0, "finality did not advance after the process restart");
    assert_safe(&hub, node.dir.path(), &s, set, 0, floor_now);
}

/// W7 (c), set change: the floor is in set 0; the voter is restarted in the next set (as
/// after the change block is finalized). The new set votes from round 1.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fin1_a_set_change_after_first_use_still_finalizes() {
    let s = signer("//Fin1-c");
    let node = Node::new();
    node.open(&s, true);
    let floor = floor_of(&s, 0);
    voted_before_restart(&node.journal(), &s, 0, 0, floor + 1..=floor + 1);
    let hub = Arc::new(Hub::default());
    let (finalized, start) = restart_and_run(1, &[(0, s.clone())], &[(0, s.clone(), node.journal())], hub.clone()).await;
    assert_eq!(start, 1, "a later set starts at round 1");
    assert!(finalized > 0, "the next set did not finalize");
    assert_safe(&hub, node.dir.path(), &s, 1, 0, 0);
}

/// W7 (c), behind/caught-up toggle: the voters stop while behind and restart once caught up
/// in the same set, twice in a row, each before a round completed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fin1_caught_up_toggles_after_first_use_still_finalize() {
    let set = 0;
    let s = signer("//Fin1-t");
    let node = Node::new();
    node.open(&s, true);
    let floor = floor_of(&s, set);
    let journal = node.journal();
    voted_before_restart(&journal, &s, set, 0, floor + 1..=floor + 1);
    // Behind: the voter stops; caught up: the worker plans again (the same path), and it is
    // behind again before a round completes, having voted once more.
    voted_before_restart(&journal, &s, set, 0, floor + 2..=floor + 2);
    let floor_now = floor_of(&s, set);
    let hub = Arc::new(Hub::default());
    let (finalized, start) = restart_and_run(set, &[(0, s.clone())], &[(0, s.clone(), journal)], hub.clone()).await;
    assert!(start > floor_now, "planned round {start}, at or below the floor {floor_now}");
    assert!(finalized > 0, "finality did not advance after the toggles");
    assert_safe(&hub, node.dir.path(), &s, set, 0, floor_now);
}

/// W7 (d): a 2-voter set (threshold 2), both keys on first use on their own nodes, both
/// restarted early: multi-voter rounds still complete.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fin1_a_two_voter_set_restarted_after_first_use_still_finalizes() {
    let set = 0;
    let (s0, s1) = (signer("//Fin1-d0"), signer("//Fin1-d1"));
    let (n0, n1) = (Node::new(), Node::new());
    n0.open(&s0, true);
    n1.open(&s1, true);
    let (f0, f1) = (floor_of(&s0, set), floor_of(&s1, set));
    let (j0, j1) = (n0.journal(), n1.journal());
    // Both voted in their first round above the floor, which did not complete (threshold 2:
    // neither can move on alone), then both nodes restarted.
    voted_before_restart(&j0, &s0, set, 0, f0 + 1..=f0 + 1);
    voted_before_restart(&j1, &s1, set, 1, f1 + 1..=f1 + 1);
    let (f0, f1) = (floor_of(&s0, set), floor_of(&s1, set));
    let hub = Arc::new(Hub::default());
    let members = [(0, s0.clone()), (1, s1.clone())];
    let (finalized, _) =
        restart_and_run(set, &members, &[(0, s0.clone(), j0), (1, s1.clone(), j1)], hub.clone()).await;
    assert!(finalized > 0, "the 2-voter set did not finalize after the restarts");
    assert_safe(&hub, n0.dir.path(), &s0, set, 0, f0);
    assert_safe(&hub, n1.dir.path(), &s1, set, 1, f1);
}

#[test]
fn fin1_vote_message_kinds_are_journaled_as_the_environment_does() {
    // The test's journal phases (0 prevote, 1 precommit) match the environment's.
    assert_eq!(VoteMessage::Prevote(hash(1), 1).phase(), 0);
    assert_eq!(VoteMessage::Precommit(hash(1), 1).phase(), 1);
}
