use super::*;
use crate::Signer;
use codec::DecodeAll;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::string::{String, ToString};

#[derive(Clone, PartialEq, Encode, Decode)]
struct Journal {
    instance: Instance,
    view: u64,
    /// Frozen when this view starts: re-sending a promise in the same view
    /// must repeat the same prior lock even after precommitting in this view.
    prior_lock: Option<Prepared>,
    prepared_value: Option<(u64, Proposal)>,
    locked: Option<Prepared>,
    // Encoded separately so historical fixed and tentative journals remain readable.
    #[codec(skip)]
    recovery: Option<RecoveryLock>,
}

#[derive(Clone, Default, PartialEq, Encode, Decode)]
struct RecoveryLock {
    // Normal view changes may safely commit different prepared values across
    // rounds. Such a key can still vote, but can no longer ratify a foreign
    // source for this slot. Remember it even when later rounds return to A.
    committed_multiple: bool,
    ratified: Option<Proposal>,
}

impl Journal {
    fn new(instance: &Instance) -> Self {
        Self {
            instance: instance.clone(),
            view: 0,
            prior_lock: None,
            prepared_value: None,
            locked: None,
            recovery: None,
        }
    }

    fn stored_bytes(&self) -> Vec<u8> {
        let mut bytes = self.encode();
        if let Some(recovery) = &self.recovery {
            (b"RAT5", recovery).encode_to(&mut bytes);
        }
        bytes
    }

    fn advance(&mut self, view: u64) -> Result<(), String> {
        if self.view > view {
            return Err("checkpoint ballot is in a higher view".into());
        }
        if self.view < view {
            self.prior_lock = self.locked.clone();
            self.view = view;
        }
        Ok(())
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut result, "{byte:02x}").expect("valid hex");
    }
    result
}

fn filename(dir: &Path, signer: &Signer, instance: &Instance) -> PathBuf {
    // Pin the snapshot *inside* the file. Reorganizing the snapshot cannot
    // get a clean journal for the same genesis, key, and handoff slot.
    dir.join(format!(
        "{}-{}-{}.checkpoint",
        hex(&instance.genesis),
        hex(&signer.account()),
        instance.height
    ))
}

