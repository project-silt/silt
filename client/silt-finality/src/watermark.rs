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
//! replaced atomically (write, fsync, rename) before every signature it allows. An in-memory
//! keystore has no watermark (dev and tests).
//!
//! **A key with no file** (an imported seed, or a key moved without its watermark) signs
//! nothing, unless the node was started with
//! `--first-use-of-key=i-have-fenced-the-primary` (the dead-disk handover, NPOS.md 6.3). Then
//! the key first listens for [`FIRST_USE_LISTEN`] (65 s, longer than a gossip resend period),
//! and its watermark starts at a **floor**, never at zero: the highest slot of any block this
//! node verified, and the highest round of the chain's current set seen in a verified vote,
//! commit, justification or completed round, or announced by a peer (capped), plus a margin
//! of 2 rounds. It signs only
//! strictly above that floor. Keys made by `seat-key generate` (never used) and the public
//! dev keys start at zero.

use codec::{Decode, Encode};
use parking_lot::Mutex;
use sp_silt_consensus::KeyHash;
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

static FIRST_USE: AtomicBool = AtomicBool::new(false);
static SEEN_SLOT: AtomicU64 = AtomicU64::new(0);
static SEEN_ROUND: Mutex<(u64, u64)> = parking_lot::const_mutex((0, 0));

/// `--first-use-of-key` was given (call before the keystore opens).
pub fn set_first_use(allowed: bool) {
    FIRST_USE.store(allowed, Ordering::SeqCst);
}

/// A verified block's slot (the slot floor of a first-use key).
pub fn observe_slot(slot: u64) {
    SEEN_SLOT.fetch_max(slot, Ordering::SeqCst);
}

/// A round seen in a verified vote, commit or justification, or the set this node's chain
/// is in (the vote floor of a first-use key).
pub fn observe_round(set_id: u64, round: u64) {
    let mut seen = SEEN_ROUND.lock();
    if (set_id, round) > *seen {
        *seen = (set_id, round);
    }
}

/// The current finality set, as this node's chain says (a vote floor of `(set, 0)`).
pub fn observe_set(set_id: u64) {
    observe_round(set_id, 0);
}

static NEIGHBOR_ROUND: Mutex<(u64, u64)> = parking_lot::const_mutex((0, 0));

/// A round a reserved peer announced in an (unsigned) neighbor message. Used only in the set
/// this node knows from its chain, at most [`NEIGHBOR_ROUND_CAP`] rounds past what it verified,
/// and only while a first-use key is listening: a lying peer can push the floor up by a few
/// rounds at most, never far enough to silence the key (N-M1).
pub fn observe_neighbor_round(set_id: u64, round: u64) {
    let mut seen = NEIGHBOR_ROUND.lock();
    if (set_id, round) > *seen {
        *seen = (set_id, round);
    }
}

/// See [`observe_neighbor_round`].
/// The first-use margin only has to cover a vote the old node made a round or two past what
/// anyone verified; it was 10,000, which let one forged packet silence a standby for a set.
pub const NEIGHBOR_ROUND_CAP: u64 = 3;

/// Rounds a first-use floor adds on top of the highest round seen: the old node may have
/// voted in a round nobody else has yet recorded (it can be at most one round past the last
/// one anyone saw it start, plus one more if that round's commit was lost).
pub const FIRST_USE_ROUND_MARGIN: u64 = 2;

#[cfg(test)]
pub(crate) fn neighbor_seen() -> (u64, u64) {
    *NEIGHBOR_ROUND.lock()
}

fn observed() -> Mark {
    observed_with(true)
}

/// Verified input only (signed votes and commits): after the listen period a first-use floor
/// keeps rising only with these, never with unsigned neighbor packets.
fn observed_verified() -> Mark {
    observed_with(false)
}

fn observed_with(neighbors: bool) -> Mark {
    let (set_id, verified) = *SEEN_ROUND.lock();
    let (n_set, n_round) = *NEIGHBOR_ROUND.lock();
    let announced =
        if neighbors && n_set == set_id { n_round.min(verified.saturating_add(NEIGHBOR_ROUND_CAP)) } else { 0 };
    let round = verified.max(announced).saturating_add(FIRST_USE_ROUND_MARGIN);
    Mark { seal_slot: SEEN_SLOT.load(Ordering::SeqCst), set_id, round }
}

#[derive(Clone, Copy, Debug, Default, Encode, Decode, PartialEq, Eq)]
pub struct Mark {
    pub seal_slot: u64,
    pub set_id: u64,
    pub round: u64,
}

