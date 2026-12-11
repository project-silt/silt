//! Silt slots: block production by the slot leader drawn from Silt seats.
//!
//! Aura-shaped (credit: `sc-consensus-aura`, Parity Technologies, Apache-2.0): fixed 3 s
//! slots, one leader per slot, a pre-runtime digest naming the slot and seat, and a seal over
//! the header. Differences: the leader is drawn from the eligible seats by a seeded hash on
//! chain (`SiltConsensusApi::slot_leader`), the seal is ML-DSA-65, and a seal journal
//! (Silt's own "record before signing" rule) stops a restarted node from sealing two blocks
//! for one slot.

use codec::{Decode, Encode};
use futures::{FutureExt, TryFutureExt};
use log::{debug, info, warn};
use sc_client_api::{AuxStore, BlockOf};
use sc_consensus::{BlockImport, BlockImportParams, ForkChoiceStrategy, StateAction, Verifier};
use sc_consensus_slots::{InherentDataProviderExt, SlotInfo, SlotProportion, StorageChanges};
use sc_transaction_pool_api::OffchainTransactionPoolFactory;
use sp_api::{ApiExt, ProvideRuntimeApi};
use sp_blockchain::HeaderBackend;
use sp_consensus::{BlockOrigin, Environment, Error as ConsensusError, Proposer, SyncOracle};
use sp_consensus_slots::Slot;
use sp_core::H256;
use sp_inherents::CreateInherentDataProviders;
use sp_runtime::{
    DigestItem,
    traits::{Block as BlockT, Header as HeaderT},
};
use sc_silt_finality::{SeatKeystore, environment::Doppelganger};
use sp_silt_consensus::{
    BlockEquivocationProof, KeyGen, SeatId, SiltConsensusApi, SiltPreDigest, Signer, check_header_seal, context,
    find_pre_digest, seal_item, seal_payload,
};
use std::{marker::PhantomData, pin::Pin, sync::Arc, time::Duration};

const LOG_TARGET: &str = "silt-slots";

/// A slot claim: the leading seat, its key generation and signer.
pub type Claim = (SeatId, KeyGen, Arc<Signer>);

fn seal_journal_key(seat: SeatId, slot: u64) -> Vec<u8> {
    let mut k = b"silt-slots/seal/".to_vec();
    k.extend_from_slice(&(seat, slot).encode());
    k
}

/// Record `(seat, slot) -> hash` in the aux DB before sealing. `false` if a different block
/// was already sealed for this seat and slot.
pub fn journal_seal<C: AuxStore>(client: &C, seat: SeatId, slot: u64, hash: H256) -> bool {
    let key = seal_journal_key(seat, slot);
    match client.get_aux(&key) {
        Ok(Some(raw)) => H256::decode(&mut &raw[..]).is_ok_and(|h| h == hash),
        Ok(None) => client.insert_aux(&[(key.as_slice(), hash.encode().as_slice())], &[]).is_ok(),
        Err(_) => false,
    }
}

fn journaled<C: AuxStore>(client: &C, seat: SeatId, slot: u64) -> Option<H256> {
    let raw = client.get_aux(&seal_journal_key(seat, slot)).ok()??;
    H256::decode(&mut &raw[..]).ok()
}

/// The slot worker.
pub struct SiltSlotWorker<B, C, E, I, SO, L> {
    pub client: Arc<C>,
    pub block_import: I,
    pub env: E,
    pub sync_oracle: SO,
    pub justification_sync_link: L,
    pub keystore: Arc<SeatKeystore>,
    pub doppelganger: Arc<Doppelganger>,
    pub genesis: H256,
    pub force_authoring: bool,
    pub block_proposal_slot_portion: SlotProportion,
    pub _p: PhantomData<B>,
}

