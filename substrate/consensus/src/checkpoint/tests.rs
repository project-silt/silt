use super::*;
use crate::Signer;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    directory: PathBuf,
    keys: Vec<Signer>,
    roster: Vec<(Account, u64)>,
    i: Instance,
    a: Proposal,
    b: Proposal,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "silt-checkpoint-tests-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        let keys: Vec<_> = (1..=4).map(|i| Signer::from_seed(&[i; 32])).collect();
        let roster = keys.iter().map(|s| (s.account(), 100)).collect();
        let i = Instance {
            genesis: [1; 32],
            anchor: [2; 32],
            height: 33,
        };
        let a = Proposal {
            genesis: i.genesis,
            parent: [3; 32],
            height: 33,
            hash: [4; 32],
        };
        let b = Proposal {
            parent: [5; 32],
            hash: [6; 32],
            ..a.clone()
        };
        Self {
            directory,
            keys,
            roster,
            i,
            a,
            b,
        }
    }
    fn c(&self) -> Committee<'_> {
        Committee {
            equal_votes: false,
            members: &self.roster,
            min_signers: 3,
            min_stake: 300,
        }
    }
    fn promise(&self, idx: usize, view: u64) -> Promise {
        self.keys[idx]
            .promise(&self.directory, &self.i, view)
            .unwrap()
    }
    fn advance(&self, indices: &[usize], view: u64) -> NewView {
        NewView {
            promises: indices.iter().map(|idx| self.promise(*idx, view)).collect(),
        }
    }
    fn prepared(&self, indices: &[usize], view: u64, value: &Proposal, nv: &NewView) -> Prepared {
        let votes = indices
            .iter()
            .map(|idx| {
                self.keys[*idx]
                    .prepare(&self.directory, &self.i, view, value, nv, &self.c())
                    .unwrap()
            })
            .collect();
        Prepared {
            view,
            value: value.clone(),
            votes,
        }
    }
    fn commit(&self, idx: usize, p: &Prepared) -> Result<Vote, String> {
        self.keys[idx].commit_checkpoint(&self.directory, &self.i, p, &self.c())
    }
    fn certificate(&self, p: &Prepared, indices: &[usize]) -> Certificate {
        Certificate {
            prepared: p.clone(),
            commits: indices
                .iter()
                .map(|idx| self.commit(*idx, p).unwrap())
                .collect(),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}
fn initial() -> NewView {
    NewView {
        promises: Vec::new(),
    }
}

#[test]
fn split_first_round_retries_and_authenticates_exactly_one_value() {
    let f = Fixture::new();
    let left = f.prepared(&[0, 1], 0, &f.a, &initial());
    let right = f.prepared(&[2, 3], 0, &f.b, &initial());
    assert!(check_prepared(&f.i, &left, &f.c()).is_err());
    assert!(f.commit(2, &right).is_err());
    assert!(f.keys[0]
        .prepare(&f.directory, &f.i, 0, &f.b, &initial(), &f.c())
        .is_err());
    let nv = f.advance(&[0, 2, 3], 1);
    assert_eq!(
        f.keys[2].prepared_value(&f.directory, &f.i).unwrap(),
        Some((0, f.b.clone()))
    );
    assert_eq!(required_value(&f.i, 1, &nv, &f.c()), Ok(None));
    let p = f.prepared(&[0, 2, 3], 1, &f.a, &nv);
    let cert = f.certificate(&p, &[0, 2, 3]);
    assert_eq!(check_commit(&f.i, &cert, &f.c()).unwrap().len(), 3);
    let mut altered = cert.clone();
    altered.prepared.value = f.b.clone();
    assert!(check_commit(&f.i, &altered, &f.c()).is_err());
    assert!(f.keys[0]
        .prepare(&f.directory, &f.i, 0, &f.a, &initial(), &f.c())
        .is_err());
    let mut sigs = cert.clone();
    sigs.commits[1] = sigs.commits[0].clone();
    assert!(check_commit(&f.i, &sigs, &f.c()).is_err());
    assert!(check_promise(&f.i, 2, &nv.promises[0], &f.c()).is_err());
    assert!(check_prepare_vote(&f.i, 1, &f.a, &cert.commits[0], &f.c()).is_err());
}

#[test]
fn a_committed_value_survives_quorum_change_and_durable_restart() {
    let f = Fixture::new();
    let p = f.prepared(&[0, 1, 2], 0, &f.a, &initial());
    let cert = f.certificate(&p, &[0, 1, 2]);
    check_commit(&f.i, &cert, &f.c()).unwrap();
    let nv = f.advance(&[1, 2, 3], 1);
    assert_eq!(required_value(&f.i, 1, &nv, &f.c()), Ok(Some(f.a.clone())));
    let restarted = Signer::from_seed(&[2; 32]);
    assert_eq!(
        restarted.promise(&f.directory, &f.i, 1).unwrap(),
        nv.promises[0]
    );
    assert_eq!(
        restarted.promised_view(&f.directory, &f.i).unwrap(),
        Some(1)
    );
    assert!(restarted
        .prepare(&f.directory, &f.i, 1, &f.b, &nv, &f.c())
        .is_err());
    assert!(restarted
        .commit_checkpoint(&f.directory, &f.i, &p, &f.c())
        .is_err());
    let recovered = f.prepared(&[1, 2, 3], 1, &f.a, &nv);
    let later = f.certificate(&recovered, &[1, 2, 3]);
    check_commit(&f.i, &later, &f.c()).unwrap();
    assert_eq!(
        restarted.promise(&f.directory, &f.i, 1).unwrap(),
        nv.promises[0]
    );
    let mut forged = nv.clone();
    forged.promises[0].locked = None;
    assert!(required_value(&f.i, 1, &forged, &f.c()).is_err());
    let foreign = Instance {
        anchor: [0; 32],
        ..f.i.clone()
    };
    assert!(check_commit(&foreign, &later, &f.c()).is_err());
    assert!(restarted.promise(&f.directory, &foreign, 2).is_err());
}

#[test]
fn higher_view_can_supersede_an_isolated_uncommitted_lock() {
    let f = Fixture::new();
    let p = f.prepared(&[0, 1, 2], 0, &f.a, &initial());
    f.commit(0, &p).unwrap();
    let nv = f.advance(&[1, 2, 3], 1);
    assert_eq!(required_value(&f.i, 1, &nv, &f.c()), Ok(None));
    for idx in [1, 2, 3] {
        assert!(f.commit(idx, &p).is_err());
    }
    let next = f.prepared(&[0, 1, 2], 1, &f.b, &nv);
    let cert = f.certificate(&next, &[0, 1, 2]);
    check_commit(&f.i, &cert, &f.c()).unwrap();
    let nv2 = f.advance(&[0, 2, 3], 2);
    assert_eq!(required_value(&f.i, 2, &nv2, &f.c()), Ok(Some(f.b.clone())));
}

#[test]
fn leader_and_quorum_are_tied_to_ledger_instance_view_and_backing() {
    let f = Fixture::new();
    let mut sorted = f.roster.clone();
    sorted.sort();
    let key = f.keys.iter().find(|k| k.account() == sorted[1].0).unwrap();
    let endorsement = key.endorse_view(&f.i, 1, &f.a);
    assert_eq!(check_leader(&f.i, 1, &f.a, &endorsement, &f.c()), Ok(()));
    for (v, p) in [(2, &f.a), (1, &f.b)] {
        assert!(check_leader(&f.i, v, p, &endorsement, &f.c()).is_err());
    }
    let mut roster = f.roster.clone();
    roster[3].1 = 150;
    let c = Committee {
        equal_votes: false,
        members: &roster,
        min_signers: 3,
        min_stake: 1,
    };
    let p = f.prepared(&[0, 1, 2], 0, &f.a, &initial());
    assert!(check_prepared(&f.i, &p, &c).is_err()); // exactly 2/3
}

#[test]
fn concurrent_writers_with_one_key_return_only_one_initial_prepare() {
    let f = Fixture::new();
    let barrier = std::sync::Barrier::new(2);
    let run = |value: &Proposal| {
        let signer = Signer::from_seed(&[1; 32]);
        barrier.wait();
        signer.prepare(&f.directory, &f.i, 0, value, &initial(), &f.c())
    };
    let results = std::thread::scope(|scope| {
        let left = scope.spawn(|| run(&f.a));
        let right = scope.spawn(|| run(&f.b));
        [left.join().unwrap(), right.join().unwrap()]
    });
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    let last = f.keys[0]
        .prepared_value(&f.directory, &f.i)
        .unwrap()
        .unwrap();
    let expected = if results[0].is_ok() { &f.a } else { &f.b };
    assert_eq!(last, (0, expected.clone()));
}

fn tentative_prepared(f: &Fixture, instance: &Instance, value: &Proposal) -> Prepared {
    let votes = f.keys[..3]
        .iter()
        .map(|key| {
            key.bootstrap_prepare(&f.directory, instance, 0, value, &initial(), &f.c())
                .unwrap()
        })
        .collect();
    Prepared {
        view: 0,
        value: value.clone(),
        votes,
    }
}

#[test]
fn first_election_prepares_survive_branch_changes_and_restart() {
    let f = Fixture::new();
    let other = Instance {
        anchor: [9; 32],
        ..f.i.clone()
    };
    let incumbent = &f.keys[0];
    let original = incumbent
        .bootstrap_prepare(&f.directory, &f.i, 0, &f.a, &initial(), &f.c())
        .unwrap();
    let alternative = incumbent
        .bootstrap_prepare(&f.directory, &other, 0, &f.b, &initial(), &f.c())
        .unwrap();
    check_prepare_vote(&f.i, 0, &f.a, &original, &f.c()).unwrap();
    check_prepare_vote(&other, 0, &f.b, &alternative, &f.c()).unwrap();

    let reopened = Signer::from_seed(&[1; 32]);
    assert_eq!(
        reopened
            .bootstrap_prepared_value(&f.directory, &f.i)
            .unwrap(),
        Some((0, f.a.clone()))
    );
    assert_eq!(
        reopened
            .bootstrap_prepared_value(&f.directory, &other)
            .unwrap(),
        Some((0, f.b.clone()))
    );
    assert!(reopened
        .bootstrap_prepare(&f.directory, &f.i, 0, &f.b, &initial(), &f.c())
        .is_err());
    reopened.bootstrap_promise(&f.directory, &other, 1).unwrap();
    assert!(reopened
        .bootstrap_prepare(&f.directory, &other, 0, &f.b, &initial(), &f.c())
        .is_err());
    assert_eq!(
        reopened
            .bootstrap_promised_view(&f.directory, &f.i)
            .unwrap(),
        Some(0)
    );
}

#[test]
fn rejected_commit_does_not_freeze_election_and_valid_commit_pins_it_across_views() {
    let f = Fixture::new();
    let other = Instance {
        anchor: [9; 32],
        ..f.i.clone()
    };
    let old = tentative_prepared(&f, &f.i, &f.a);
    let winning = tentative_prepared(&f, &other, &f.b);
    let key = &f.keys[0];
    key.bootstrap_promise(&f.directory, &f.i, 1).unwrap();
    assert!(key
        .bootstrap_commit_checkpoint(&f.directory, &f.i, &old, &f.c())
        .is_err());
    let mut insufficient = old.clone();
    insufficient.votes.pop();
    assert!(key
        .bootstrap_commit_checkpoint(&f.directory, &f.i, &insufficient, &f.c())
        .is_err());
    let vote = key
        .bootstrap_commit_checkpoint(&f.directory, &other, &winning, &f.c())
        .unwrap();
    check_commit_vote(&other, 0, &f.b, &vote, &f.c()).unwrap();

    let reopened = Signer::from_seed(&[1; 32]);
    let next = reopened.bootstrap_promise(&f.directory, &other, 2).unwrap();
    assert_eq!(next.locked, Some(winning));
    assert!(reopened.bootstrap_promise(&f.directory, &f.i, 2).is_err());
    assert!(reopened
        .bootstrap_commit_checkpoint(&f.directory, &f.i, &old, &f.c())
        .is_err());
    assert!(reopened
        .commit_checkpoint(&f.directory, &f.i, &old, &f.c())
        .is_err());
    assert_eq!(
        reopened
            .bootstrap_prepared_value(&f.directory, &f.i)
            .unwrap(),
        Some((0, f.a.clone()))
    );
}

#[test]
fn independent_processes_can_commit_to_only_one_first_election() {
    use codec::DecodeAll;
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    const INPUT: &str = "SILT_TEST_BOOTSTRAP_COMMIT_INPUT";
    type Input = (Instance, Prepared, Vec<(Account, u64)>);
    if let Some(file) = std::env::var_os(INPUT) {
        let path = PathBuf::from(file);
        let bytes = fs::read(&path).unwrap();
        let (instance, prepared, members) = Input::decode_all(&mut &bytes[..]).unwrap();
        let committee = Committee {
            equal_votes: false,
            members: &members,
            min_signers: 3,
            min_stake: 300,
        };
        let signer = Signer::from_seed(&[1; 32]);
        std::io::stdin().read_exact(&mut [0u8]).unwrap();
        let vote = signer.bootstrap_commit_checkpoint(
            path.parent().unwrap(),
            &instance,
            &prepared,
            &committee,
        );
        fs::write(path.with_extension("vote"), vote.encode()).unwrap();
        return;
    }

    let f = Fixture::new();
    let other = Instance {
        anchor: [9; 32],
        ..f.i.clone()
    };
    let candidates = [(&f.i, &f.a), (&other, &f.b)];
    let mut children = Vec::new();
    for (n, (instance, value)) in candidates.iter().enumerate() {
        let path = f.directory.join(format!("attempt-{n}.scale"));
        let ready = tentative_prepared(&f, instance, value);
        fs::write(&path, (instance, ready, &f.roster).encode()).unwrap();
        children.push(Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "checkpoint::tests::independent_processes_can_commit_to_only_one_first_election"])
            .env(INPUT, &path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn().unwrap());
    }
    for child in &mut children {
        child.stdin.take().unwrap().write_all(&[1]).unwrap();
    }
    let mut successes = 0;
    for (n, child) in children.iter_mut().enumerate() {
        assert!(child.wait().unwrap().success());
        let bytes = fs::read(f.directory.join(format!("attempt-{n}.vote"))).unwrap();
        match Result::<Vote, String>::decode_all(&mut &bytes[..]).unwrap() {
            Ok(vote) => {
                let (instance, value) = candidates[n];
                check_commit_vote(instance, 0, value, &vote, &f.c()).unwrap();
                successes += 1;
            }
            Err(reason) => assert_eq!(
                reason,
                "different snapshot already pinned for checkpoint slot"
            ),
        }
    }
    assert_eq!(successes, 1);
}

