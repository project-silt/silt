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
}

/// Short display of a key hash.
pub fn short(kh: &H256) -> String {
    format!("0x{}…", hex::encode(&kh.as_bytes()[..6]))
}

#[cfg(test)]
mod tests {
    use super::*;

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
