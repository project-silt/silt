use super::*;
use std::{
    collections::BTreeMap,
    fs,
    pin::pin,
    task::{Context as TaskContext, Poll, Waker},
    time::{SystemTime, UNIX_EPOCH},
};

// The in-process transport has no external waits. Production uses SDK peer I/O.
fn ready<F: Future>(f: F) -> F::Output {
    match pin!(f).poll(&mut TaskContext::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("test transport unexpectedly blocked"),
    }
}

struct Network {
    directory: PathBuf,
    keys: Vec<Signer>,
    replicas: Vec<Replica>,
    online: Vec<usize>,
    ctx: Context,
    bodies: BTreeMap<[u8; 32], Candidate>,
    lose_commits: bool,
}
impl Network {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "silt-sdk-ballot-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        let mut keys = vec![];
        let mut replicas = vec![];
        for id in 0..4 {
            let dir = directory.join(id.to_string());
            fs::create_dir(&dir).unwrap();
            keys.push(Signer::from_seed(&[id; 32]));
            replicas.push(Replica::new(Signer::from_seed(&[id; 32]), dir).unwrap());
        }
        let ctx = Context {
            equal_votes: false,
            instance: Instance {
                genesis: [17; 32],
                anchor: [8; 32],
                height: 32,
            },
            members: keys.iter().map(|s| (s.account(), 10)).collect(),
            min_signers: 3,
            min_stake: 30,
        };
        Self {
            directory,
            keys,
            replicas,
            ctx,
            online: vec![0, 1, 2, 3],
            bodies: Default::default(),
            lose_commits: false,
        }
    }
    fn leader_key(&self, view: u64) -> Signer {
        let leader = self.ctx.leader(view).unwrap();
        let seed = self
            .keys
            .iter()
            .position(|k| k.account() == leader)
            .unwrap() as u8;
        Signer::from_seed(&[seed; 32])
    }
    fn run(&mut self, view: u64, candidate: Candidate) -> Result<(Certificate, Candidate)> {
        ready(certify(&self.ctx.clone(), view, &self.leader_key(view), candidate, self))
    }
    fn enter_retry(&mut self) {
        let view = checkpoint::FIRST_LOGICAL_VIEW;
        let wishes: Vec<_> = self
            .online
            .iter()
            .map(|&i| {
                self.keys[i]
                    .checkpoint_wish(
                        &self.directory.join(i.to_string()),
                        &self.ctx.instance,
                        view,
                    )
                    .unwrap()
            })
            .collect();
        for &i in &self.online {
            for w in &wishes {
                self.replicas[i].receive_wish(&self.ctx, w).unwrap();
            }
            assert_eq!(self.replicas[i].tick(&self.ctx).unwrap().0, view);
        }
    }
    fn candidate(&self, marker: u8) -> Candidate {
        Candidate {
            value: Proposal {
                genesis: self.ctx.instance.genesis,
                height: self.ctx.instance.height,
                parent: [7; 32],
                hash: [marker; 32],
            },
            body: vec![marker; 32],
        }
    }
}
impl Drop for Network {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}
impl PeerRound for Network {
    async fn exchange(&mut self, req: Request) -> Result<Vec<Reply>> {
        let mut replies = vec![];
        let bytes = req.encode();
        for &i in &self.online {
            let decoded: Request = decode_wire(&bytes)?;
            let answer = self.replicas[i].respond(&self.ctx, &decoded, |c, _| {
                if c.body != c.value.hash {
                    return Err("unverified candidate".into());
                }
                self.bodies.insert(c.value.hash, c.clone());
                Ok(())
            });
            if let Ok(r) = answer {
                replies.push(decode_wire(&r.encode())?);
                replies.push(r); // a duplicated delivery cannot supply missing stake
            }
        }
        if self.lose_commits && matches!(req, Request::Commit { .. }) {
            replies.clear();
        }
        Ok(replies)
    }
    async fn recover(&mut self, p: &Proposal) -> Result<Candidate> {
        self.bodies
            .get(&p.hash)
            .cloned()
            .ok_or_else(|| "missing stored body".into())
    }
}

#[test]
fn reconnecting_quorum_recovers_locked_block_across_restarts_and_changed_leader() {
    let mut peers = Network::new();
    let a = peers.candidate(21);
    let b = peers.candidate(22);
    peers.online = vec![0, 1];
    assert!(peers.run(0, a.clone()).is_err());
    peers.online = vec![1, 2, 3];
    peers.lose_commits = true;
    assert!(peers.run(0, a.clone()).is_err());
    assert!(peers.bodies.contains_key(&a.value.hash));
    for i in 0..4 {
        peers.replicas[i] = Replica::new(
            Signer::from_seed(&[i as u8; 32]),
            peers.directory.join(i.to_string()),
        )
        .unwrap();
    }
    peers.online = vec![0, 1, 2]; // a new, intersecting quorum with a restored key
    peers.lose_commits = false;
    peers.enter_retry();
    let (cert, selected) = peers.run(checkpoint::FIRST_LOGICAL_VIEW, b).unwrap();
    assert_eq!(selected.value, a.value);
    assert_eq!(cert.prepared.value, a.value);
    checkpoint::check_commit(&peers.ctx.instance, &cert, &peers.ctx.committee()).unwrap();
}