fn ratification(f: &Fixture) -> Ratification {
    Ratification {
        source: Instance {
            anchor: [8; 32],
            ..f.i.clone()
        },
        target_anchor: f.i.anchor,
        target: f.a.clone(),
    }
}

// Model a target quorum certificate received over the network.
// Construct phase signatures directly for tests that exercise inconsistent or
// old statements, without mutating the source signer's durable state.
fn target_certificate(f: &Fixture, view: u64, value: &Proposal) -> Certificate {
    let message = vote_bytes(&f.i, view, value);
    let votes = |domain: &[u8]| {
        f.keys[..3]
            .iter()
            .map(|s| s.sign(domain, &message))
            .collect()
    };
    Certificate {
        prepared: Prepared {
            view,
            value: value.clone(),
            votes: votes(PREPARE),
        },
        commits: votes(COMMIT),
    }
}

#[test]
fn ratification_binds_source_target_and_verifies_both_quorums() {
    let f = Fixture::new();
    let s = ratification(&f);
    let target = target_certificate(&f, 0, &f.a);
    let mut bad_target = target.clone();
    bad_target.commits.pop();
    assert!(f.keys[0]
        .ratify_bootstrap(&f.directory, &s, &f.c(), &bad_target, &f.c())
        .is_err());
    let outsider = Signer::from_seed(&[31; 32]);
    assert!(outsider
        .ratify_bootstrap(&f.directory, &s, &f.c(), &target, &f.c())
        .is_err());

    let votes = f.keys[..3]
        .iter()
        .map(|k| {
            k.ratify_bootstrap(&f.directory, &s, &f.c(), &target, &f.c())
                .unwrap()
        })
        .collect();
    let cert = RatificationCertificate {
        statement: s.clone(),
        votes,
    };
    check_ratification(&s, &cert, &f.c()).unwrap();
    assert_eq!(
        check_ratification_vote(&s, &cert.votes[0], &f.c()).unwrap(),
        f.keys[0].account()
    );
    let mut altered = s.clone();
    altered.source.anchor[0] ^= 1;
    assert!(check_ratification(&altered, &cert, &f.c()).is_err());
    assert!(check_ratification_vote(&altered, &cert.votes[0], &f.c()).is_err());
    altered = s.clone();
    altered.target_anchor[0] ^= 1;
    assert!(check_ratification_vote(&altered, &cert.votes[0], &f.c()).is_err());
    altered = s.clone();
    altered.target.hash[0] ^= 1;
    assert!(check_ratification_vote(&altered, &cert.votes[0], &f.c()).is_err());
    assert!(check_ratification_vote(&s, &target.commits[0], &f.c()).is_err());
    let mut short = cert.clone();
    short.votes.pop();
    assert!(check_ratification(&s, &short, &f.c()).is_err());
    let mut repeated = cert;
    repeated.votes[2] = repeated.votes[0].clone();
    assert!(check_ratification(&s, &repeated, &f.c()).is_err());
}