/// How long a first-use key listens before its floor is fixed.
pub const FIRST_USE_LISTEN: Duration = Duration::from_secs(65);

/// The acknowledgement `--first-use-of-key` must be given.
pub const FIRST_USE_ACK: &str = "i-have-fenced-the-primary";

enum State {
    /// The file exists (or was just created): sign strictly above it (votes: see `allow_vote`).
    Marked { mark: Mark, strict_round: bool },
    /// No file. With first use allowed: listening since `since`. Without: never signs.
    Fresh { first_use: bool, since: Instant },
}

pub struct Watermark {
    path: PathBuf,
    state: Mutex<State>,
    listen: Duration,
}

impl Watermark {
    fn path_of(dir: &Path, key_hash: &KeyHash) -> PathBuf {
        dir.join(format!("mldsa65-{}.watermark", hex::encode(key_hash.as_bytes())))
    }

    /// Open the watermark of `key_hash` in keystore directory `dir`. Without a file, the key
    /// is fresh: it signs only after a first-use floor (if `--first-use-of-key` was given).
    pub fn open(dir: &Path, key_hash: &KeyHash) -> Result<Self, String> {
        Self::open_with(dir, key_hash, FIRST_USE.load(Ordering::SeqCst), FIRST_USE_LISTEN)
    }