#[test]
fn fresh_retry_builds_after_signed_promises_and_never_builds_with_only_two() {
    let view = checkpoint::FIRST_LOGICAL_VIEW;
    let mut peers = Network::new();
    peers.enter_retry();
    let ctx = peers.ctx.clone();
    let leader = peers.leader_key(view);
    peers.online = vec![0, 1];
    let err = ready(certify_fresh(&ctx, view, &leader, async {
        panic!("fresh proposal built before a promise quorum");
    }, &mut peers)).unwrap_err();
    assert!(err.contains("quorum"));

    peers.online.push(2);
    let directory = peers.directory.clone();
    let candidate = peers.candidate(55);
    let build = async {
        for id in 0..3 {
            let signer = Signer::from_seed(&[id; 32]);
            assert_eq!(signer.promised_view(&directory.join(id.to_string()), &ctx.instance)?, Some(view));
        }
        Ok(candidate.clone())
    };
    let (cert, selected) = ready(certify_fresh(&ctx, view, &leader, build, &mut peers)).unwrap();
    assert_eq!(selected.value, candidate.value);
    checkpoint::check_commit(&ctx.instance, &cert, &ctx.committee()).unwrap();
}

#[test]
fn timed_retry_uses_only_the_required_locked_body_even_if_unavailable() {
    let view = checkpoint::FIRST_LOGICAL_VIEW;
    let mut peers = Network::new();
    let candidate = peers.candidate(62);
    peers.lose_commits = true;
    assert!(peers.run(0, candidate.clone()).is_err());
    peers.lose_commits = false;
    peers.enter_retry();
    let ctx = peers.ctx.clone();
    let leader = peers.leader_key(view);
    let bodies = std::mem::take(&mut peers.bodies);
    let build = || async { panic!("a locked value must never be replaced by a fresh proposal") };
    assert_eq!(ready(certify_fresh(&ctx, view, &leader, build(), &mut peers)).unwrap_err(),
               "missing stored body");
    peers.bodies = bodies;
    let (cert, recovered) = ready(certify_fresh(&ctx, view, &leader, build(), &mut peers)).unwrap();
    assert_eq!(recovered.body, candidate.body);
    assert_eq!(cert.prepared.value, candidate.value);
    checkpoint::check_commit(&ctx.instance, &cert, &ctx.committee()).unwrap();
}

#[test]
fn coordinator_rotates_and_each_replica_checks_the_block_before_releasing_a_vote() {
    let mut peers = Network::new();
    let mut ctx = peers.ctx.clone();
    let mut leaders = BTreeSet::new();
    for h in 32..36 {
        ctx.instance.height = h;
        leaders.insert(ctx.leader(0).unwrap());
    }
    assert_eq!(leaders.len(), 4);
    let mut candidate = peers.candidate(5);
    candidate.body.clear();
    assert!(peers.run(0, candidate.clone()).is_err());
    assert!(peers.bodies.is_empty());
    let rogue = Signer::from_seed(&[78; 32]);
    let rejected = ready(certify(
        &peers.ctx.clone(),
        0,
        &rogue,
        peers.candidate(5),
        &mut peers,
    ));
    assert!(rejected.is_err());
    let (cert, _) = peers.run(0, peers.candidate(6)).unwrap();
    assert_eq!(cert.commits.len(), 4, "all four distinct commit replies count, despite duplicate deliveries and a three-vote quorum");
}

#[test]
fn recovery_witness_detects_a_missing_ballot_or_wish_inside_an_intact_directory() {
    let mut peers = Network::new();
    let instance = peers.ctx.instance.clone();
    let empty = peers.replicas[0].journal_digest(&instance).unwrap();
    peers.run(0, peers.candidate(3)).unwrap();
    let prepared = peers.replicas[0].journal_digest(&instance).unwrap();
    assert_ne!(empty, prepared);
    peers.enter_retry();
    let expected = peers.replicas[0].journal_digest(&instance).unwrap();
    assert_ne!(prepared, expected);
    let directory = peers.directory.join("0");
    for extension in ["checkpoint", "wish"] {
        let journal = fs::read_dir(&directory)
            .unwrap()
            .filter_map(|p| p.ok().map(|e| e.path()))
            .find(|p| p.extension().is_some_and(|v| v == extension))
            .unwrap();
        let moved = directory.join("removed-for-recovery-test");
        fs::rename(&journal, &moved).unwrap();
        assert_ne!(
            peers.replicas[0].journal_digest(&instance).unwrap(),
            expected
        );
        fs::rename(&moved, &journal).unwrap();
        assert_eq!(
            peers.replicas[0].journal_digest(&instance).unwrap(),
            expected
        );
    }
}