#[test]
fn ratification_and_normal_votes_keep_one_target_across_restart() {
    let f = Fixture::new();
    let s = ratification(&f);
    let original = target_certificate(&f, 0, &f.a);
    let later = target_certificate(&f, 1, &f.b);
    let source_prepare = tentative_prepared(&f, &s.source, &f.b);
    let first = &f.keys[0];
    first
        .ratify_bootstrap(&f.directory, &s, &f.c(), &original, &f.c())
        .unwrap();
    let reopened = Signer::from_seed(&[1; 32]);
    let mut another_source = s.clone();
    another_source.source.anchor = [44; 32];
    reopened
        .ratify_bootstrap(&f.directory, &another_source, &f.c(), &original, &f.c())
        .unwrap();
    reopened
        .ratifiable_bootstrap_commit(&f.directory, &f.i, &original.prepared, &f.c())
        .unwrap();
    assert!(reopened
        .ratifiable_bootstrap_commit(&f.directory, &f.i, &later.prepared, &f.c())
        .is_err());
    assert!(reopened
        .commit_checkpoint(&f.directory, &f.i, &later.prepared, &f.c())
        .is_err());
    let different_target = Ratification {
        target: f.b.clone(),
        ..s.clone()
    };
    assert!(reopened
        .ratify_bootstrap(&f.directory, &different_target, &f.c(), &later, &f.c())
        .is_err());

    // A previous normal commit on the source election also excludes ratification.
    let fourth = &f.keys[3];
    fourth
        .ratifiable_bootstrap_commit(&f.directory, &s.source, &source_prepare, &f.c())
        .unwrap();
    assert!(fourth
        .ratify_bootstrap(&f.directory, &s, &f.c(), &original, &f.c())
        .is_err());
}

