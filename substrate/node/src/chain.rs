use codec::{Decode, DecodeAll, Encode};
use serde_json::{json, Value};
use silt_consensus::checkpoint::{
    self, Certificate, Committee, Instance, Ratification, RatificationCertificate,
};
use silt_consensus::{
    check_certificate, check_work, mine_nonce_while, Account, Proposal, Signer, Vote,
};
use silt_runtime::{Action, Genesis, Payload, SignedTx, Status};
use sp_core::{storage::StateVersion, Blake2Hasher, H256};
use sp_runtime::{
    generic::{Digest, DigestItem, Header as GenericHeader},
    traits::{BlakeTwo256, Hash as _, Header as _},
};
use sp_state_machine::{Ext, InMemoryBackend, OverlayedChanges};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, String>;
pub type Header = GenericHeader<u32, BlakeTwo256>;
mod bootstrap;
mod pool;
mod pow_timing;
mod readiness;
mod retention;
mod storage;
mod trust;
pub use bootstrap::{BootstrapWork, RatificationRequest, NEEDS_RATIFICATION};
type Trie = InMemoryBackend<Blake2Hasher>;
const VERSION: StateVersion = StateVersion::V1;

#[derive(Clone, Encode, Decode)]
pub struct Envelope {
    pub(super) header: Header,
    body: Payload,
    justification: Vec<Vote>,
    checkpoint: Option<Certificate>,
}

pub struct MiningJob {
    proposal: Proposal,
    header: Header,
    body: Payload,
    difficulty: u32,
}

impl MiningJob {
    pub fn search(&self, current: impl FnMut() -> bool) -> Option<u64> {
        let p = &self.proposal;
        mine_nonce_while(
            &p.genesis,
            &p.parent,
            p.height,
            &p.hash,
            self.difficulty,
            current,
        )
    }
}

struct State {
    header: Header,
    stamp: Option<pow_timing::Stamp>,
    total_work: u64,
    trie: Trie,
    ledger: Status,
    signers: Vec<String>,
    projected_election: std::sync::OnceLock<Result<(usize, u64)>>,
}

/// Only the certified predecessor may authorize the next step. The voting
/// weights for the election block itself always come from the older election.
#[derive(Clone, Copy)]
struct BallotSlot {
    height: u32,
    anchor: u32,
    electorate: u32,
    mined: bool,
}

pub struct Chain {
    pub config: Genesis,
    pub genesis: [u8; 32],
    states: Vec<State>,
    blocks: Vec<Envelope>,
    directory: PathBuf,
    _lock: fs::File,
    store: storage::Store,
    trusted: Option<(u32, H256)>,
    launch_anchor: Option<(u32, H256)>,
    pending: Vec<SignedTx>,
    retained_work: Option<BootstrapWork>,
    retention: retention::Retention,
}

fn read_state(trie: &Trie) -> Status {
    let mut overlay = OverlayedChanges::default();
    let mut ext = Ext::new(&mut overlay, trie, None, VERSION);
    sp_externalities::set_and_run_with_externalities(&mut ext, silt_runtime::status)
}

fn execute(
    trie: &Trie,
    genesis: &[u8; 32],
    parent: H256,
    height: u32,
    body: &Payload,
) -> Result<Trie> {
    let mut overlay = OverlayedChanges::default();
    let mut ext = Ext::new(&mut overlay, trie, None, VERSION);
    let built = sp_externalities::set_and_run_with_externalities(&mut ext, || {
        silt_runtime::apply_block(genesis, parent.as_fixed_bytes(), height, body)
    })?;
    let changes = overlay.drain_storage_changes(trie, VERSION)?;
    if *built.state_root() != changes.transaction_storage_root
        || *built.extrinsics_root() != extrinsics_root(body)
        || *built.number() != height
        || *built.parent_hash() != parent
        || !built.digest().logs.is_empty()
    {
        return Err("FRAME finalized a different pre-seal header".into());
    }
    Ok(trie.update_backend(changes.transaction_storage_root, changes.transaction))
}

fn extrinsics_root(body: &Payload) -> H256 {
    BlakeTwo256::ordered_trie_root(vec![body.encode()], VERSION)
}

impl Chain {
    pub fn open(config: Genesis, directory: &Path) -> Result<Self> {
        Self::open_with_launch_anchor(config, directory, None, None)
    }

