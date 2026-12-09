//! The vote journal: record a vote durably *before* signing it, so a crash and restart can
//! never sign a conflicting vote (after Silt's `checkpoint/journal.rs`).
//!
//! One append-only file per committee set: `<dir>/votes-<set_id>.log`, a sequence of SCALE
//! records `(seat, round, phase, target_hash, target_number)`, fsynced after every append.
//!
//! Next to it, `<dir>/completed-<set_id>.bin` holds the last completed round and its votes
//! (replaced atomically each round), as GRANDPA keeps its voter set state: a restarted node
//! starts after that round and can still serve it to peers that need to catch up.

use codec::{Decode, Encode};
use parking_lot::Mutex;
use sp_core::H256;
use sp_silt_consensus::{SeatId, SetId};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::PathBuf,
};

/// Result of asking the journal before signing.
#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    /// New vote recorded; sign it.
    New,
    /// The same vote was recorded before; signing again gives identical bytes.
    Same,
    /// A different target was recorded for this (set, round, phase, seat): never sign.
    Conflict,
}

#[derive(Encode, Decode)]
struct Record {
    seat: SeatId,
    round: u64,
    phase: u8,
    hash: H256,
    number: u32,
}

type Key = (SeatId, u64, u8);

struct Inner {
    set_id: Option<SetId>,
    map: HashMap<Key, (H256, u32)>,
    file: Option<fs::File>,
}

/// Vote journal. `dir = None` keeps it in memory (tests and simulations).
pub struct VoteJournal {
    dir: Option<PathBuf>,
    inner: Mutex<Inner>,
}

impl VoteJournal {
    pub fn new(dir: Option<PathBuf>) -> Self {
        if let Some(d) = &dir {
            let _ = fs::create_dir_all(d);
        }
        Self { dir, inner: Mutex::new(Inner { set_id: None, map: HashMap::new(), file: None }) }
    }

