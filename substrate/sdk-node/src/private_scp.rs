//! Operator-pinned private SCP block import. The runtime still executes each block body.
use crate::{
    consensus::{ImportVerifier, SCP_ANCHOR_KEY},
    service::Client,
    Block,
};
use sc_client_api::{AuxStore, StorageProvider};
use sc_consensus::{BlockImportParams, ForkChoiceStrategy};
use silt_consensus::scp::{Anchor, ENGINE, TERMINAL_HEIGHT};
use silt_runtime::Header;
use sp_blockchain::HeaderBackend;
use sp_runtime::{generic::DigestItem, traits::Header as _};
use std::sync::Arc;

pub(crate) fn load(
    client: &Client,
    stored: Option<&[u8]>,
    requested: Option<&[u8]>,
) -> Result<Option<Arc<Anchor>>, String> {
    let Some(bytes) = requested.or(stored) else {
        return Ok(None);
    };
    let anchor = Anchor::from_json(bytes)?;
    check_roster(client, client.info().best_hash, &anchor, false)?;
    if client.info().genesis_hash.0 != anchor.genesis() {
        return Err("wrong private SCP genesis".into());
    }
    if let Some(old) = stored {
        if Anchor::from_json(old)?.session() != anchor.session() {
            return Err("private SCP trust conflicts with the database".into());
        }
    } else {
        if client.info().best_number > TERMINAL_HEIGHT {
            return Err("cannot replace already imported post-terminal history".into());
        }
        if client.info().best_number == TERMINAL_HEIGHT
            && client.info().best_hash.0 != anchor.terminal()
        {
            return Err("private terminal does not match the existing block".into());
        }
        client
            .insert_aux(&[(SCP_ANCHOR_KEY, bytes)], &[])
            .map_err(|e| e.to_string())?;
    }
    Ok(Some(Arc::new(anchor)))
}

// At the terminal boundary verify the charter in the exact PoW parent state.
// During historical replay a v33 node cannot read a charter from its future.
fn check_roster(
    client: &Client,
    at: sp_core::H256,
    anchor: &Anchor,
    terminal: bool,
) -> Result<(), String> {
    use sp_api::{Core, ProvideRuntimeApi};
    let version = client
        .runtime_api()
        .version(at)
        .map_err(|e| e.to_string())?;
    let roster_key =
        sp_core::storage::StorageKey(silt_runtime::sdk::scp::roster_storage_key().to_vec());
    if version.spec_name.as_ref() == "silt-scp-lab" && (matches!(version.spec_version, 39..=41) || (cfg!(feature = "private-scp-v42") && version.spec_version == 42)) {
        if let Some(stored) = client.storage(client.info().genesis_hash, &roster_key).map_err(|e| e.to_string())? {
            if stored.0.as_slice() == anchor.roster_commitment().as_slice() {
                return Ok(());
            }
            return Err("private roster does not match chain state".into());
        }
        #[cfg(feature = "private-scp-v40")]
        if (matches!(version.spec_version, 40 | 41) || (cfg!(feature = "private-scp-v42") && version.spec_version == 42)) {
            use codec::DecodeAll;
            use silt_runtime::sdk::pow_bridge::{Transition, MIGRATION};
            let record = client
                .storage(at, &sp_core::storage::StorageKey(MIGRATION.to_vec()))
                .map_err(|e| e.to_string())?
                .ok_or("missing PoW transition record")?;
            let plan = Transition::decode_all(&mut &record.0[..]).map_err(|e| e.to_string())?;
            if plan.genesis == anchor.genesis()
                && plan.roster == anchor.roster_commitment()
                && plan.parent_height < TERMINAL_HEIGHT
                && client
                    .hash(plan.parent_height)
                    .map_err(|e| e.to_string())?
                    .map(|h| h.0)
                    == Some(plan.parent_hash)
            {
                return Ok(());
            }
        }
    }
    if cfg!(feature = "private-scp-v40")
        && !terminal
        && version.spec_name.as_ref() == "silt-pq"
        && version.spec_version == 33
        && client.info().best_number < TERMINAL_HEIGHT
    {
        return Ok(());
    }
    Err("private SCP requires an opted-in runtime and matching roster".into())
}

fn timed_scp(client: &Client, parent: sp_core::H256) -> Result<bool, String> {
    use sp_api::{Core, ProvideRuntimeApi};
    let version = client
        .runtime_api()
        .version(parent)
        .map_err(|e| e.to_string())?;
    Ok(version.spec_name.as_ref() == "silt-scp-lab" && (matches!(version.spec_version, 40 | 41) || (cfg!(feature = "private-scp-v42") && version.spec_version == 42)))
}

fn clock_slot(data: &[u8]) -> Result<u64, String> {
    use codec::DecodeAll;
    u64::decode_all(&mut &data[..]).map_err(|_| "invalid SCP slot".into())
}

