//! rc9c (val8, W7 eleventh review): a catch-up the voter refuses must not strand the
//! messages behind it.
//!
//! finality-grandpa 0.16.3 returns from `process_incoming` on a refused catch-up right after
//! the stream returned `Ready`, so no waker is registered. Here a real voter with no other
//! wake source (an observer, or a seated voter whose round timers are spent and whose round
//! cannot complete) gets [refused catch-up, valid commit] on its one channel. With
//! `worker::Rewake` the commit finalizes; with the bare channel it does not (which also
//! proves the test reaches the bug, so it fails if fix 1 is reverted).

use finality_grandpa::{
    CatchUp, CompactCommit, Precommit,
    voter::{Callback, CommunicationIn, Voter},
};
use futures::{StreamExt, channel::mpsc, stream::BoxStream};
use parking_lot::Mutex;
use sc_silt_finality::{
    Error, SignedMessage,
    chain::{ChainAccess, TargetCheck},
    environment::{Doppelganger, Environment, FinalityNetwork, SetInfo, Shared},
    journal::VoteJournal,
    metrics::Metrics,
    worker::Rewake,
};
use sp_core::H256;
use sp_silt_consensus::{
    FinalityCertificate, SeatId, SetId, Signature, Signer, VoteEquivocationProof, VoteMessage, context, vote_payload,
};
use std::{sync::Arc, time::Duration};

const SET: SetId = 1;
const TIP: u32 = 20;

fn genesis() -> H256 {
    H256::repeat_byte(0x51)
}

fn hash(n: u32) -> H256 {
    if n == 0 { genesis() } else { H256::from_low_u64_be(n as u64) }
}

/// A straight chain #0..=#20, all imported.
struct Line {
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
        Ok(SET)
    }

    fn report_vote_equivocation(&self, _proof: VoteEquivocationProof) {}

    fn has_block(&self, hash_: H256) -> bool {
        (0..=TIP).any(|n| hash(n) == hash_)
    }
}

/// A network that never delivers a vote (no wake from round streams).
struct Silent;

impl FinalityNetwork for Silent {
    fn round_messages(&self, _set_id: SetId, _round: u64) -> BoxStream<'static, SignedMessage> {
        futures::stream::pending().boxed()
    }
    fn send_vote(&self, _set_id: SetId, _round: u64, _msg: SignedMessage) {}
    fn send_commit(&self, _cert: FinalityCertificate) {}
    fn note_round(&self, _set_id: SetId, _round: u64) {}
}

type Item = Result<CommunicationIn<H256, u32, Signature, SeatId>, Error>;

fn signer(i: SeatId) -> Arc<Signer> {
    Arc::new(Signer::from_seed(sp_silt_consensus::dev_seed(&format!("//Wake{i}"))))
}

