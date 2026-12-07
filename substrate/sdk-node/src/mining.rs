use crate::{
    consensus::{now_millis, ENGINE},
    service::{Client, Pool},
    Block,
};
use codec::Encode;
use sc_block_builder::BlockBuilderBuilder;
use sc_consensus::import_queue::{ImportQueueService, IncomingBlock};
use sc_transaction_pool_api::InPoolTransaction;
use silt_runtime::sdk::{stage_extrinsic, SiltApi, Stage};
use sp_api::ProvideRuntimeApi;
use sp_blockchain::HeaderBackend;
use sp_core::H256;
use sp_runtime::{
    generic::{Digest, DigestItem},
    traits::Header as _,
    Justifications,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

// Retry prepares also carry the signed view-change proof. Leave room for it
// and the mandatory payout, and allow the rest of the ready queue to drain
// over later blocks. Validators accept blocks up to the runtime validity limit.
#[derive(Clone, Copy)]
pub(crate) struct RetryBudget {
    bytes: usize,
    allow_oversized_first: bool,
}

pub(crate) fn retry_tx_budget(view: u64) -> RetryBudget {
    // A large transaction gets its ordinary proposal and its first retry. If
    // full delivery keeps timing out, a later proposer can still advance height.
    let first = view == silt_consensus::checkpoint::FIRST_LOGICAL_VIEW;
    RetryBudget {
        bytes: if first { 48 * 1024 } else { 24 * 1024 },
        allow_oversized_first: first,
    }
}

fn push_ready<T: Encode>(
    ready: impl Iterator<Item = T>,
    deadline: Option<Instant>,
    byte_limit: Option<RetryBudget>,
    mut push: impl FnMut(T) -> bool,
) {
    let mut used = 0;
    for tx in ready {
        if deadline.is_some_and(|end| Instant::now() >= end) {
            break;
        }
        let size = byte_limit.map_or(0, |_| tx.encoded_size());
        // A large leading transaction may fill a block on its own. Breaking
        // preserves queue order and leaves unselected items for the next parent.
        if byte_limit.is_some_and(|limit| {
            size > limit.bytes.saturating_sub(used) && (used > 0 || !limit.allow_oversized_first)
        }) {
            break;
        }
        if push(tx) {
            used += size;
        }
    }
}

pub(crate) fn candidate(
    client: &Client,
    pool: &Pool,
    parent: H256,
    inherent: impl Into<sp_runtime::OpaqueExtrinsic>,
    digest: Digest,
    transaction_deadline: Option<Instant>,
    max_transaction_bytes: Option<RetryBudget>,
) -> Result<Block, String> {
    let mut builder = BlockBuilderBuilder::new(client)
        .on_parent_block(parent)
        .fetch_parent_block_number(client)
        .and_then(|b| b.with_inherent_digests(digest).build())
        .map_err(|e| e.to_string())?;
    builder.push(inherent.into()).map_err(|e| e.to_string())?;
    let ready = pool
        .ready()
        .take(silt_runtime::MAX_BLOCK_TRANSACTIONS)
        .map(|tx| tx.data().clone());
    // The pool is shared across forks. Charge only items actually accepted on this parent.
    push_ready(ready, transaction_deadline, max_transaction_bytes, |tx| {
        builder.push(tx.as_ref().clone()).is_ok()
    });
    Ok(builder.build().map_err(|e| e.to_string())?.block)
}

pub(crate) fn incoming(
    block: Block,
    justifications: Option<Justifications>,
) -> IncomingBlock<Block> {
    IncomingBlock {
        hash: block.header.hash(),
        header: Some(block.header),
        body: Some(block.extrinsics),
        justifications,
        origin: None,
        allow_missing_state: false,
        skip_execution: false,
        import_existing: false,
        state: None,
    }
}

pub(crate) async fn run(
    client: Arc<Client>,
    pool: Arc<Pool>,
    mut queue: Box<dyn ImportQueueService<Block>>,
    account: [u8; 32],
    mine_until: Option<u32>,
) {
    loop {
        let info = client.info();
        if mine_until.is_some_and(|last| info.best_number >= last) {
            tokio::time::sleep(Duration::from_millis(250)).await;
            continue;
        }
        let result = mine(
            client.clone(),
            pool.clone(),
            info.genesis_hash,
            info.best_hash,
            account,
        )
        .await;
        match result {
            Ok(Some(block)) => {
                queue.import_blocks(sp_consensus::BlockOrigin::Own, vec![incoming(block, None)]);
                // Avoid producing duplicates while the shared serial import queue executes the block.
                let until = Instant::now() + Duration::from_secs(2);
                while client.info().best_hash == info.best_hash && Instant::now() < until {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
            Ok(None) => tokio::time::sleep(Duration::from_millis(100)).await,
            Err(e) => {
                log::warn!(target: "silt::mining", "Unable to build next mining block: {e}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

async fn mine(
    client: Arc<Client>,
    pool: Arc<Pool>,
    genesis: H256,
    parent: H256,
    account: [u8; 32],
) -> Result<Option<Block>, String> {
    let state = client
        .runtime_api()
        .consensus_state(parent)
        .map_err(|e| e.to_string())?;
    let height = client
        .number(parent)
        .map_err(|e| e.to_string())?
        .ok_or("unknown mining parent")?
        .checked_add(1)
        .ok_or("block height overflow")?;
    if state.pos_active || state.terminal_height.is_some_and(|last| height > last) {
        return Ok(None);
    }
    let now = now_millis()?;
    if !super::consensus::mining_open(now, state.mining_start_ms) {
        return Ok(None);
    }
    let time = now.max(
        state
            .last_timestamp
            .checked_add(1)
            .ok_or("timestamp overflow")?,
    );
    if time > now.saturating_add(6_000) {
        return Ok(None);
    }
    let difficulty = state.next_difficulty;
    if difficulty == 0 {
        return Err("zero PoW difficulty".into());
    }
    let digest = Digest {
        logs: vec![DigestItem::PreRuntime(ENGINE, (time, difficulty).encode())],
    };
    let mut block = candidate(
        &client,
        &*pool,
        parent,
        stage_extrinsic(Stage::Pow(account)),
        digest,
        None,
        None,
    )?;
    let hash = block.header.hash();
    let nonce = tokio::task::spawn_blocking(move || {
        let deadline = Instant::now() + Duration::from_secs(2);
        silt_consensus::mine_nonce_while(
            &genesis.0,
            &parent.0,
            u64::from(height),
            &hash.0,
            difficulty,
            || Instant::now() < deadline && client.info().best_hash == parent,
        )
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(nonce.map(|winner| {
        block
            .header
            .digest_mut()
            .push(DigestItem::Seal(ENGINE, winner.encode()));
        block
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn included(lengths: &[usize], byte_limit: Option<usize>, reject: Option<usize>) -> Vec<usize> {
        let mut chosen = Vec::new();
        let ready = lengths.iter().map(|len| vec![0u8; *len]);
        let budget = byte_limit.map(|bytes| RetryBudget { bytes, allow_oversized_first: true });
        push_ready(ready, None, budget, |tx| {
            if Some(tx.len()) == reject {
                return false;
            }
            chosen.push(tx.len());
            true
        });
        chosen
    }

    #[test]
    fn an_oversized_head_cannot_block_every_recovery_view() {
        let first = silt_consensus::checkpoint::FIRST_LOGICAL_VIEW;
        for (view, expected) in [(first, 1), (first + 1, 0)] {
            let mut count = 0;
            let ready = [vec![0u8; 100 * 1024]].into_iter();
            push_ready(ready, None, Some(retry_tx_budget(view)), |_| { count += 1; true });
            assert_eq!(count, expected);
        }
    }

    #[test]
    fn retry_charges_encoded_sizes_and_keeps_pool_order() {
        // SCALE adds one length byte for these short payloads.
        assert_eq!(included(&[3, 5, 1], Some(10), None), [3, 5]);
        assert_eq!(included(&[3, 6, 1], Some(10), None), [3]);
        assert_eq!(included(&[3, 5, 1], None, None), [3, 5, 1]);
    }

    #[test]
    fn first_valid_oversize_transaction_remains_eligible() {
        assert_eq!(included(&[12, 1], Some(10), None), [12]);
        assert_eq!(included(&[12, 5, 3], Some(10), Some(12)), [5, 3]);
    }
}
