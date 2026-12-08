use crate::{service::Client, Block};
use codec::{DecodeAll, Encode};
use sc_client_api::{backend::Backend, AuxStore};
use sc_consensus::{
    import_queue::Verifier, BlockImportParams, ForkChoiceStrategy, JustificationImport, StateAction,
};
use silt_consensus::{
    checkpoint::{self, Certificate, Committee, Instance},
    Proposal,
};
use silt_runtime::{
    sdk::{slots, ConsensusState, SiltApi, SiltFinalityApi, SiltSlotApi},
    Account, Header,
};
use sp_api::{Core, ProvideRuntimeApi};
use sp_blockchain::HeaderBackend;
use sp_core::H256;
use sp_runtime::{generic::DigestItem, traits::Header as _, Justification};
use std::{
    str::FromStr,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

pub const ENGINE: [u8; 4] = *b"SILT";
pub(crate) const SCP_ANCHOR_KEY: &[u8] = b"silt-sdk/private-scp-anchor/v1";
const ANCHOR_KEY: &[u8] = b"silt-sdk/first-election/v1";
// A staking block may carry the digest that FRAME independently regenerates
// when executing its authorized code update. Mining seals remain distinct.
pub(crate) fn staking_digest(logs: &[DigestItem]) -> bool {
    matches!(logs, [] | [DigestItem::RuntimeEnvironmentUpdated]) || staking_slot(logs).is_some()
}

pub(crate) fn staking_slot(logs: &[DigestItem]) -> Option<u64> {
    let data = match logs {
        [DigestItem::PreRuntime(slots::ENGINE, data)]
        | [DigestItem::PreRuntime(slots::ENGINE, data), DigestItem::RuntimeEnvironmentUpdated] => data,
        _ => return None,
    };
    u64::decode_all(&mut &data[..]).ok()
}

const MAX_CERTIFICATE_BYTES: usize = 1_048_576;

#[derive(Clone, Copy, Debug, PartialEq, Eq, codec::Encode, codec::Decode)]
pub struct LaunchAnchor {
    pub height: u32,
    pub hash: H256,
}

impl FromStr for LaunchAnchor {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let (height, hash) = s.split_once(':').ok_or("expected HEIGHT:0xHASH")?;
        let height = height.parse().map_err(|_| "invalid election height")?;
        if height == 0 {
            return Err("the funded election must follow genesis".into());
        }
        let hash = hash.parse().map_err(|_| "invalid election block hash")?;
        Ok(Self { height, hash })
    }
}

pub(crate) fn now_millis() -> Result<u64, String> {
    unix_millis(SystemTime::now())
}

pub(crate) fn unix_millis(at: SystemTime) -> Result<u64, String> {
    at.duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis()
        .try_into()
        .map_err(|_| "clock exceeds u64".into())
}

pub(crate) fn work_key(hash: H256) -> Vec<u8> {
    (b"silt-sdk/work/v1", hash).encode()
}

/// Check the announced opening against this node's clock. Header clock drift
/// tolerance applies only once mining has opened.
pub(crate) fn mining_open(now: u64, opening: u64) -> bool {
    now >= opening
}

#[test]
fn genesis_start_is_independent_of_header_clock_tolerance() {
    assert!(!mining_open(9_999, 10_000));
    assert!(mining_open(10_000, 10_000));
    assert!(mining_open(10_001, 10_000));
}

fn target_work(difficulty: u32) -> Result<u128, String> {
    if difficulty == 0 {
        return Err("zero mining difficulty".into());
    }
    let outcomes = 1u128 << 64;
    Ok(outcomes / (outcomes / u128::from(difficulty)))
}

fn preferred_work(hash: H256, work: u128, best: H256, best_work: u128) -> bool {
    work > best_work || (work == best_work && hash < best)
}

