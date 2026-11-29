//! Locally verified finalized snapshots. No network RPC accepts a snapshot or voting watermark.
use super::*;
use sp_state_machine::backend::Backend;
use std::collections::BTreeMap;

#[derive(Encode, Decode, Clone)]
pub(super) struct Pin {
    pub header: Header,
    pub summary: Vec<u8>,
}
#[derive(Encode, Decode, Clone, PartialEq, Eq)]
pub(super) struct Anchor {
    height: u32,
    hash: H256,
    digest: H256,
}
#[derive(Encode, Decode)]
pub(super) struct Floor {
    genesis: [u8; 32],
    current: Anchor,
    previous: Option<Anchor>,
    observer_only: bool,
}
#[derive(Default)]
pub(super) struct Retention {
    depth: Option<u32>,
    bootstrap_limit: u32,
    pub base: u32,
    pub base_view: Option<u64>,
    pub pins: Vec<Pin>,
    pub floor: Option<Floor>,
    loaded: Option<Anchor>,
}
#[derive(Encode, Decode)]
struct Snapshot {
    genesis: [u8; 32],
    depth: u32,
    header: Header,
    view: Option<u64>,
    signers: Vec<String>,
    total_work: u64,
    pins: Vec<Pin>,
    entries: Vec<(Vec<u8>, Vec<u8>)>,
}

fn atomically_write(path: &Path, data: &[u8]) -> Result<()> {
    let staged = path.with_extension("new");
    let mut file = fs::File::create(&staged).map_err(|e| e.to_string())?;
    file.write_all(data)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    fs::rename(staged, path).map_err(|e| e.to_string())?;
    storage::indeterminate(
        fs::File::open(path.parent().expect("private directory")).and_then(|f| f.sync_all()),
    );
    Ok(())
}
fn optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

