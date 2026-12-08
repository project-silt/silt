//! Block import wrapper that can skip historical gap backfill.
//!
//! Silt: this replaces the former `ConditionalEVMBlockImport`. The Frontier
//! branch was removed with EVM support; only the history-backfill switch remains.

use sc_consensus::{BlockCheckParams, BlockImport, BlockImportParams, ImportResult};
use sp_consensus::{BlockOrigin, Error as ConsensusError};
use sp_runtime::traits::Block as BlockT;
use std::marker::PhantomData;

pub struct BackfillBlockImport<B: BlockT, I> {
    inner: I,
    skip_history_backfill: bool,
    _marker: PhantomData<B>,
}

impl<B, I> Clone for BackfillBlockImport<B, I>
where
    B: BlockT,
    I: Clone + BlockImport<B>,
{
    fn clone(&self) -> Self {
        BackfillBlockImport {
            inner: self.inner.clone(),
            skip_history_backfill: self.skip_history_backfill,
            _marker: PhantomData,
        }
    }
}

impl<B, I> BackfillBlockImport<B, I>
where
    B: BlockT,
    I: BlockImport<B>,
    I::Error: Into<ConsensusError>,
{
    pub fn new(inner: I, skip_history_backfill: bool) -> Self {
        Self {
            inner,
            skip_history_backfill,
            _marker: PhantomData,
        }
    }
}

#[async_trait::async_trait]
impl<B, I> BlockImport<B> for BackfillBlockImport<B, I>
where
    B: BlockT,
    I: BlockImport<B> + Send + Sync,
    I::Error: Into<ConsensusError>,
{
    type Error = ConsensusError;

    async fn check_block(&self, block: BlockCheckParams<B>) -> Result<ImportResult, Self::Error> {
        self.inner.check_block(block).await.map_err(Into::into)
    }

    async fn import_block(
        &self,
        mut block: BlockImportParams<B>,
    ) -> Result<ImportResult, Self::Error> {
        if self.skip_history_backfill && matches!(block.origin, BlockOrigin::NetworkInitialSync) {
            // During initial network sync, Substrate can mark missing historical ranges as "gaps"
            // (`create_gap = true`) and then backfill them later. When history backfill is set to
            // `skip`, we disable gap creation so no history reconstruction work is scheduled.
            // `build-patched-spec` just defaults this setting to `skip`.
            block.create_gap = false;
        }
        self.inner.import_block(block).await.map_err(Into::into)
    }
}
