use super::*;
use std::os::unix::fs::symlink;

const SIGNER: [u8; 32] = [1; 32];

fn canonical(height: u32) -> Result<H256> {
    Ok(H256::from_low_u64_be(u64::from(height) + 17))
}

fn open(dir: &Path, db: Option<&[u8]>, height: u32) -> Result<Retention> {
    Retention::open(dir, canonical(0)?, SIGNER, db, height, canonical)
}

#[test]
fn only_remove_exact_local_names_after_the_witness_is_durable() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut retention = open(dir, None, 100).unwrap();
    let file = |suffix: &str| dir.join(format!("{}{suffix}", retention.prefix));
    let old = file("32.checkpoint");
    let lock = file("32.checkpoint-lock");
    let wish = file(&format!("32.{}.wish", "a".repeat(64)));
    let current = file("101.checkpoint");
    let late = file("code.checkpoint");
    let other = dir.join("another-32.checkpoint");
    let fake = file("32.bak");
    let link = file("31.checkpoint");
    for path in [&old, &lock, &wish, &current, &late, &other, &fake] {
        fs::write(path, b"ballot").unwrap();
    }
    symlink(&other, &link).unwrap();
    let mut saved = Vec::new();
    assert!(retention
        .before_vote(101, 100, canonical, |_| Err("simulated DB failure".into()))
        .is_err());
    assert!(old.exists() && lock.exists() && wish.exists());
    // A concurrent signer cannot delete lock inodes under a live ballot writer.
    assert!(open(dir, None, 100).is_err());
    drop(retention);
    // Interrupted after disk fsync but before the DB witness. Retry with the same
    // finalized history, and prove the files still exist inside the DB write.
    let mut retry = open(dir, None, 100).unwrap();
    retry
        .before_vote(101, 100, canonical, |value| {
            assert!(old.exists() && lock.exists() && wish.exists());
            saved = value.to_vec();
            Ok(())
        })
        .unwrap();
    assert!(!old.exists() && !lock.exists() && !wish.exists());
    assert!([current, late, other, fake, link]
        .iter()
        .all(|p| p.exists()));
    assert!(retry
        .before_vote(100, 100, canonical, |_| panic!())
        .is_err());
    retry
        .before_vote(101, 100, canonical, |_| {
            panic!("same batch was written twice")
        })
        .unwrap();
    drop(retry);
    let pruned = Floor::decode_all(&mut saved.as_slice()).unwrap();
    assert_eq!(pruned.height, 68);
    assert!(open(dir, Some(&saved), 67).is_err());
    assert!(Retention::open(
        dir,
        canonical(0).unwrap(),
        SIGNER,
        Some(&saved),
        100,
        |_| Ok(H256::zero())
    )
    .is_err());
    let marker = dir.join(format!(
        "{:x}-{:x}-closed-v1",
        canonical(0).unwrap(),
        H256(SIGNER)
    ));
    fs::write(&marker, b"truncated").unwrap();
    assert!(open(dir, Some(&saved), 100).is_err());
    let previous = Floor {
        height: 0,
        hash: canonical(0).unwrap(),
        ..pruned
    };
    fs::write(&marker, previous.encode()).unwrap();
    assert!(open(dir, Some(&saved), 100).is_err());
    fs::remove_file(marker).unwrap();
    assert!(open(dir, Some(&saved), 100).is_err());
}

#[test]
fn batching_bounds_resolved_journal_growth_and_restarts_keep_active_slots() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut retention = open(dir, None, 0).unwrap();
    let mut db = Vec::new();
    let mut highest_count = 0;
    for height in 1..=180 {
        retention
            .before_vote(u64::from(height), height - 1, canonical, |b| {
                db = b.to_vec();
                Ok(())
            })
            .unwrap();
        let chosen = dir.join(format!("{}{height}.checkpoint", retention.prefix));
        fs::write(&chosen, [1u8; 16_103]).unwrap();
        let count = fs::read_dir(dir)
            .unwrap()
            .filter_map(std::result::Result::ok)
            .filter(|e| e.path().extension().is_some_and(|s| s == "checkpoint"))
            .count();
        highest_count = highest_count.max(count);
        assert!(count <= (BATCH + KEEP) as usize && chosen.exists());
        if height == 101 {
            drop(retention);
            retention = open(dir, Some(&db), height).unwrap();
            assert!(chosen.exists());
        }
    }
    assert_eq!(highest_count, 64);
}