impl Chain {
    pub fn set_retention(&mut self, depth: u32, bootstrap_limit: Option<u32>) -> Result<()> {
        if !self.config.sessions || !(2..=65_536).contains(&depth) {
            return Err(
                "retained-history mode needs a session-enabled genesis and 2–65536 recent blocks"
                    .into(),
            );
        }
        let limit = bootstrap_limit.unwrap_or_else(|| self.bootstrap_limit().unwrap_or(4096));
        if limit == 0 {
            return Err("bootstrap history limit must be positive".into());
        }
        atomically_write(
            &self.directory.join("retention-policy.scale"),
            &(self.genesis, depth, limit).encode(),
        )?;
        self.retention.bootstrap_limit = limit;
        self.retention.depth = Some(depth);
        self.maybe_prune()
    }
    pub fn retention_depth(&self) -> Option<u32> {
        self.retention.depth
    }
    pub fn observer_only(&self) -> bool {
        self.retention
            .floor
            .as_ref()
            .is_some_and(|f| f.observer_only)
    }
    pub fn bootstrap_limit(&self) -> Option<u32> {
        self.retention.depth.map(|_| {
            if self.retention.bootstrap_limit == 0 {
                4096
            } else {
                self.retention.bootstrap_limit
            }
        })
    }
    pub fn history_base(&self) -> u32 {
        self.retention.base
    }
    pub fn history_info(&self) -> Value {
        json!({"depth":self.retention.depth, "bootstrapBlockLimit":self.bootstrap_limit(), "assistedObserverOnly":self.observer_only(), "oldestState":self.retention.base,
               "inMemoryStates":self.states.len(), "retainedBodies":self.blocks.len(),
               "pinnedHeaders":self.retention.pins.len(),
               "signingFloor":self.retention.floor.as_ref().map(|f|f.current.height)})
    }
    fn floor_file(&self) -> PathBuf {
        self.votes_dir().join("verified-retention-floor.scale")
    }
    fn snapshot_file(&self) -> PathBuf {
        self.directory.join("verified-state.scale")
    }
    pub(super) fn load_retained_state(&mut self) -> Result<()> {
        let assisted = optional(&self.directory.join("assisted-observer.scale"))?;
        if let Some(bytes) = optional(&self.directory.join("retention-policy.scale"))? {
            let (genesis, depth, limit) =
                <([u8; 32], u32, u32)>::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())?;
            if genesis != self.genesis
                || !(2..=65_536).contains(&depth)
                || limit == 0
                || !self.config.sessions
            {
                return Err("invalid local retained history configuration".into());
            }
            self.retention.depth = Some(depth);
            self.retention.bootstrap_limit = limit;
        }
        if let Some(bytes) = optional(&self.floor_file())? {
            let floor = Floor::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())?;
            if floor.genesis != self.genesis
                || !self.config.sessions
                || floor.observer_only != assisted.is_some()
            {
                return Err("local signing history belongs to a different genesis".into());
            }
            self.retention.floor = Some(floor);
        }
        if let Some(bytes) = assisted {
            let (genesis, _, _, _) = <([u8; 32], u32, H256, H256)>::decode_all(&mut &bytes[..])
                .map_err(|e| e.to_string())?;
            if genesis != self.genesis || !self.observer_only() {
                return Err("missing assisted observer restrictions".into());
            }
        }
        let Some(bytes) = optional(&self.snapshot_file())? else {
            return Ok(());
        };
        let floor = self
            .retention
            .floor
            .as_ref()
            .ok_or("missing signer watermark for the retained state")?;
        let digest = BlakeTwo256::hash(&bytes);
        let anchor = std::iter::once(&floor.current)
            .chain(floor.previous.as_ref())
            .find(|a| a.digest == digest)
            .ok_or("retained state differs from the verified local checkpoint")?
            .clone();
        let snap = Snapshot::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())?;
        if snap.genesis != self.genesis
            || snap.header.hash() != anchor.hash
            || *snap.header.number() != anchor.height
        {
            return Err("invalid retained checkpoint header".into());
        }
        let top: BTreeMap<_, _> = snap.entries.into_iter().collect();
        let trie = Trie::from((
            sp_core::storage::Storage {
                top,
                children_default: Default::default(),
            },
            VERSION,
        ));
        if trie.root() != snap.header.state_root() {
            return Err("retained state root does not match its header".into());
        }
        let ledger = read_state(&trie);
        if !ledger.pos_active || ledger.height != anchor.height {
            return Err("invalid retained consensus phase".into());
        }
        self.retention.depth = self.retention.depth.or(Some(snap.depth));
        self.retention.base = anchor.height;
        self.retention.loaded = Some(anchor);
        self.retention.base_view = snap.view;
        self.retention.pins = snap.pins;
        self.states = vec![State {
            header: snap.header,
            trie,
            ledger,
            signers: snap.signers,
            total_work: snap.total_work,
            stamp: None,
            projected_election: Default::default(),
        }];
        if !self.launch_anchor_matches() {
            return Err("retained state requires its original launch manifest".into());
        }
        Ok(())
    }

    pub fn check_signing_floor(&self) -> Result<()> {
        if let Some(f) = &self.retention.floor {
            if self.header(f.current.height).map(|h| h.hash()) != Some(f.current.hash) {
                return Err("restore the canonical history matching the local signing watermark before signing".into());
            }
        }
        Ok(())
    }
    pub fn export_observer_checkpoint(
        &self,
        height: u32,
        depth: u32,
        path: &Path,
    ) -> Result<Value> {
        if self.observer_only() || !(2..=65_536).contains(&depth) {
            return Err(
                "export requires a locally verified chain and a valid retention window".into(),
            );
        }
        let snap = self.snapshot(height, depth)?;
        let bytes = snap.encode();
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        output
            .write_all(&bytes)
            .and_then(|_| output.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(
            json!({"genesis":hex::encode(self.genesis),"height":height,"hash":hex::encode(snap.header.hash()),
            "snapshot_blake2_256":hex::encode(BlakeTwo256::hash(&bytes)),"bytes":bytes.len()}),
        )
    }
    pub fn import_observer_checkpoint(
        &mut self,
        bytes: &[u8],
        height: u32,
        hash: H256,
        digest: H256,
    ) -> Result<()> {
        if self.height() != 0
            || self.retention.floor.is_some()
            || BlakeTwo256::hash(bytes) != digest
        {
            return Err(
                "checkpoint digest differs from the reviewed file, or node home is in use".into(),
            );
        }
        let snap = Snapshot::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())?;
        if !self.config.sessions
            || snap.genesis != self.genesis
            || *snap.header.number() != height
            || snap.header.hash() != hash
            || !(2..=65_536).contains(&snap.depth)
        {
            return Err(
                "checkpoint does not match the independently pinned finalized hash and genesis"
                    .into(),
            );
        }
        let anchor = Anchor {
            height,
            hash,
            digest,
        };
        let floor = Floor {
            genesis: self.genesis,
            current: anchor,
            previous: None,
            observer_only: true,
        };
        atomically_write(
            &self.directory.join("assisted-observer.scale"),
            &(self.genesis, height, hash, digest).encode(),
        )?;
        atomically_write(&self.floor_file(), &floor.encode())?;
        atomically_write(&self.snapshot_file(), bytes)?;
        self.load_retained_state()?;
        self.store.install_observer_tip(height, hash)?;
        self.trust_finalized(height, hash)?;
        self.check_signing_floor()
    }
    fn pin_samples(&self) -> Result<Vec<Pin>> {
        let mut heights = vec![
            0,
            self.first_election_height().ok_or("missing election")?,
            self.snapshot_height(),
            self.terminal_height(),
            self.terminal_height() + 1,
        ];
        if let Some((h, _)) = self.trusted {
            heights.push(h);
        }
        heights.sort_unstable();
        heights.dedup();
        heights
            .into_iter()
            .map(|h| {
                Ok(Pin {
                    header: self.header(h).ok_or("historical pin unavailable")?,
                    summary: serde_json::to_vec(&self.summary(h)?).map_err(|e| e.to_string())?,
                })
            })
            .collect()
    }
    fn snapshot(&self, base: u32, depth: u32) -> Result<Snapshot> {
        if !self.config.sessions || base > self.finalized() || !self.state(base)?.ledger.pos_active
        {
            return Err("snapshot requires a finalized session-enabled staking block".into());
        }
        let state = self.state(base)?;
        let entries = state
            .trie
            .pairs(Default::default())
            .map_err(|e| e.to_string())?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        if entries
            .iter()
            .any(|(k, _)| k.starts_with(b":child_storage:"))
        {
            return Err("retained-state format does not support child tries".into());
        }
        let view = self.summary(base)?["checkpointView"].as_u64();
        Ok(Snapshot {
            genesis: self.genesis,
            depth,
            header: state.header.clone(),
            signers: state.signers.clone(),
            total_work: state.total_work,
            view,
            pins: self.pin_samples()?,
            entries,
        })
    }
    pub(super) fn maybe_prune(&mut self) -> Result<()> {
        let Some(depth) = self.retention.depth else {
            return Ok(());
        };
        if !self.transaction_pos()
            || self
                .height()
                .saturating_sub(self.retention.base.max(self.terminal_height() + 1))
                < 2 * depth
        {
            return Ok(());
        }
        let base = self.height() - depth;
        if self
            .retention
            .floor
            .as_ref()
            .is_some_and(|f| base < f.current.height)
        {
            return Ok(());
        }
        let snap = self.snapshot(base, depth)?;
        let view = snap.view;
        let bytes = snap.encode();
        let anchor = Anchor {
            height: base,
            hash: snap.header.hash(),
            digest: BlakeTwo256::hash(&bytes),
        };
        let floor = Floor {
            genesis: self.genesis,
            current: anchor.clone(),
            previous: self.retention.loaded.clone(),
            observer_only: self.observer_only(),
        };
        // Publish the anti-rollback watermark before removing any old record.
        // A crash may leave either the previous snapshot plus its journal, or
        // the new snapshot. Both were verified here and both replay to the watermark.
        atomically_write(&self.floor_file(), &floor.encode())?;
        self.retention.floor = Some(floor);
        atomically_write(&self.snapshot_file(), &bytes)?;
        let start = self.retention.base;
        let count = (base - start) as usize;
        self.states.drain(..count);
        self.blocks.drain(..count);
        self.retention.base = base;
        self.retention.base_view = view;
        self.retention.loaded = Some(anchor);
        self.retention.pins = snap.pins;
        self.store.discard_prefix(base, start == 0)?;
        self.discard_old_votes(base)
    }
    fn discard_old_votes(&self, base: u32) -> Result<()> {
        let tag = format!("{}-", hex::encode(self.genesis));
        let hash = |s: &str| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit());
        for entry in fs::read_dir(self.votes_dir()).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let height = if let Some(tail) = name.strip_prefix("candidate-pos-") {
                tail.strip_suffix(".scale")
                    .and_then(|s| s.split_once('-'))
                    .filter(|(_, h)| hash(h))
                    .and_then(|(n, _)| n.parse::<u32>().ok())
            } else if let Some(tail) = name.strip_prefix(&tag) {
                tail.split_once('-')
                    .filter(|(account, _)| hash(account))
                    .and_then(|(_, v)| v.split_once('.'))
                    .filter(|(_, v)| {
                        *v == "checkpoint" || v.strip_suffix(".wish").is_some_and(hash)
                    })
                    .and_then(|(s, _)| s.parse::<u32>().ok())
            } else {
                None
            };
            if height.is_some_and(|h| h <= base) {
                fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
    pub(super) fn append_retained(
        &mut self,
        common: u32,
        expected: &str,
        suffix: Vec<Envelope>,
        extra_proof: bool,
    ) -> Result<()> {
        let old = self.height();
        if extra_proof
            || common != old
            || suffix.is_empty()
            || hex::encode(self.state(old)?.header.hash()) != expected
        {
            return Err("a retained staking node can only extend its finalized head".into());
        }
        let count = self.blocks.len();
        let result = (|| {
            for block in suffix {
                if *block.header.number()
                    != self.height().checked_add(1).ok_or("height overflow")?
                {
                    return Err("nonconsecutive finalized suffix".into());
                }
                let state = self.verify(&block)?;
                self.states.push(state);
                self.blocks.push(block);
            }
            self.verify_trust()?;
            let pending = self.valid_pool(self.pending.iter())?;
            self.store
                .save(self, old as usize, &self.blocks[count..], &pending, false)?;
            self.pending = pending;
            Ok(())
        })();
        if let Err(e) = result {
            self.blocks.truncate(count);
            self.states.truncate(count + 1);
            return Err(e);
        }
        self.maybe_prune()
    }
}