#[test]
fn normal_view_changes_survive_while_past_conflicting_commits_disable_ratification() {
    let f = Fixture::new();
    let s = ratification(&f);
    let original = target_certificate(&f, 0, &f.a);
    let later = target_certificate(&f, 1, &f.b);
    let last = target_certificate(&f, 2, &f.a);
    for c in [&original, &later, &last] {
        f.keys[0]
            .ratifiable_bootstrap_commit(&f.directory, &f.i, &c.prepared, &f.c())
            .unwrap();
    }
    assert!(Signer::from_seed(&[1; 32])
        .ratify_bootstrap(&f.directory, &s, &f.c(), &last, &f.c())
        .is_err());
}

#[test]
fn recovery_seed_counts_only_distinct_source_weight_and_requires_over_one_third() {
    let f = Fixture::new();
    let keys: Vec<_> = f.keys.iter().map(Signer::account).collect();
    let outsider = [222; 32];
    let members = [(keys[0], 2), (keys[1], 1), (keys[2], 3)];
    let source = Committee {
        equal_votes: false,
        members: &members,
        min_signers: 2,
        min_stake: 1,
    };
    assert!(check_ratification_overlap(&[keys[0], outsider], &source).is_err());
    assert!(check_ratification_overlap(&[keys[0], keys[0]], &source).is_err());
    check_ratification_overlap(&[keys[0], keys[1], outsider], &source).unwrap();
}