impl ImportVerifier {
    pub(crate) fn check_scp_parent(&self, header: &Header, anchor: &Anchor) -> Result<(), String> {
        let height = *header.number();
        let parent = *header.parent_hash();
        if self
            .client
            .number(parent)
            .map_err(|e| e.to_string())?
            .and_then(|n| n.checked_add(1))
            != Some(height)
        {
            return Err("SCP child does not immediately follow its parent".into());
        }
        if height == TERMINAL_HEIGHT + 1 {
            check_roster(&self.client, parent, anchor, true)?;
            if parent.0 != anchor.terminal() {
                return Err("first SCP child must extend the pinned terminal PoW block".into());
            }
        } else if height <= TERMINAL_HEIGHT || self.client.info().finalized_hash != parent {
            return Err("SCP child must extend the finalized tip".into());
        }
        let [DigestItem::PreRuntime(ENGINE, data)] = header.digest().logs.as_slice() else {
            return Err("expected one SCP pre-runtime digest".into());
        };
        if timed_scp(&self.client, parent)? {
            let slot = clock_slot(data)?;
            if slot > silt_runtime::sdk::slots::slot_at(crate::consensus::now_millis()?) {
                return Err("SCP block slot is in the future".into());
            }
        } else if !data.is_empty() {
            return Err("unexpected v39 SCP clock payload".into());
        }
        Ok(())
    }

    pub(crate) fn check_scp_import(
        &self,
        block: &mut BlockImportParams<Block>,
        anchor: &Anchor,
    ) -> Result<(), String> {
        self.check_scp_parent(&block.header, anchor)?;
        let justifications = block
            .justifications
            .as_ref()
            .ok_or("missing SCP quorum certificate")?;
        if justifications.iter().count() != 1 {
            return Err("expected exactly one SCP justification".into());
        }
        let proof = justifications
            .get(ENGINE)
            .ok_or("private chain requires an SCP certificate")?;
        anchor.verify(*block.header.number(), &block.header.hash().0, proof)?;
        block.finalized = true;
        block.fork_choice = Some(ForkChoiceStrategy::Custom(true));
        Ok(())
    }
}

