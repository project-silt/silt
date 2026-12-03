use crate::{
    consensus::{now_millis, ENGINE},
    service::{Client, Pool},
    Block,
};
use codec::Encode;
use sc_block_builder::BlockBuilderBuilder;
use sc_consensus::import_queue::{ImportQueueService, IncomingBlock};
use sc_transaction_pool_api::InPoolTransaction;
use silt_runtime::sdk::{stage_extrinsic, Extrinsic, SiltApi, Stage};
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

pub(crate) fn candidate(
    client: &Client,
    pool: &Pool,
    parent: H256,
    inherent: Extrinsic,
    digest: Digest,
    transaction_deadline: Option<Instant>,
) -> Result<Block, String> {
    let mut builder = BlockBuilderBuilder::new(client)
        .on_parent_block(parent)
        .fetch_parent_block_number(client)
        .and_then(|b| b.with_inherent_digests(digest).build())
        .map_err(|e| e.to_string())?;
    builder.push(inherent.into()).map_err(|e| e.to_string())?;
    for tx in pool.ready().take(silt_runtime::MAX_BLOCK_TRANSACTIONS) {
        if transaction_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            // Stopping iteration leaves the remaining transactions in the pool.
            break;
        }
        // The pool is shared across forks. Validate every item on this exact parent.
        let _ = builder.push(tx.data().as_ref().clone());
    }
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