    pub fn open_with(dir: &Path, key_hash: &KeyHash, first_use: bool, listen: Duration) -> Result<Self, String> {
        let path = Self::path_of(dir, key_hash);
        let state = match fs::read(&path) {
            Ok(bytes) => State::Marked {
                mark: Mark::decode(&mut &bytes[..])
                    .map_err(|e| format!("{}: unreadable watermark ({e}); refusing to sign", path.display()))?,
                strict_round: false,
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if first_use {
                    log::warn!(target: crate::LOG_TARGET, "🔑 First use of a key without a watermark ({}): listening {}s, then signing only above the highest slot and round seen", path.display(), listen.as_secs());
                } else {
                    log::error!(target: crate::LOG_TARGET, "🛑 {} is missing: this key will not sign. Move the key's watermark with it, or (after fencing the old node) start once with --first-use-of-key={FIRST_USE_ACK}. See silt/NPOS.md 6.3.", path.display());
                }
                State::Fresh { first_use, since: Instant::now() }
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        Ok(Self { path, state: Mutex::new(state), listen })
    }

    /// Create the watermark of a key that has never signed (a newly generated or dev key) at
    /// zero, unless it exists.
    pub fn create_unused(dir: &Path, key_hash: &KeyHash) -> Result<(), String> {
        let path = Self::path_of(dir, key_hash);
        if path.exists() {
            return Ok(());
        }
        let w = Self { path, state: Mutex::new(State::Fresh { first_use: false, since: Instant::now() }), listen: Duration::ZERO };
        if w.store(&Mark::default()) { Ok(()) } else { Err("cannot write the signing watermark".into()) }
    }

    /// The current mark (`None` while the key is fresh).
    pub fn mark(&self) -> Option<Mark> {
        match &*self.state.lock() {
            State::Marked { mark, .. } => Some(*mark),
            State::Fresh { .. } => None,
        }
    }

    /// For a fresh key: fix the floor once the listen period is over. False if it may not
    /// sign yet (or ever).
    fn settle(&self, state: &mut State) -> bool {
        match state {
            State::Marked { .. } => true,
            State::Fresh { first_use: false, .. } => false,
            State::Fresh { first_use: true, since } => {
                if since.elapsed() < self.listen {
                    return false;
                }
                let floor = observed();
                if !self.store(&floor) {
                    return false;
                }
                log::warn!(target: crate::LOG_TARGET, "🔑 First-use floor fixed: slot {}, set {} round {}; signing only above it", floor.seal_slot, floor.set_id, floor.round);
                *state = State::Marked { mark: floor, strict_round: true };
                true
            }
        }
    }

    fn store(&self, mark: &Mark) -> bool {
        let tmp = self.path.with_extension("watermark.tmp");
        let ok = fs::File::create(&tmp)
            .and_then(|mut f| f.write_all(&mark.encode()).and_then(|_| f.sync_all()))
            .and_then(|_| fs::rename(&tmp, &self.path))
            // The rename itself must survive a crash or power loss: sync the directory.
            .and_then(|_| match self.path.parent() {
                Some(dir) => fs::File::open(dir).and_then(|d| d.sync_all()),
                None => Ok(()),
            });
        if let Err(e) = &ok {
            log::error!(target: crate::LOG_TARGET, "cannot store the signing watermark {}: {e}", self.path.display());
        }
        ok.is_ok()
    }

    /// May the key seal a block for `slot`? Raises the watermark first.
    pub fn allow_seal(&self, slot: u64) -> bool {
        let mut state = self.state.lock();
        if !self.settle(&mut state) {
            return false;
        }
        let State::Marked { mark, .. } = &mut *state else { return false };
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
    /// A first-use floor is strict: never a vote in the floor's round, journal or not.
    pub fn allow_vote(&self, set_id: u64, round: u64, journal_has_round: bool) -> bool {
        let mut state = self.state.lock();
        if !self.settle(&mut state) {
            return false;
        }
        let State::Marked { mark, strict_round } = &mut *state else { return false };
        // Until a first-use key's first vote, its vote floor keeps rising with what is seen
        // (the floor may have been fixed by a seal right after sync, before the rounds were
        // heard; the finality worker listens again after sync before voting).
        if *strict_round {
            let o = observed_verified();
            if (o.set_id, o.round) > (mark.set_id, mark.round) {
                let new = Mark { set_id: o.set_id, round: o.round, ..*mark };
                if !self.store(&new) {
                    return false;
                }
                *mark = new;
            }
        }
        let here = (set_id, round);
        let seen = (mark.set_id, mark.round);
        if here < seen || (here == seen && (*strict_round || (!journal_has_round && seen != (0, 0)))) {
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
        *strict_round = false;
        true
    }
}

/// What the finality worker must respect before starting a voter for a set.
#[derive(Debug, PartialEq, Eq)]
pub enum VoteFloor {
    /// A first-use key still listening: start no voter yet.
    Wait,
    /// The key voted up to this round of the set (0: nothing in this set).
    Round(u64),
    /// The key voted in a later set: it must not vote in this one at all.
    LaterSet,
}

impl Watermark {
    /// The vote floor for `set_id` (fixes a first-use floor once its listen is over).
    pub fn vote_floor(&self, set_id: u64) -> VoteFloor {
        let mut state = self.state.lock();
        if !self.settle(&mut state) {
            return VoteFloor::Wait;
        }
        let State::Marked { mark, strict_round } = &mut *state else { return VoteFloor::Wait };
        if *strict_round {
            let o = observed_verified();
            if (o.set_id, o.round) > (mark.set_id, mark.round) {
                let new = Mark { set_id: o.set_id, round: o.round, ..*mark };
                if self.store(&new) {
                    *mark = new;
                }
            }
        }
        match mark.set_id.cmp(&set_id) {
            core::cmp::Ordering::Greater => VoteFloor::LaterSet,
            core::cmp::Ordering::Equal => VoteFloor::Round(mark.round),
            core::cmp::Ordering::Less => VoteFloor::Round(0),
        }
    }
}

/// The vote floor of `key_hash` (no watermark: no floor).
pub fn vote_floor(key_hash: &KeyHash, set_id: u64) -> VoteFloor {
    of(key_hash).map_or(VoteFloor::Round(0), |w| w.vote_floor(set_id))
}

fn registry() -> &'static Mutex<HashMap<KeyHash, Arc<Watermark>>> {
    static REG: OnceLock<Mutex<HashMap<KeyHash, Arc<Watermark>>>> = OnceLock::new();
    REG.get_or_init(Default::default)
}

/// Test builds only (feature `unsafe-no-signing-watermark`, for the A13 double-sign slash
/// test): no key gets a watermark, so a second copy of a key can sign a second block for a
/// slot or a second vote in a round. The node refuses mainnet chains with this build.
pub const DISABLED: bool = cfg!(feature = "unsafe-no-signing-watermark");

/// Register the watermark of a key held in an on-disk keystore.
pub fn register(key_hash: KeyHash, wm: Watermark) {
    if DISABLED {
        return;
    }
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
        Watermark::create_unused(dir.path(), &kh).unwrap();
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
        Watermark::create_unused(dir.path(), &kh).unwrap();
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
    fn a_fresh_key_signs_nothing_without_first_use() {
        let dir = tempfile::tempdir().unwrap();
        let kh = H256::repeat_byte(10);
        let w = Watermark::open_with(dir.path(), &kh, false, Duration::ZERO).unwrap();
        assert!(!w.allow_seal(1_000_000));
        assert!(!w.allow_vote(9, 9, false));
        // A generated (never used) key starts at zero.
        Watermark::create_unused(dir.path(), &kh).unwrap();
        let w = Watermark::open_with(dir.path(), &kh, false, Duration::ZERO).unwrap();
        assert!(w.allow_seal(1));
        assert!(w.allow_vote(0, 1, false));
    }

    #[test]
    fn a_first_use_key_never_signs_at_or_below_the_observed_floor() {
        let dir = tempfile::tempdir().unwrap();
        let kh = H256::repeat_byte(11);
        observe_slot(500);
        observe_round(3, 40);
        // Still listening: nothing.
        let w = Watermark::open_with(dir.path(), &kh, true, Duration::from_secs(3600)).unwrap();
        assert!(!w.allow_seal(10_000));
        assert!(!w.allow_vote(3, 99, false));
        // After the listen period the floor is what was observed (never zero).
        let w = Watermark::open_with(dir.path(), &kh, true, Duration::ZERO).unwrap();
        observe_round(3, 41); // heard during the listen period
        observe_neighbor_round(3, u64::MAX); // a lying peer: capped a few rounds past verified
        observe_neighbor_round(2, 900); // an older set: ignored
        for slot in [0, 1, 499, 500] {
            assert!(!w.allow_seal(slot), "slot {slot}");
        }
        let floor = w.mark().unwrap();
        assert!(floor.seal_slot >= 500);
        assert_eq!((floor.set_id, floor.round), (3, 41 + NEIGHBOR_ROUND_CAP + FIRST_USE_ROUND_MARGIN));
        for (s, r, j) in [(0, 1, false), (3, 1, true), (3, 40, true), (floor.set_id, floor.round, true)] {
            assert!(!w.allow_vote(s, r, j), "set {s} round {r}");
        }
        assert!(w.allow_seal(floor.seal_slot + 1));
        assert!(w.allow_vote(floor.set_id, floor.round + 1, false));
        // The floor is on disk: a restart keeps it.
        let w = Watermark::open_with(dir.path(), &kh, true, Duration::ZERO).unwrap();
        assert!(!w.allow_seal(floor.seal_slot + 1));
        assert!(!w.allow_vote(floor.set_id, floor.round, false));

        // N-M1: after the listen, only verified rounds raise a first-use floor. A second key
        // fixes its floor, then the committee verifiably moves to round 60: the floor follows
        // the verified round (+ margin), not the u64::MAX neighbor (+ cap).
        let kh2 = H256::repeat_byte(13);
        let w2 = Watermark::open_with(dir.path(), &kh2, true, Duration::ZERO).unwrap();
        assert_eq!(w2.vote_floor(3), VoteFloor::Round(41 + NEIGHBOR_ROUND_CAP + FIRST_USE_ROUND_MARGIN));
        observe_round(3, 60);
        assert_eq!(w2.vote_floor(3), VoteFloor::Round(60 + FIRST_USE_ROUND_MARGIN));
        assert!(w2.allow_vote(3, 60 + FIRST_USE_ROUND_MARGIN + 1, false), "votes within a few rounds of the committee");
    }

    #[test]
    fn the_voter_starts_above_the_vote_floor() {
        let dir = tempfile::tempdir().unwrap();
        let kh = H256::repeat_byte(12);
        let w = Watermark::open_with(dir.path(), &kh, true, Duration::from_secs(3600)).unwrap();
        assert_eq!(w.vote_floor(1), VoteFloor::Wait);
        Watermark::create_unused(dir.path(), &kh).unwrap();
        let w = Watermark::open_with(dir.path(), &kh, false, Duration::ZERO).unwrap();
        assert_eq!(w.vote_floor(4), VoteFloor::Round(0));
        assert!(w.allow_vote(4, 7, false));
        assert_eq!(w.vote_floor(4), VoteFloor::Round(7));
        assert_eq!(w.vote_floor(5), VoteFloor::Round(0));
        assert_eq!(w.vote_floor(3), VoteFloor::LaterSet);
    }

    #[test]
    fn unreadable_file_refuses() {
        let dir = tempfile::tempdir().unwrap();
        let kh = H256::repeat_byte(9);
        std::fs::write(dir.path().join(format!("mldsa65-{}.watermark", hex::encode(kh.as_bytes()))), b"x").unwrap();
        assert!(Watermark::open(dir.path(), &kh).is_err());
    }
}