fn select_by_work(
    block: &mut BlockImportParams<Block>,
    difficulty: Option<u32>,
    hash: H256,
    best: H256,
    read_work: impl Fn(H256) -> Result<u128, String>,
) -> Result<bool, String> {
    let Some(difficulty) = difficulty else {
        return Ok(block.finalized);
    };
    let work = read_work(*block.header.parent_hash())?
        .checked_add(target_work(difficulty)?)
        .ok_or("work overflow")?;
    block.auxiliary.push((work_key(hash), Some(work.encode())));
    if block.finalized {
        return Ok(true);
    }
    let best_work = read_work(best)?;
    Ok(preferred_work(hash, work, best, best_work))
}

#[cfg(test)]
mod work_tests {
    use super::*;
    use sp_consensus::BlockOrigin;

    #[test]
    fn staking_never_reads_or_records_mining_work() {
        let parent = H256::repeat_byte(1);
        let hash = H256::repeat_byte(2);
        let best = H256::repeat_byte(3);
        let header = Header::new(33, H256::zero(), H256::zero(), parent, Default::default());
        let mut block = BlockImportParams::<Block>::new(BlockOrigin::Own, header);
        block.finalized = true;
        assert!(
            select_by_work(&mut block, None, hash, best, |_| panic!("PoS work lookup")).unwrap()
        );
        assert!(block.auxiliary.is_empty());

        // A certified mining block still persists work for mining descendants.
        assert!(select_by_work(&mut block, Some(2), hash, best, |h| {
            assert_eq!(h, parent);
            Ok(5)
        })
        .unwrap());
        assert_eq!(
            block.auxiliary,
            vec![(work_key(hash), Some(7u128.encode()))]
        );
    }
}

/// The same fork-specific anchor and signing electorate are used for local signing
/// and verification of peer certificates. Only a certificate may advance finality.
pub struct Ballot {
    pub equal_votes: bool,
    pub instance: Instance,
    pub members: Vec<(Account, u64)>,
    pub min_signers: u32,
    pub min_stake: u64,
    pub mined: bool,
}

#[derive(Clone)]
pub struct ImportVerifier {
    pub client: Arc<Client>,
    backend: Arc<sc_service::TFullBackend<Block>>,
    anchor: Option<LaunchAnchor>,
    #[cfg(feature = "private-scp")]
    pub(crate) scp: Option<Arc<silt_consensus::scp::Anchor>>,
    #[cfg(feature = "private-scp")]
    pub(crate) scp_import_lock: Arc<tokio::sync::Mutex<()>>,
}

impl ImportVerifier {
    pub(crate) fn slot_floor(&self, parent: H256) -> Result<Option<u64>, String> {
        let api = self.client.runtime_api();
        let version = api.version(parent).map_err(|e| e.to_string())?;
        if version.spec_version < 33 || version.spec_name.as_ref() != "silt-pq" {
            return Ok(None);
        }
        api.staking_slot_floor(parent)
            .map_err(|e| e.to_string())?
            .map_err(|_| "missing staking schedule in parent state".into())
    }

    fn check_staking_header(&self, parent: H256, header: &Header) -> Result<(), String> {
        let logs = header.digest().logs.as_slice();
        match self.slot_floor(parent)? {
            Some(floor) => {
                let slot = staking_slot(logs).ok_or("invalid shared-slot staking header")?;
                slots::check_child(floor, slot).map_err(str::to_owned)
            }
            None if matches!(logs, [] | [DigestItem::RuntimeEnvironmentUpdated]) => Ok(()),
            None => Err("unexpected staking header digest".into()),
        }
    }

    pub fn new(
        client: Arc<Client>,
        backend: Arc<sc_service::TFullBackend<Block>>,
        requested: Option<LaunchAnchor>,
    ) -> Result<Self, String> {
        Self::open(client, backend, requested, None)
    }