#[async_trait::async_trait]
impl<B, C, E, I, SO, L, Error> sc_consensus_slots::SimpleSlotWorker<B> for SiltSlotWorker<B, C, E, I, SO, L>
where
    B: BlockT<Hash = H256>,
    C: ProvideRuntimeApi<B> + BlockOf + AuxStore + HeaderBackend<B> + Send + Sync,
    C::Api: SiltConsensusApi<B>,
    E: Environment<B, Error = Error> + Send + Sync,
    E::Proposer: Proposer<B, Error = Error>,
    I: BlockImport<B> + Send + Sync + 'static,
    SO: SyncOracle + Send + Clone + Sync,
    L: sc_consensus::JustificationSyncLink<B>,
    Error: std::error::Error + Send + From<ConsensusError> + 'static,
{
    type BlockImport = I;
    type SyncOracle = SO;
    type JustificationSyncLink = L;
    type CreateProposer = Pin<Box<dyn futures::Future<Output = Result<E::Proposer, ConsensusError>> + Send + 'static>>;
    type Proposer = E::Proposer;
    type Claim = Claim;
    type AuxData = ();

    fn logging_target(&self) -> &'static str {
        LOG_TARGET
    }

    fn block_import(&mut self) -> &mut Self::BlockImport {
        &mut self.block_import
    }

    fn aux_data(&self, _header: &B::Header, _slot: Slot) -> Result<(), ConsensusError> {
        Ok(())
    }

    fn authorities_len(&self, _: &()) -> Option<usize> {
        None
    }

    async fn claim_slot(&mut self, header: &B::Header, slot: Slot, _: &()) -> Option<Claim> {
        // The best block's slot is part of a first-use key's floor (silt/NPOS.md 6.3).
        if let Some(parent) = find_pre_digest(header.digest().logs()) {
            sc_silt_finality::watermark::observe_slot(parent.slot);
        }
        let (seat, kg, key) = self.client.runtime_api().slot_leader(header.hash(), *slot).ok()??;
        let signer = self.keystore.signer(&key.key_hash())?;
        if !self.doppelganger.can_sign(seat) {
            debug!(target: LOG_TARGET, "seat {seat} leads slot {slot} but may not sign yet (doppelganger check)");
            return None;
        }
        if self.doppelganger.probe_slot(seat) {
            info!(target: LOG_TARGET, "👀 Seat {seat} leads slot {slot}, its first since start: not sealing it (doppelganger probe)");
            return None;
        }
        Some((seat, kg, signer))
    }

    fn pre_digest_data(&self, slot: Slot, claim: &Claim) -> Vec<DigestItem> {
        vec![SiltPreDigest { slot: *slot, seat: claim.0, key_gen: claim.1 }.to_digest_item()]
    }

    async fn block_import_params(
        &self,
        header: B::Header,
        header_hash: &H256,
        body: Vec<B::Extrinsic>,
        storage_changes: StorageChanges<B>,
        claim: Claim,
        _: (),
    ) -> Result<BlockImportParams<B>, ConsensusError> {
        let pre = find_pre_digest(header.digest().logs()).ok_or_else(|| ConsensusError::Other("no pre-digest".into()))?;
        if !journal_seal(&*self.client, claim.0, pre.slot, *header_hash) {
            return Err(ConsensusError::Other(
                format!("seal journal: seat {} already sealed another block for slot {}", claim.0, pre.slot).into(),
            ));
        }
        // Silt: the signing watermark next to the key (silt/NPOS.md 6.3).
        if !sc_silt_finality::watermark::allow_seal(&claim.2.key_hash(), pre.slot) {
            return Err(ConsensusError::Other(
                format!("signing watermark: seat {} may not seal slot {} (at or below its watermark, or no watermark yet)", claim.0, pre.slot).into(),
            ));
        }
        let sig = claim.2.sign(context::SEAL, &seal_payload(&self.genesis, header_hash));
        let mut import = BlockImportParams::new(BlockOrigin::Own, header);
        import.post_digests.push(seal_item(&sig));
        import.body = Some(body);
        import.state_action = StateAction::ApplyChanges(sc_consensus::StorageChanges::Changes(storage_changes));
        import.fork_choice = Some(ForkChoiceStrategy::LongestChain);
        Ok(import)
    }

    fn force_authoring(&self) -> bool {
        self.force_authoring
    }

    fn sync_oracle(&mut self) -> &mut SO {
        &mut self.sync_oracle
    }

    fn justification_sync_link(&mut self) -> &mut L {
        &mut self.justification_sync_link
    }

    fn proposer(&mut self, block: &B::Header) -> Self::CreateProposer {
        self.env
            .init(block)
            .map_err(|e| ConsensusError::ClientImport(format!("{e:?}")))
            .boxed()
    }

    fn telemetry(&self) -> Option<sc_telemetry::TelemetryHandle> {
        None
    }

    fn proposing_remaining_duration(&self, slot_info: &SlotInfo<B>) -> Duration {
        let parent_slot = find_pre_digest(slot_info.chain_head.digest().logs()).map(|p| Slot::from(p.slot));
        sc_consensus_slots::proposing_remaining_duration(
            parent_slot,
            slot_info,
            &self.block_proposal_slot_portion,
            None,
            sc_consensus_slots::SlotLenienceType::Exponential,
            LOG_TARGET,
        )
    }
}

