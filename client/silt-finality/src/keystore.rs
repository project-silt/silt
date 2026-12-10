//! The seat keystore: ML-DSA-65 seeds stored one file per key.
//!
//! `sc_keystore::LocalKeystore` cannot hold ML-DSA keys (it names files after the full
//! public key, 3,904 hex characters, and only signs with classical schemes), so seats use
//! this small store: `<dir>/mldsa65-<hex(KeyHash)>.json` holding
//! `{ "scheme": 0, "seed": "0x…", "key_hash": "0x…" }`, file mode 0600, directory 0700.
//! Only seeds are stored; the public key is derived.

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use sp_core::H256;
use sp_silt_consensus::{KeyHash, SCHEME_MLDSA65, Signer};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Serialize, Deserialize)]
struct KeyFile {
    scheme: u8,
    seed: String,
    key_hash: String,
}

/// Seeds held by this node, by key hash.
pub struct SeatKeystore {
    dir: Option<PathBuf>,
    keys: RwLock<BTreeMap<KeyHash, Arc<Signer>>>,
}

fn parse_hex32(s: &str) -> Result<[u8; 32], String> {
    let raw = hex::decode(s.trim_start_matches("0x")).map_err(|e| e.to_string())?;
    <[u8; 32]>::try_from(raw.as_slice()).map_err(|_| "expected 32 bytes".to_string())
}

impl SeatKeystore {
    /// An in-memory keystore (dev mode, tests).
    pub fn in_memory() -> Self {
        Self { dir: None, keys: RwLock::new(BTreeMap::new()) }
    }

    /// Open (creating) a keystore directory and load every key in it.
    pub fn open(dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(|e| format!("seat keystore {}: {e}", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
        let store = Self { dir: Some(dir.to_path_buf()), keys: RwLock::new(BTreeMap::new()) };
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if !(name.starts_with("mldsa65-") && name.ends_with(".json")) {
                continue;
            }
            let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let file: KeyFile = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            if file.scheme != SCHEME_MLDSA65 {
                continue;
            }
            let signer = Signer::from_seed(parse_hex32(&file.seed)?);
            // Silt: the key's signing watermark (an unreadable one stops the node).
            crate::watermark::register(signer.key_hash(), crate::watermark::Watermark::open(dir, &signer.key_hash())?);
            store.keys.write().insert(signer.key_hash(), Arc::new(signer));
        }
        Ok(store)
    }

    /// Add an imported seed (written to disk if the keystore has a directory). It may have
    /// signed elsewhere, so without its watermark it signs nothing until a first-use floor
    /// (silt/NPOS.md 6.3). Returns its key hash.
    pub fn insert_seed(&self, seed: [u8; 32]) -> Result<KeyHash, String> {
        self.insert(seed, false)
    }

    /// Add a key that has never signed (a public dev key): its watermark starts at zero.
    pub fn insert_unused_seed(&self, seed: [u8; 32]) -> Result<KeyHash, String> {
        self.insert(seed, true)
    }

    fn insert(&self, seed: [u8; 32], unused: bool) -> Result<KeyHash, String> {
        let signer = Signer::from_seed(seed);
        let kh = signer.key_hash();
        if let Some(dir) = &self.dir {
            let path = dir.join(format!("mldsa65-{}.json", hex::encode(kh.as_bytes())));
            let body = serde_json::to_string_pretty(&KeyFile {
                scheme: SCHEME_MLDSA65,
                seed: format!("0x{}", hex::encode(seed)),
                key_hash: format!("0x{}", hex::encode(kh.as_bytes())),
            })
            .map_err(|e| e.to_string())?;
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&path).map_err(|e| e.to_string())?;
            f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
            if unused {
                crate::watermark::Watermark::create_unused(dir, &kh)?;
            }
            crate::watermark::register(kh, crate::watermark::Watermark::open(dir, &kh)?);
        }
        self.keys.write().insert(kh, Arc::new(signer));
        Ok(kh)
    }

    /// Generate a new seed from the OS RNG.
    pub fn generate(&self) -> Result<KeyHash, String> {
        let mut seed = [0u8; 32];
        use rand::RngCore;
        rand::rngs::OsRng.fill_bytes(&mut seed);
        self.insert(seed, true)
    }

    pub fn signer(&self, kh: &KeyHash) -> Option<Arc<Signer>> {
        self.keys.read().get(kh).cloned()
    }

    pub fn key_hashes(&self) -> Vec<KeyHash> {
        self.keys.read().keys().copied().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.read().is_empty()
    }

