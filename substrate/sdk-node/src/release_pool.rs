//! Keep predictable release transactions that are too early out of the SDK's
//! invalidation stream. The fork-aware pool can temporarily ban their bytes on
//! every view after a transient rejection. A complete authorization still goes
//! through the normal pool and the runtime validates again during dispatch.
use crate::{
    service::{Client, Pool},
    Block,
};
use async_trait::async_trait;
use sc_transaction_pool::{
    error::Error, ChainApi, FullChainApi, Transaction, ValidateTransactionPriority,
};
use sc_transaction_pool_api::{
    error::Error as PoolError, ChainEvent, ImportNotificationStream, LocalTransactionPool,
    MaintainedTransactionPool, PoolStatus, ReadyTransactions, TransactionPool, TransactionSource,
    TransactionStatusStreamFor, TxInvalidityReportMap,
};
use sp_core::H256;
use sp_runtime::{
    transaction_validity::{TransactionValidity, TransactionValidityError},
    OpaqueExtrinsic,
};
use std::{collections::HashMap, pin::Pin, sync::Arc, time::Duration};

pub(super) struct ReleasePool {
    pub inner: Arc<Pool>,
    pub api: FullChainApi<Client, Block>,
}

fn release_call(xt: &OpaqueExtrinsic) -> bool {
    // Bare v5 / SiltTransactions / enact, approve, rotate or accept. Inspect
    // the fixed prefix only; decoding unrelated signed transactions here is unnecessary.
    matches!(xt.inner(), [5, 2, 3..=6, ..])
}

fn check_transient(result: TransactionValidity) -> Result<(), Error> {
    if let Err(TransactionValidityError::Unknown(reason)) = result {
        return Err(PoolError::UnknownTransaction(reason).into());
    }
    Ok(()) // Preserve the SDK's normal treatment of permanent invalidity.
}

impl ReleasePool {
    async fn preflight(
        &self,
        at: H256,
        source: TransactionSource,
        xt: &OpaqueExtrinsic,
    ) -> Result<(), Error> {
        if release_call(xt) {
            // Use the same API/parent/source as admission. The SDK runs these
            // Wasm queries on bounded validation workers outside the async executor.
            let result = self
                .api
                .validate_transaction(
                    at,
                    source,
                    Arc::new(xt.clone()),
                    ValidateTransactionPriority::Submitted,
                )
                .await?;
            check_transient(result)?;
        }
        Ok(())
    }
}

type Entry = Transaction<H256, Arc<OpaqueExtrinsic>>;
type Ready = Box<dyn ReadyTransactions<Item = Arc<Entry>> + Send>;

#[async_trait]
impl TransactionPool for ReleasePool {
    type Block = Block;
    type Hash = H256;
    type InPoolTransaction = Entry;
    type Error = Error;

    async fn submit_one(
        &self,
        at: H256,
        source: TransactionSource,
        xt: OpaqueExtrinsic,
    ) -> Result<H256, Error> {
        self.preflight(at, source, &xt).await?;
        self.inner.submit_one(at, source, xt).await
    }

    async fn submit_and_watch(
        &self,
        at: H256,
        source: TransactionSource,
        xt: OpaqueExtrinsic,
    ) -> Result<Pin<Box<TransactionStatusStreamFor<Self>>>, Error> {
        self.preflight(at, source, &xt).await?;
        self.inner.submit_and_watch(at, source, xt).await
    }

    async fn submit_at(
        &self,
        at: H256,
        source: TransactionSource,
        xts: Vec<OpaqueExtrinsic>,
    ) -> Result<Vec<Result<H256, Error>>, Error> {
        if !xts.iter().any(release_call) {
            return self.inner.submit_at(at, source, xts).await;
        }
        let mut slots = Vec::with_capacity(xts.len());
        let mut eligible = Vec::with_capacity(xts.len());
        for xt in xts {
            let checked = self.preflight(at, source, &xt).await;
            if checked.is_ok() {
                eligible.push(xt);
            }
            slots.push(checked);
        }
        let mut results = if eligible.is_empty() {
            Vec::new()
        } else {
            self.inner.submit_at(at, source, eligible).await?
        }
        .into_iter();
        Ok(slots
            .into_iter()
            .map(|slot| {
                slot.and_then(|()| {
                    results
                        .next()
                        .expect("one SDK result per submitted extrinsic")
                })
            })
            .collect())
    }

    async fn ready_at(&self, at: H256) -> Ready {
        self.inner.ready_at(at).await
    }
    async fn ready_at_with_timeout(&self, at: H256, timeout: Duration) -> Ready {
        self.inner.ready_at_with_timeout(at, timeout).await
    }
    fn ready(&self) -> Ready {
        self.inner.ready()
    }
    async fn report_invalid(
        &self,
        at: Option<H256>,
        errors: TxInvalidityReportMap<H256>,
    ) -> Vec<Arc<Entry>> {
        self.inner.report_invalid(at, errors).await
    }
    fn futures(&self) -> Vec<Entry> {
        self.inner.futures()
    }
    fn status(&self) -> PoolStatus {
        self.inner.status()
    }
    fn import_notification_stream(&self) -> ImportNotificationStream<H256> {
        self.inner.import_notification_stream()
    }
    fn on_broadcasted(&self, peers: HashMap<H256, Vec<String>>) {
        self.inner.on_broadcasted(peers)
    }
    fn hash_of(&self, xt: &OpaqueExtrinsic) -> H256 {
        self.inner.hash_of(xt)
    }
    fn ready_transaction(&self, hash: &H256) -> Option<Arc<Entry>> {
        self.inner.ready_transaction(hash)
    }
}

impl LocalTransactionPool for ReleasePool {
    type Block = Block;
    type Hash = H256;
    type Error = Error;
    fn submit_local(&self, at: H256, xt: OpaqueExtrinsic) -> Result<H256, Error> {
        if release_call(&xt) {
            check_transient(self.api.validate_transaction_blocking(
                at,
                TransactionSource::Local,
                Arc::new(xt.clone()),
            )?)?;
        }
        self.inner.submit_local(at, xt)
    }
}

#[async_trait]
impl MaintainedTransactionPool for ReleasePool {
    async fn maintain(&self, event: ChainEvent<Block>) {
        self.inner.maintain(event).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sp_runtime::transaction_validity::{
        InvalidTransaction, UnknownTransaction, ValidTransaction,
    };

    #[test]
    fn preflight_only_the_governance_calls_under_silts_bare_v5_envelope() {
        for call in 0..=7 {
            let xt = OpaqueExtrinsic::from_blob(vec![5, 2, call, 0]);
            assert_eq!(release_call(&xt), (3..=6).contains(&call));
        }
        for bytes in [vec![], vec![5, 2], vec![5, 3, 5], vec![4, 2, 5]] {
            assert!(!release_call(&OpaqueExtrinsic::from_blob(bytes)));
        }
    }

    #[test]
    fn only_temporary_unknowns_are_returned_before_sdk_admission() {
        assert!(check_transient(Ok(ValidTransaction::default())).is_ok());
        assert!(check_transient(InvalidTransaction::Call.into()).is_ok());
        assert!(matches!(
            check_transient(UnknownTransaction::CannotLookup.into()),
            Err(Error::Pool(PoolError::UnknownTransaction(
                UnknownTransaction::CannotLookup
            )))
        ));
    }
}
