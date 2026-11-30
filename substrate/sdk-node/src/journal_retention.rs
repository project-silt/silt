//! Discard resolved local vote files only after both stores durably fence those heights.
//! The public block proofs and the still-active vote/DB witness are independent of these files.
use codec::{Decode, DecodeAll, Encode};
use sp_core::H256;
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;
const KEEP: u32 = 32;
const BATCH: u32 = 32;

#[derive(Clone, PartialEq, Eq, Encode, Decode)]
pub(crate) struct Floor {
    genesis: H256,
    signer: [u8; 32],
    height: u32,
    hash: H256,
}

pub(crate) struct Retention {
    dir: PathBuf,
    directory_lock: File,
    prefix: String,
    floor: Floor,
    // If writing a witness or unlinking any file fails, retry before another vote.
    needs_sync: bool,
}

impl Retention {
    pub(crate) fn db_key(signer: [u8; 32]) -> Vec<u8> {
        (b"silt-sdk/closed-journal/v1", signer).encode()
    }

    pub(crate) fn open(
        dir: &Path,
        genesis: H256,
        signer: [u8; 32],
        database: Option<&[u8]>,
        finalized: u32,
        mut canonical: impl FnMut(u32) -> Result<H256>,
    ) -> Result<Self> {
        let directory_lock = File::open(dir).map_err(|e| e.to_string())?;
        directory_lock
            .try_lock()
            .map_err(|e| format!("validator journal is already in use or unavailable: {e}"))?;
        let prefix = format!("{:x}-{:x}-", genesis, H256(signer));
        let initial = Floor {
            genesis,
            signer,
            height: 0,
            hash: genesis,
        };
        let decode = |bytes: &[u8]| {
            Floor::decode_all(&mut &bytes[..])
                .map_err(|_| "invalid closed-journal checkpoint".to_string())
        };
        let file = dir.join(format!("{prefix}closed-v1"));
        let disk = match fs::read(file) {
            Ok(bytes) => Some(decode(&bytes)?),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        let database = database.map(decode).transpose()?;
        for f in [&disk, &database].into_iter().flatten() {
            if f.genesis != genesis
                || f.signer != signer
                || f.height > finalized
                || canonical(f.height)? != f.hash
            {
                return Err("closed-journal checkpoint conflicts with finalized chain; restore matching data".into());
            }
        }
        if database
            .as_ref()
            .is_some_and(|db| disk.as_ref().is_none_or(|f| f.height < db.height))
        {
            return Err("validator's closed-journal checkpoint is missing or older than its database witness".into());
        }
        // A file ahead of the DB is the safe crash point before obsolete files were removed.
        Ok(Self {
            dir: dir.to_owned(),
            directory_lock,
            prefix,
            floor: disk.unwrap_or(initial),
            needs_sync: true,
        })
    }

    pub(crate) fn before_vote(
        &mut self,
        ballot: u64,
        finalized: u32,
        mut canonical: impl FnMut(u32) -> Result<H256>,
        mut persist: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        if finalized < self.floor.height || ballot <= u64::from(finalized) {
            return Err(
                "checkpoint height is already closed or local finalized history moved backwards"
                    .into(),
            );
        }
        let eligible = finalized.saturating_sub(KEEP);
        if eligible.saturating_sub(self.floor.height) >= BATCH {
            let hash = canonical(eligible)?;
            self.floor.height = eligible;
            self.floor.hash = hash;
            self.needs_sync = true;
        }
        if !self.needs_sync {
            return Ok(());
        }
        let marker = self.dir.join(format!("{}closed-v1", self.prefix));
        let temp = marker.with_extension("pending");
        let bytes = self.floor.encode();
        // This order ensures a missing/old DB can never cause us to sign a deleted height.
        // Open exclusively. A left-over staging name can be unlinked and recreated under the
        // lifetime directory lock without ever truncating a symlink or unrelated hard link.
        match fs::remove_file(&temp) {
            Ok(()) => (),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => return Err(e.to_string()),
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(temp, marker).map_err(|e| e.to_string())?;
        self.directory_lock.sync_all().map_err(|e| e.to_string())?;
        persist(&bytes)?;
        for entry in fs::read_dir(&self.dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            if name
                .to_str()
                .and_then(|s| owned_slot(s, &self.prefix))
                .is_some_and(|height| height <= self.floor.height)
                && entry.file_type().map_err(|e| e.to_string())?.is_file()
            {
                fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
            }
        }
        self.directory_lock.sync_all().map_err(|e| e.to_string())?;
        self.needs_sync = false;
        Ok(())
    }
}

fn owned_slot(name: &str, prefix: &str) -> Option<u32> {
    let (number, kind) = name.strip_prefix(prefix)?.split_once('.')?;
    let height = number.parse::<u32>().ok()?;
    if number != height.to_string() {
        return None;
    }
    let known = matches!(
        kind,
        "checkpoint" | "checkpoint-lock" | "checkpoint-pending"
    ) || kind.split_once('.').is_some_and(|(anchor, ext)| {
        anchor.len() == 64
            && anchor
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && matches!(ext, "wish" | "wish-pending" | "tentative")
    });
    known.then_some(height)
}

#[cfg(test)]
mod tests;