    pub(crate) fn open(
        client: Arc<Client>,
        backend: Arc<sc_service::TFullBackend<Block>>,
        requested: Option<LaunchAnchor>,
        private_anchor: Option<&[u8]>,
    ) -> Result<Self, String> {
        let stored = client.get_aux(SCP_ANCHOR_KEY).map_err(|e| e.to_string())?;
        #[cfg(not(feature = "private-scp"))]
        if stored.is_some() || private_anchor.is_some() {
            return Err("this database requires the private SCP node build".into());
        }
        #[cfg(feature = "private-scp")]
        let scp = crate::private_scp::load(&client, stored.as_deref(), private_anchor)?;
        let old = client
            .get_aux(ANCHOR_KEY)
            .map_err(|e| e.to_string())?
            .map(|v| LaunchAnchor::decode_all(&mut &v[..]).map_err(|e| e.to_string()))
            .transpose()?;
        if let (Some(a), Some(b)) = (old, requested) {
            if a != b {
                return Err("installed election conflicts with the supplied manifest".into());
            }
        }
        if old.is_none() {
            if let Some(anchor) = requested {
                client
                    .insert_aux(&[(ANCHOR_KEY, anchor.encode().as_slice())], &[])
                    .map_err(|e| e.to_string())?;
            }
        }
        let verifier = Self {
            client,
            backend,
            anchor: old.or(requested),
            #[cfg(feature = "private-scp")]
            scp,
            #[cfg(feature = "private-scp")]
            scp_import_lock: Default::default(),
        };
        verifier.resume_finality()?;
        Ok(verifier)
    }

    pub(crate) fn justification_engine(&self, height: u32) -> [u8; 4] {
        #[cfg(feature = "private-scp")]
        if self.scp.is_some() && height > silt_consensus::scp::TERMINAL_HEIGHT {
            return silt_consensus::scp::ENGINE;
        }
        let _ = height;
        ENGINE
    }

    pub fn state(&self, hash: H256) -> Result<ConsensusState, String> {
        self.client
            .runtime_api()
            .consensus_state(hash)
            .map_err(|e| e.to_string())
    }

    pub(crate) fn ancestor(&self, mut hash: H256, height: u32) -> Result<H256, String> {
        loop {
            let header = self
                .client
                .header(hash)
                .map_err(|e| e.to_string())?
                .ok_or("missing branch ancestor")?;
            if *header.number() == height {
                return Ok(hash);
            }
            if *header.number() < height {
                return Err("ancestor is above the branch".into());
            }
            {
                // Both canonical-height lookups must see the same chain.
                // Release the read guard before walking another side-branch header.
                let _import_guard = self.backend.get_import_lock().read();
                if self
                    .client
                    .hash(*header.number())
                    .map_err(|e| e.to_string())?
                    == Some(hash)
                {
                    return self
                        .client
                        .hash(height)
                        .map_err(|e| e.to_string())?
                        .ok_or("missing canonical ancestor".into());
                }
            }
            hash = *header.parent_hash();
        }
    }

    fn imported_work(&self, hash: H256) -> sp_blockchain::Result<Option<u128>> {
        if hash == self.client.info().genesis_hash {
            return Ok(Some(0));
        }
        self.client
            .get_aux(&work_key(hash))?
            .map(|bytes| {
                u128::decode_all(&mut &bytes[..])
                    .map_err(|e| sp_blockchain::Error::Backend(e.to_string()))
            })
            .transpose()
    }

