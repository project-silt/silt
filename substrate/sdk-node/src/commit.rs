//! Import a certified fork block and then finalize it as an already-known
//! block. This avoids the SDK combined import path marking the competing parent
//! as best while also committing the child as finalized.
use crate::consensus::{ImportVerifier, ENGINE};
use codec::{DecodeAll, Encode};
use sc_client_api::{
    backend::{BlockImportOperation, Finalizer, LockImportRun},
    AuxStore,
};
use sc_consensus::{BlockCheckParams, BlockImport, BlockImportParams, ImportResult, StateAction};
use silt_runtime::sdk::Block;
use sp_blockchain::HeaderBackend;
use sp_core::H256;
use sp_runtime::{generic::DigestItem, traits::Header as _, Justification};

const PENDING: &[u8] = b"silt-sdk/pending-finality/v1";

fn head_after_finalizing(
    client: &(impl HeaderBackend<Block>
          + sp_blockchain::HeaderMetadata<Block, Error = sp_blockchain::Error>),
    hash: H256,
) -> sp_blockchain::Result<H256> {
    let best = client.info().best_hash;
    if best == hash {
        return Ok(hash);
    }
    let route = sp_blockchain::tree_route(client, best, hash)?;
    Ok(if route.common_block().hash == hash {
        best
    } else {
        hash
    })
}

impl ImportVerifier {
    pub(crate) fn resume_finality(&self) -> Result<(), String> {
        // Older databases may have committed best=parent and finalized=child.
        // Reconcile the SDK's canonical index from already verified finality.
        self.client
            .lock_import_and_run(|op| -> sp_blockchain::Result<()> {
                let info = self.client.info();
                if info.finalized_number == 0 {
                    return Ok(());
                }
                let selected = head_after_finalizing(&*self.client, info.finalized_hash)?;
                if selected != info.best_hash {
                    op.op.mark_head(selected)?;
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        self.finish_pending()
    }

    fn finish_pending(&self) -> Result<(), String> {
        if let Some(bytes) = self.client.get_aux(PENDING).map_err(|e| e.to_string())? {
            let (hash, proof) =
                <(H256, Justification)>::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())?;
            self.commit_proof(hash, proof, true)?;
        }
        Ok(())
    }

    pub(crate) fn commit_proof(
        &self,
        hash: H256,
        proof: Justification,
        clear_pending: bool,
    ) -> Result<(), String> {
        if proof.0 != ENGINE {
            return Err("unknown justification engine".into());
        }
        let header = self
            .client
            .header(hash)
            .map_err(|e| e.to_string())?
            .ok_or("unknown checkpoint")?;
        let initial = self.client.info();
        if *header.number() > initial.finalized_number {
            let mined = matches!(
                header.digest().logs.last(),
                Some(DigestItem::Seal(ENGINE, _))
            );
            self.verify_certificate(&header, &proof.1, mined)?;
        }
        self.client
            .lock_import_and_run(|op| -> sp_blockchain::Result<()> {
                let info = self.client.info();
                if *header.number() <= info.finalized_number {
                    if sp_blockchain::tree_route(&*self.client, info.finalized_hash, hash)?
                        .common_block()
                        .hash
                        != hash
                    {
                        return Err(sp_blockchain::Error::NotInFinalizedChain);
                    }
                } else {
                    if initial.finalized_hash != info.finalized_hash {
                        return Err(sp_blockchain::Error::Backend(
                            "checkpoint slot moved during verification".into(),
                        ));
                    }
                    let selected = head_after_finalizing(&*self.client, hash)?;
                    self.client.apply_finality(op, hash, Some(proof), true)?;
                    // Preserve a higher-work descendant, or select the certified
                    // fork itself. Both operations update in the same DB batch.
                    op.op.mark_head(selected)?;
                }
                if clear_pending {
                    op.op.insert_aux([(PENDING.to_vec(), None)])?;
                }
                Ok(())
            })
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc_client_api::{backend::NewBlockState, in_mem::Blockchain};
    use silt_runtime::Header;
    fn add(db: &Blockchain<Block>, parent: H256, h: u32, tag: u8) -> H256 {
        let hdr = Header::new(
            h,
            H256::default(),
            H256::repeat_byte(tag),
            parent,
            Default::default(),
        );
        let hash = hdr.hash();
        db.insert(hash, hdr, None, None, NewBlockState::Normal, true)
            .unwrap();
        hash
    }
    #[test]
    fn terminal_fork_and_its_parent_cannot_remain_best_after_certification() {
        let db = Blockchain::<Block>::new();
        let genesis = add(&db, H256::zero(), 0, 0);
        db.set_head(genesis).unwrap();
        let parent = add(&db, genesis, 1, 1);
        let terminal = add(&db, parent, 2, 2);
        let sibling = add(&db, parent, 2, 3);
        let child = add(&db, terminal, 3, 4);
        for previous_head in [parent, sibling, terminal] {
            db.set_head(previous_head).unwrap();
            assert_eq!(head_after_finalizing(&db, terminal).unwrap(), terminal);
        }
        db.set_head(child).unwrap();
        assert_eq!(head_after_finalizing(&db, terminal).unwrap(), child);
    }
}

#[async_trait::async_trait]
impl BlockImport<Block> for ImportVerifier {
    type Error = sp_consensus::Error;
    async fn check_block(
        &self,
        block: BlockCheckParams<Block>,
    ) -> Result<ImportResult, Self::Error> {
        self.client.check_block(block).await
    }
    async fn import_block(
        &self,
        mut block: BlockImportParams<Block>,
    ) -> Result<ImportResult, Self::Error> {
        let bad = sp_consensus::Error::ClientImport;
        if !matches!(block.state_action, StateAction::Execute) || block.body.is_none() {
            return Err(bad("Silt import requires complete, executed blocks".into()));
        }
        self.finish_pending().map_err(bad)?;
        let hash = block.post_hash();
        let proof = if block.finalized {
            let j = block
                .justifications
                .take()
                .ok_or_else(|| bad("missing verified certificate".into()))?;
            let proof = (
                ENGINE,
                j.get(ENGINE)
                    .ok_or_else(|| bad("missing Silt certificate".into()))?
                    .clone(),
            );
            // Once the block exists, startup can independently replay this proof
            // even if the process stopped between the two SDK operations.
            block
                .auxiliary
                .push((PENDING.to_vec(), Some((hash, &proof).encode())));
            block.finalized = false;
            Some(proof)
        } else {
            None
        };
        let result = self.client.import_block(block).await?;
        if matches!(
            result,
            ImportResult::Imported(_) | ImportResult::AlreadyInChain
        ) {
            if let Some(proof) = proof {
                self.commit_proof(hash, proof, true).map_err(bad)?;
            }
        }
        Ok(result)
    }
}