    fn path(&self, set_id: SetId) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(format!("votes-{set_id}.log")))
    }

    fn load(&self, inner: &mut Inner, set_id: SetId) -> std::io::Result<()> {
        inner.map.clear();
        inner.file = None;
        inner.set_id = Some(set_id);
        let Some(path) = self.path(set_id) else { return Ok(()) };
        if path.exists() {
            let mut buf = Vec::new();
            fs::File::open(&path)?.read_to_end(&mut buf)?;
            let mut input = &buf[..];
            // A torn last record (crash mid-write) decodes as an error and is ignored: it
            // was never signed, because signing happens only after the fsync.
            let mut good = 0usize;
            while let Ok(r) = Record::decode(&mut input) {
                inner.map.insert((r.seat, r.round, r.phase), (r.hash, r.number));
                good = buf.len() - input.len();
            }
            if good < buf.len() {
                // Drop the torn tail so later appends stay aligned.
                fs::OpenOptions::new().write(true).open(&path)?.set_len(good as u64)?;
            }
        }
        inner.file = Some(fs::OpenOptions::new().create(true).append(true).open(&path)?);
        // Keep the journals of the last few sets only.
        if let Some(dir) = &self.dir {
            if let Ok(entries) = fs::read_dir(dir) {
                for e in entries.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    let n = name
                        .strip_prefix("votes-")
                        .and_then(|s| s.strip_suffix(".log"))
                        .or_else(|| name.strip_prefix("completed-").and_then(|s| s.strip_suffix(".bin")));
                    if let Some(n) = n {
                        if n.parse::<u64>().is_ok_and(|n| n.saturating_add(8) < set_id) {
                            let _ = fs::remove_file(e.path());
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Record `(seat, round, phase) -> target` before signing.
    pub fn record(&self, set_id: SetId, seat: SeatId, round: u64, phase: u8, target: (H256, u32)) -> Recorded {
        let mut inner = self.inner.lock();
        if inner.set_id != Some(set_id) && self.load(&mut inner, set_id).is_err() {
            return Recorded::Conflict;
        }
        let key = (seat, round, phase);
        if let Some(prev) = inner.map.get(&key) {
            return if *prev == target { Recorded::Same } else { Recorded::Conflict };
        }
        if let Some(f) = inner.file.as_mut() {
            let rec = Record { seat, round, phase, hash: target.0, number: target.1 }.encode();
            if f.write_all(&rec).and_then(|_| f.sync_data()).is_err() {
                return Recorded::Conflict; // cannot make it durable: do not sign
            }
        }
        inner.map.insert(key, target);
        Recorded::New
    }

    /// Was this exact vote recorded (by this node)? Used by the doppelganger check.
    pub fn contains(&self, set_id: SetId, seat: SeatId, round: u64, phase: u8, target: (H256, u32)) -> bool {
        let mut inner = self.inner.lock();
        if inner.set_id != Some(set_id) && self.load(&mut inner, set_id).is_err() {
            return false;
        }
        inner.map.get(&(seat, round, phase)) == Some(&target)
    }

    /// Store the last completed round of `set_id` (SCALE bytes), replacing the old one.
    pub fn save_completed(&self, set_id: SetId, bytes: &[u8]) {
        let Some(dir) = &self.dir else { return };
        let tmp = dir.join(format!("completed-{set_id}.tmp"));
        let ok = fs::File::create(&tmp)
            .and_then(|mut f| f.write_all(bytes).and_then(|_| f.sync_data()))
            .and_then(|_| fs::rename(&tmp, dir.join(format!("completed-{set_id}.bin"))));
        if let Err(e) = ok {
            log::warn!(target: crate::LOG_TARGET, "could not store the completed round: {e}");
        }
    }

    /// The bytes stored by [`Self::save_completed`] for `set_id`.
    pub fn load_completed(&self, set_id: SetId) -> Option<Vec<u8>> {
        fs::read(self.dir.as_ref()?.join(format!("completed-{set_id}.bin"))).ok()
    }

    /// The target recorded for `(set_id, seat, round, phase)`, if any.
    pub fn recorded(&self, set_id: SetId, seat: SeatId, round: u64, phase: u8) -> Option<(H256, u32)> {
        let mut inner = self.inner.lock();
        if inner.set_id != Some(set_id) && self.load(&mut inner, set_id).is_err() {
            return None;
        }
        inner.map.get(&(seat, round, phase)).copied()
    }

    /// Highest round recorded for `set_id` by any local seat.
    pub fn last_round(&self, set_id: SetId) -> u64 {
        let mut inner = self.inner.lock();
        if inner.set_id != Some(set_id) && self.load(&mut inner, set_id).is_err() {
            return 0;
        }
        inner.map.keys().map(|k| k.1).max().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(b: u8, n: u32) -> (H256, u32) {
        (H256::repeat_byte(b), n)
    }

    #[test]
    fn never_signs_conflicting_vote_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let j = VoteJournal::new(Some(dir.path().to_path_buf()));
        assert_eq!(j.record(3, 1, 7, 0, t(1, 10)), Recorded::New);
        assert_eq!(j.record(3, 1, 7, 0, t(1, 10)), Recorded::Same);
        assert_eq!(j.record(3, 1, 7, 0, t(2, 10)), Recorded::Conflict);
        drop(j);
        // "Crash" and restart: the journal is reloaded from disk.
        let j = VoteJournal::new(Some(dir.path().to_path_buf()));
        assert_eq!(j.record(3, 1, 7, 0, t(2, 10)), Recorded::Conflict);
        assert_eq!(j.record(3, 1, 7, 1, t(2, 10)), Recorded::New);
        assert_eq!(j.recorded(3, 1, 7, 0), Some(t(1, 10)));
        assert_eq!(j.recorded(3, 1, 8, 0), None);
        j.save_completed(3, b"round 6");
        j.save_completed(3, b"round 7");
        drop(j);
        let j = VoteJournal::new(Some(dir.path().to_path_buf()));
        assert_eq!(j.load_completed(3).as_deref(), Some(&b"round 7"[..]));
        assert_eq!(j.load_completed(4), None);
        assert_eq!(j.last_round(3), 7);
    }

    #[test]
    fn crash_between_journal_and_sign() {
        // The record is durable before the signature exists. A crash after the write and
        // before signing leaves the record; the restarted node may sign that same target
        // (identical deterministic bytes) but never another one.
        let dir = tempfile::tempdir().unwrap();
        {
            let j = VoteJournal::new(Some(dir.path().to_path_buf()));
            assert_eq!(j.record(0, 4, 1, 1, t(9, 3)), Recorded::New);
            // crash here
        }
        // A torn trailing record is ignored.
        let path = dir.path().join("votes-0.log");
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&[1, 2, 3]).unwrap();
        let j = VoteJournal::new(Some(dir.path().to_path_buf()));
        assert_eq!(j.record(0, 4, 1, 1, t(9, 3)), Recorded::Same);
        assert_eq!(j.record(0, 4, 1, 1, t(8, 3)), Recorded::Conflict);
    }

    #[test]
    fn sets_are_separate() {
        let j = VoteJournal::new(None);
        assert_eq!(j.record(1, 0, 1, 0, t(1, 1)), Recorded::New);
        assert_eq!(j.record(2, 0, 1, 0, t(2, 1)), Recorded::New);
        assert!(j.contains(2, 0, 1, 0, t(2, 1)));
    }
}