    fn work(&self, hash: H256) -> Result<u128, String> {
        self.imported_work(hash)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "missing cumulative work for imported block".into())
    }

    /// SDK duplicate block imports do not rerun fork choice. A peer may
    /// advertise a verified mining suffix we already have on a side branch.
    /// After certification rewinds best, re-evaluate that suffix using only
    /// local executed state, stored work and the current finalized ancestry.
    pub(crate) fn reconsider_mined_tip(&self, hash: H256) -> sp_blockchain::Result<()> {
        use sc_client_api::backend::{
            BlockImportOperation, ImportNotificationAction, ImportSummary, LockImportRun,
        };
        let client = &*self.client;
        let info = client.info();
        if info.finalized_number == 0 || hash == info.best_hash {
            return Ok(());
        }
        let Some(header) = client.header(hash)? else {
            return Ok(());
        };
        if *header.number() <= info.finalized_number
            || !matches!(
                header.digest().logs.last(),
                Some(DigestItem::Seal(ENGINE, _))
            )
        {
            return Ok(());
        }
        let (Some(work), Some(best_work)) = (
            self.imported_work(hash)?,
            self.imported_work(info.best_hash)?,
        ) else {
            return Ok(());
        };
        if !preferred_work(hash, work, info.best_hash, best_work)
            || sp_blockchain::lowest_common_ancestor(client, hash, info.finalized_hash)?.hash
                != info.finalized_hash
        {
            return Ok(());
        }
        // Compute ancestry before the database write lock. A change in either
        // head invalidates the comparison; the next peer poll retries it.
        let route = if *header.parent_hash() == info.best_hash {
            None
        } else {
            Some(sp_blockchain::tree_route(
                client,
                info.best_hash,
                *header.parent_hash(),
            )?)
        };
        client.lock_import_and_run(|op| {
            let now = client.info();
            if (now.finalized_hash, now.best_hash) != (info.finalized_hash, info.best_hash)
                || client.block_status(hash)? != sp_consensus::BlockStatus::InChainWithState
            {
                return Ok(());
            }
            op.op.mark_head(hash)?;
            // Pool, new-head subscriptions and network announcements must see
            // the same route as a normal SDK import that switches the best tip.
            op.notify_imported = Some(ImportSummary {
                hash,
                origin: sp_consensus::BlockOrigin::NetworkBroadcast,
                header,
                is_new_best: true,
                storage_changes: None,
                tree_route: route,
                import_notification_action: ImportNotificationAction::RecentBlock,
            });
            Ok(())
        })
    }

    /// Terminal height and election are derived from funded state; they may move together.
    pub fn ballot_context(&self, branch: H256) -> Result<Ballot, String> {
        #[cfg(feature = "private-scp")]
        if self.scp.is_some() {
            return Err("private SCP chain does not use the NPoS ballot protocol".into());
        }
        let state = self.state(branch)?;
        let info = self.client.info();
        if info.finalized_number != 0
            && self.ancestor(branch, info.finalized_number)? != info.finalized_hash
        {
            return Err("branch does not extend finalized history".into());
        }
        self.ballot_after(branch, state, info.finalized_number)
    }

    /// Recreate the electorate that signed an already certified reward parent.
    /// At handoff the preceding finalized checkpoint is the mining snapshot.
    /// At session turnover the just-installed electorate signs the *next* height.
    pub fn reward_parent_ballot(&self, value: &Proposal) -> Result<Ballot, String> {
        let branch = H256(value.parent);
        let state = self.state(branch)?;
        let terminal = state.terminal_height.ok_or("missing terminal height")?;
        let height = u32::try_from(value.height).map_err(|e| e.to_string())?;
        if height < terminal {
            return Err("checkpoint precedes the terminal mining block".into());
        }
        let preceding = if height == terminal {
            let offset = state
                .first_election
                .and_then(|h| h.checked_sub(state.bootstrap_height))
                .ok_or("invalid first election")?;
            state
                .snapshot_height
                .checked_add(offset)
                .ok_or("snapshot height overflow")?
        } else {
            height - 1
        };
        let ballot = self.ballot_after(branch, state, preceding)?;
        if ballot.instance.height != value.height || ballot.instance.genesis != value.genesis {
            return Err("wrong historical reward ballot".into());
        }
        Ok(ballot)
    }

    fn ballot_after(
        &self,
        branch: H256,
        state: ConsensusState,
        finalized: u32,
    ) -> Result<Ballot, String> {
        let first = state
            .first_election
            .ok_or("waiting for a funded election")?;
        let manifest = self
            .anchor
            .ok_or("waiting for the verified launch election")?;
        let info = self.client.info();
        if first != manifest.height
            || (finalized < first && self.ancestor(branch, first)? != manifest.hash)
        {
            return Err("branch does not contain the verified funded election".into());
        }
        let offset = first
            .checked_sub(state.bootstrap_height)
            .ok_or("invalid first election")?;
        let first_vote = first.checked_add(2).ok_or("checkpoint height overflow")?;
        let snapshot = state
            .snapshot_height
            .checked_add(offset)
            .ok_or("election height overflow")?;
        let terminal = state
            .pow_blocks
            .checked_add(offset)
            .ok_or("terminal height overflow")?;
        let (height, anchor, electorate, mined) = if finalized < first_vote {
            (first_vote, first, first, true)
        } else if finalized < snapshot {
            (snapshot, first_vote, first, true)
        } else if finalized < terminal {
            (terminal, snapshot, snapshot, true)
        } else if finalized == terminal {
            (
                terminal.checked_add(1).ok_or("height overflow")?,
                terminal,
                snapshot,
                false,
            )
        } else {
            (
                finalized.checked_add(1).ok_or("height overflow")?,
                finalized,
                finalized,
                false,
            )
        };
        let anchor_hash = self.ancestor(branch, anchor)?;
        let electorate_hash = if anchor == electorate {
            anchor_hash
        } else {
            self.ancestor(branch, electorate)?
        };
        let voting = self.state(electorate_hash)?;
        // Both current and replayed ballots use the rules of their electorate's state.
        // When upgrading, this can differ from the version on the chain tip.
        let api = self.client.runtime_api();
        let version = api.version(electorate_hash).map_err(|e| e.to_string())?;
        let equal_votes = version.spec_version >= 30
            && api.equal_votes(electorate_hash).map_err(|e| e.to_string())?;
        Ok(Ballot {
            equal_votes,
            instance: Instance {
                genesis: info.genesis_hash.0,
                anchor: anchor_hash.0,
                height: u64::from(height),
            },
            members: voting.committee,
            min_stake: voting.min_signing_stake,
            min_signers: voting.min_signers,
            mined,
        })
    }

    pub(crate) fn verify_certificate(
        &self,
        header: &Header,
        bytes: &[u8],
        mined: bool,
    ) -> Result<(), String> {
        if *header.number() > 400_000 {
            let version = self.client.runtime_api().version(*header.parent_hash()).map_err(|e| e.to_string())?;
            let spec = version.spec_name.as_ref();
            if spec == "silt-scp-lab" || (spec == "silt-pq" && version.spec_version == crate::checkpoints::MAINNET_SCP_SPEC) {
                return Err("SCP blocks require the authorized SCP import path".into());
            }
        }
        if bytes.len() > MAX_CERTIFICATE_BYTES {
            return Err("oversized Silt justification".into());
        }
        let cert = Certificate::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())?;
        let ballot = self.ballot_context(*header.parent_hash())?;
        let proposal = Proposal {
            genesis: self.client.info().genesis_hash.0,
            parent: header.parent_hash().0,
            height: u64::from(*header.number()),
            hash: header.hash().0,
        };
        if ballot.mined != mined
            || ballot.instance.height != proposal.height
            || cert.prepared.value != proposal
        {
            return Err("certificate does not identify the expected checkpoint".into());
        }
        checkpoint::check_commit(
            &ballot.instance,
            &cert,
            &Committee {
                equal_votes: ballot.equal_votes,
                members: &ballot.members,
                min_signers: ballot.min_signers,
                min_stake: ballot.min_stake,
            },
        )
        .map_err(str::to_owned)?;
        Ok(())
    }

    pub(crate) fn validate_candidate(
        &self,
        candidate: &silt_consensus::driver::Candidate,
        ballot: &Ballot,
        preferred: bool,
    ) -> Result<Block, String> {
        let mut block: Block = silt_consensus::driver::decode_wire(&candidate.body)?;
        let sealed = block.header.clone();
        let parent = *sealed.parent_hash();
        let h = *sealed.number();
        let actual = self.ballot_context(parent)?;
        if actual.instance != ballot.instance
            || actual.members != ballot.members
            || actual.equal_votes != ballot.equal_votes
            || actual.mined != ballot.mined
            || candidate.value
                != (Proposal {
                    genesis: self.client.info().genesis_hash.0,
                    height: u64::from(h),
                    parent: parent.0,
                    hash: sealed.hash().0,
                })
            || candidate.value.height != ballot.instance.height
            || self
                .client
                .number(parent)
                .map_err(|e| e.to_string())?
                .and_then(|n| n.checked_add(1))
                != Some(h)
        {
            return Err("proposal does not extend the expected election and signing slot".into());
        }
        if ballot.mined {
            self.verify_pow(&mut block.header, &self.state(parent)?)?;
            if preferred && self.client.hash(h).map_err(|e| e.to_string())? != Some(sealed.hash()) {
                return Err("waiting for the preferred mined checkpoint".into());
            }
        } else {
            self.check_staking_header(parent, &sealed)?;
            if parent != self.client.info().finalized_hash {
                return Err("staking proposal must extend the finalized tip".into());
            }
        }
        // This executes every signed action, the one stage reward and both trie
        // root checks in the actual parent Wasm. Dropping this API drops its overlay.
        self.client
            .runtime_api()
            .execute_block(parent, block.clone().into())
            .map_err(|e| e.to_string())?;
        block.header = sealed;
        Ok(block)
    }

    fn verify_pow(
        &self,
        header: &mut Header,
        state: &ConsensusState,
    ) -> Result<(DigestItem, u32), String> {
        let seal = header.digest_mut().pop().ok_or("missing mining seal")?;
        let DigestItem::Seal(ENGINE, bytes) = &seal else {
            return Err("invalid mining seal".into());
        };
        let nonce = u64::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())?;
        let data = match header.digest().logs.as_slice() {
            [DigestItem::PreRuntime(ENGINE, data)] => data,
            #[cfg(feature = "private-scp-v40")]
            [DigestItem::PreRuntime(ENGINE, data), DigestItem::RuntimeEnvironmentUpdated] => data,
            _ => return Err("expected one timed mining digest".into()),
        };
        let (timestamp, difficulty) =
            <(u64, u32)>::decode_all(&mut &data[..]).map_err(|e| e.to_string())?;
        let now = now_millis()?;
        if !mining_open(now, state.mining_start_ms)
            || difficulty != state.next_difficulty
            || timestamp <= state.last_timestamp
            || timestamp > now.saturating_add(6_000)
        {
            return Err("incorrect mining difficulty or timestamp".into());
        }
        silt_consensus::check_work(
            &self.client.info().genesis_hash.0,
            &header.parent_hash().0,
            u64::from(*header.number()),
            &header.hash().0,
            difficulty,
            nonce,
        )
        .map_err(str::to_owned)?;
        Ok((seal, difficulty))
    }
}