#[test]
fn ratification_and_conflicting_normal_commit_race_through_one_durable_slot() {
    let f = Fixture::new();
    let s = ratification(&f);
    let target = target_certificate(&f, 0, &f.a);
    let prepared = tentative_prepared(&f, &s.source, &f.b);
    let barrier = std::sync::Barrier::new(2);
    let (ratified, committed) = std::thread::scope(|scope| {
        let one = scope.spawn(|| {
            let key = Signer::from_seed(&[1; 32]);
            barrier.wait();
            key.ratify_bootstrap(&f.directory, &s, &f.c(), &target, &f.c())
        });
        let two = scope.spawn(|| {
            let key = Signer::from_seed(&[1; 32]);
            barrier.wait();
            key.ratifiable_bootstrap_commit(&f.directory, &s.source, &prepared, &f.c())
        });
        (one.join().unwrap(), two.join().unwrap())
    });
    assert_ne!(ratified.is_ok(), committed.is_ok());
    if let Ok(vote) = ratified {
        check_ratification_vote(&s, &vote, &f.c()).unwrap();
    }
    if let Ok(vote) = committed {
        check_commit_vote(&s.source, 0, &f.b, &vote, &f.c()).unwrap();
    }
}

#[test]
fn full_committee_retry_shares_certificates_and_authenticates_every_promise() {
    let f = Fixture::new();
    let keys: Vec<_> = (1..=64).map(|id| Signer::from_seed(&[id; 32])).collect();
    let roster: Vec<_> = keys.iter().map(|k| (k.account(), 1)).collect();
    let committee = Committee {
        equal_votes: false,
        members: &roster,
        min_signers: 1,
        min_stake: 1,
    };
    let prepare = vote_bytes(&f.i, 1, &f.a);
    let mut lock = Prepared {
        view: 1,
        value: f.a.clone(),
        votes: keys[..43]
            .iter()
            .map(|s| s.sign(PREPARE, &prepare))
            .collect(),
    };
    let promise = promise_bytes(&f.i, 2, Some(&lock));
    let legacy = NewView {
        promises: keys[..43]
            .iter()
            .map(|signer| {
                // Each quorum can list the same authentic prepare votes in a different order.
                lock.votes.rotate_left(1);
                Promise {
                    locked: Some(lock.clone()),
                    vote: signer.sign(PROMISE, &promise),
                }
            })
            .collect(),
    };
    assert!(legacy.encoded_size() > 4 * 1024 * 1024);
    let mut compact = CompactNewView::from_promises(legacy).unwrap();
    assert_eq!(compact.locks.len(), 1);
    assert!(compact.encoded_size() < 512 * 1024);
    assert_eq!(
        required_value(&f.i, 2, &compact, &committee).unwrap(),
        Some(f.a.clone())
    );
    assert!(keys[0]
        .prepare(&f.directory, &f.i, 2, &f.b, &compact, &committee)
        .is_err());
    compact.promises[0].0 = Some(7);
    assert!(required_value(&f.i, 2, &compact, &committee).is_err());
    compact.promises[0].0 = None;
    assert!(required_value(&f.i, 2, &compact, &committee).is_err());
    compact.promises[0].0 = Some(0);
    compact.locks[0].votes.pop();
    assert!(required_value(&f.i, 2, &compact, &committee).is_err());
}