    pub fn open_with_launch_anchor(
        config: Genesis,
        directory: &Path,
        launch_anchor: Option<(u32, H256)>,
        expected_genesis: Option<[u8; 32]>,
    ) -> Result<Self> {
        fs::create_dir_all(directory).map_err(|e| e.to_string())?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join("LOCK"))
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|_| "data directory already locked".to_string())?;
        fs::create_dir_all(directory.join("votes")).map_err(|e| e.to_string())?;
        let storage = silt_runtime::genesis_storage(&config)?;
        let trie = Trie::from((storage, VERSION));
        let header = Header::new(
            0,
            BlakeTwo256::ordered_trie_root(Vec::new(), VERSION),
            *trie.root(),
            H256::zero(),
            Digest::default(),
        );
        let genesis = header.hash().0;
        if expected_genesis.is_some_and(|expected| expected != genesis) {
            return Err("launch manifest belongs to a different genesis".into());
        }
        let state = State {
            ledger: read_state(&trie),
            stamp: None,
            total_work: 0,
            header,
            trie,
            signers: vec![],
            projected_election: Default::default(),
        };
        let mut chain = Self {
            config,
            genesis,
            states: vec![state],
            blocks: vec![],
            directory: directory.to_owned(),
            _lock: lock,
            store: storage::Store::default(),
            trusted: None,
            launch_anchor: None,
            pending: vec![],
            retained_work: None,
            retention: Default::default(),
        };
        chain.load_launch_anchor()?;
        let saved_launch = chain.launch_anchor;
        if let Some((height, hash)) = launch_anchor {
            chain.check_launch_parameters(height, hash)?;
            if saved_launch.is_some_and(|pin| pin != (height, hash)) {
                return Err("this data directory is committed to another launch anchor".into());
            }
            // Replay needs the candidate anchor to verify historical certificates.
            // Publish it only after checking the database genesis and history.
            chain.launch_anchor = launch_anchor;
        }
        chain.load_retained_state()?;
        if let Some((blocks, retained, pending)) = chain.store.load(
            directory,
            genesis,
            chain.config.pow_bootstrap_recovery,
            chain.retention.base,
            chain.states[0].header.hash(),
        )? {
            for block in blocks {
                if *block.header.number() != chain.height() + 1 {
                    return Err("journal heights are not consecutive".into());
                }
                let state = chain.verify(&block)?;
                chain.states.push(state);
                chain.blocks.push(block);
            }
            if let Some(proof) = retained {
                if chain.finalized() == 0 {
                    return Err("detached work requires a certified bootstrap".into());
                }
                chain.verify_bootstrap_work(&proof)?;
                chain.retained_work = Some(proof);
            }
            chain.pending = chain.valid_pool(pending.iter())?;
        } else {
            if chain.retention.floor.is_some() {
                return Err("missing database for the local finalized retention checkpoint".into());
            }
            chain.store.save(&chain, 0, &[], &[], false)?;
        }
        chain.check_signing_floor()?;
        if chain.retention.base > 0 {
            chain.store.discard_prefix(chain.retention.base, false)?;
        }
        chain.load_trust()?;
        if let Some((height, hash)) = launch_anchor.filter(|_| saved_launch.is_none()) {
            chain.launch_anchor = None;
            chain.install_launch_anchor(height, hash)?;
        }
        Ok(chain)
    }

    pub fn height(&self) -> u32 {
        self.retention.base + self.blocks.len() as u32
    }
    pub fn header(&self, h: u32) -> Option<Header> {
        self.state(h).ok().map(|s| s.header.clone()).or_else(|| {
            self.retention
                .pins
                .iter()
                .find(|p| *p.header.number() == h)
                .map(|p| p.header.clone())
        })
    }
    pub fn header_by_hash(&self, hash: H256) -> Option<Header> {
        self.states
            .iter()
            .rev()
            .map(|s| &s.header)
            .chain(self.retention.pins.iter().map(|p| &p.header))
            .find(|header| header.hash() == hash)
            .cloned()
    }
    pub fn finalized(&self) -> u32 {
        if self.pos_active() {
            self.height()
        } else {
            self.mining_slots()
                .into_iter()
                .flatten()
                .rev()
                .find(|s| self.has_certificate(s.height))
                .map_or(0, |s| s.height)
        }
    }
    pub fn pos_active(&self) -> bool {
        self.states.last().expect("genesis").ledger.pos_active
    }
    pub fn transaction_pos(&self) -> bool {
        self.config.economy && self.pos_active()
    }
    pub fn pool_open(&self) -> bool {
        self.config.economy || !self.pos_active()
    }
    /// V6 derives the election from executed bonds, never from a peer's advertised height.
    pub fn first_election_height(&self) -> Option<u32> {
        if self.config.anchored_launch {
            self.states.last().expect("genesis").ledger.first_election
        } else {
            (self.config.bootstrap_height != 0).then_some(self.config.bootstrap_height)
        }
    }
    fn election_delay(&self) -> u32 {
        if self.config.anchored_launch {
            let earliest = self
                .first_election_height()
                .unwrap_or(self.height().saturating_add(1));
            earliest.saturating_sub(self.config.bootstrap_height)
        } else {
            0
        }
    }
    pub fn snapshot_height(&self) -> u32 {
        self.config
            .snapshot_height
            .saturating_add(self.election_delay())
    }
    pub fn terminal_height(&self) -> u32 {
        self.config.pow_blocks.saturating_add(self.election_delay())
    }
    /// A locator diverging below this height cannot be imported, even if it claims a certificate.
    pub fn required_prefix(&self) -> u32 {
        if self.config.pow_bootstrap_recovery || self.config.anchored_launch {
            return self.finalized();
        }
        let (pin_at, anchor) = if self.config.bootstrap_height == 0 {
            (self.config.pow_blocks, self.config.snapshot_height)
        } else {
            (
                self.config.bootstrap_height + 2,
                self.config.bootstrap_height,
            )
        };
        self.finalized()
            .max(if self.height() >= pin_at { anchor } else { 0 })
    }
    fn has_certificate(&self, h: u32) -> bool {
        self.blocks
            .get(h as usize - 1)
            .is_some_and(|b| b.checkpoint.is_some())
    }
    fn mining_slots(&self) -> Option<[BallotSlot; 3]> {
        let boot = self
            .config
            .bootstrap_height
            .saturating_add(self.election_delay());
        let snapshot = self.snapshot_height();
        let terminal = self.terminal_height();
        (boot != 0).then(|| {
            [
                BallotSlot {
                    height: boot.saturating_add(2),
                    anchor: boot,
                    electorate: boot,
                    mined: true,
                },
                BallotSlot {
                    height: snapshot,
                    anchor: boot.saturating_add(2),
                    electorate: boot,
                    mined: true,
                },
                BallotSlot {
                    height: terminal,
                    anchor: snapshot,
                    electorate: snapshot,
                    mined: true,
                },
            ]
        })
    }
    fn next_slot(&self) -> BallotSlot {
        if self.transaction_pos() {
            let parent = self.height();
            return BallotSlot {
                height: parent.saturating_add(1),
                anchor: parent,
                electorate: parent,
                mined: false,
            };
        }
        if let Some(slots) = self.mining_slots() {
            if let Some(slot) = slots.into_iter().find(|s| !self.has_certificate(s.height)) {
                return slot;
            }
        }
        BallotSlot {
            height: self.terminal_height().saturating_add(1),
            anchor: if self.config.bootstrap_height == 0 {
                self.snapshot_height()
            } else {
                self.terminal_height()
            },
            electorate: self.snapshot_height(),
            mined: false,
        }
    }
    pub fn next_work_checkpoint(&self) -> Option<u32> {
        let slot = self.next_slot();
        slot.mined.then_some(slot.height)
    }
    pub fn bootstrap_ballot(&self) -> bool {
        self.config.pow_bootstrap_recovery
            && self.next_work_checkpoint() == Some(self.config.bootstrap_height + 2)
    }
    pub fn hashes(&self) -> Vec<String> {
        if self.retention.base > 0 {
            return vec![];
        }
        self.states
            .iter()
            .map(|s| hex::encode(s.header.hash()))
            .collect()
    }
    pub fn blocks_after(&self, height: u32, hash: H256) -> Result<&[Envelope]> {
        if self.state(height)?.header.hash() != hash {
            return Err("sync parent changed".into());
        }
        Ok(&self.blocks[(height - self.retention.base) as usize..])
    }
    pub fn wire(&self, h: u32) -> Result<String> {
        self.blocks
            .get(
                h.checked_sub(self.retention.base)
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("block body unavailable here; use an archive peer")?
                    as usize,
            )
            .map(|b| hex::encode(b.encode()))
            .ok_or("unknown block".into())
    }
    fn state(&self, h: u32) -> Result<&State> {
        let i = h
            .checked_sub(self.retention.base)
            .ok_or("historical state pruned; use an archive peer")?;
        self.states.get(i as usize).ok_or("unknown height".into())
    }
    pub fn summary(&self, h: u32) -> Result<Value> {
        if h < self.retention.base {
            let sample = self
                .retention
                .pins
                .iter()
                .find(|p| *p.header.number() == h)
                .ok_or("historical state pruned; use an archive peer")?;
            return serde_json::from_slice(&sample.summary).map_err(|e| e.to_string());
        }
        let state = self.state(h)?;
        let ledger = &state.ledger;
        let first = self.terminal_height().saturating_add(1);
        let pos = ledger.pos_active;
        let first_hash = if pos {
            Some(hex::encode(
                self.header(first).ok_or("missing handoff header")?.hash(),
            ))
        } else {
            None
        };
        let committee: Vec<_> = ledger
            .committee
            .iter()
            .map(|(a, s)| json!({"account":hex::encode(a),"stake":s}))
            .collect();
        let accounted = ledger.balances.iter().map(|x| x.1).sum::<u64>()
            + ledger.bonds.iter().map(|x| x.1).sum::<u64>()
            + ledger.nominations.iter().map(|x| x.1).sum::<u64>()
            + ledger.immature.iter().map(|x| x.2).sum::<u64>();
        let existing = if self.config.economy {
            ledger
                .pow_issued
                .checked_add(ledger.pos_issued)
                .and_then(|issued| issued.checked_sub(ledger.native_burned))
                .ok_or("invalid SILT supply")?
        } else {
            accounted
        };
        let mut summary = json!({"height":h,"hash":hex::encode(state.header.hash()),"parent":hex::encode(state.header.parent_hash()),
            "stateRoot":hex::encode(state.header.state_root()),"extrinsicsRoot":hex::encode(state.header.extrinsics_root()),
            "genesis":hex::encode(self.genesis),"powIssued":ledger.pow_issued,"posIssued":ledger.pos_issued,
            "existing":existing,"phase":if pos {"pos"}else{"pow"},
            "kind":if h==0{"genesis"}else if pos{"pos"}else{"pow"},"handoffHeight":if pos{Some(first)}else{None},
            "handoffHash":first_hash,"terminalPowHash":ledger.terminal_pow_hash.map(hex::encode),
            "committee":committee,"ledger":ledger,"signers":state.signers,
            "checkpointView":h.checked_sub(self.retention.base+1).and_then(|i|self.blocks.get(i as usize)).and_then(|b|b.checkpoint.as_ref()).map(|c|c.prepared.view).or_else(||(h==self.retention.base).then_some(self.retention.base_view).flatten())});
        if self.config.mining_start_ms != 0 {
            summary["cumulativeWork"] = json!(state.total_work);
            if let Some(stamp) = state.stamp {
                summary["miningTimestampMs"] = json!(stamp.ms);
                summary["miningDifficulty"] = json!(stamp.difficulty);
            }
        }
        Ok(summary)
    }
    pub fn subnet_page(&self, height: u32, limit: u32, after: &str) -> Result<Value> {
        if height > self.finalized() {
            return Err("registry lookup requires a finalized height".into());
        }
        let cursor = if after == "-" {
            None
        } else {
            Some(Self::ticker(after)?)
        };
        self.read_economy(height, || {
            silt_runtime::subnets::page(cursor.as_ref(), limit)
        })
    }
    fn ticker(text: &str) -> Result<silt_runtime::subnets::AssetId> {
        text.as_bytes()
            .to_vec()
            .try_into()
            .map_err(|_| "invalid subnet ticker".into())
    }
    pub fn holding(&self, height: u32, ticker: &str, actor: Account) -> Result<Value> {
        if height > self.finalized() {
            return Err("holding lookup requires a finalized height".into());
        }
        let id = Self::ticker(ticker)?;
        self.read_economy(height, || {
            let subnet = silt_runtime::subnets::get(&id).ok_or("unknown subnet")?;
            Ok(
                json!({"height":height,"asset":ticker,"account":hex::encode(actor),"subnet":subnet,
                "balance":silt_runtime::subnets::balance(&id,&actor),
                "registeredMiner":silt_runtime::subnets::admitted(&id,&actor)}),
            )
        })
    }
    pub fn economy_snapshot(&self, height: u32) -> Result<Value> {
        self.read_economy(height, silt_runtime::economy::snapshot)
    }
    pub fn preflight(
        &self,
        height: u32,
        actor: Account,
        action: silt_runtime::Action,
    ) -> Result<Value> {
        if height > self.finalized() {
            return Err("preflight requires finalized state".into());
        }
        self.read_economy(height, || {
            crate::wallet::preflight::describe(self.genesis, height, actor, &action)
        })
    }
    pub fn fee_quote(&self, asset: &str, actor: Account, min_price: u64) -> Result<Value> {
        let asset = asset
            .as_bytes()
            .to_vec()
            .try_into()
            .map_err(|_| "invalid subnet ticker")?;
        self.read_economy(self.height(), || {
            silt_runtime::market::quote_book_fee(&actor, &asset, min_price, silt_runtime::BASE_FEE)
        })
    }
    fn read_economy<T: serde::Serialize>(
        &self,
        height: u32,
        f: impl FnOnce() -> Result<T>,
    ) -> Result<Value> {
        if !self.config.economy {
            return Err("economic state requires a v7 chain".into());
        }
        let state = self.state(height)?;
        let mut overlay = OverlayedChanges::default();
        let mut ext = Ext::new(&mut overlay, &state.trie, None, VERSION);
        sp_externalities::set_and_run_with_externalities(&mut ext, || {
            serde_json::to_value(f()?).map_err(|e| e.to_string())
        })
    }
    fn build(&self, parent_height: u32, body: &Payload) -> Result<State> {
        let parent = self.state(parent_height)?;
        let height = parent_height.checked_add(1).ok_or("height overflow")?;
        if matches!(body, Payload::Pow { .. })
            && self.bootstrap_limit().is_some_and(|limit| height > limit)
        {
            return Err("bootstrap history ceiling reached; continue on an archive node or import a reviewed observer checkpoint".into());
        }
        let trie = execute(
            &parent.trie,
            &self.genesis,
            parent.header.hash(),
            height,
            body,
        )?;
        let header = Header::new(
            height,
            extrinsics_root(body),
            *trie.root(),
            parent.header.hash(),
            Digest::default(),
        );
        Ok(State {
            stamp: None,
            total_work: parent.total_work,
            projected_election: Default::default(),
            ledger: read_state(&trie),
            header,
            trie,
            signers: vec![],
        })
    }
    fn verify(&self, b: &Envelope) -> Result<State> {
        let h = *b.header.number();
        if h == 0 || h > self.height() + 1 {
            return Err("non-consecutive height".into());
        }
        let parent = self.state(h - 1)?;
        if b.header.parent_hash() != &parent.header.hash() {
            return Err("parent mismatch".into());
        }
        let mut state = self.build(h - 1, &b.body)?;
        match &b.body {
            Payload::Pow { .. } => {
                if !b.justification.is_empty() {
                    return Err("unexpected PoW justification".into());
                }
                self.verify_mining_header(&mut state, &b.header)?;
                if let Some(cert) = &b.checkpoint {
                    let slot = self.next_slot();
                    if !slot.mined
                        || slot.height != h
                        || self.proposal(&state.header) != cert.prepared.value
                    {
                        return Err(
                            "wrong mined checkpoint or missing predecessor certificate".into()
                        );
                    }
                    state.signers = self.commit_signers(cert)?;
                }
            }
            Payload::Pos | Payload::PosTransactions { .. } => {
                let p = self.proposal(&state.header);
                if matches!(b.body, Payload::PosTransactions { .. })
                    != (self.config.economy && parent.ledger.pos_active)
                {
                    return Err("unexpected PoS block body for this phase".into());
                }
                if !parent.ledger.pos_active || self.config.economy {
                    let cert = b
                        .checkpoint
                        .as_ref()
                        .ok_or("missing checkpoint commit certificate")?;
                    if self.next_slot().mined
                        || !b.justification.is_empty()
                        || cert.prepared.value != p
                    {
                        return Err("wrong checkpoint choice or justification".into());
                    }
                    state.signers = self.commit_signers(cert)?;
                } else {
                    if b.checkpoint.is_some() {
                        return Err("checkpoint certificate repeated".into());
                    }
                    check_certificate(&p, &parent.ledger.committee, 1, 0, &b.justification)?;
                    for vote in &b.justification {
                        state
                            .signers
                            .push(hex::encode(silt_consensus::verify_vote(&p, vote)?));
                    }
                }
            }
        }
        if state.header != b.header {
            return Err("executed header, state root, or extrinsics root mismatch".into());
        }
        Ok(state)
    }
    fn proposal(&self, h: &Header) -> Proposal {
        Proposal {
            genesis: self.genesis,
            parent: h.parent_hash().0,
            height: u64::from(*h.number()),
            hash: h.hash().0,
        }
    }
    fn candidate(&self) -> Result<State> {
        let tip = self.states.last().expect("genesis");
        if self.height() < self.terminal_height() {
            return Err("before handoff height".into());
        }
        let anchor = if tip.ledger.pos_active {
            self.height()
        } else {
            self.terminal_height()
        };
        self.build(anchor, &self.candidate_body())
    }
    fn candidate_body(&self) -> Payload {
        if self.transaction_pos() {
            Payload::PosTransactions {
                txs: self.pending.clone(),
            }
        } else {
            Payload::Pos
        }
    }
    pub fn next_proposal(&self) -> Result<Proposal> {
        let slot = self.next_slot();
        if slot.mined {
            return Ok(self.proposal(&self.state(slot.height)?.header));
        }
        Ok(self.proposal(&self.candidate()?.header))
    }
    // Snapshot the exact bytes before network I/O. A newly gossiped transaction
    // can change the preferred local candidate without invalidating this one.
    pub fn ballot_proposal(&self) -> Result<(Proposal, Option<Envelope>)> {
        if self.transaction_pos() {
            let body = self.candidate_body();
            let header = self.build(self.height(), &body)?.header;
            Ok((
                self.proposal(&header),
                Some(Envelope {
                    header,
                    body,
                    justification: vec![],
                    checkpoint: None,
                }),
            ))
        } else {
            Ok((self.next_proposal()?, None))
        }
    }
    pub fn prefers_initial(&self, value: &Proposal, branch: &[Envelope]) -> Result<bool> {
        if self.transaction_pos() {
            // check_value separately recomputes the proposed header and state.
            return Ok(matches!(branch, [candidate] if matches!(
                &candidate.body, Payload::PosTransactions { txs } if txs == &self.pending
            )));
        }
        Ok(self.next_proposal()? == *value)
    }
    pub fn vote(&self, signer: &Signer, p: &Proposal) -> Result<Vote> {
        if !self.pos_active() || self.config.economy {
            return Err("this PoS block requires checkpoint ballots".into());
        }
        if &self.next_proposal()? != p {
            return Err("proposal differs from local canonical candidate".into());
        }
        let parent = self.state((p.height - 1) as u32)?;
        if !parent
            .ledger
            .committee
            .iter()
            .any(|(a, _)| *a == signer.account())
        {
            return Err("not elected".into());
        }
        signer
            .sign_vote(&self.directory.join("votes"), p)
            .map_err(|e| e.to_string())
    }
    pub fn votes_dir(&self) -> PathBuf {
        self.directory.join("votes")
    }

    pub fn instance(&self) -> Result<Instance> {
        self.check_launch_permission()?;
        let slot = self.next_slot();
        Ok(Instance {
            genesis: self.genesis,
            anchor: self.state(slot.anchor)?.header.hash().0,
            height: u64::from(slot.height),
        })
    }

    pub fn electorate(&self) -> Result<Committee<'_>> {
        Ok(Committee {
            equal_votes: false,
            members: &self.state(self.next_slot().electorate)?.ledger.committee,
            min_signers: self.config.min_signers,
            min_stake: self.config.min_signing_stake,
        })
    }

    fn commit_signers(&self, cert: &Certificate) -> Result<Vec<String>> {
        Ok(
            checkpoint::check_commit(&self.instance()?, cert, &self.electorate()?)?
                .into_iter()
                .map(hex::encode)
                .collect(),
        )
    }

    pub fn branch_key(&self, value: &Proposal) -> [u8; 32] {
        if self.config.bootstrap_height == 0 {
            value.parent
        } else {
            value.hash
        }
    }

    pub fn branch(&self, terminal: &[u8; 32]) -> Result<Vec<Envelope>> {
        if self.transaction_pos() {
            let body = self.candidate_body();
            let header = self.build(self.height(), &body)?.header;
            if header.hash().as_fixed_bytes() == terminal {
                return Ok(vec![Envelope {
                    header,
                    body,
                    justification: vec![],
                    checkpoint: None,
                }]);
            }
        }
        if !self.pos_active() {
            let slot = self.next_slot();
            if self
                .next_proposal()
                .is_ok_and(|value| self.branch_key(&value) == *terminal)
            {
                let end = if slot.mined {
                    slot.height
                } else {
                    self.terminal_height()
                };
                return Ok(self.blocks[slot.anchor as usize..end as usize].to_vec());
            }
        }
        let path = self.candidate_file(terminal);
        let path = if path.exists() {
            path
        } else {
            self.votes_dir()
                .join(format!("candidate-{}.scale", hex::encode(terminal)))
        };
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        Vec::<Envelope>::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())
    }

    // Preserve candidate availability after PoW fork choice moves. Publish only
    // fully executed branches, before emitting a prepare or commit signature.
    pub fn remember_branch(&self, terminal: &[u8; 32], branch: &[Envelope]) -> Result<()> {
        let dir = self.votes_dir();
        let path = self.candidate_file(terminal);
        if path.exists() {
            return Ok(());
        }
        let tmp = dir.join("candidate.new");
        let mut file = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        file.write_all(&branch.encode())
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(tmp, path).map_err(|e| e.to_string())?;
        fs::File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())
    }
    fn candidate_file(&self, key: &[u8; 32]) -> PathBuf {
        if self.config.sessions && self.transaction_pos() {
            self.votes_dir().join(format!(
                "candidate-pos-{}-{}.scale",
                self.next_slot().height,
                hex::encode(key)
            ))
        } else {
            self.votes_dir()
                .join(format!("candidate-{}.scale", hex::encode(key)))
        }
    }

    // Replay from the predecessor of this ballot. Certifying an already mined
    // block only attaches evidence; the header and ledger stay identical.
    pub fn checkpoint_child(&mut self, branch: &[Envelope]) -> Result<Header> {
        if self.transaction_pos() {
            let [candidate] = branch else {
                return Err("PoS proposal needs one transaction block".into());
            };
            if !matches!(candidate.body, Payload::PosTransactions { .. })
                || !candidate.justification.is_empty()
                || candidate.checkpoint.is_some()
                || candidate.header.parent_hash() != &self.state(self.height())?.header.hash()
            {
                return Err("invalid transaction proposal".into());
            }
            let header = self.build(self.height(), &candidate.body)?.header;
            if header != candidate.header {
                return Err("transaction proposal differs from execution".into());
            }
            return Ok(header);
        }
        let slot = self.next_slot();
        let snapshot = slot.anchor as usize;
        let terminal = if slot.mined {
            slot.height
        } else {
            self.terminal_height()
        } as usize;
        if self.pos_active()
            || self.height() < slot.anchor
            || branch.len() != terminal - snapshot
            || branch
                .iter()
                .any(|b| !matches!(b.body, Payload::Pow { .. }) || b.checkpoint.is_some())
        {
            return Err("invalid checkpoint candidate branch".into());
        }
        if terminal <= self.blocks.len()
            && self.blocks[snapshot..terminal]
                .iter()
                .zip(branch)
                .all(|(a, b)| a.encode() == b.encode())
        {
            return self.ballot_header(slot);
        }
        let saved_blocks = self.blocks.split_off(snapshot);
        let saved_states = self.states.split_off(snapshot + 1);
        let checked = (|| {
            for b in branch {
                if *b.header.number() != self.height() + 1 {
                    return Err("nonconsecutive candidate branch".into());
                }
                let state = self.verify(b)?;
                self.blocks.push(b.clone());
                self.states.push(state);
            }
            self.ballot_header(slot)
        })();
        self.blocks.truncate(snapshot);
        self.states.truncate(snapshot + 1);
        self.blocks.extend(saved_blocks);
        self.states.extend(saved_states);
        checked
    }

    fn ballot_header(&self, slot: BallotSlot) -> Result<Header> {
        if slot.mined {
            self.header(slot.height)
                .ok_or("missing mined candidate".into())
        } else {
            Ok(self.build(self.terminal_height(), &Payload::Pos)?.header)
        }
    }

    pub fn check_value(&mut self, value: &Proposal, branch: &[Envelope]) -> Result<()> {
        let header = self.checkpoint_child(branch)?;
        if &self.proposal(&header) != value {
            return Err("checkpoint value differs from its verified branch".into());
        }
        Ok(())
    }

    pub fn finish_checkpoint(
        &mut self,
        cert: Certificate,
        mut branch: Vec<Envelope>,
    ) -> Result<()> {
        let header = self.checkpoint_child(&branch)?;
        if self.proposal(&header) != cert.prepared.value {
            return Err("checkpoint header mismatch".into());
        }
        let slot = self.next_slot();
        if slot.mined || self.transaction_pos() {
            branch
                .last_mut()
                .ok_or("missing checkpoint candidate")?
                .checkpoint = Some(cert);
        } else {
            branch.push(Envelope {
                header,
                body: Payload::Pos,
                justification: vec![],
                checkpoint: Some(cert),
            });
        }
        let anchor = slot.anchor;
        let hash = hex::encode(self.state(anchor)?.header.hash());
        self.adopt(anchor, &hash, branch)
    }

    fn commit(&mut self, block: Envelope, state: State) -> Result<()> {
        let parent = self.height() as usize;
        self.blocks.push(block);
        self.states.push(state);
        match self.valid_pool(self.pending.iter()).and_then(|pending| {
            self.store
                .save(self, parent, &self.blocks[parent..], &pending, false)?;
            Ok(pending)
        }) {
            Ok(pending) => {
                self.pending = pending;
                Ok(())
            }
            Err(e) => {
                self.blocks.pop();
                self.states.pop();
                Err(e)
            }
        }
    }
    pub fn finish_pos(&mut self, p: &Proposal, votes: Vec<Vote>) -> Result<()> {
        if self.config.economy {
            return Err("transaction block requires a checkpoint commit certificate".into());
        }
        let candidate = self.candidate()?;
        if &self.proposal(&candidate.header) != p {
            return Err("stale proposal".into());
        }
        let block = Envelope {
            header: candidate.header,
            body: Payload::Pos,
            justification: votes,
            checkpoint: None,
        };
        let state = self.verify(&block)?;
        self.commit(block, state)
    }
    pub fn mining_job(&self, who: Account, guard_elections: bool) -> Result<MiningJob> {
        self.check_launch_prefix()?;
        if self.awaiting_trust().is_some() {
            return Err("waiting for trusted finalized checkpoint".into());
        }
        let body = Payload::Pow {
            miner: who,
            txs: self.pending.clone(),
        };
        let candidate = self.build(self.height(), &body)?;
        if guard_elections {
            self.check_mining_election(&candidate)?;
        }
        let mut header = candidate.header;
        let difficulty = self.prepare_work(&mut header, self.real_time()?)?;
        Ok(MiningJob {
            proposal: self.proposal(&header),
            header,
            body,
            difficulty,
        })
    }

    pub fn mining_parent_current(&self, job: &MiningJob) -> bool {
        let tip = self.states.last().expect("genesis");
        !tip.ledger.pos_active
            && self.check_launch_prefix().is_ok()
            && tip.header.hash().0 == job.proposal.parent
            && u64::from(self.height()) + 1 == job.proposal.height
    }

    pub fn finish_mining(&mut self, mut job: MiningJob, nonce: u64) -> Result<()> {
        if !self.mining_parent_current(&job) {
            return Err("mining parent changed".into());
        }
        job.header
            .digest_mut()
            .push(DigestItem::Seal(*b"SILT", nonce.encode()));
        let block = Envelope {
            header: job.header,
            body: job.body,
            justification: vec![],
            checkpoint: None,
        };
        let state = self.verify(&block)?;
        self.check_sealed_launch_candidate(&state)?;
        self.commit(block, state)
    }

    #[cfg(test)]
    pub fn mine(&mut self, who: Account) -> Result<()> {
        let job = self.mining_job(who, false)?;
        let nonce = job.search(|| true).ok_or("nonce range exhausted")?;
        self.finish_mining(job, nonce)
    }

    // The advertised prefix is only a locator. Validate the entire suffix
    // before replacing canonical state or publishing the journal.
    pub fn adopt(&mut self, common: u32, expected: &str, suffix: Vec<Envelope>) -> Result<()> {
        self.adopt_with_work(common, expected, suffix, None)
    }

    pub fn adopt_with_work(
        &mut self,
        common: u32,
        expected: &str,
        suffix: Vec<Envelope>,
        evidence: Option<BootstrapWork>,
    ) -> Result<()> {
        self.adopt_with_ratification(common, expected, suffix, evidence, None)
    }

    pub fn adopt_with_ratification(
        &mut self,
        common: u32,
        expected: &str,
        mut suffix: Vec<Envelope>,
        evidence: Option<BootstrapWork>,
        certificate: Option<&RatificationCertificate>,
    ) -> Result<()> {
        if self.retention.base > 0 {
            return self.append_retained(
                common,
                expected,
                suffix,
                evidence.is_some() || certificate.is_some(),
            );
        }
        if suffix.is_empty() || hex::encode(self.state(common)?.header.hash()) != expected {
            return Err("stale peer prefix".into());
        }
        let finalized = self.finalized();
        let previously_matched = self.launch_anchor_matches();
        let old_height = self.height();
        let old_hash = self.state(old_height)?.header.hash();
        let old_weight = self.fork_weight();
        if common < self.required_prefix() {
            return Err("fork precedes a finalized block or pinned election snapshot".into());
        }
        let height = u32::try_from(suffix.len())
            .ok()
            .and_then(|n| common.checked_add(n))
            .ok_or("height overflow")?;
        // A peer can have a newer proof for a block we already mined, while
        // temporarily lagging our tip. Keep its compatible descendants.
        if height < old_height
            && self.state(height)?.header.hash() == suffix.last().expect("nonempty").header.hash()
        {
            suffix.extend_from_slice(&self.blocks[height as usize..]);
        }
        // Authenticate the deciding source committee while its validated state is still
        // installed. The candidate's entire history and target certificate are independently
        // executed below. No external roster or claimed balance is used for this decision.
        if let Some(cert) = certificate {
            let statement = self.ratification_statement(common, &suffix)?;
            checkpoint::check_ratification(
                &statement,
                cert,
                &self.ratification_committee(&statement)?,
            )?;
        }
        let prior_work_tip = self.retained_work_hint();
        let old_work = self.strongest_work();
        let original_retained = self.retained_work.take();
        let original_blocks = self.blocks.split_off(common as usize);
        let original_states = self.states.split_off(common as usize + 1);
        let result = (|| {
            for b in suffix {
                if *b.header.number() != self.height() + 1 {
                    return Err("nonconsecutive peer suffix".to_string());
                }
                let state = self.verify(&b)?;
                self.states.push(state);
                self.blocks.push(b);
            }
            self.verify_trust()?;
            self.check_launch_prefix()?;
            if previously_matched && !self.launch_anchor_matches() {
                return Err("fork precedes the common launch anchor".into());
            }
            if certificate.is_some() && self.finalized() == 0 {
                return Err("ratification requires a verified target checkpoint".into());
            }
            self.compare_election_work(old_work, evidence, certificate.is_some())?;
            // Only verified, sequential certificates outrank accumulated work.
            // A claimed certificate in a locator or a peer response is never sufficient.
            let reached_common_launch = !previously_matched && self.launch_anchor_matches();
            if !reached_common_launch
                && self.finalized() <= finalized
                && (self.fork_weight() < old_weight
                    || (self.fork_weight() == old_weight
                        && self.state(self.height())?.header.hash() >= old_hash))
            {
                return Err("inferior work branch".into());
            }
            // Recover still-valid actions from the displaced canonical blocks, in nonce order.
            let displaced = original_blocks.iter().flat_map(|b| match &b.body {
                Payload::Pow { txs, .. } | Payload::PosTransactions { txs } => txs.as_slice(),
                Payload::Pos => &[],
            });
            let pending = self.valid_pool(displaced.chain(&self.pending))?;
            self.store.save(
                self,
                common as usize,
                &self.blocks[common as usize..],
                &pending,
                prior_work_tip != self.retained_work_hint(),
            )?;
            self.pending = pending;
            Ok(())
        })();
        if result.is_err() {
            self.retained_work = original_retained;
            self.blocks.truncate(common as usize);
            self.states.truncate(common as usize + 1);
            self.blocks.extend(original_blocks);
            self.states.extend(original_states);
        }
        result?;
        self.maybe_prune()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    struct Directory(PathBuf);
    impl Directory {
        fn fresh() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let ordinal = NEXT.fetch_add(1, Ordering::Relaxed);
            Self(std::env::temp_dir().join(format!(
                "silt-sdk-db-{}-{stamp}-{ordinal}",
                std::process::id()
            )))
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn spec() -> Genesis {
        Genesis {
            pow_blocks: 4,
            snapshot_height: 3,
            bootstrap_height: 0,
            pow_bootstrap_recovery: false,
            bootstrap_ratification: false,
            anchored_launch: false,
            economy: false,
            mining_start_ms: 0,
            session_upgrade_at: 0,
            sessions: false,
            difficulty: 4,
            seats: 1,
            min_signers: 1,
            min_signing_stake: 10,
            min_self_bond: 10,
            maturity: 1,
        }
    }
    mod transaction_tests;

    #[test]
    fn mining_snapshots_can_be_cancelled_and_stale_work_does_not_mint() {
        let home = Directory::fresh();
        let miner = Signer::from_seed(&[29; 32]);
        let mut chain = Chain::open(spec(), &home.0).unwrap();
        chain.mine(miner.account()).unwrap();
        let job = chain.mining_job(miner.account(), false).unwrap();
        let stale = chain.mining_job(miner.account(), false).unwrap();
        assert!(job.search(|| false).is_none());
        let nonce = job.search(|| true).unwrap();
        chain.queue(&miner, Action::Bond { amount: 10 }).unwrap();
        chain.finish_mining(job, nonce).unwrap();
        // This transaction arrived while hashing the old snapshot. It stays
        // available for the next block because that snapshot did not include it.
        assert_eq!(chain.pending.len(), 1);
        assert!(!chain.mining_parent_current(&stale));
        let before = chain.summary(2).unwrap();
        assert!(chain.finish_mining(stale, nonce).is_err());
        assert_eq!(chain.height(), 2);
        assert_eq!(chain.summary(2).unwrap(), before);
        chain.mine(miner.account()).unwrap();
        assert!(chain.pending.is_empty());
    }

    fn one_key_certificate(chain: &Chain, signer: &Signer) -> Certificate {
        // Use this key's own one-member test committee so that the importer
        // must independently decide whether the signer is actually eligible.
        let members = [(signer.account(), 100u64)];
        let committee = Committee {
            equal_votes: false,
            members: &members,
            min_signers: 1,
            min_stake: 10,
        };
        let value = chain.next_proposal().unwrap();
        let inst = chain.instance().unwrap();
        let directory = chain.votes_dir();
        let initial = checkpoint::NewView { promises: vec![] };
        let prepare = if chain.bootstrap_ballot() {
            signer.bootstrap_prepare(&directory, &inst, 0, &value, &initial, &committee)
        } else {
            signer.prepare(&directory, &inst, 0, &value, &initial, &committee)
        }
        .unwrap();
        let prepared = checkpoint::Prepared {
            view: 0,
            value,
            votes: vec![prepare],
        };
        let vote = if chain.bootstrap_ballot() && chain.config.bootstrap_ratification {
            signer.ratifiable_bootstrap_commit(&directory, &inst, &prepared, &committee)
        } else if chain.bootstrap_ballot() {
            signer.bootstrap_commit_checkpoint(&directory, &inst, &prepared, &committee)
        } else {
            signer.commit_checkpoint(&directory, &inst, &prepared, &committee)
        }
        .unwrap();
        Certificate {
            prepared,
            commits: vec![vote],
        }
    }

    #[test]
    fn guarded_miner_waits_at_the_election_and_accepts_a_late_funded_bond() {
        let spec = Genesis {
            bootstrap_height: 6,
            snapshot_height: 10,
            pow_blocks: 12,
            pow_bootstrap_recovery: true,
            bootstrap_ratification: true,
            ..spec()
        };
        let signer = Signer::from_seed(&[44; 32]);
        let home = Directory::fresh();
        let mut chain = Chain::open(spec.clone(), &home.0).unwrap();
        let guarded_mine = |chain: &mut Chain| -> Result<()> {
            let job = chain.mining_job(signer.account(), true)?;
            let nonce = job.search(|| true).unwrap();
            chain.finish_mining(job, nonce)
        };
        while chain.height() < 5 {
            guarded_mine(&mut chain).unwrap();
        }
        let parent = chain.hashes()[5].clone();
        let before = chain.summary(5).unwrap();
        assert!(guarded_mine(&mut chain)
            .unwrap_err()
            .contains("election at block 6"));
        assert_eq!(chain.height(), 5);
        assert_eq!(chain.summary(5).unwrap(), before);
        let peer_home = Directory::fresh();
        let mut peer = Chain::open(spec.clone(), &peer_home.0).unwrap();
        peer.adopt(0, &hex::encode(chain.genesis), chain.blocks.clone())
            .unwrap();
        peer.mine(signer.account()).unwrap();
        let import_home = Directory::fresh();
        let mut importer = Chain::open(spec, &import_home.0).unwrap();
        importer
            .adopt(0, &hex::encode(chain.genesis), chain.blocks.clone())
            .unwrap();
        assert!(guarded_mine(&mut importer).is_err());
        // Independently mined, valid underfunded blocks remain importable.
        importer
            .adopt(5, &parent, peer.blocks[5..].to_vec())
            .unwrap();
        assert_eq!(
            importer.status_with_readiness(true).unwrap()["handoffReadiness"]
                ["blockedOnThisBranchAt"],
            6
        );
        chain.queue(&signer, Action::Bond { amount: 10 }).unwrap();
        guarded_mine(&mut chain).unwrap();
        assert_eq!(chain.height(), 6);
        assert_eq!(
            chain.header(6).unwrap().parent_hash(),
            &chain.header(5).unwrap().hash()
        );
        let frozen = chain.status_with_readiness(true).unwrap();
        assert_eq!(
            frozen["handoffReadiness"]["elections"][0]["electedBackingGrains"],
            10
        );
        assert_eq!(frozen["powIssued"], 6 * silt_runtime::INITIAL_SUBSIDY);
    }

    #[test]
    fn readiness_identifies_underfunded_elections_and_guards_new_local_staking() {
        let spec = Genesis {
            bootstrap_height: 6,
            snapshot_height: 10,
            pow_blocks: 12,
            pow_bootstrap_recovery: true,
            bootstrap_ratification: true,
            min_signing_stake: 100,
            ..spec()
        };
        let a = Signer::from_seed(&[31; 32]);
        let b = Signer::from_seed(&[32; 32]);
        let p = Signer::from_seed(&[33; 32]);
        let q = Signer::from_seed(&[34; 32]);
        let bond = Action::Bond { amount: 10 };
        let nominate = |amount, target| Action::Nominate {
            amount,
            targets: vec![target],
        };
        let readiness =
            |chain: &Chain| chain.status_with_readiness(false).unwrap()["handoffReadiness"].clone();

        let empty_home = Directory::fresh();
        let mut empty = Chain::open(spec.clone(), &empty_home.0).unwrap();
        assert!(readiness(&empty)["elections"][0]["electedValidators"].is_null());
        assert_eq!(
            readiness(&empty)["ifElectedNow"]["fullElectorateCanReachQuorum"],
            false
        );
        while empty.height() < 6 {
            empty.mine(a.account()).unwrap();
        }
        let blocked = readiness(&empty);
        assert_eq!(blocked["blockedOnThisBranchAt"], 6);
        assert_eq!(blocked["elections"][0]["electedBackingGrains"], 0);
        assert!(empty
            .queue(&a, bond.clone())
            .unwrap_err()
            .contains("block 6"));

        let home = Directory::fresh();
        let mut chain = Chain::open(spec.clone(), &home.0).unwrap();
        chain.mine(a.account()).unwrap();
        chain.queue(&a, bond.clone()).unwrap();
        chain.mine(b.account()).unwrap();
        chain.queue(&b, bond.clone()).unwrap();
        chain.mine(p.account()).unwrap();
        chain.queue(&p, nominate(50, a.account())).unwrap();
        chain.mine(q.account()).unwrap();
        chain.queue(&q, nominate(40, a.account())).unwrap();
        chain.mine(p.account()).unwrap();
        chain.mine(p.account()).unwrap();
        let first = readiness(&chain);
        assert_eq!(first["ifElectedNow"]["backingGrains"], 100);
        assert_eq!(first["ifElectedNow"]["forElectionAt"], 10);
        assert_eq!(first["elections"][0]["electedBackingGrains"], 100);
        assert_eq!(first["elections"][0]["fullElectorateCanReachQuorum"], true);
        assert!(first["elections"][1]["fullElectorateCanReachQuorum"].is_null());

        let sibling_home = Directory::fresh();
        let mut sibling = Chain::open(spec, &sibling_home.0).unwrap();
        sibling
            .adopt(0, &hex::encode(chain.genesis), chain.blocks.clone())
            .unwrap();
        // Redirect one nomination before the successor election. The new winner
        // has 61 grains and cannot meet the 100-grain floor alone.
        chain.queue(&p, nominate(1, b.account())).unwrap();
        chain.mine(p.account()).unwrap();
        let projection = &readiness(&chain)["ifElectedNow"];
        assert_eq!(projection["asOfHeight"], 7);
        assert_eq!(projection["backingGrains"], 61);
        assert_eq!(projection["fullElectorateCanReachQuorum"], false);
        while chain.height() < 9 {
            chain.mine(p.account()).unwrap();
        }
        assert!(chain.mining_job(p.account(), true).is_err());
        assert_eq!(chain.height(), 9);
        chain.mine(p.account()).unwrap();
        let second = readiness(&chain);
        assert!(second["ifElectedNow"].is_null());
        assert_eq!(second["blockedOnThisBranchAt"], 10);
        assert_eq!(second["elections"][0]["electedBackingGrains"], 100);
        assert_eq!(second["elections"][1]["electedBackingGrains"], 61);
        assert_eq!(
            second["elections"][1]["fullElectorateCanReachQuorum"],
            false
        );
        assert!(chain.queue(&a, bond).unwrap_err().contains("block 10"));
        assert!(chain
            .queue(&p, nominate(1, b.account()))
            .unwrap_err()
            .contains("block 10"));

        while sibling.height() < 10 {
            sibling.mine(p.account()).unwrap();
        }
        let sufficient = readiness(&sibling);
        assert_eq!(sufficient["state"], "awaitingHandoffCertificate");
        assert_eq!(sufficient["validatorReachability"], "unknown");
        assert!(sufficient["blockedOnThisBranchAt"].is_null());
        assert!(sibling
            .queue(&p, nominate(1, a.account()))
            .unwrap_err()
            .contains("final election"));
    }

    #[test]
    fn bare_first_prepare_can_follow_stronger_pow_only_in_the_recovery_profile() {
        use crate::{agreement, Node};
        for recovery in [false, true] {
            let home = Directory::fresh();
            let peer = Directory::fresh();
            let cfg = Genesis {
                bootstrap_height: 4,
                snapshot_height: 8,
                pow_blocks: 10,
                pow_bootstrap_recovery: recovery,
                ..spec()
            };
            let signer = Signer::from_seed(&[19; 32]);
            let mut left = Chain::open(cfg.clone(), &home.0).unwrap();
            let mut right = Chain::open(cfg.clone(), &peer.0).unwrap();
            left.mine(signer.account()).unwrap();
            left.queue(&signer, Action::Bond { amount: 10 }).unwrap();
            left.mine(signer.account()).unwrap();
            left.mine(signer.account()).unwrap();
            let parent = left.hashes()[3].clone();
            right
                .adopt(0, &hex::encode(left.genesis), left.blocks.clone())
                .unwrap();
            while left.height() < 6 {
                left.mine([1; 32]).unwrap();
            }
            while right.height() < 7 {
                right.mine([2; 32]).unwrap();
            }
            let left_hash = left.header(6).unwrap().hash();
            let right_hash = right.header(6).unwrap().hash();
            assert_ne!(left_hash, right_hash);
            // Exercise both arrival orders at identical, verified mining work.
            for (first, second, prefer_second) in [
                (&left, &right, right_hash < left_hash),
                (&right, &left, left_hash < right_hash),
            ] {
                let observer_home = Directory::fresh();
                let mut observer = Chain::open(cfg.clone(), &observer_home.0).unwrap();
                observer
                    .adopt(0, &hex::encode(first.genesis), first.blocks[..6].to_vec())
                    .unwrap();
                assert_eq!(
                    observer
                        .adopt(3, &parent, second.blocks[3..6].to_vec())
                        .is_ok(),
                    recovery && prefer_second
                );
                if recovery {
                    assert_eq!(
                        observer.header(6).unwrap().hash(),
                        left_hash.min(right_hash)
                    );
                }
            }
            let make_node = |chain, signer| Node {
                chain,
                signer: Some(signer),
                mining: false,
                paused: false,
                last_block: std::time::Instant::now(),
                proposal_interval: std::time::Duration::from_secs(3),
                checkpoint_started: None,
                pending_checkpoint_reads: Default::default(),
                mining_in_progress: false,
                guard_elections: false,
            };
            let prepare = |chain: &Chain| {
                let instance = chain.instance().unwrap();
                let value = chain.next_proposal().unwrap();
                let branch = chain.branch(&chain.branch_key(&value)).unwrap();
                agreement::Request::Prepare {
                    instance,
                    view: 0,
                    value,
                    branch,
                    proof: checkpoint::NewView { promises: vec![] },
                    leader: None,
                }
            };
            let left_prepare = prepare(&left);
            let right_prepare = prepare(&right);
            let mut n = make_node(left, signer);
            assert!(agreement::respond(&mut n, &left_prepare).is_ok());
            assert!(agreement::respond(&mut n, &right_prepare).is_err());
            assert_eq!(n.chain.finalized(), 0);
            let joined = n.chain.adopt(3, &parent, right.blocks[3..].to_vec());
            assert_eq!(joined.is_ok(), recovery);
            drop(n);
            let mut n = make_node(
                Chain::open(cfg, &home.0).unwrap(),
                Signer::from_seed(&[19; 32]),
            );
            if recovery {
                assert!(agreement::respond(&mut n, &left_prepare).is_err());
                assert!(agreement::respond(&mut n, &right_prepare).is_ok());
                assert_eq!(n.chain.hashes(), right.hashes());
            } else {
                assert!(agreement::respond(&mut n, &right_prepare).is_err());
                assert!(agreement::respond(&mut n, &left_prepare).is_ok());
            }
            assert_eq!(n.chain.finalized(), 0);
        }
    }

    #[test]
    fn weaker_certified_election_needs_ratification_from_verified_local_stake() {
        let source_dir = Directory::fresh();
        let target_dir = Directory::fresh();
        let config = Genesis {
            bootstrap_height: 4,
            snapshot_height: 8,
            pow_blocks: 10,
            pow_bootstrap_recovery: true,
            bootstrap_ratification: true,
            ..spec()
        };
        let voter = Signer::from_seed(&[27; 32]);
        let mut source = Chain::open(config.clone(), &source_dir.0).unwrap();
        let mut target = Chain::open(config.clone(), &target_dir.0).unwrap();
        source.mine(voter.account()).unwrap();
        source.queue(&voter, Action::Bond { amount: 10 }).unwrap();
        source.mine(voter.account()).unwrap();
        source.mine(voter.account()).unwrap();
        target
            .adopt(0, &hex::encode(source.genesis), source.blocks.clone())
            .unwrap();
        let common = source.hashes()[3].clone();
        while source.height() < 15 {
            source.mine([2; 32]).unwrap();
        }
        while target.height() < 10 {
            target.mine([3; 32]).unwrap();
        }
        for _ in [6, 8, 10, 11] {
            let cert = one_key_certificate(&target, &voter);
            let branch = target
                .branch(&target.branch_key(&cert.prepared.value))
                .unwrap();
            target.finish_checkpoint(cert, branch).unwrap();
        }
        drop(target);
        let mut target = Chain::open(config.clone(), &target_dir.0).unwrap();
        let target_chain = target.blocks[3..].to_vec();
        let source_chain = source.blocks[3..].to_vec();
        let req = source.ratification_request(3, &target_chain).unwrap();
        let ledger_before = source.summary(15).unwrap();
        let disk_before = fs::read(source_dir.0.join("chain.scale")).unwrap();
        assert_eq!(
            source.adopt(3, &common, target_chain.clone()).unwrap_err(),
            NEEDS_RATIFICATION
        );

        let mut wrong_target = req.clone();
        wrong_target.statement.target_anchor[0] ^= 1;
        assert!(source.ratification_vote(&wrong_target, &voter).is_err());
        let mut wrong_source = req.clone();
        wrong_source.statement.source.anchor[0] ^= 1;
        assert!(target.ratification_vote(&wrong_source, &voter).is_err());
        assert!(source
            .ratification_vote(&req, &Signer::from_seed(&[99; 32]))
            .is_err());
        let vote = source.ratification_vote(&req, &voter).unwrap();
        let target_side_vote = target.ratification_vote(&req, &voter).unwrap();
        let roster = source.ratification_committee(&req.statement).unwrap();
        assert_eq!(
            checkpoint::check_ratification_vote(&req.statement, &target_side_vote, &roster)
                .unwrap(),
            voter.account()
        );
        let certificate = RatificationCertificate {
            statement: req.statement.clone(),
            votes: vec![vote],
        };
        let mut wrong = certificate.clone();
        wrong.statement.target.hash[0] ^= 1;
        let mut wrong_source = certificate.clone();
        wrong_source.statement.source.anchor[0] ^= 1;
        let mut insufficient = certificate.clone();
        insufficient.votes.clear();
        for bad in [wrong, wrong_source, insufficient] {
            assert!(source
                .adopt_with_ratification(3, &common, target_chain.clone(), None, Some(&bad))
                .is_err());
        }
        let mut invalid_target = target_chain.clone();
        invalid_target.last_mut().unwrap().checkpoint = None;
        assert!(source
            .adopt_with_ratification(3, &common, invalid_target, None, Some(&certificate))
            .is_err());
        assert_eq!(source.finalized(), 0);
        assert_eq!(source.summary(15).unwrap(), ledger_before);
        assert_eq!(
            fs::read(source_dir.0.join("chain.scale")).unwrap(),
            disk_before
        );
        source
            .adopt_with_ratification(3, &common, target_chain, None, Some(&certificate))
            .unwrap();
        assert_eq!(source.hashes(), target.hashes());
        assert_eq!(source.finalized(), 11);
        assert_eq!(source.summary(11).unwrap()["existing"], 2_750_000_000u64);
        assert!(source
            .adopt_with_ratification(3, &common, source_chain, None, Some(&certificate))
            .is_err());
        drop(source);
        let restarted = Chain::open(config, &source_dir.0).unwrap();
        assert_eq!(restarted.summary(11).unwrap(), target.summary(11).unwrap());
    }

    #[test]
    fn unfinalized_source_rejects_self_elected_private_target_without_source_committers() {
        let source_dir = Directory::fresh();
        let target_dir = Directory::fresh();
        let config = Genesis {
            bootstrap_height: 4,
            snapshot_height: 8,
            pow_blocks: 10,
            pow_bootstrap_recovery: true,
            bootstrap_ratification: true,
            ..spec()
        };
        let a = Signer::from_seed(&[44; 32]);
        let b = Signer::from_seed(&[45; 32]);
        let mut source = Chain::open(config.clone(), &source_dir.0).unwrap();
        let mut target = Chain::open(config, &target_dir.0).unwrap();
        source.mine(a.account()).unwrap();
        source.mine(b.account()).unwrap();
        source.mine(a.account()).unwrap();
        target
            .adopt(0, &hex::encode(source.genesis), source.blocks.clone())
            .unwrap();
        source.queue(&a, Action::Bond { amount: 10 }).unwrap();
        target.queue(&b, Action::Bond { amount: 10 }).unwrap();
        while source.height() < 12 {
            source.mine(a.account()).unwrap();
        }
        while target.height() < 6 {
            target.mine(b.account()).unwrap();
        }
        let cert = one_key_certificate(&target, &b);
        let branch = target
            .branch(&target.branch_key(&cert.prepared.value))
            .unwrap();
        target.finish_checkpoint(cert.clone(), branch).unwrap();
        let req = source.ratification_request(3, &target.blocks[3..]).unwrap();
        assert_eq!(
            source.state(4).unwrap().ledger.committee,
            vec![(a.account(), 10)]
        );
        assert_eq!(
            target.state(4).unwrap().ledger.committee,
            vec![(b.account(), 10)]
        );
        let overlap_err = checkpoint::check_ratification_overlap(
            &[b.account()],
            &source.ratification_committee(&req.statement).unwrap(),
        )
        .unwrap_err();
        assert_eq!(source.ratification_vote(&req, &a).unwrap_err(), overlap_err);
        assert!(target.ratification_vote(&req, &b).is_err());
        // The private target can manufacture a proof using its own weights; the importer
        // derives the source weights from its own blocks and rejects that signature.
        let fake_members = [(b.account(), 10)];
        let fake = Committee {
            equal_votes: false,
            members: &fake_members,
            min_signers: 1,
            min_stake: 10,
        };
        let fake_cert = RatificationCertificate {
            votes: vec![b
                .ratify_bootstrap(&target.votes_dir(), &req.statement, &fake, &cert, &fake)
                .unwrap()],
            statement: req.statement,
        };
        let common = source.hashes()[3].clone();
        assert!(source
            .adopt_with_ratification(
                3,
                &common,
                target.blocks[3..].to_vec(),
                None,
                Some(&fake_cert)
            )
            .is_err());
        assert_eq!(source.finalized(), 0);
        assert_eq!(source.height(), 12);
    }

    #[test]
    fn recovering_election_requires_real_mining_work_even_after_peer_restarts_in_pos() {
        let home = Directory::fresh();
        let peer = Directory::fresh();
        let config = Genesis {
            bootstrap_height: 4,
            snapshot_height: 8,
            pow_blocks: 10,
            pow_bootstrap_recovery: true,
            ..spec()
        };
        let voter = Signer::from_seed(&[15; 32]);
        let mut producer = Chain::open(config.clone(), &home.0).unwrap();
        let mut follower = Chain::open(config.clone(), &peer.0).unwrap();
        producer.mine(voter.account()).unwrap();
        producer.queue(&voter, Action::Bond { amount: 10 }).unwrap();
        producer.mine(voter.account()).unwrap();
        producer.mine(voter.account()).unwrap();
        follower
            .adopt(0, &hex::encode(producer.genesis), producer.blocks.clone())
            .unwrap();
        while producer.height() < 13 {
            producer.mine([1; 32]).unwrap();
        }
        while follower.height() < 12 {
            follower.mine([2; 32]).unwrap();
        }
        assert_ne!(producer.hashes()[4], follower.hashes()[4]);
        let winning_mined_tip = producer.hashes()[13].clone();
        let stale_work = follower.strongest_work().unwrap();
        let inconsistent = Directory::fresh();
        fs::create_dir_all(&inconsistent.0).unwrap();
        fs::write(
            inconsistent.0.join("chain.scale"),
            (follower.genesis, &follower.blocks, Some(&stale_work)).encode(),
        )
        .unwrap();
        assert!(
            matches!(Chain::open(config.clone(), &inconsistent.0), Err(e)
            if e.contains("requires a certified bootstrap"))
        );
        let rival_prefix = follower.blocks.clone();
        let common = producer.hashes()[3].clone();

        for h in [6, 8, 10, 11] {
            let certificate = one_key_certificate(&producer, &voter);
            let branch = producer
                .branch(&producer.branch_key(&certificate.prepared.value))
                .unwrap();
            producer.finish_checkpoint(certificate, branch).unwrap();
            assert_eq!(producer.finalized(), h);
            if h == 6 {
                assert!(producer
                    .adopt(3, &common, rival_prefix[3..].to_vec())
                    .is_err());
            }
        }
        // Advance past the competing miner. Counting these blocks as work
        // would incorrectly make the detached mining proof unnecessary.
        while producer.height() < 15 {
            let p = producer.next_proposal().unwrap();
            let v = producer.vote(&voter, &p).unwrap();
            producer.finish_pos(&p, vec![v]).unwrap();
        }
        assert_eq!(
            producer.retained_work_hint(),
            Some((13, winning_mined_tip.clone()))
        );
        drop(producer);
        let producer = Chain::open(config.clone(), &home.0).unwrap();
        let proof: BootstrapWork =
            crate::decode(&json!(producer.retained_work_wire().unwrap())).unwrap();
        let suffix = producer.blocks[3..].to_vec();
        let before = follower.summary(12).unwrap();
        assert!(follower.adopt(3, &common, suffix.clone()).is_err());
        let mut bad_seal = proof.clone();
        *bad_seal.blocks.last_mut().unwrap().header.digest_mut() = Digest::default();
        let mut stake_block = proof.clone();
        stake_block
            .blocks
            .extend_from_slice(&producer.blocks[10..11]);
        for bad in [stale_work, bad_seal, stake_block] {
            assert!(follower
                .adopt_with_work(3, &common, suffix.clone(), Some(bad))
                .is_err());
            assert_eq!(follower.summary(12).unwrap(), before);
            assert_eq!(follower.finalized(), 0);
            assert!(follower.retained_work.is_none());
        }
        follower
            .adopt_with_work(3, &common, suffix, Some(proof))
            .unwrap();
        assert_eq!(follower.hashes(), producer.hashes());
        assert_eq!(follower.finalized(), 15);
        let handoff = follower.summary(11).unwrap();
        assert_eq!(handoff["powIssued"], 2_500_000_000u64);
        assert_eq!(handoff["posIssued"], 250_000_000u64);
        assert_eq!(handoff["existing"], 2_750_000_000u64);
        assert!(follower
            .adopt(3, &common, rival_prefix[3..].to_vec())
            .is_err());
        drop(follower);
        let follower = Chain::open(config, &peer.0).unwrap();
        assert_eq!(follower.summary(11).unwrap(), handoff);
        assert_eq!(follower.retained_work_hint(), Some((13, winning_mined_tip)));
    }

    #[test]
    fn mining_pool_survives_other_miners_restart_and_an_orphaned_inclusion() {
        let home = Directory::fresh();
        let fork_home = Directory::fresh();
        let spec = Genesis {
            pow_blocks: 15,
            snapshot_height: 12,
            ..spec()
        };
        let mut chain = Chain::open(spec.clone(), &home.0).unwrap();
        let mut fork = Chain::open(spec.clone(), &fork_home.0).unwrap();
        let a = Signer::from_seed(&[1; 32]);
        let b = Signer::from_seed(&[2; 32]);
        for miner in [a.account(), b.account()] {
            chain.mine(miner).unwrap();
        }
        fork.adopt(0, &hex::encode(chain.genesis), chain.blocks.clone())
            .unwrap();
        for signer in [&a, &b, &a] {
            chain
                .queue(
                    signer,
                    Action::Transfer {
                        to: [99; 32],
                        amount: 7,
                    },
                )
                .unwrap();
        }
        let pending = chain.pending.clone();
        assert_eq!(
            pending.iter().map(|tx| tx.nonce).collect::<Vec<_>>(),
            vec![0, 0, 1]
        );
        fork.mine([3; 32]).unwrap();
        let common = hex::encode(fork.header(2).unwrap().hash());
        chain.adopt(2, &common, fork.blocks[2..].to_vec()).unwrap();
        assert_eq!(pending, chain.pending);
        drop(chain);
        let mut chain = Chain::open(spec, &home.0).unwrap();
        chain.merge_pool(&pending).unwrap();
        assert_eq!(pending, chain.pending);
        chain.mine([4; 32]).unwrap();
        assert!(chain.pending.is_empty());
        for _ in 4..=5 {
            fork.mine([5; 32]).unwrap();
        }
        chain
            .adopt(
                3,
                &hex::encode(fork.header(3).unwrap().hash()),
                fork.blocks[3..].to_vec(),
            )
            .unwrap();
        assert_eq!(chain.pending, pending);
        chain.mine([5; 32]).unwrap();
        assert_eq!(
            chain
                .states
                .last()
                .unwrap()
                .ledger
                .balances
                .iter()
                .find(|(acc, _)| *acc == [99; 32])
                .unwrap()
                .1,
            21
        );
    }

    #[test]
    fn indexed_storage_migrates_only_on_write_and_rolls_back_failed_block_insert() {
        let origin = Directory::fresh();
        let legacy = Directory::fresh();
        let mut src = Chain::open(spec(), &origin.0).unwrap();
        let owner = Signer::from_seed(&[2; 32]);
        src.mine(owner.account()).unwrap();
        let bytes = (src.genesis, src.blocks.clone()).encode();
        fs::create_dir_all(&legacy.0).unwrap();
        let path = legacy.0.join("chain.scale");
        fs::write(&path, &bytes).unwrap();
        let mut chain = Chain::open(spec(), &legacy.0).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        chain.queue(&owner, Action::Bond { amount: 10 }).unwrap();
        assert_eq!(
            fs::read(legacy.0.join("chain.scale.legacy")).unwrap(),
            bytes
        );
        assert!(fs::read(&path).unwrap().starts_with(b"SQLite format 3\0"));
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("CREATE TRIGGER stop_insert BEFORE INSERT ON blocks BEGIN SELECT RAISE(ABORT,'storage unavailable'); END").unwrap();
        assert!(chain.mine(owner.account()).is_err());
        assert_eq!(chain.height(), 1);
        assert_eq!(chain.pending.len(), 1);
        drop(chain);
        let mut chain = Chain::open(spec(), &legacy.0).unwrap();
        assert_eq!((chain.height(), chain.pending.len()), (1, 1));
        db.execute_batch("DROP TRIGGER stop_insert").unwrap();
        chain.mine(owner.account()).unwrap();
        assert_eq!(
            chain.states.last().unwrap().ledger.bonds,
            vec![(owner.account(), 10)]
        );
    }

    #[test]
    fn launch_configuration_checks_the_database_before_persisting_and_composes_with_trust() {
        let cfg = Genesis {
            pow_blocks: 12,
            snapshot_height: 10,
            bootstrap_height: 6,
            anchored_launch: true,
            ..spec()
        };
        let pin = (9, H256::repeat_byte(1));
        let legacy_home = Directory::fresh();
        let mut legacy = Chain::open(spec(), &legacy_home.0).unwrap();
        legacy.mine([4; 32]).unwrap();
        let known_head = legacy.header(1).unwrap();
        drop(legacy);
        assert!(
            Chain::open_with_launch_anchor(cfg.clone(), &legacy_home.0, Some(pin), None).is_err()
        );
        assert!(!legacy_home.0.join("launch-anchor.scale").exists());
        let legacy = Chain::open(spec(), &legacy_home.0).unwrap();
        assert_eq!(legacy.header(1).unwrap(), known_head);
        let ab = Directory::fresh();
        let mut node = Chain::open_with_launch_anchor(cfg.clone(), &ab.0, Some(pin), None).unwrap();
        assert!(node.trust_finalized(pin.0, H256::repeat_byte(2)).is_err());
        node.trust_finalized(pin.0, pin.1).unwrap();
        assert_eq!(node.first_certificate_covering(6), 11);
        assert_eq!(node.first_certificate_covering(12), 13);
        drop(node);
        let node = Chain::open(cfg.clone(), &ab.0).unwrap();
        assert_eq!(node.awaiting_trust(), Some(pin));
        let ba = Directory::fresh();
        let mut node = Chain::open(cfg.clone(), &ba.0).unwrap();
        node.trust_finalized(pin.0, H256::repeat_byte(2)).unwrap();
        assert!(node.install_launch_anchor(pin.0, pin.1).is_err());
        drop(node);
        assert!(Chain::open_with_launch_anchor(cfg, &ba.0, Some(pin), None).is_err());
        assert!(!ba.0.join("launch-anchor.scale").exists());
    }

    #[test]
    fn common_launch_anchor_reconciles_disjoint_funded_elections_before_finality() {
        let cfg = Genesis {
            bootstrap_height: 6,
            snapshot_height: 10,
            pow_blocks: 12,
            anchored_launch: true,
            ..spec()
        };
        let (left_home, right_home, fresh_home) =
            (Directory::fresh(), Directory::fresh(), Directory::fresh());
        let left_key = Signer::from_seed(&[83; 32]);
        let right_key = Signer::from_seed(&[84; 32]);
        let mut left = Chain::open(cfg.clone(), &left_home.0).unwrap();
        let mut right = Chain::open(cfg.clone(), &right_home.0).unwrap();
        let origin = hex::encode(left.genesis);
        left.mine(left_key.account()).unwrap();
        left.queue(&left_key, Action::Bond { amount: 100 }).unwrap();
        while left.height() < 8 {
            left.mine(left_key.account()).unwrap();
        }
        while right.height() < 8 {
            right.mine(right_key.account()).unwrap();
        }
        right
            .queue(&right_key, Action::Bond { amount: 100 })
            .unwrap();
        while right.height() < 12 {
            right.mine(right_key.account()).unwrap();
        }
        assert_eq!(left.first_election_height(), Some(6));
        assert_eq!(right.first_election_height(), Some(9));
        for side in [&left, &right] {
            assert!(side
                .instance()
                .unwrap_err()
                .contains("common mined launch anchor"));
            assert_eq!(side.finalized(), 0);
        }

        let first = left.header(6).unwrap().hash();
        let other = right.header(9).unwrap().hash();
        assert!(left
            .install_launch_anchor(7, left.header(7).unwrap().hash())
            .is_err());
        left.install_launch_anchor(6, first).unwrap();
        right.install_launch_anchor(6, first).unwrap();
        assert!(right.install_launch_anchor(9, other).is_err());
        assert!(right.mine(right_key.account()).is_err());
        assert!(right.instance().is_err());
        drop(right);
        let mut right = Chain::open(cfg.clone(), &right_home.0).unwrap();
        assert_eq!(right.height(), 12);
        assert!(!right.launch_anchor_matches());
        // Matching, replayed PoW overrides the heavier but ineligible fork.
        right.adopt(0, &origin, left.blocks.clone()).unwrap();
        assert!(right.launch_anchor_matches());
        assert_eq!(right.height(), 8);
        let cert = one_key_certificate(&left, &left_key);
        let branch = left.branch(&left.branch_key(&cert.prepared.value)).unwrap();
        left.finish_checkpoint(cert, branch).unwrap();

        let mut fresh = Chain::open(cfg.clone(), &fresh_home.0).unwrap();
        assert!(fresh.adopt(0, &origin, left.blocks.clone()).is_err());
        assert_eq!(fresh.height(), 0);
        fresh.install_launch_anchor(9, other).unwrap();
        assert!(fresh.adopt(0, &origin, left.blocks.clone()).is_err());
        assert_eq!(fresh.finalized(), 0);
        right
            .adopt(
                7,
                &hex::encode(left.header(7).unwrap().hash()),
                left.blocks[7..].to_vec(),
            )
            .unwrap();
        assert_eq!(right.finalized(), 8);
        drop(right);
        let right = Chain::open(cfg, &right_home.0).unwrap();
        assert!(right.launch_anchor_matches());
        assert_eq!(right.header(8).unwrap(), left.header(8).unwrap());
        assert_eq!(right.finalized(), 8);
    }

    #[test]
    fn cold_join_persists_its_own_checkpoint_and_checks_a_fully_certified_candidate() {
        fn produce(home: &Directory, seed: u8) -> Chain {
            let key = Signer::from_seed(&[seed; 32]);
            let mut c = Chain::open(spec(), &home.0).unwrap();
            c.mine(key.account()).unwrap();
            c.queue(&key, Action::Bond { amount: 10 }).unwrap();
            while c.height() < 4 {
                c.mine(key.account()).unwrap();
            }
            let cert = one_key_certificate(&c, &key);
            let path = c.branch(&c.branch_key(&cert.prepared.value)).unwrap();
            c.finish_checkpoint(cert, path).unwrap();
            c
        }
        let first = Directory::fresh();
        let other = Directory::fresh();
        let home = Directory::fresh();
        let known = produce(&first, 1);
        let foreign = produce(&other, 2);
        let hash = known.header(5).unwrap().hash();
        let genesis = hex::encode(known.genesis);
        let mut node = Chain::open(spec(), &home.0).unwrap();
        node.trust_finalized(5, hash).unwrap();
        drop(node);
        let mut node = Chain::open(spec(), &home.0).unwrap();
        assert!(node.mining_job([4; 32], false).is_err());
        assert!(node.adopt(0, &genesis, foreign.blocks.clone()).is_err());
        assert!(node.adopt(0, &genesis, known.blocks[..4].to_vec()).is_err());
        assert_eq!((node.height(), node.finalized()), (0, 0));
        node.adopt(0, &genesis, known.blocks.clone()).unwrap();
        assert_eq!(node.awaiting_trust(), None);
        drop(node);
        let node = Chain::open(spec(), &home.0).unwrap();
        assert_eq!(node.header(node.finalized()).unwrap().hash(), hash);
    }

    #[test]
    fn mined_election_needs_outgoing_votes_and_replay_requires_every_predecessor() {
        let home = Directory::fresh();
        let peer = Directory::fresh();
        let config = Genesis {
            bootstrap_height: 4,
            snapshot_height: 8,
            pow_blocks: 10,
            ..spec()
        };
        let old = Signer::from_seed(&[10; 32]);
        let new = Signer::from_seed(&[11; 32]);
        let mut source = Chain::open(config.clone(), &home.0).unwrap();
        let mut follower = Chain::open(config.clone(), &peer.0).unwrap();
        source.mine(new.account()).unwrap();
        source.mine(old.account()).unwrap();
        source.queue(&old, Action::Bond { amount: 10 }).unwrap();
        while source.height() < 7 {
            source.mine(old.account()).unwrap();
        }
        source.queue(&new, Action::Bond { amount: 30 }).unwrap();
        let initial = one_key_certificate(&source, &old);
        let work = source
            .branch(&source.branch_key(&initial.prepared.value))
            .unwrap();
        source.finish_checkpoint(initial, work).unwrap();
        assert_eq!((source.height(), source.finalized()), (7, 6));
        follower
            .adopt(0, &hex::encode(source.genesis), source.blocks.clone())
            .unwrap();
        assert_eq!(source.pending.len(), 1);
        while source.height() < 10 {
            source.mine(new.account()).unwrap();
        }
        while follower.height() < 12 {
            follower.mine(old.account()).unwrap();
        }
        assert_ne!(source.hashes()[8], follower.hashes()[8]);

        let bogus = one_key_certificate(&source, &new);
        let branch = source
            .branch(&source.branch_key(&bogus.prepared.value))
            .unwrap();
        let before = source.summary(10).unwrap();
        assert!(source.finish_checkpoint(bogus, branch.clone()).is_err());
        assert_eq!(source.finalized(), 6);
        assert_eq!(source.summary(10).unwrap(), before);

        source
            .finish_checkpoint(one_key_certificate(&source, &old), branch)
            .unwrap();
        assert_eq!((source.height(), source.finalized()), (10, 8));
        assert_eq!(source.electorate().unwrap().members, &[(new.account(), 30)]);
        // Its newer finality proof outranks a taller, provisional mining tip.
        follower
            .adopt(7, &source.hashes()[7], source.blocks[7..].to_vec())
            .unwrap();
        assert_eq!(source.hashes(), follower.hashes());
        assert_eq!(follower.finalized(), 8);
        for expected_final in [10, 11] {
            let cert = one_key_certificate(&source, &new);
            let work = source
                .branch(&source.branch_key(&cert.prepared.value))
                .unwrap();
            source.finish_checkpoint(cert, work).unwrap();
            assert_eq!(source.finalized(), expected_final);
        }
        let tip = source.summary(11).unwrap();
        assert_eq!(tip["powIssued"], 2_500_000_000u64);
        assert_eq!(tip["posIssued"], 250_000_000u64);
        let id = source.genesis;
        let good = source.blocks.clone();
        drop(source);
        assert_eq!(
            Chain::open(config.clone(), &home.0)
                .unwrap()
                .summary(11)
                .unwrap(),
            tip
        );
        for h in [6usize, 8, 10] {
            let mut missing = good.clone();
            missing[h - 1].checkpoint = None;
            fs::write(home.0.join("chain.scale"), (id, missing).encode()).unwrap();
            assert!(
                Chain::open(config.clone(), &home.0).is_err(),
                "accepted missing proof at {h}"
            );
        }
    }

    #[test]
    fn disk_replay_validates_parent_genesis_and_exact_height_sequence() {
        let dir = Directory::fresh();
        let mut chain = Chain::open(spec(), &dir.0).unwrap();
        assert!(Chain::open(spec(), &dir.0).is_err());
        chain.mine([1; 32]).unwrap();
        let valid = chain.summary(1).unwrap();
        let mut blocks = chain.blocks.clone();
        let first = blocks[0].clone();
        let id = chain.genesis;
        drop(chain);
        assert_eq!(
            Chain::open(spec(), &dir.0).unwrap().summary(1).unwrap(),
            valid
        );
        let mut other = spec();
        other.difficulty += 1;
        assert!(Chain::open(other, &dir.0).is_err());
        blocks.push(first);
        fs::write(dir.0.join("chain.scale"), (id, blocks).encode()).unwrap();
        assert!(matches!(Chain::open(spec(),&dir.0),Err(e) if e.contains("consecutive")));
    }

    #[test]
    fn committed_choice_can_recover_its_archived_work_after_reorg_and_restart() {
        let home = Directory::fresh();
        let rival = Directory::fresh();
        let mut a = Chain::open(spec(), &home.0).unwrap();
        let mut b = Chain::open(spec(), &rival.0).unwrap();
        let validator = Signer::from_seed(&[3; 32]);
        a.mine(validator.account()).unwrap();
        a.queue(&validator, Action::Bond { amount: 10 }).unwrap();
        a.mine(validator.account()).unwrap();
        a.mine(validator.account()).unwrap();
        b.adopt(0, &hex::encode(a.genesis), a.blocks.clone())
            .unwrap();
        a.mine([1; 32]).unwrap();
        b.mine([2; 32]).unwrap();
        b.mine([2; 32]).unwrap();
        let choice = a.next_proposal().unwrap();
        let inst = a.instance().unwrap();
        let work = a.branch(&choice.parent).unwrap();
        let dir = a.votes_dir();
        let initial = checkpoint::NewView { promises: vec![] };
        let electorate = a.electorate().unwrap();
        let prepare = validator
            .prepare(&dir, &inst, 0, &choice, &initial, &electorate)
            .unwrap();
        let prepared = checkpoint::Prepared {
            view: 0,
            value: choice.clone(),
            votes: vec![prepare],
        };
        a.remember_branch(&choice.parent, &work).unwrap();
        validator
            .commit_checkpoint(&dir, &inst, &prepared, &electorate)
            .unwrap();
        let anchor = hex::encode(inst.anchor);
        a.adopt(3, &anchor, b.blocks[3..].to_vec()).unwrap();
        assert_ne!(a.next_proposal().unwrap(), choice);
        let provisional = a.summary(5).unwrap();
        drop(a);
        let mut a = Chain::open(spec(), &home.0).unwrap();
        let promise = validator.promise(&dir, &inst, 1).unwrap();
        let nv = checkpoint::NewView {
            promises: vec![promise],
        };
        let locked = checkpoint::required_value(&inst, 1, &nv, &a.electorate().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(locked, choice);
        let work = a.branch(&locked.parent).unwrap();
        a.check_value(&locked, &work).unwrap();
        assert_eq!(a.summary(5).unwrap(), provisional);
        let vote = validator
            .prepare(&dir, &inst, 1, &locked, &nv, &a.electorate().unwrap())
            .unwrap();
        let prepared = checkpoint::Prepared {
            view: 1,
            value: locked,
            votes: vec![vote],
        };
        let commit = validator
            .commit_checkpoint(&dir, &inst, &prepared, &a.electorate().unwrap())
            .unwrap();
        a.finish_checkpoint(
            Certificate {
                prepared,
                commits: vec![commit],
            },
            work,
        )
        .unwrap();
        assert_eq!(a.hashes()[4], hex::encode(choice.parent));
        let final_state = a.summary(5).unwrap();
        assert_eq!(final_state["existing"], provisional["existing"]);
        assert_eq!(final_state["powIssued"], 1_000_000_000u64);
        assert_eq!(final_state["posIssued"], 250_000_000u64);
        assert_eq!(final_state["checkpointView"], 1);
        assert!(a.adopt(3, &anchor, b.blocks[3..].to_vec()).is_err());
        drop(a);
        assert_eq!(
            Chain::open(spec(), &home.0).unwrap().summary(5).unwrap(),
            final_state
        );
    }

    #[test]
    fn uncertified_and_altered_blocks_cannot_replace_work_suffix() {
        let dir = Directory::fresh();
        let mut chain = Chain::open(spec(), &dir.0).unwrap();
        let signer = Signer::from_seed(&[1; 32]);
        chain.mine(signer.account()).unwrap();
        chain.queue(&signer, Action::Bond { amount: 10 }).unwrap();
        for _ in 0..4 {
            chain.mine(signer.account()).unwrap();
        }
        let before = chain.summary(5).unwrap();
        let proposal = chain.next_proposal().unwrap();
        assert!(chain.finish_pos(&proposal, vec![]).is_err());
        assert_eq!(before, chain.summary(5).unwrap());
        assert!(chain.vote(&signer, &proposal).is_err());
        let inst = chain.instance().unwrap();
        let journal = chain.votes_dir();
        let committee = chain.electorate().unwrap();
        let nv = checkpoint::NewView { promises: vec![] };
        let vote = signer
            .prepare(&journal, &inst, 0, &proposal, &nv, &committee)
            .unwrap();
        let prepared = checkpoint::Prepared {
            view: 0,
            value: proposal.clone(),
            votes: vec![vote],
        };
        let commit = signer
            .commit_checkpoint(&journal, &inst, &prepared, &committee)
            .unwrap();
        let cert = Certificate {
            prepared,
            commits: vec![commit],
        };
        let mut bogus = chain.candidate().unwrap().header;
        bogus.set_state_root(H256::repeat_byte(17));
        let block = Envelope {
            header: bogus,
            body: Payload::Pos,
            justification: vec![],
            checkpoint: Some(cert.clone()),
        };
        let anchor = chain.hashes()[4].clone();
        assert!(chain.adopt(4, &anchor, vec![block]).is_err());
        assert_eq!(before, chain.summary(5).unwrap());
        chain
            .finish_checkpoint(cert, chain.branch(&proposal.parent).unwrap())
            .unwrap();
        let at = chain.summary(5).unwrap();
        assert_eq!(at["phase"], "pos");
        assert_eq!(at["powIssued"], 1_000_000_000u64);
        assert_eq!(at["posIssued"], 250_000_000u64);
        assert_eq!(at["existing"], before["existing"]);
        drop(chain);
        assert_eq!(Chain::open(spec(), &dir.0).unwrap().summary(5).unwrap(), at);
    }
}