/// The private producer provides the SCALE stage inherent. The actual parent Wasm
/// builds the roots. Supplying an unsigned candidate never advances the chain.
pub(crate) fn register_rpc(
    module: &mut jsonrpsee::RpcModule<()>,
    verifier: ImportVerifier,
    pool: Arc<crate::service::Pool>,
) -> Result<(), sc_service::Error> {
    use codec::{DecodeAll, Encode};
    use jsonrpsee::types::ErrorObjectOwned;
    use sc_consensus::{import_queue::Verifier, BlockImport};
    use sp_consensus::BlockOrigin;
    use sp_core::Bytes;
    use sp_runtime::{generic::Digest, Justifications, OpaqueExtrinsic};
    let error = |s: String| ErrorObjectOwned::owned(-32000, s, None::<()>);
    let registration =
        |e: jsonrpsee::core::RegisterMethodError| sc_service::Error::Other(e.to_string());
    let check = verifier.clone();
    module
        .register_method(
            "silt_privateScpValidateCandidate",
            move |params, _, _| -> Result<sp_core::H256, ErrorObjectOwned> {
                use sp_api::{Core, ProvideRuntimeApi};
                let (bytes,): (Bytes,) = params.parse()?;
                if bytes.len() > 16 * 1024 * 1024 {
                    return Err(error("oversized private candidate".into()));
                }
                let block = Block::decode_all(&mut &bytes[..]).map_err(|e| error(e.to_string()))?;
                let anchor = check
                    .scp
                    .as_ref()
                    .ok_or_else(|| error("missing private anchor".into()))?;
                let hash = block.header.hash();
                let parent = *block.header.parent_hash();
                if *block.header.number() <= TERMINAL_HEIGHT
                    || (*block.header.number() == TERMINAL_HEIGHT + 1
                        && check.client.info().finalized_number >= TERMINAL_HEIGHT + 1)
                {
                    return Err(error(
                        "candidate does not extend the current SCP tip".into(),
                    ));
                }
                check
                    .check_scp_parent(&block.header, anchor)
                    .map_err(error)?;
                if timed_scp(&check.client, parent).map_err(error)? {
                    let [DigestItem::PreRuntime(ENGINE, data)] =
                        block.header.digest().logs.as_slice()
                    else {
                        return Err(error("missing SCP slot".into()));
                    };
                    let slot = clock_slot(data).map_err(error)?;
                    let now = silt_runtime::sdk::slots::slot_at(
                        crate::consensus::now_millis().map_err(error)?,
                    );
                    if now.saturating_sub(slot) > 1 {
                        return Err(error("new proposal has an expired SCP slot".into()));
                    }
                }
                check
                    .client
                    .runtime_api()
                    .execute_block(parent, block.into())
                    .map_err(|e| error(e.to_string()))?;
                Ok(hash)
            },
        )
        .map_err(registration)?;
    let v = verifier.clone();
    module.register_method("silt_privateScpCandidate",move |params,_,_| -> Result<serde_json::Value,ErrorObjectOwned> {
        let (parent,inherent):(sp_core::H256,Bytes)=params.parse()?;
        let anchor=v.scp.as_ref().ok_or_else(||error("missing private anchor".into()))?;
        let parent_number=v.client.number(parent).map_err(|e|error(e.to_string()))?.ok_or_else(||error("unknown parent".into()))?;
        if (parent_number==TERMINAL_HEIGHT && parent.0!=anchor.terminal())
            || (parent_number>TERMINAL_HEIGHT && parent!=v.client.info().finalized_hash)
            || parent_number<TERMINAL_HEIGHT {return Err(error("parent is not the SCP handoff tip".into()));}
        if inherent.len()>1_048_576 {return Err(error("oversized private inherent".into()));}
        let inherent=OpaqueExtrinsic::decode_all(&mut &inherent[..]).map_err(|e|error(e.to_string()))?;
        let payload = if timed_scp(&v.client,parent).map_err(error)? {
            let slot=silt_runtime::sdk::slots::slot_at(crate::consensus::now_millis().map_err(error)?);
            let parent_header=v.client.header(parent).map_err(|e|error(e.to_string()))?.ok_or_else(||error("missing parent header".into()))?;
            let previous = if parent_number==TERMINAL_HEIGHT {
                let ts = parent_header.digest().logs.iter().find_map(|item| match item {
                    DigestItem::PreRuntime(id,data) if *id==silt_runtime::sdk::ENGINE => <(u64,u32)>::decode_all(&mut &data[..]).ok(),
                    _ => None,
                }).ok_or_else(||error("missing PoW clock".into()))?.0;
                silt_runtime::sdk::slots::slot_at(ts)
            } else {
                let [DigestItem::PreRuntime(ENGINE,data)]=parent_header.digest().logs.as_slice() else {return Err(error("missing parent SCP clock".into()));};
                clock_slot(data).map_err(error)?
            };
            if slot<=previous { return Err(error("waiting for next SCP slot".into())); }
            slot.encode()
        } else { vec![] };
        let digest=Digest{logs:vec![DigestItem::PreRuntime(ENGINE,payload)]};
        let block=crate::mining::candidate(&v.client,&*pool,parent,inherent,digest,None,None).map_err(error)?;
        Ok(serde_json::json!({"block":Bytes(block.encode()),"header":Bytes(block.header.encode()),"hash":block.header.hash(),"height":*block.header.number()}))
    }).map_err(registration)?;
    module
        .register_async_method("silt_privateScpImport", move |params, _, _| {
            let v = verifier.clone();
            async move {
                let (raw, certificate): (Bytes, Bytes) = params.parse()?;
                if raw.len() > 16 * 1024 * 1024 || certificate.len() > 1_048_576 {
                    return Err(error("oversized private SCP import".into()));
                }
                let block = Block::decode_all(&mut &raw[..]).map_err(|e| error(e.to_string()))?;
                if *block.header.number() <= TERMINAL_HEIGHT {
                    return Err(error("SCP import is post-terminal only".into()));
                }
                let hash = block.header.hash();
                let height = *block.header.number();
                let already_finalized = || -> Result<bool, String> {
                    use sc_client_api::BlockBackend;
                    if v.client.info().finalized_number < height {
                        return Ok(false);
                    }
                    if v.client.hash(height).map_err(|e| e.to_string())? != Some(hash)
                        || v.client
                            .block_body(hash)
                            .map_err(|e| e.to_string())?
                            .as_deref()
                            != Some(block.extrinsics.as_slice())
                    {
                        return Err("candidate differs from existing finalized history".into());
                    }
                    v.scp.as_ref().ok_or("missing SCP trust")?.verify(
                        height,
                        &hash.0,
                        &certificate.0,
                    )?;
                    Ok(true)
                };
                if already_finalized().map_err(error)? {
                    return Ok(hash);
                }
                let mut params = BlockImportParams::new(BlockOrigin::Own, block.header.clone());
                params.body = Some(block.extrinsics.clone());
                params.justifications = Some(Justifications::from((ENGINE, certificate.0.clone())));
                let result = async {
                    let verified = v.verify(params).await?;
                    v.import_block(verified).await.map_err(|e| e.to_string())
                }
                .await;
                // A duplicate delivery may have won the race while this call was
                // verifying. A valid retry returns its existing canonical hash.
                if !already_finalized().map_err(error)? {
                    result.map_err(error)?;
                    return Err(error("SCP candidate did not finalize".into()));
                }
                Ok::<_, ErrorObjectOwned>(hash)
            }
        })
        .map_err(registration)?;
    Ok(())
}