#[cfg(unix)]
#[test]
fn checkpoint_restart_publishes_wishes_and_promises_from_fresh_staging_files() {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;

    let f = Fixture::new();
    let key = &f.keys[0];
    let directory = &f.directory;
    key.checkpoint_wish(directory, &f.i, FIRST_LOGICAL_VIEW)
        .unwrap();
    f.promise(0, 1);

    for (extension, staging_ext) in [
        ("wish", "wish-pending"),
        ("checkpoint", "checkpoint-pending"),
    ] {
        let record = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|ext| ext == extension))
            .unwrap();
        let staging = record.with_extension(staging_ext);
        fs::write(&staging, b"unfinished write").unwrap();
        let mut interrupted = fs::File::open(&staging).unwrap();
        if extension == "wish" {
            key.checkpoint_wish(directory, &f.i, FIRST_LOGICAL_VIEW + 1)
                .unwrap();
        } else {
            f.promise(0, 2);
        }
        let mut prior = Vec::new();
        interrupted.read_to_end(&mut prior).unwrap();
        assert_eq!(prior, b"unfinished write");
        assert!(!staging.exists());
        assert_eq!(
            fs::metadata(&record).unwrap().permissions().mode() & 0o077,
            0
        );
    }
    assert_eq!(
        key.wished_view(directory, &f.i).unwrap(),
        FIRST_LOGICAL_VIEW + 1
    );
    assert_eq!(key.promised_view(directory, &f.i).unwrap(), Some(2));
}