/// Verifies imported blocks: pre-digest, leader, seal, and block equivocation.
pub struct SiltVerifier<B: BlockT, C, CIDP> {
    pub client: Arc<C>,
    pub create_inherent_data_providers: CIDP,
    pub genesis: H256,
    pub pool: Option<OffchainTransactionPoolFactory<B>>,
    pub keystore: Arc<SeatKeystore>,
    pub doppelganger: Arc<Doppelganger>,
    /// Slot at which this node started. Seals from earlier slots are history (seen while
    /// syncing, possibly made by this same node before a restart that lost its database);
    /// only later seals can come from another live node running our key.
    pub started_slot: u64,
}

#[async_trait::async_trait]
impl<B, C, CIDP> Verifier<B> for SiltVerifier<B, C, CIDP>
where
    B: BlockT<Hash = H256>,
    C: ProvideRuntimeApi<B> + AuxStore + HeaderBackend<B> + Send + Sync,
    C::Api: SiltConsensusApi<B>,
    CIDP: CreateInherentDataProviders<B, ()> + Send + Sync,
    CIDP::InherentDataProviders: InherentDataProviderExt + Send + Sync,
{
    async fn verify(&self, mut block: BlockImportParams<B>) -> Result<BlockImportParams<B>, String> {
        if block.with_state() || block.state_action.skip_execution_checks() {
            block.fork_choice = Some(ForkChoiceStrategy::Custom(block.with_state()));
            return Ok(block);
        }
        let hash = block.header.hash();
        let parent = *block.header.parent_hash();
        let pre = find_pre_digest(block.header.digest().logs()).ok_or("missing Silt pre-digest")?;

        let idp = self
            .create_inherent_data_providers
            .create_inherent_data_providers(parent, ())
            .await
            .map_err(|e| e.to_string())?;
        let slot_now = idp.slot();
        if pre.slot > u64::from(slot_now).saturating_add(1) {
            return Err(format!("block {hash:?} is for slot {}, more than one slot in the future", pre.slot));
        }

        let api = self.client.runtime_api();
        let (seat, kg, key) = api
            .slot_leader(parent, pre.slot)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("no leader for slot {} at {parent:?}", pre.slot))?;
        if seat != pre.seat || kg != pre.key_gen {
            return Err(format!("block {hash:?}: seat {} is not the leader of slot {} (seat {seat} is)", pre.seat, pre.slot));
        }
        if check_header_seal(&block.header, &self.genesis, &key) != Some(pre) {
            return Err(format!("block {hash:?}: bad seal"));
        }
        // The slot floor of a first-use key (silt/NPOS.md 6.3).
        sc_silt_finality::watermark::observe_slot(pre.slot);

        // Doppelganger: a seal by one of our seats that this node did not make.
        if block.origin != BlockOrigin::Own
            && pre.slot >= self.started_slot
            && self.keystore.signer(&key.key_hash()).is_some()
            && journaled(&*self.client, seat, pre.slot) != Some(sealed_pre_hash(&block.header))
        {
            self.doppelganger.seen_foreign(seat, "block seal");
        }

        // Equivocation: two blocks by one seat for one slot.
        if let Some(proof) = sc_consensus_slots::check_equivocation(
            &*self.client,
            Slot::from(u64::from(slot_now).saturating_add(1)),
            Slot::from(pre.slot),
            &block.header,
            &(seat, kg),
        )
        .ok()
        .flatten()
        // The same block with another encoding of its seal is not a second block: compare
        // the headers without their seals, as the runtime's proof check does (C-L3).
        .filter(|p| sealed_pre_hash(&p.first_header) != sealed_pre_hash(&p.second_header))
        {
            warn!(target: LOG_TARGET, "⚠️ Seat {seat} sealed two blocks for slot {}; reporting", pre.slot);
            let report = BlockEquivocationProof {
                slot: pre.slot,
                seat,
                key_gen: kg,
                first: proof.first_header,
                second: proof.second_header,
            };
            let best = self.client.info().best_hash;
            let mut api = self.client.runtime_api();
            if let Some(pool) = &self.pool {
                api.register_extension(pool.offchain_transaction_pool(best));
            }
            match api.submit_block_equivocation_report(best, report) {
                Ok(true) => info!(target: LOG_TARGET, "block equivocation report submitted"),
                // `false`: the pool refused the unsigned report. Normally a duplicate: every
                // node that imports both blocks reports, the report's tag is the offence's
                // canonical key (seat, slot; C-M1), so once one report is pending (or the
                // offence is already on chain) the others are refused.
                Ok(false) => info!(
                    target: LOG_TARGET,
                    "block equivocation by seat {seat} already reported (pending or on chain); this node's copy was not needed"
                ),
                Err(e) => warn!(target: LOG_TARGET, "block equivocation report failed: {e:?}"),
            }
        }

        // Move the seal to the post-digests.
        let seal = block.header.digest_mut().pop().ok_or("missing seal")?;
        block.post_digests.push(seal);
        block.post_hash = Some(hash);
        block.fork_choice = Some(ForkChoiceStrategy::LongestChain);
        Ok(block)
    }
}

