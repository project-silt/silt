use super::*;

fn profile() -> Genesis {
    Genesis {
        bootstrap_height: 100,
        snapshot_height: 120,
        pow_blocks: 130,
        difficulty: 4,
        min_signers: 1,
        seats: 1,
        min_self_bond: 1,
        min_signing_stake: 1,
        maturity: 1,
        anchored_launch: true,
        economy: true,
        mining_start_ms: 1_700_000_000_000,
        session_upgrade_at: 0,
        ..Default::default()
    }
}

struct Run(PathBuf);
impl Run {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "silt-timing-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        Self(path)
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn timed_job(chain: &Chain, now: u64) -> MiningJob {
    let mut job = chain.mining_job([1; 32], false).unwrap();
    job.header.digest_mut().logs.clear();
    job.difficulty = chain.prepare_work(&mut job.header, now).unwrap();
    job.proposal = chain.proposal(&job.header);
    job
}
fn mine_at(chain: &mut Chain, now: u64) {
    let job = timed_job(chain, now);
    let nonce = job.search(|| true).unwrap();
    chain.finish_mining(job, nonce).unwrap();
}

#[test]
fn timed_headers_retarget_both_directions_and_replay_identically() {
    let dir = Run::new("replay");
    let config = profile();
    let mut chain = Chain::open(config.clone(), &dir.0).unwrap();
    let mut now = config.mining_start_ms;
    for h in 1..=18 {
        now += 750;
        mine_at(&mut chain, now);
        assert_eq!(chain.stamp_at(h).unwrap().difficulty, 4);
    }
    for h in 19..=34 {
        now += 24_000;
        mine_at(&mut chain, now);
        assert_eq!(chain.stamp_at(h).unwrap().difficulty, 16);
    }
    now += 3_000;
    mine_at(&mut chain, now);
    assert_eq!(chain.stamp_at(35).unwrap().difficulty, 4);
    assert_eq!(chain.fork_weight(), 18 * 4 + 16 * 16 + 4);
    let summary = chain.summary(35).unwrap();
    drop(chain);
    let fresh = Chain::open(config, &dir.0).unwrap();
    assert_eq!(summary, fresh.summary(35).unwrap());
}

#[test]
fn seal_binds_time_rejects_false_targets_and_future_headers() {
    let dir = Run::new("header");
    let config = profile();
    let mut chain = Chain::open(config.clone(), &dir.0).unwrap();
    let stamp_ms = config.mining_start_ms + 3_000;
    mine_at(&mut chain, stamp_ms);
    let mut baseline = chain.blocks[0].clone();
    let bad_time = Stamp {
        ms: config.mining_start_ms,
        difficulty: 4,
    };
    for (stamp, message) in [
        (bad_time, "must increase"),
        (
            Stamp {
                ms: now_ms().unwrap() + 100_000,
                difficulty: 4,
            },
            "future",
        ),
        (
            Stamp {
                ms: stamp_ms,
                difficulty: 1,
            },
            "incorrect mining difficulty",
        ),
    ] {
        baseline.header.digest_mut().logs[0] = DigestItem::PreRuntime(ENGINE, stamp.encode());
        assert!(chain.verify(&baseline).err().unwrap().contains(message));
    }
    let mut swapped = chain.blocks[0].clone();
    swapped.header.digest_mut().logs.swap(0, 1);
    assert!(chain.verify(&swapped).is_err());
    let nonce = match &chain.blocks[0].header.digest().logs[1] {
        DigestItem::Seal(_, payload) => u64::decode_all(&mut &payload[..]).unwrap(),
        _ => unreachable!(),
    };
    // A modified timestamp produces a new mining challenge even when the
    // runtime execution and its state root are unchanged.
    let mut altered = chain.blocks[0].clone();
    let different = (stamp_ms + 1..stamp_ms + 1000).find(|ms| {
        altered.header.digest_mut().logs[0] = DigestItem::PreRuntime(
            ENGINE,
            Stamp {
                ms: *ms,
                difficulty: 4,
            }
            .encode(),
        );
        let mut unsigned = altered.header.clone();
        unsigned.digest_mut().logs.pop();
        check_work(
            &chain.genesis,
            &chain.genesis,
            1,
            unsigned.hash().as_fixed_bytes(),
            4,
            nonce,
        )
        .is_err()
    });
    assert!(different.is_some());
    assert!(chain.verify(&altered).is_err());
}

#[test]
fn shorter_heavier_branch_beats_longer_easier_branch_in_both_orders() {
    let one = Run::new("heavy");
    let two = Run::new("light");
    let config = profile();
    let mut a = Chain::open(config.clone(), &one.0).unwrap();
    let mut b = Chain::open(config.clone(), &two.0).unwrap();
    for h in 1..=20 {
        mine_at(&mut a, config.mining_start_ms + 750 * h);
    }
    for h in 1..=28 {
        mine_at(&mut b, config.mining_start_ms + 12_000 * h);
    }
    assert_eq!((a.height(), a.fork_weight()), (20, 104));
    assert_eq!((b.height(), b.fork_weight()), (28, 82));
    let genesis = hex::encode(a.genesis);
    assert!(a.adopt(0, &genesis, b.blocks.clone()).is_err());
    b.adopt(0, &genesis, a.blocks.clone()).unwrap();
    assert_eq!(a.summary(20).unwrap(), b.summary(20).unwrap());
    assert_eq!(b.height(), 20);
    assert_eq!(b.summary(20).unwrap()["existing"], 20u64 * 250_000_000);
    assert_eq!(target_work(u32::MAX), u64::from(u32::MAX));
    assert_eq!(adjusted(u32::MAX, 1), u32::MAX);
    assert_eq!(adjusted(1, u64::MAX), 1);
}
