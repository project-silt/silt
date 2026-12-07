//! Import a certified fork block and then finalize it as an already-known
//! block. This avoids the SDK combined import path marking the competing parent
//! as best while also committing the child as finalized.
use crate::consensus::{ImportVerifier, ENGINE};
use crate::Block;
use codec::{DecodeAll, Encode};
use sc_client_api::{
    backend::{BlockImportOperation, Finalizer, LockImportRun},
    AuxStore,
};
use sc_consensus::{BlockCheckParams, BlockImport, BlockImportParams, ImportResult, StateAction};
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
        let header = self
            .client
            .header(hash)
            .map_err(|e| e.to_string())?
            .ok_or("unknown checkpoint")?;
        if proof.0 != self.justification_engine(*header.number()) {
            return Err("unknown justification engine".into());
        }
        let initial = self.client.info();
        if *header.number() > initial.finalized_number {
            #[cfg(feature = "private-scp")]
            if let Some(anchor) = &self.scp {
                if *header.number() > silt_consensus::scp::TERMINAL_HEIGHT {
                    self.check_scp_parent(&header, anchor)?;
                    self.verify_scp_certificate(anchor, &header, &proof.1)?;
                    return self.finalize_checked(
                        hash,
                        *header.number(),
                        proof,
                        initial.finalized_hash,
                        clear_pending,
                    );
                }
            }
            let mined = matches!(
                header.digest().logs.last(),
                Some(DigestItem::Seal(ENGINE, _))
            );
            self.verify_certificate(&header, &proof.1, mined)?;
        }
        self.finalize_checked(
            hash,
            *header.number(),
            proof,
            initial.finalized_hash,
            clear_pending,
        )
    }

    fn finalize_checked(
        &self,
        hash: H256,
        height: u32,
        proof: Justification,
        checked_finalized: H256,
        clear_pending: bool,
    ) -> Result<(), String> {
        let mut advanced = false;
        self.client
            .lock_import_and_run(|op| -> sp_blockchain::Result<()> {
                let info = self.client.info();
                if height <= info.finalized_number {
                    if sp_blockchain::tree_route(&*self.client, info.finalized_hash, hash)?
                        .common_block()
                        .hash
                        != hash
                    {
                        return Err(sp_blockchain::Error::NotInFinalizedChain);
                    }
                } else {
                    if checked_finalized != info.finalized_hash {
                        return Err(sp_blockchain::Error::Backend(
                            "checkpoint slot moved during verification".into(),
                        ));
                    }
                    // For a known block the SDK finalizer selects the certified
                    // fork or retains a best descendant in this transaction.
                    // The database permits only one mark_head per operation.
                    self.client.apply_finality(op, hash, Some(proof), true)?;
                    advanced = true;
                }
                if clear_pending {
                    op.op.insert_aux([(PENDING.to_vec(), None)])?;
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        if advanced {
            crate::finality::recovery_trace::database_advanced(height, hash);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc_client_api::{
        backend::{Backend, NewBlockState},
        in_mem::Blockchain,
    };
    use sc_service::{BuildGenesisBlock, TFullBackend};
    use silt_runtime::Header;
    use std::sync::Arc;

    struct EmptyGenesis(Arc<TFullBackend<Block>>);

    impl BuildGenesisBlock<Block> for EmptyGenesis {
        type BlockImportOperation = <TFullBackend<Block> as Backend<Block>>::BlockImportOperation;

        fn build_genesis_block(self) -> sp_blockchain::Result<(Block, Self::BlockImportOperation)> {
            let mut op = self.0.begin_operation()?;
            let version = sp_runtime::StateVersion::V1;
            let root = op.set_genesis_state(Default::default(), true, version)?;
            Ok((
                sc_service::construct_genesis_block::<Block>(root, version),
                op,
            ))
        }
    }

    fn test_client() -> (tempfile::TempDir, Arc<TFullBackend<Block>>, ImportVerifier) {
        let dir = tempfile::tempdir().unwrap();
        let backend = sc_service::new_db_backend(sc_client_db::DatabaseSettings {
            trie_cache_maximum_size: None,
            state_pruning: None,
            source: sc_service::DatabaseSource::ParityDb {
                path: dir.path().to_owned(),
            },
            blocks_pruning: sc_service::BlocksPruning::KeepAll,
            pruning_filters: vec![],
            metrics_registry: None,
        })
        .unwrap();
        let client: crate::service::Client = sc_service::client::new_with_backend(
            backend.clone(),
            sc_executor::WasmExecutor::builder().build(),
            EmptyGenesis(backend.clone()),
            Box::new(sp_core::testing::TaskExecutor::new()),
            None,
            None,
            Default::default(),
        )
        .unwrap();
        let v = ImportVerifier::new(Arc::new(client), backend.clone(), None).unwrap();
        (dir, backend, v)
    }

    #[test]
    fn known_certified_fork_changes_paritydb_head_once_and_preserves_best_descendants() {
        let (_dir, _backend, v) = test_client();
        let genesis = v.client.info().genesis_hash;
        let add = |parent, height, tag, state| {
            let h = Header::new(
                height,
                H256::repeat_byte(tag),
                H256::zero(),
                parent,
                Default::default(),
            );
            let hash = h.hash();
            v.client
                .lock_import_and_run(|op| op.op.set_block_data(h, Some(vec![]), None, state, true))
                .unwrap();
            hash
        };
        let a = add(genesis, 1, 1, NewBlockState::Best);
        let _a2 = add(a, 2, 2, NewBlockState::Best);
        let b = add(genesis, 1, 3, NewBlockState::Normal);
        v.finalize_checked(b, 1, (ENGINE, vec![1]), genesis, false)
            .unwrap();
        assert_eq!(v.client.info().best_hash, b);
        assert_eq!(v.client.info().finalized_hash, b);
        assert_eq!(v.client.hash(1).unwrap(), Some(b));
        assert_eq!(v.client.hash(2).unwrap(), None);

        let b2 = add(b, 2, 4, NewBlockState::Best);
        let b3 = add(b2, 3, 5, NewBlockState::Best);
        v.finalize_checked(b2, 2, (ENGINE, vec![2]), b, false)
            .unwrap();
        assert_eq!(v.client.info().best_hash, b3);
        assert_eq!(v.client.info().finalized_hash, b2);
        assert_eq!(v.client.hash(3).unwrap(), Some(b3));
    }

    #[test]
    fn ancestor_lookup_stays_on_its_requested_branch_while_the_best_head_changes() {
        let (_dir, _backend, v) = test_client();
        let genesis = v.client.info().genesis_hash;
        let append = |parent, number, tag, state| {
            let header = Header::new(
                number,
                H256::repeat_byte(tag),
                H256::zero(),
                parent,
                Default::default(),
            );
            let hash = header.hash();
            v.client
                .lock_import_and_run(|op| {
                    op.op
                        .set_block_data(header, Some(vec![]), None, state, true)
                })
                .unwrap();
            hash
        };
        let a = append(genesis, 1, 1, NewBlockState::Best);
        let a2 = append(a, 2, 2, NewBlockState::Best);
        let b = append(genesis, 1, 3, NewBlockState::Normal);
        let b2 = append(b, 2, 4, NewBlockState::Normal);
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                for head in [b2, a2].into_iter().cycle().take(32) {
                    v.client
                        .lock_import_and_run(|op| op.op.mark_head(head))
                        .unwrap();
                }
            });
            start.wait();
            for _ in 0..64 {
                assert_eq!(v.ancestor(a2, 1).unwrap(), a);
                assert_eq!(v.ancestor(b2, 1).unwrap(), b);
            }
        });
        assert_eq!(v.client.info().best_hash, a2);
    }

    #[test]
    fn cached_mining_branch_can_become_best_after_its_checkpoint_wins() {
        use futures::{FutureExt, StreamExt};
        use sc_client_api::BlockchainEvents;
        use sp_runtime::generic::Digest;
        let (_dir, backend, v) = test_client();
        let genesis = v.client.info().genesis_hash;
        let root = *v.client.header(genesis).unwrap().unwrap().state_root();
        let add = |parent, height, tag, state, work: Option<u128>, available| {
            let h = Header::new(
                height,
                H256::repeat_byte(tag),
                if available {
                    root
                } else {
                    H256::repeat_byte(0xfe)
                },
                parent,
                Digest {
                    logs: vec![DigestItem::Seal(ENGINE, vec![tag])],
                },
            );
            let hash = h.hash();
            v.client
                .lock_import_and_run(|op| -> sp_blockchain::Result<()> {
                    if available {
                        backend.begin_state_operation(&mut op.op, parent)?;
                    }
                    if let Some(work) = work {
                        op.op.insert_aux([(
                            crate::consensus::work_key(hash),
                            Some(work.encode()),
                        )])?;
                    }
                    op.op.set_block_data(h, Some(vec![]), None, state, true)
                })
                .unwrap();
            hash
        };
        let a = add(genesis, 1, 1, NewBlockState::Best, Some(80), true);
        let a2 = add(a, 2, 2, NewBlockState::Best, Some(160), true);
        let b = add(genesis, 1, 3, NewBlockState::Normal, Some(20), true);
        let mut equal = [
            add(b, 2, 4, NewBlockState::Normal, Some(40), true),
            add(b, 2, 5, NewBlockState::Normal, Some(40), true),
        ];
        equal.sort();
        let pruned = add(b, 2, 6, NewBlockState::Normal, Some(100), false);
        let no_work = add(b, 2, 7, NewBlockState::Normal, None, true);
        v.finalize_checked(b, 1, (ENGINE, vec![1]), genesis, false)
            .unwrap();
        assert_eq!(v.client.hash(2).unwrap(), None);
        assert_eq!(
            v.client.block_status(equal[1]).unwrap(),
            sp_consensus::BlockStatus::InChainWithState
        );
        assert_ne!(
            v.client.block_status(pruned).unwrap(),
            sp_consensus::BlockStatus::InChainWithState
        );
        for advertised in [a2, no_work, pruned] {
            v.reconsider_mined_tip(advertised).unwrap();
            assert_eq!(v.client.info().best_hash, b);
        }
        let mut notifications = v.client.import_notification_stream();
        v.reconsider_mined_tip(equal[1]).unwrap();
        let first = notifications.next().now_or_never().unwrap().unwrap();
        assert_eq!(first.hash, equal[1]);
        assert!(first.is_new_best);
        assert_eq!(v.client.hash(2).unwrap(), Some(equal[1]));
        v.reconsider_mined_tip(equal[0]).unwrap();
        let next = notifications.next().now_or_never().unwrap().unwrap();
        assert_eq!(next.hash, equal[0]);
        assert_eq!(
            next.tree_route.as_ref().unwrap().retracted()[0].hash,
            equal[1]
        );
        v.reconsider_mined_tip(equal[1]).unwrap();
        v.reconsider_mined_tip(a2).unwrap();
        assert_eq!(v.client.hash(1).unwrap(), Some(b));
        assert_eq!(v.client.hash(2).unwrap(), Some(equal[0]));
        assert_eq!(v.client.info().best_hash, equal[0]);
        assert_eq!(v.client.info().finalized_hash, b);
    }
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
        #[cfg(feature = "private-scp")]
        let _scp_guard = if self.scp.is_some() {
            Some(self.scp_import_lock.lock().await)
        } else {
            None
        };
        self.finish_pending().map_err(bad)?;
        #[cfg(feature = "private-scp")]
        if let Some(anchor) = self
            .scp
            .as_ref()
            .filter(|_| *block.header.number() > silt_consensus::scp::TERMINAL_HEIGHT)
        {
            // Queue and operator RPC can deliver the same height concurrently.
            // Recheck finality under the shared lock before writing the recovery marker.
            if *block.header.number() <= self.client.info().finalized_number {
                return Err(bad("SCP height already finalized".into()));
            }
            if !block.post_digests.is_empty() || block.post_hash() != block.header.hash() {
                return Err(bad("unexpected post-consensus SCP digest or hash".into()));
            }
            self.check_scp_import(&mut block, anchor).map_err(bad)?;
        }
        let hash = block.post_hash();
        let proof = if block.finalized {
            let j = block
                .justifications
                .take()
                .ok_or_else(|| bad("missing verified certificate".into()))?;
            let engine = self.justification_engine(*block.header.number());
            let proof = (
                engine,
                j.get(engine)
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