#[test]
fn ordinary_vote_recovers_from_interrupted_staging_without_overwriting_history() {
    let f = Fixture::new();
    let key = &f.keys[0];
    let account: String = key.account().iter().map(|b| format!("{b:02x}")).collect();
    let staging = f.directory.join(format!("{account}.vote-pending"));
    fs::write(&staging, [1, 2, 3]).unwrap();
    let first = key.sign_vote(&f.directory, &f.a).unwrap();
    assert!(!staging.exists());
    let published = fs::read_dir(&f.directory)
        .unwrap()
        .filter_map(|i| i.ok())
        .map(|i| i.path())
        .find(|p| p.extension().is_some_and(|e| e == "vote"))
        .unwrap();
    let original = fs::read(&published).unwrap();
    // Interruption after the atomic link, before temporary-name cleanup.
    fs::hard_link(&published, &staging).unwrap();
    let next = Proposal {
        height: f.a.height + 1,
        ..f.a.clone()
    };
    key.sign_vote(&f.directory, &next).unwrap();
    assert_eq!(fs::read(&published).unwrap(), original);
    assert_eq!(key.sign_vote(&f.directory, &f.a).unwrap(), first);
    assert!(key.sign_vote(&f.directory, &f.b).is_err());
    fs::write(&published, [0]).unwrap();
    assert!(key.sign_vote(&f.directory, &f.a).is_err());

    let gate = std::sync::Barrier::new(2);
    let sign = |mut candidate: Proposal| {
        candidate.height += 2;
        gate.wait();
        Signer::from_seed(&[1; 32])
            .sign_vote(&f.directory, &candidate)
            .is_ok()
    };
    std::thread::scope(|scope| {
        let a = scope.spawn(|| sign(f.a.clone()));
        let b = scope.spawn(|| sign(f.b.clone()));
        assert_ne!(a.join().unwrap(), b.join().unwrap());
    });
}

#[test]
fn equal_finality_separates_seat_count_from_economic_backing() {
    let members = [([1; 32], 1_650), ([2; 32], 150), ([3; 32], 150), ([4; 32], 150)];
    let elected = Committee { members: &members, min_signers: 3, min_stake: 450, equal_votes: true };
    for skipped in 0..4 {
        let rest: Vec<_> = members.iter().enumerate()
            .filter(|(i, _)| *i != skipped).map(|(_, m)| m.0).collect();
        assert!(elected.quorum(&rest).is_ok());
    }
    let small = &[[2; 32], [3; 32], [4; 32]];
    assert!(Committee { equal_votes: false, ..elected }.quorum(small).is_err());
    assert!(Committee { min_stake: 451, ..elected }.quorum(small).is_err());
    assert!(elected.quorum(&[[1; 32], [2; 32], [2; 32]]).is_err());
    assert!(Committee { min_signers: 1, ..elected }.quorum(&[[1; 32], [2; 32]]).is_err());
    let three = Committee { members: &members[..3], min_signers: 1, min_stake: 1, ..elected };
    assert!(three.quorum(&[[1; 32], [2; 32]]).is_err()); // exactly two thirds
    assert!(check_ratification_overlap(&[[1; 32]], &elected).is_err());
    assert!(check_ratification_overlap(&[[3; 32], [4; 32]], &elected).is_ok());
}
