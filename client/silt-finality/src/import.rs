//! Block import wrapper and justification import: a block that arrives with a Silt
//! finality justification (a [`FinalityCertificate`]) is finalized once the certificate is
//! checked against the committee recorded in the chain's own state.

use crate::{Number, chain::ClientChain};
use codec::Decode;
use sc_client_api::{AuxStore, Backend, BlockBackend, Finalizer, HeaderBackend};
use sc_consensus::{BlockCheckParams, BlockImport, BlockImportParams, ImportResult, JustificationImport};
use sp_api::ProvideRuntimeApi;
use sp_blockchain::HeaderMetadata;
use sp_core::H256;
use sp_runtime::{
    Justification,
    traits::{Block as BlockT, Header as HeaderT},
};
use sp_silt_consensus::{FinalityCertificate, SILT_FINALITY_ENGINE_ID, SiltConsensusApi};
use std::sync::Arc;

/// Check a justification for block `(hash, number)`.
pub fn verify_justification<B, BE, C>(
    chain: &ClientChain<B, BE, C>,
    hash: H256,
    number: Number,
    data: &[u8],
) -> Result<FinalityCertificate, String>
where
    B: BlockT<Hash = H256>,
    B::Header: HeaderT<Number = Number>,
    BE: Backend<B> + 'static,
    C: HeaderBackend<B>
        + HeaderMetadata<B, Error = sp_blockchain::Error>
        + Finalizer<B, BE>
        + AuxStore
        + BlockBackend<B>
        + ProvideRuntimeApi<B>
        + Send
        + Sync
        + 'static,
    C::Api: SiltConsensusApi<B>,
{
    let cert = FinalityCertificate::decode(&mut &data[..]).map_err(|e| e.to_string())?;
    if cert.target_hash != hash || cert.target_number != number {
        return Err("justification is for another block".into());
    }
    let client = &chain.client;
    let api = client.runtime_api();
    let st = api.finality_state(hash).map_err(|e| e.to_string())?;
    let allowed = cert.set_id == st.current_set_id
        || st.pending_change.is_some_and(|(s, b)| s == cert.set_id && number >= b);
    if !allowed {
        return Err(format!("justification by set {} not allowed at #{number}", cert.set_id));
    }
    let members = api
        .committee(hash, cert.set_id)
        .map_err(|e| e.to_string())?
        .ok_or("unknown committee")?;
    let keyed: Vec<_> = members.into_iter().map(|(s, _, k)| (s, k)).collect();
    let genesis = client.hash(0).map_err(|e| e.to_string())?.ok_or("no genesis")?;
    cert.check(&genesis, &keyed, |h, n| {
        if n == number {
            return *h == hash;
        }
        if n < number {
            return false;
        }
        sp_blockchain::tree_route(&**client, hash, *h).is_ok_and(|r| r.common_block().hash == hash)
    })
    .map_err(|e| format!("{e:?}"))?;
    crate::watermark::observe_round(cert.set_id, cert.round);
    Ok(cert)
}

/// Wraps the inner block import (the client).
pub struct SiltBlockImport<B: BlockT, BE, C, I> {
    inner: I,
    chain: Arc<ClientChain<B, BE, C>>,
}

impl<B: BlockT, BE, C, I: Clone> Clone for SiltBlockImport<B, BE, C, I> {
    fn clone(&self) -> Self {
        Self { inner: self.inner.clone(), chain: self.chain.clone() }
    }
}

impl<B: BlockT, BE, C, I> SiltBlockImport<B, BE, C, I> {
    pub fn new(inner: I, chain: Arc<ClientChain<B, BE, C>>) -> Self {
        Self { inner, chain }
    }
}

#[async_trait::async_trait]
impl<B, BE, C, I> BlockImport<B> for SiltBlockImport<B, BE, C, I>
where
    B: BlockT<Hash = H256>,
    B::Header: HeaderT<Number = Number>,
    BE: Backend<B> + 'static,
    C: HeaderBackend<B>
        + HeaderMetadata<B, Error = sp_blockchain::Error>
        + Finalizer<B, BE>
        + AuxStore
        + BlockBackend<B>
        + ProvideRuntimeApi<B>
        + Send
        + Sync
        + 'static,
    C::Api: SiltConsensusApi<B>,
    I: BlockImport<B, Error = sp_consensus::Error> + Send + Sync,
{
    type Error = sp_consensus::Error;

    async fn check_block(&self, block: BlockCheckParams<B>) -> Result<ImportResult, Self::Error> {
        self.inner.check_block(block).await
    }

    async fn import_block(&self, mut block: BlockImportParams<B>) -> Result<ImportResult, Self::Error> {
        let hash = block.post_hash();
        let number = *block.header.number();
        let ours = block
            .justifications
            .take()
            .and_then(|j| j.into_justification(SILT_FINALITY_ENGINE_ID));
        let change = sp_silt_consensus::find_consensus_log(block.header.digest().logs()).is_some();
        let mut result = self.inner.import_block(block).await?;
        // A committee-change block without its justification: ask peers for it (sync keeps
        // retrying), as GRANDPA does. A node that did not vote, or missed the old set's
        // commit, could otherwise never learn that the change was finalized.
        if let ImportResult::Imported(aux) = &mut result {
            if change && ours.is_none() {
                aux.needs_justification = true;
            }
        }
        if let (ImportResult::Imported(_), Some(data)) = (&result, ours) {
            match verify_justification(&self.chain, hash, number, &data) {
                Ok(cert) => {
                    if let Err(e) = self.chain.apply_finality(hash, number, &cert) {
                        log::warn!(target: crate::LOG_TARGET, "cannot finalize #{number} from its justification: {e}");
                    }
                }
                Err(e) => log::warn!(target: crate::LOG_TARGET, "bad justification for #{number}: {e}"),
            }
        }
        Ok(result)
    }
}

#[async_trait::async_trait]
impl<B, BE, C, I> JustificationImport<B> for SiltBlockImport<B, BE, C, I>
where
    B: BlockT<Hash = H256>,
    B::Header: HeaderT<Number = Number>,
    BE: Backend<B> + 'static,
    C: HeaderBackend<B>
        + HeaderMetadata<B, Error = sp_blockchain::Error>
        + Finalizer<B, BE>
        + AuxStore
        + BlockBackend<B>
        + ProvideRuntimeApi<B>
        + Send
        + Sync
        + 'static,
    C::Api: SiltConsensusApi<B>,
    I: Send + Sync,
{
    type Error = sp_consensus::Error;

    async fn on_start(&mut self) -> Vec<(H256, Number)> {
        Vec::new()
    }

    async fn import_justification(&mut self, hash: H256, number: Number, justification: Justification) -> Result<(), Self::Error> {
        if justification.0 != SILT_FINALITY_ENGINE_ID {
            return Ok(());
        }
        let cert = verify_justification(&self.chain, hash, number, &justification.1)
            .map_err(sp_consensus::Error::ClientImport)?;
        self.chain
            .apply_finality(hash, number, &cert)
            .map_err(sp_consensus::Error::ClientImport)
    }
}
