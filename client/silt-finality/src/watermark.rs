//! The signing watermark (silt/NPOS.md 6.3): a small file next to each seat key that records
//! the highest slot the key sealed and the highest `(set, round)` it voted in. The node
//! refuses to seal at or below that slot, or to vote at or below that round unless its own
//! vote journal (in the database) already holds that round.
//!
//! The journals live in the database, so a node restarted on an empty database, or a
//! standby given the key, forgets them; the watermark travels with the key, so neither can
//! sign a second block for a slot or a second vote in a round the key already used.
//!
//! File: `<keystore>/mldsa65-<hex(KeyHash)>.watermark`, SCALE `(seal_slot, set_id, round)`,
//! replaced atomically (write, fsync, rename) before every signature it allows. A key with no
//! file starts at zero. An in-memory keystore has no watermark (dev and tests).

use codec::{Decode, Encode};
use parking_lot::Mutex;
use sp_silt_consensus::KeyHash;
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

#[derive(Clone, Copy, Debug, Default, Encode, Decode, PartialEq, Eq)]
pub struct Mark {
    pub seal_slot: u64,
    pub set_id: u64,
    pub round: u64,
}

pub struct Watermark {
    path: PathBuf,
    mark: Mutex<Mark>,
}

impl Watermark {
    /// Open (or start) the watermark of `key_hash` in keystore directory `dir`.
    pub fn open(dir: &Path, key_hash: &KeyHash) -> Result<Self, String> {
        let path = dir.join(format!("mldsa65-{}.watermark", hex::encode(key_hash.as_bytes())));
        let mark = match fs::read(&path) {
            Ok(bytes) => Mark::decode(&mut &bytes[..])
                .map_err(|e| format!("{}: unreadable watermark ({e}); refusing to sign", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Mark::default(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        Ok(Self { path, mark: Mutex::new(mark) })
    }

    pub fn mark(&self) -> Mark {
        *self.mark.lock()
    }

    fn store(&self, mark: &Mark) -> bool {
        let tmp = self.path.with_extension("watermark.tmp");
        let ok = fs::File::create(&tmp)
            .and_then(|mut f| f.write_all(&mark.encode()).and_then(|_| f.sync_all()))
            .and_then(|_| fs::rename(&tmp, &self.path));
        if let Err(e) = &ok {
            log::error!(target: crate::LOG_TARGET, "cannot store the signing watermark {}: {e}", self.path.display());
        }
        ok.is_ok()
    }

    /// May the key seal a block for `slot`? Raises the watermark first.
    pub fn allow_seal(&self, slot: u64) -> bool {
        let mut mark = self.mark.lock();
        if slot <= mark.seal_slot {
            return false;
        }
        let new = Mark { seal_slot: slot, ..*mark };
        if !self.store(&new) {
            return false;
        }
        *mark = new;
        true
    }

    /// May the key vote in `(set_id, round)`? `journal_has_round` is whether this node's vote
    /// journal already holds a vote of this key in that round (then the database is the one
    /// that voted, and the journal guards the phases). Raises the watermark first.
    pub fn allow_vote(&self, set_id: u64, round: u64, journal_has_round: bool) -> bool {
        let mut mark = self.mark.lock();
        let here = (set_id, round);
        let seen = (mark.set_id, mark.round);
        if here < seen || (here == seen && !journal_has_round && seen != (0, 0)) {
            return false;
        }
        if here == seen {
            return true;
        }
        let new = Mark { set_id, round, ..*mark };
        if !self.store(&new) {
            return false;
        }
        *mark = new;
        true
    }
}

fn registry() -> &'static Mutex<HashMap<KeyHash, Arc<Watermark>>> {
    static REG: OnceLock<Mutex<HashMap<KeyHash, Arc<Watermark>>>> = OnceLock::new();
    REG.get_or_init(Default::default)
}

/// Register the watermark of a key held in an on-disk keystore.
pub fn register(key_hash: KeyHash, wm: Watermark) {
    registry().lock().insert(key_hash, Arc::new(wm));
}

/// The watermark of `key_hash`, if its keystore is on disk.
pub fn of(key_hash: &KeyHash) -> Option<Arc<Watermark>> {
    registry().lock().get(key_hash).cloned()
}

/// Seal guard: true if `key_hash` may seal `slot` (always true without a watermark).
pub fn allow_seal(key_hash: &KeyHash, slot: u64) -> bool {
    of(key_hash).is_none_or(|w| w.allow_seal(slot))
}

/// Vote guard: true if `key_hash` may vote in `(set_id, round)`.
pub fn allow_vote(key_hash: &KeyHash, set_id: u64, round: u64, journal_has_round: bool) -> bool {
    of(key_hash).is_none_or(|w| w.allow_vote(set_id, round, journal_has_round))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sp_core::H256;

    #[test]
    fn seal_is_strictly_increasing_and_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let kh = H256::repeat_byte(7);
        let w = Watermark::open(dir.path(), &kh).unwrap();
        assert!(w.allow_seal(10));
        assert!(!w.allow_seal(10));
        assert!(!w.allow_seal(9));
        assert!(w.allow_seal(11));
        // A fresh node (empty database) with the same key: the file is what it remembers.
        let w = Watermark::open(dir.path(), &kh).unwrap();
        assert!(!w.allow_seal(11));
        assert!(w.allow_seal(12));
    }

    #[test]
    fn votes_need_a_new_round_unless_the_journal_has_it() {
        let dir = tempfile::tempdir().unwrap();
        let kh = H256::repeat_byte(8);
        let w = Watermark::open(dir.path(), &kh).unwrap();
        assert!(w.allow_vote(0, 1, false)); // prevote, round 1
        assert!(w.allow_vote(0, 1, true)); // precommit, same round, journal has the prevote
        // Empty database: the journal forgot round 1, so no vote in it or below.
        let w = Watermark::open(dir.path(), &kh).unwrap();
        assert!(!w.allow_vote(0, 1, false));
        assert!(!w.allow_vote(0, 0, false));
        assert!(w.allow_vote(0, 2, false));
        // A new set starts again at round 1.
        assert!(w.allow_vote(1, 1, false));
        assert!(!w.allow_vote(0, 5, true));
    }

    #[test]
    fn unreadable_file_refuses() {
        let dir = tempfile::tempdir().unwrap();
        let kh = H256::repeat_byte(9);
        std::fs::write(dir.path().join(format!("mldsa65-{}.watermark", hex::encode(kh.as_bytes()))), b"x").unwrap();
        assert!(Watermark::open(dir.path(), &kh).is_err());
    }
}