    /// Seat keys in the keystore directory that this process has not loaded: added after the
    /// node started (`seat-key generate`/`insert` by another process, add_key.sh). They are
    /// used only after a restart, which gives them the same doppelganger, watermark and
    /// first-use checks as every key found at start (silt/NPOS.md 6.3). Never loaded live.
    pub fn not_loaded_on_disk(&self) -> Vec<KeyHash> {
        let Some(dir) = &self.dir else { return Vec::new() };
        let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
        let loaded = self.keys.read();
        entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter_map(|name| {
                let hex_hash = name.strip_prefix("mldsa65-")?.strip_suffix(".json")?;
                let raw = hex::decode(hex_hash).ok()?;
                (raw.len() == 32).then(|| KeyHash::from_slice(&raw))
            })
            .filter(|kh| !loaded.contains_key(kh))
            .collect()
    }
}

/// Operator warnings about this node's seat keys (W6, A13 stage L, Dec 10): a validator node
/// whose elected seat's key was added after start, or that has no key at all, authors and
/// votes for nothing, and finality can stall without any other sign. `members` are the
/// committee seats (current and pending set) with their key hashes.
pub fn key_warnings(loaded: &[KeyHash], not_loaded: &[KeyHash], members: &[(u32, KeyHash)]) -> Vec<String> {
    let mut out = Vec::new();
    for (seat, kh) in members {
        if not_loaded.contains(kh) {
            out.push(format!(
                "elected as seat {seat}, but its key {} was added to the keystore after this node started: \
                 this node will not author or vote for it. Restart the node, then check the log shows \
                 'local voting seats [{seat}]'",
                short(kh)
            ));
        }
    }
    let idle: Vec<String> =
        not_loaded.iter().filter(|kh| !members.iter().any(|(_, m)| m == *kh)).map(short).collect();
    if !idle.is_empty() {
        out.push(format!(
            "seat key(s) {} were added to the keystore after this node started and are not in use; \
             restart the node to load them",
            idle.join(", ")
        ));
    }
    if loaded.is_empty() && not_loaded.is_empty() {
        out.push(
            "validator node with no seat key: this node will not author or vote. Insert the key \
             (`seat-key generate` or `insert`, then `Seats.set_validator_key`), restart, then check the \
             log shows 'local voting seats [N]'"
                .into(),
        );
    }
    out
}

/// Short display of a key hash.
pub fn short(kh: &H256) -> String {
    format!("0x{}…", hex::encode(&kh.as_bytes()[..6]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_added_after_start_are_reported_not_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let running = SeatKeystore::open(dir.path()).unwrap();
        // A validator node with no key at all.
        assert!(key_warnings(&running.key_hashes(), &running.not_loaded_on_disk(), &[])[0]
            .starts_with("validator node with no seat key"));
        // add_key.sh / `seat-key generate` writes a key while the node runs.
        let kh = SeatKeystore::open(dir.path()).unwrap().generate().unwrap();
        assert!(running.key_hashes().is_empty(), "never loaded live");
        assert_eq!(running.not_loaded_on_disk(), vec![kh]);
        // Elected with that key: the warning names the seat and says to restart.
        let w = key_warnings(&running.key_hashes(), &running.not_loaded_on_disk(), &[(3, kh)]);
        assert_eq!(w.len(), 1);
        assert!(w[0].starts_with("elected as seat 3") && w[0].contains("Restart") && w[0].contains("local voting seats [3]"));
        // Not elected yet: still told to restart.
        let w = key_warnings(&running.key_hashes(), &running.not_loaded_on_disk(), &[]);
        assert!(w[0].contains("restart the node to load them"));
        // After a restart the key is loaded and nothing is reported.
        let restarted = SeatKeystore::open(dir.path()).unwrap();
        assert!(restarted.not_loaded_on_disk().is_empty());
        assert!(key_warnings(&restarted.key_hashes(), &restarted.not_loaded_on_disk(), &[(3, kh)]).is_empty());
    }

    #[test]
    fn roundtrip_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let ks = SeatKeystore::open(dir.path()).unwrap();
        let kh = ks.insert_seed([5; 32]).unwrap();
        let again = SeatKeystore::open(dir.path()).unwrap();
        assert_eq!(again.key_hashes(), vec![kh]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let f = dir.path().join(format!("mldsa65-{}.json", hex::encode(kh.as_bytes())));
            assert_eq!(fs::metadata(f).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