#[async_trait::async_trait]
impl Verifier<Block> for ImportVerifier {
    async fn verify(
        &self,
        mut block: BlockImportParams<Block>,
    ) -> Result<BlockImportParams<Block>, String> {
        // A complete body, executed against its verified parent, is mandatory for this chain.
        if block.body.is_none()
            || !matches!(
                block.state_action,
                StateAction::Execute | StateAction::ExecuteIfPossible
            )
        {
            return Err("Silt requires full block execution".into());
        }
        block.state_action = StateAction::Execute;
        block.create_gap = false;
        let sealed = block.header.clone();
        let hash = sealed.hash();
        if block.post_hash.is_some_and(|claimed| claimed != hash) {
            return Err("block hash mismatch".into());
        }
        let parent = *sealed.parent_hash();
        let height = *sealed.number();
        let info = self.client.info();
        if info.finalized_number > 0
            && (height <= info.finalized_number
                || self.ancestor(parent, info.finalized_number)? != info.finalized_hash)
        {
            return Err("new block does not extend finalized history".into());
        }
        crate::checkpoints::check(
            &format!("{:x}", info.genesis_hash),
            height,
            &format!("{:x}", hash),
        )?;
        // Refuse a branch that forks too far below our best block. Its fork
        // point must be at or above the floor, so the floor's canonical block
        // must be an ancestor of the new block. Finality already pins
        // everything up to the finalized block, so only check above it.
        if let Some(floor) = crate::checkpoints::fork_floor(info.best_number)
            .filter(|floor| *floor > info.finalized_number)
        {
            let canonical = self.client.hash(floor).map_err(|e| e.to_string())?;
            if height <= floor || Some(self.ancestor(parent, floor)?) != canonical {
                return Err(format!(
                    "refusing a reorg deeper than {} blocks: block {height} does not extend block {floor} of the best chain",
                    crate::checkpoints::MAX_REORG_DEPTH
                ));
            }
        }
        #[cfg(feature = "private-scp")]
        if let Some(anchor) = &self.scp {
            let terminal = silt_consensus::scp::TERMINAL_HEIGHT;
            if height > terminal {
                self.check_scp_import(&mut block, anchor)?;
                return Ok(block);
            }
            if height == terminal && hash.0 != anchor.terminal() {
                return Err("terminal PoW block disagrees with the private launch anchor".into());
            }
        }
        if height > 400_000 {
            let version = self.client.runtime_api().version(parent).map_err(|e| e.to_string())?;
            let spec = version.spec_name.as_ref();
            if spec == "silt-scp-lab" || (spec == "silt-pq" && version.spec_version == crate::checkpoints::MAINNET_SCP_SPEC) {
                return Err("SCP blocks require the authorized SCP import path".into());
            }
        }
        let state = self.state(parent)?;
        let mined = !state.pos_active && state.terminal_height.is_none_or(|last| height <= last);
        let proof = block
            .justifications
            .as_ref()
            .map(|j| {
                if j.iter().count() != 1 {
                    return Err("expected one Silt justification");
                }
                j.get(ENGINE).ok_or("unknown justification engine")
            })
            .transpose()?;
        if let Some(proof) = proof {
            self.verify_certificate(&sealed, proof, mined)?;
        } else if !mined {
            return Err("missing staking certificate".into());
        }
        block.finalized = proof.is_some();
        let difficulty = if mined {
            let (seal, difficulty) = self.verify_pow(&mut block.header, &state)?;
            block.post_digests.push(seal);
            Some(difficulty)
        } else {
            self.check_staking_header(parent, &sealed)?;
            None
        };
        let mut wins = select_by_work(&mut block, difficulty, hash, info.best_hash, |h| {
            self.work(h)
        })?;
        if let Some(pin) = self
            .anchor
            .filter(|pin| info.finalized_number < pin.height && height >= pin.height)
        {
            let election = if height == pin.height {
                hash
            } else {
                self.ancestor(parent, pin.height)?
            };
            if election != pin.hash {
                return Err("conflicting launch election".into());
            }
            if info.best_number < pin.height
                || self.ancestor(info.best_hash, pin.height)? != pin.hash
            {
                wins = true;
            }
        }
        block.fork_choice = Some(ForkChoiceStrategy::Custom(wins));
        Ok(block)
    }
}

#[async_trait::async_trait]
impl JustificationImport<Block> for ImportVerifier {
    type Error = sp_consensus::Error;
    async fn on_start(&mut self) -> Vec<(H256, u32)> {
        Vec::new()
    }
    async fn import_justification(
        &mut self,
        hash: H256,
        number: u32,
        proof: Justification,
    ) -> Result<(), Self::Error> {
        let bad = |msg: &str| sp_consensus::Error::ClientImport(msg.to_owned());
        if proof.0 != self.justification_engine(number) {
            return Err(bad("unknown justification engine"));
        }
        let header = self
            .client
            .header(hash)
            .map_err(|e| bad(&e.to_string()))?
            .ok_or_else(|| bad("unknown checkpoint"))?;
        if *header.number() != number {
            return Err(bad("wrong checkpoint height"));
        }
        self.commit_proof(hash, proof, false)
            .map_err(sp_consensus::Error::ClientImport)
    }
}