fn read_journal(path: &Path) -> Result<Option<Journal>, String> {
    match fs::read(path) {
        Ok(bytes) => {
            let mut input = &bytes[..];
            let mut journal =
                Journal::decode(&mut input).map_err(|_| "invalid durable checkpoint journal")?;
            if !input.is_empty() {
                let (tag, recovery) = <([u8; 4], RecoveryLock)>::decode_all(&mut input)
                    .map_err(|_| "invalid durable checkpoint recovery state")?;
                if &tag != b"RAT5" {
                    return Err("unknown checkpoint journal format".into());
                }
                journal.recovery = Some(recovery);
            }
            Ok(Some(journal))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

// Fixed snapshots keep the historical one-file journal. A provisional first election
// keeps each anchor's tentative votes separately. All writers use the same slot
// lock. The first commit promotes that anchor's completed journal to the fixed
// slot file, so the choice and its prepare certificate become durable together.
#[derive(Clone, Copy, PartialEq)]
enum RecordMode {
    Fixed,
    Tentative,
}

fn tentative_path(slot: &Path, instance: &Instance) -> PathBuf {
    slot.with_extension(format!("{}.tentative", hex(&instance.anchor)))
}

/// The caller holds the slot lock and syncs the containing directory before signing.
/// Reuse the staging name after a restart, always with a fresh file.
fn publish_record(staging: &Path, destination: &Path, bytes: &[u8]) -> std::io::Result<()> {
    match fs::remove_file(staging) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(staging)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(staging, destination)
}

fn checked(journal: Option<Journal>, instance: &Instance) -> Result<Option<Journal>, String> {
    if journal.as_ref().is_some_and(|j| &j.instance != instance) {
        return Err("different snapshot already pinned for checkpoint slot".into());
    }
    Ok(journal)
}

fn inspect(slot: &Path, instance: &Instance, mode: RecordMode) -> Result<Option<Journal>, String> {
    let pinned = read_journal(slot)?;
    if mode == RecordMode::Fixed || pinned.as_ref().is_some_and(|j| &j.instance == instance) {
        return checked(pinned, instance);
    }
    // Past tentative ballots remain observable even after another anchor was pinned.
    checked(read_journal(&tentative_path(slot, instance))?, instance)
}

impl Signer {
    /// Bind a host recovery witness to the exact durable ballot and wish, including
    /// whether either file has been created. Serialize the two reads with writers.
    pub fn checkpoint_journal_digest(
        &self,
        dir: &Path,
        instance: &Instance,
    ) -> Result<[u8; 32], String> {
        use sha2::{Digest, Sha384};
        fn contents(path: &Path) -> Result<Option<Vec<u8>>, String> {
            match fs::read(path) {
                Ok(data) => Ok(Some(data)),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.to_string()),
            }
        }
        let slot = filename(dir, self, instance);
        let guard = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(slot.with_extension("checkpoint-lock"))
            .map_err(|e| e.to_string())?;
        guard.lock_shared().map_err(|e| e.to_string())?;
        let data = (
            b"silt-sdk/vote-recovery/v1",
            self.account(),
            instance,
            contents(&slot)?,
            contents(&self.wish_path(dir, instance))?,
        )
            .encode();
        Ok(Sha384::digest(data)[..32]
            .try_into()
            .expect("32-byte witness"))
    }

    // Wishes do not pin an election or authorize any block. Keep their high
    // water mark per anchor, outside the historical vote journal, so restarted
    // members can retransmit even if they never got enough replies to vote.
    fn wish_path(&self, dir: &Path, instance: &Instance) -> PathBuf {
        filename(dir, self, instance).with_extension(format!("{}.wish", hex(&instance.anchor)))
    }

    pub fn wished_view(&self, dir: &Path, instance: &Instance) -> Result<u64, String> {
        match fs::read(self.wish_path(dir, instance)) {
            Ok(bytes) => {
                let view = u64::decode_all(&mut &bytes[..])
                    .map_err(|_| "invalid saved checkpoint wish")?;
                if view < FIRST_LOGICAL_VIEW {
                    return Err("invalid saved checkpoint wish".into());
                }
                Ok(view)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(0),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn checkpoint_wish(
        &self,
        dir: &Path,
        instance: &Instance,
        requested: u64,
    ) -> Result<Wish, String> {
        if requested < FIRST_LOGICAL_VIEW {
            return Err("invalid checkpoint wish".into());
        }
        let path = self.wish_path(dir, instance);
        let guard = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(filename(dir, self, instance).with_extension("checkpoint-lock"))
            .map_err(|e| e.to_string())?;
        guard.lock().map_err(|e| e.to_string())?;
        let previous = self.wished_view(dir, instance)?;
        let view = previous.max(requested);
        if view > previous {
            let temp = path.with_extension("wish-pending");
            publish_record(&temp, &path, &view.encode()).map_err(|e| e.to_string())?;
        }
        File::open(dir)
            .and_then(|d| d.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(Wish {
            view,
            vote: self.sign(WISH, &(instance, view).encode()),
        })
    }

    /// All processes using this key must retain this directory across restarts.
    /// Serialize writers with a separate permanent lock inode; publish the
    /// complete state atomically, and sync both file and directory before signing.
    fn record<T>(
        &self,
        dir: &Path,
        instance: &Instance,
        view: Option<u64>,
        mode: RecordMode,
        change: impl FnOnce(&mut Journal) -> Result<T, String>,
    ) -> Result<T, String> {
        let path = filename(dir, self, instance);
        let guard = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("checkpoint-lock"))
            .map_err(|e| e.to_string())?;
        guard.lock().map_err(|e| e.to_string())?;
        let pinned = checked(read_journal(&path)?, instance)?;
        let tentative = tentative_path(&path, instance);
        let (previous, destination, promote) = match pinned {
            Some(journal) => (Some(journal), &path, false),
            None => {
                let previous = checked(read_journal(&tentative)?, instance)?;
                let promote = mode == RecordMode::Fixed && previous.is_some();
                let destination = if mode == RecordMode::Tentative {
                    &tentative
                } else {
                    &path
                };
                (previous, destination, promote)
            }
        };
        let mut next = previous.clone().unwrap_or_else(|| Journal::new(instance));
        if let Some(view) = view {
            next.advance(view)?;
        }
        let result = change(&mut next)?;
        if promote || previous.as_ref() != Some(&next) {
            let temp = path.with_extension("checkpoint-pending");
            publish_record(&temp, destination, &next.stored_bytes()).map_err(|e| e.to_string())?;
        }
        File::open(dir)
            .and_then(|d| d.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    pub fn promised_view(&self, dir: &Path, instance: &Instance) -> Result<Option<u64>, String> {
        Ok(inspect(&filename(dir, self, instance), instance, RecordMode::Fixed)?.map(|j| j.view))
    }

    pub fn prepared_value(
        &self,
        dir: &Path,
        instance: &Instance,
    ) -> Result<Option<(u64, Proposal)>, String> {
        Ok(
            inspect(&filename(dir, self, instance), instance, RecordMode::Fixed)?
                .and_then(|j| j.prepared_value),
        )
    }

    pub fn endorse_view(&self, instance: &Instance, view: u64, value: &Proposal) -> Vote {
        self.sign(LEADER, &vote_bytes(instance, view, value))
    }

    pub fn bootstrap_prepared_value(
        &self,
        dir: &Path,
        instance: &Instance,
    ) -> Result<Option<(u64, Proposal)>, String> {
        Ok(inspect(
            &filename(dir, self, instance),
            instance,
            RecordMode::Tentative,
        )?
        .and_then(|j| j.prepared_value))
    }

    pub fn bootstrap_promised_view(
        &self,
        dir: &Path,
        instance: &Instance,
    ) -> Result<Option<u64>, String> {
        Ok(inspect(
            &filename(dir, self, instance),
            instance,
            RecordMode::Tentative,
        )?
        .map(|j| j.view))
    }

    pub fn promise(&self, dir: &Path, instance: &Instance, view: u64) -> Result<Promise, String> {
        self.promise_in(dir, instance, view, RecordMode::Fixed)
    }

    pub fn bootstrap_promise(
        &self,
        dir: &Path,
        instance: &Instance,
        view: u64,
    ) -> Result<Promise, String> {
        self.promise_in(dir, instance, view, RecordMode::Tentative)
    }

    fn promise_in(
        &self,
        dir: &Path,
        instance: &Instance,
        view: u64,
        mode: RecordMode,
    ) -> Result<Promise, String> {
        let locked = self.record(dir, instance, Some(view), mode, |j| {
            Ok(j.prior_lock.clone())
        })?;
        let vote = self.sign(PROMISE, &promise_bytes(instance, view, locked.as_ref()));
        Ok(Promise { locked, vote })
    }

    pub fn prepare<'proof>(
        &self,
        dir: &Path,
        instance: &Instance,
        view: u64,
        value: &Proposal,
        new_view: impl Into<ViewProof<'proof>>,
        committee: &Committee<'_>,
    ) -> Result<Vote, String> {
        self.prepare_in(
            dir,
            instance,
            view,
            value,
            new_view,
            committee,
            RecordMode::Fixed,
        )
    }

    pub fn bootstrap_prepare<'proof>(
        &self,
        dir: &Path,
        instance: &Instance,
        view: u64,
        value: &Proposal,
        new_view: impl Into<ViewProof<'proof>>,
        committee: &Committee<'_>,
    ) -> Result<Vote, String> {
        self.prepare_in(
            dir,
            instance,
            view,
            value,
            new_view,
            committee,
            RecordMode::Tentative,
        )
    }

    fn prepare_in<'proof>(
        &self,
        dir: &Path,
        instance: &Instance,
        view: u64,
        value: &Proposal,
        new_view: impl Into<ViewProof<'proof>>,
        committee: &Committee<'_>,
        mode: RecordMode,
    ) -> Result<Vote, String> {
        check_value(instance, value)?;
        committee.member(self.account())?;
        if let Some(required) = required_value(instance, view, new_view, committee)? {
            if &required != value {
                return Err("new view must preserve its highest certified lock".into());
            }
        }
        self.record(dir, instance, Some(view), mode, |j| {
            if j.prepared_value
                .as_ref()
                .is_some_and(|(v, p)| *v == view && p != value)
            {
                return Err("conflicting checkpoint prepare in the same view".into());
            }
            j.prepared_value = Some((view, value.clone()));
            Ok(())
        })?;
        Ok(self.sign(PREPARE, &vote_bytes(instance, view, value)))
    }

    /// A bootstrap commit uses the same exclusive slot file as any finality vote.
    /// The first commit carries the winning tentative journal into that file.
    pub fn bootstrap_commit_checkpoint(
        &self,
        dir: &Path,
        instance: &Instance,
        prepared: &Prepared,
        committee: &Committee<'_>,
    ) -> Result<Vote, String> {
        self.commit_checkpoint(dir, instance, prepared, committee)
    }

    pub fn commit_checkpoint(
        &self,
        dir: &Path,
        instance: &Instance,
        prepared: &Prepared,
        committee: &Committee<'_>,
    ) -> Result<Vote, String> {
        self.commit_in(dir, instance, prepared, committee, false)
    }

    /// In the recoverable profile also retain whether past normal commits
    /// have ever changed value across views. Their ordinary retry rules apply.
    pub fn ratifiable_bootstrap_commit(
        &self,
        dir: &Path,
        instance: &Instance,
        prepared: &Prepared,
        committee: &Committee<'_>,
    ) -> Result<Vote, String> {
        self.commit_in(dir, instance, prepared, committee, true)
    }

    fn commit_in(
        &self,
        dir: &Path,
        instance: &Instance,
        prepared: &Prepared,
        committee: &Committee<'_>,
        ratifiable: bool,
    ) -> Result<Vote, String> {
        committee.member(self.account())?;
        check_prepared(instance, prepared, committee)?;
        self.record(dir, instance, Some(prepared.view), RecordMode::Fixed, |j| {
            if ratifiable || j.recovery.is_some() {
                let state = j.recovery.get_or_insert_with(RecoveryLock::default);
                if state
                    .ratified
                    .as_ref()
                    .is_some_and(|v| v != &prepared.value)
                {
                    return Err("commit conflicts with ratified first checkpoint".into());
                }
                if j.locked.as_ref().is_some_and(|v| v.value != prepared.value) {
                    state.committed_multiple = true;
                }
            }
            if let Some(lock) = &j.locked {
                if lock.view == prepared.view {
                    if lock.value != prepared.value {
                        return Err("conflicting checkpoint precommit".into());
                    }
                    return Ok(());
                }
            }
            j.locked = Some(prepared.clone());
            Ok(())
        })?;
        Ok(self.sign(
            COMMIT,
            &vote_bytes(instance, prepared.view, &prepared.value),
        ))
    }

    pub fn ratify_bootstrap(
        &self,
        dir: &Path,
        statement: &Ratification,
        source: &Committee<'_>,
        target_cert: &Certificate,
        target_committee: &Committee<'_>,
    ) -> Result<Vote, String> {
        statement.validate()?;
        source.member(self.account())?;
        if statement.target != target_cert.prepared.value {
            return Err("target certificate is for a different first checkpoint".into());
        }
        let target = statement.target_instance();
        check_commit(&target, target_cert, target_committee)?;
        // Ratification pins the *target* instance and value. Multiple source
        // histories can therefore authorize the same finalized checkpoint.
        // This uses the very same lock and atomic file as a normal commit.
        self.record(dir, &target, None, RecordMode::Fixed, |j| {
            let state = j.recovery.get_or_insert_with(RecoveryLock::default);
            if state.committed_multiple
                || j.locked
                    .as_ref()
                    .is_some_and(|p| p.value != statement.target)
                || state
                    .ratified
                    .as_ref()
                    .is_some_and(|p| p != &statement.target)
            {
                return Err("ratification conflicts with a prior first-checkpoint decision".into());
            }
            state.ratified = Some(statement.target.clone());
            Ok(())
        })?;
        Ok(self.sign(RATIFY, &statement.encode()))
    }
}