fn sealed_pre_hash<H: HeaderT<Hash = H256>>(header: &H) -> H256 {
    let mut h = header.clone();
    h.digest_mut().pop();
    h.hash()
}

/// Manual-seal digest provider (`--sealing`): writes a `SiltPreDigest` for the slot of the
/// block's timestamp and that slot's leader. No seal: the runtime does not check seals.
pub struct SiltConsensusDataProvider<B, C> {
    pub client: Arc<C>,
    pub slot_duration_ms: u64,
    pub _p: PhantomData<B>,
}

impl<B, C> sc_consensus_manual_seal::consensus::ConsensusDataProvider<B> for SiltConsensusDataProvider<B, C>
where
    B: BlockT<Hash = H256>,
    C: ProvideRuntimeApi<B> + Send + Sync,
    C::Api: SiltConsensusApi<B>,
{
    type Proof = ();

    fn create_digest(
        &self,
        parent: &B::Header,
        inherents: &sp_inherents::InherentData,
    ) -> Result<sp_runtime::Digest, sc_consensus_manual_seal::Error> {
        use sp_timestamp::TimestampInherentData;
        let ts = inherents
            .timestamp_inherent_data()
            .map_err(|e| sc_consensus_manual_seal::Error::StringError(e.to_string()))?
            .ok_or_else(|| sc_consensus_manual_seal::Error::StringError("no timestamp".into()))?;
        let slot = ts.as_millis() / self.slot_duration_ms.max(1);
        let (seat, key_gen, _) = self
            .client
            .runtime_api()
            .slot_leader(parent.hash(), slot)
            .map_err(|e| sc_consensus_manual_seal::Error::StringError(e.to_string()))?
            .ok_or_else(|| sc_consensus_manual_seal::Error::StringError(format!("no leader for slot {slot}")))?;
        Ok(sp_runtime::Digest { logs: vec![SiltPreDigest { slot, seat, key_gen }.to_digest_item()] })
    }

    fn append_block_import(
        &self,
        _parent: &B::Header,
        _params: &mut BlockImportParams<B>,
        _inherents: &sp_inherents::InherentData,
        _proof: (),
    ) -> Result<(), sc_consensus_manual_seal::Error> {
        Ok(())
    }
}

/// The slot inherent-data provider: carries the current slot for the slot worker (Silt
/// needs no slot inherent; the slot is in the pre-digest).
pub struct SlotProvider(pub Slot);

impl std::ops::Deref for SlotProvider {
    type Target = Slot;
    fn deref(&self) -> &Slot {
        &self.0
    }
}

#[async_trait::async_trait]
impl sp_inherents::InherentDataProvider for SlotProvider {
    async fn provide_inherent_data(&self, _: &mut sp_inherents::InherentData) -> Result<(), sp_inherents::Error> {
        Ok(())
    }
    async fn try_handle_error(
        &self,
        _: &sp_inherents::InherentIdentifier,
        _: &[u8],
    ) -> Option<Result<(), sp_inherents::Error>> {
        None
    }
}

impl SlotProvider {
    pub fn from_timestamp(ts: sp_timestamp::Timestamp, slot_ms: u64) -> Self {
        Self(Slot::from(ts.as_millis() / slot_ms.max(1)))
    }
}