/// Feed [refused catch-up, valid commit for #10] to a voter with no other wake source;
/// return the block finalized afterwards.
async fn run(seated: bool, rewake: bool) -> u32 {
    // Seated: two members (threshold 2) and only one local, so the round never completes;
    // short timers, spent before the messages arrive. Observer: one remote member, timers of
    // an hour.
    let signers = [signer(0), signer(1)];
    let members = if seated { 2 } else { 1 };
    let set = Arc::new(SetInfo::new(SET, (0..members).map(|s| (s, 0, signers[s as usize].public())).collect()).unwrap());
    let period = if seated { Duration::from_millis(20) } else { Duration::from_secs(3600) };
    let shared = Arc::new(Shared::new(
        genesis(),
        period,
        Metrics::default(),
        Arc::new(VoteJournal::new(None)),
        Arc::new(Doppelganger::new(Duration::ZERO, true)),
    ));
    let chain = Arc::new(Line { finalized: Mutex::new(0) });
    let env = Arc::new(Environment {
        chain: chain.clone(),
        net: Arc::new(Silent),
        set: set.clone(),
        local: seated.then(|| (0, signers[0].clone())),
        shared,
    });
    let (tx, rx) = mpsc::unbounded::<Item>();
    let global_in: BoxStream<'static, Item> = if rewake { Rewake(rx).boxed() } else { rx.boxed() };
    let last_round = 5;
    let voter = Voter::new(
        env,
        set.voters.clone(),
        (global_in, sc_silt_finality::NullSink),
        last_round,
        Vec::new(),
        (genesis(), 0),
        (genesis(), 0),
    );
    let task = tokio::spawn(async move {
        let _ = voter.await;
    });
    // Let the voter start and, if seated, spend its round timers.
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Refused: its round is not above the voter's best round (6).
    let stale = CatchUp { round_number: 3, prevotes: Vec::new(), precommits: Vec::new(), base_hash: genesis(), base_number: 0 };
    let (t, round) = (10u32, 50u64);
    let auth_data = (0..members)
        .map(|s| {
            let msg = VoteMessage::Precommit(hash(t), t);
            (signers[s as usize].sign(context::FINALITY_VOTE, &vote_payload(&genesis(), SET, round, &msg)), s)
        })
        .collect::<Vec<_>>();
    let commit = CompactCommit {
        target_hash: hash(t),
        target_number: t,
        precommits: vec![Precommit::new(hash(t), t); members as usize],
        auth_data,
    };
    tx.unbounded_send(Ok(CommunicationIn::CatchUp(stale, Callback::Blank))).unwrap();
    tx.unbounded_send(Ok(CommunicationIn::Commit(round, commit, Callback::Blank))).unwrap();

    tokio::time::sleep(Duration::from_millis(700)).await;
    task.abort();
    let f = *chain.finalized.lock();
    f
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_reads_a_commit_behind_a_refused_catch_up() {
    assert_eq!(run(false, true).await, 10, "with Rewake the commit finalizes");
    assert_eq!(run(false, false).await, 0, "the bare channel strands it (the upstream bug this guards)");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_seated_voter_with_spent_timers_reads_a_commit_behind_a_refused_catch_up() {
    assert_eq!(run(true, true).await, 10, "with Rewake the commit finalizes");
    assert_eq!(run(true, false).await, 0, "the bare channel strands it (the upstream bug this guards)");
}

/// R9c-L1 with the real voter: a refused round-R catch-up (real votes, a base above their
/// targets) must not stop the honest round-R one. Both go through the real `CatchUpGate` and
/// its callbacks, so the voter's own outcomes (Bad, then Good) drive the gate.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_catch_up_does_not_burn_its_round_with_the_real_voter() {
    use finality_grandpa::{Prevote, SignedPrecommit, SignedPrevote};
    use sc_silt_finality::worker::CatchUpGate;

    let s0 = signer(0);
    let set = Arc::new(SetInfo::new(SET, vec![(0, 0, s0.public())]).unwrap());
    let shared = Arc::new(Shared::new(
        genesis(),
        Duration::from_secs(3600),
        Metrics::default(),
        Arc::new(VoteJournal::new(None)),
        Arc::new(Doppelganger::new(Duration::ZERO, true)),
    ));
    let env = Arc::new(Environment {
        chain: Arc::new(Line { finalized: Mutex::new(0) }),
        net: Arc::new(Silent),
        set: set.clone(),
        local: None,
        shared,
    });
    let (tx, rx) = mpsc::unbounded::<Item>();
    let voter = Voter::new(
        env,
        set.voters.clone(),
        (Rewake(rx), sc_silt_finality::NullSink),
        5,
        Vec::new(),
        (genesis(), 0),
        (genesis(), 0),
    );
    let state = voter.voter_state();
    let best = move || state.get().best_round.0;
    let task = tokio::spawn(async move {
        let _ = voter.await;
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(best(), 6);

    let round = 10u64;
    let t = 10u32;
    let sign = |msg: VoteMessage| s0.sign(context::FINALITY_VOTE, &vote_payload(&genesis(), SET, round, &msg));
    let catch_up = |base: u32| CatchUp {
        round_number: round,
        prevotes: vec![SignedPrevote { prevote: Prevote::new(hash(t), t), signature: sign(VoteMessage::Prevote(hash(t), t)), id: 0 }],
        precommits: vec![SignedPrecommit {
            precommit: Precommit::new(hash(t), t),
            signature: sign(VoteMessage::Precommit(hash(t), t)),
            id: 0,
        }],
        base_hash: hash(base),
        base_number: base,
    };
    let gate = CatchUpGate::default();
    // Real round-10 votes with a base above their target: the voter refuses it.
    let cbs = gate.admit(round, Some(best()), 1).expect("first copy forwarded");
    for cb in cbs {
        tx.unbounded_send(Ok(CommunicationIn::CatchUp(catch_up(15), cb))).unwrap();
    }
    for _ in 0..100 {
        if gate.fresh(round, Some(best())) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(best(), 6, "the bad catch-up was refused");

    // The honest round-10 catch-up is still forwarded, and the voter applies it.
    let cbs = gate.admit(round, Some(best()), 1).expect("the honest copy is forwarded");
    for cb in cbs {
        tx.unbounded_send(Ok(CommunicationIn::CatchUp(catch_up(0), cb))).unwrap();
    }
    for _ in 0..100 {
        if best() == round + 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(best(), round + 1, "the voter moved to the round after the catch-up");
    // Accepted: the round is done, even against a stale view of the voter's round.
    assert!(!gate.fresh(round, Some(0)));
    task.abort();
}
