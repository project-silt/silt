use crate::{account, chain::Result, decode, http, lock, Shared};
use codec::Encode;
use silt_runtime::{SignedTx, MAX_BLOCK_TRANSACTIONS};
use sp_core::H256;
use sp_runtime::traits::{BlakeTwo256, Hash as _};
use std::{
    thread,
    time::{Duration, Instant},
};

const PUSH_BATCH: usize = 4;

#[derive(Default)]
struct Outbound {
    inventory: Option<(H256, H256, u64)>,
    offset: usize,
    retry: Option<Instant>,
}

pub fn follow(shared: Shared, peers: Vec<http::Peer>) {
    thread::spawn(move || {
        let mut peers: Vec<_> = peers
            .into_iter()
            .map(|peer| (peer, Outbound::default()))
            .collect();
        loop {
            if !lock(&shared).chain.pool_open() {
                return;
            }
            for (peer, sent) in &mut peers {
                let _ = poll(&shared, *peer, sent);
            }
            thread::sleep(Duration::from_millis(750));
        }
    });
}

fn poll(shared: &Shared, peer: http::Peer, sent: &mut Outbound) -> Result<()> {
    let advertised = http::get(peer, "/pool")?;
    let count = advertised["count"]
        .as_u64()
        .filter(|n| *n <= MAX_BLOCK_TRANSACTIONS as u64)
        .ok_or("invalid peer pool count")? as usize;
    let id = advertised["hash"].as_str().ok_or("missing pool hash")?;
    let hash = H256::from(account(id)?);
    let height = advertised["height"].as_u64().unwrap_or(0);
    {
        let node = lock(shared);
        if !node.chain.pool_open()
            || node.chain.pool_hash() == hash
            || advertised["genesis"] != hex::encode(node.chain.genesis)
        {
            return Ok(());
        }
    }
    let txs: Vec<SignedTx> = if count == 0 {
        Vec::new()
    } else {
        decode(&http::get(peer, &format!("/pool/{id}"))?)?
    };
    if txs.len() != count || BlakeTwo256::hash_of(&txs) != hash {
        return Err("peer transaction inventory changed".into());
    }
    let outbound = {
        let mut node = lock(shared);
        node.chain.merge_pool(&txs)?;
        let inventory = (node.chain.pool_hash(), hash, height);
        if sent.inventory != Some(inventory)
            || sent.retry.is_some_and(|time| Instant::now() >= time)
        {
            sent.inventory = Some(inventory);
            sent.offset = 0;
            sent.retry = None;
        }
        if sent.retry.is_some() || count == MAX_BLOCK_TRANSACTIONS {
            return Ok(());
        }
        let pending = node.chain.pending_for_peer(&txs, sent.offset, PUSH_BATCH);
        sent.offset += pending.len();
        if pending.len() < PUSH_BATCH {
            sent.retry = Some(Instant::now() + Duration::from_secs(5));
        }
        pending
    };
    // An observer can have only outbound connections. Relay its submissions
    // through the same signed admission path available to local wallet clients.
    for tx in outbound {
        let _ = http::post(peer, "/transaction", &tx.encode());
    }
    Ok(())
}
