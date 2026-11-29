//! Validate peer history using a small tip summary, hashes, and bounded pages.
use crate::{
    account,
    chain::{self, BootstrapWork, Chain, Envelope, Result},
    decode, http, lock, recovery, Node, Shared,
};
use codec::Encode;
use serde_json::{json, Value};
use sp_core::H256;
use sp_runtime::traits::Header as _;
use std::time::Instant;

fn legacy(shared: &Shared, peers: &[http::Peer], port: http::Peer) -> Result<()> {
    if lock(shared).chain.retention_depth().is_some() {
        return Err("retained-history mode requires paged peer sync".into());
    }
    let locator = http::get(port, "/chain")?;
    let remote: Vec<String> =
        serde_json::from_value(locator["hashes"].clone()).map_err(|e| e.to_string())?;
    let (ours, pending, required_prefix) = {
        let node = lock(shared);
        (
            node.chain.hashes(),
            node.chain.next_work_checkpoint(),
            node.chain.required_prefix(),
        )
    };
    if remote.is_empty() || remote.len() > 100_000 || remote[0] != ours[0] {
        return Err("different or invalid genesis".into());
    }
    let mut shared_len = ours.iter().zip(&remote).take_while(|(a, b)| a == b).count();
    // A mined header has the same hash before and after its certificate arrives.
    // Include the first common block whose proof we still lack in the download.
    // The peer's finalized height is only a hint. Chain import checks every proof.
    if let Some(height) = pending {
        if locator["finalized"].as_u64().unwrap_or(0) >= u64::from(height) {
            shared_len = shared_len.min(height as usize);
        }
    }
    if shared_len - 1 < required_prefix as usize {
        return Err("peer history diverges before the required common prefix".into());
    }
    let work_hint: Option<(u32, String)> =
        serde_json::from_value(locator["retainedWork"].clone()).map_err(|e| e.to_string())?;
    let evidence = if let Some((h, hash)) = work_hint {
        if lock(shared)
            .chain
            .needs_bootstrap_work(h, account(&hash)?.into())
        {
            Some(decode::<BootstrapWork>(&http::get(
                port,
                "/bootstrap-work",
            )?)?)
        } else {
            None
        }
    } else {
        None
    };
    if shared_len == remote.len() {
        if let Some(proof) = evidence {
            lock(shared).chain.learn_bootstrap_work(proof)?;
        }
        return Ok(());
    }
    let mut branch = Vec::new();
    for h in shared_len..remote.len() {
        let b: Envelope = decode(&http::get(port, &format!("/wire/{h}"))?)?;
        branch.push(b);
    }
    let common = (shared_len - 1) as u32;
    let parent = &remote[shared_len - 1];
    import_branch(shared, peers, port, common, parent, branch, evidence)
}

fn import_branch(
    shared: &Shared,
    peers: &[http::Peer],
    port: http::Peer,
    common: u32,
    parent: &str,
    branch: Vec<Envelope>,
    evidence: Option<BootstrapWork>,
) -> Result<()> {
    let request = {
        let mut node = lock(shared);
        let boot = node.chain.config.bootstrap_height;
        if !node.chain.config.bootstrap_ratification
            || node.chain.finalized() != 0
            || common >= boot
            || node.chain.height() < boot
            || u64::from(common) + (branch.len() as u64) < u64::from(boot) + 2
        {
            return import(&mut node, |chain| {
                chain.adopt_with_work(common, parent, branch, evidence)
            });
        }
        match import(&mut node, |chain| {
            chain.adopt_with_work(common, parent, branch.clone(), evidence.clone())
        }) {
            Err(e) if e == chain::NEEDS_RATIFICATION => {
                node.chain.ratification_request(common, &branch)?
            }
            other => return other,
        }
    };
    // The first attempt verified the candidate. Ask the source electorate
    // outside the lock, then revalidate against the current state on import.
    let cert = recovery::obtain(shared, peers, port, &request)?;
    let mut node = lock(shared);
    recovery::archive(&node.chain, &request.statement, &cert)?;
    import(&mut node, |chain| {
        chain.adopt_with_ratification(common, parent, branch, evidence, Some(&cert))
    })
}

fn import(node: &mut Node, apply: impl FnOnce(&mut Chain) -> Result<()>) -> Result<()> {
    let tip = |chain: &Chain| chain.header(chain.height()).expect("genesis").hash();
    let old = tip(&node.chain);
    apply(&mut node.chain)?;
    if tip(&node.chain) != old {
        node.last_block = Instant::now();
    }
    Ok(())
}

const PAGE_BLOCKS: u32 = 32;
const CATCHUP_BLOCKS: u32 = 128;

fn height(v: &Value) -> Result<u32> {
    v.as_u64()
        .and_then(|n| n.try_into().ok())
        .ok_or("invalid sync height".into())
}

fn hash(v: &Value) -> Result<H256> {
    account(v.as_str().ok_or("missing sync hash")?).map(H256::from)
}

fn local_hash(chain: &Chain, h: u32) -> Result<H256> {
    chain
        .header(h)
        .map(|header| header.hash())
        .ok_or("unknown sync height".into())
}

pub fn respond(chain: &Chain, path: &[&str]) -> Result<Value> {
    let number = |s: &str| s.parse::<u32>().map_err(|_| "invalid sync height");
    match path {
        ["tip"] => Ok(json!({
            "genesis":hex::encode(chain.genesis), "height":chain.height(),
            "hash": hex::encode(local_hash(chain, chain.height())?), "finalized":chain.finalized(),
            "retainedWork":chain.retained_work_hint(),
            "oldestState":chain.history_base(),
        })),
        ["hash", h] => Ok(json!(hex::encode(local_hash(chain, number(h)?)?))),
        ["blocks", h, parent, count] => wire_page(
            chain.blocks_after(number(h)?, account(parent)?.into())?,
            number(count)?,
        ),
        ["work", tip, h, parent, count] => wire_page(
            chain.work_after(account(tip)?.into(), number(h)?, account(parent)?.into())?,
            number(count)?,
        ),
        _ => Err("unknown sync request".into()),
    }
}

// Hex uses two bytes per encoded byte, plus quotes and a comma per entry.
fn wire_page(blocks: &[Envelope], count: u32) -> Result<Value> {
    if !(1..=PAGE_BLOCKS).contains(&count) {
        return Err("invalid page length".into());
    }
    let mut items = Vec::new();
    let mut size = 2;
    for block in blocks.iter().take(count as usize) {
        let encoded = block.encode();
        let next = size + encoded.len() * 2 + 3;
        if next > http::MAX_BODY {
            if items.is_empty() {
                return Err("one block exceeds the peer transport limit".into());
            }
            break;
        }
        size = next;
        items.push(Value::String(hex::encode(encoded)));
    }
    Ok(Value::Array(items))
}

struct Tip {
    genesis: H256,
    hash: H256,
    height: u32,
    finalized: u32,
    retained_work: Option<(u32, String)>,
}

impl Tip {
    fn read(v: &Value) -> Result<Self> {
        let result = Self {
            genesis: hash(&v["genesis"])?,
            hash: hash(&v["hash"])?,
            height: height(&v["height"])?,
            finalized: height(&v["finalized"])?,
            retained_work: serde_json::from_value(v["retainedWork"].clone())
                .map_err(|e| e.to_string())?,
        };
        if result.finalized > result.height || (result.height == 0 && result.hash != result.genesis)
        {
            return Err("inconsistent sync tip".into());
        }
        Ok(result)
    }

    fn hash_at(&self, port: http::Peer, h: u32) -> Result<H256> {
        if h == self.height {
            return Ok(self.hash);
        }
        if h == 0 {
            return Ok(self.genesis);
        }
        hash(&http::get(port, &format!("/sync/hash/{h}"))?)
    }
}

// Called after checking genesis. Header hashes commit to their full ancestry.
fn common_height(upper: u32, mut same: impl FnMut(u32) -> Result<bool>) -> Result<u32> {
    if upper == 0 || same(upper)? {
        return Ok(upper);
    }
    let (mut lo, mut hi) = (0, upper);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if same(mid)? {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(lo)
}

struct Range {
    after: u32,
    end: u32,
}

fn import_range(
    local: u32,
    remote: u32,
    common: u32,
    pending: Option<u32>,
    advertised_final: u32,
) -> Range {
    // Certificates are detached from mined headers. Re-fetch a shared header
    // when its certificate has arrived at the remote since our initial import.
    let after = match pending {
        Some(h) if h <= advertised_final && h <= common => h - 1,
        _ => common,
    };
    let divergent = common < local.min(remote);
    let window = after.saturating_add(CATCHUP_BLOCKS);
    // Compare complete competitive alternatives atomically. Fetching just an
    // arbitrary first page of a deep fork can leave valid higher-work branches
    // permanently rejected. A bounded extension past our own tip suffices.
    let limit = if divergent {
        window.max(local.saturating_add(1))
    } else {
        window
    };
    Range {
        after,
        end: remote.min(limit),
    }
}

fn fetch_range(
    r: Range,
    mut parent: H256,
    expected_end: Option<H256>,
    mut get: impl FnMut(u32, H256, u32) -> Result<Value>,
) -> Result<Vec<Envelope>> {
    let mut h = r.after;
    let mut blocks = Vec::new();
    while h < r.end {
        let n = (r.end - h).min(PAGE_BLOCKS);
        let page = get(h, parent, n)?;
        let items = page.as_array().ok_or("invalid block page")?;
        if items.is_empty() || items.len() > n as usize {
            return Err("invalid block page length".into());
        }
        for item in items {
            let block: Envelope = decode(item)?;
            h += 1;
            if *block.header.number() != h || *block.header.parent_hash() != parent {
                return Err("sync history changed during page download".into());
            }
            parent = block.header.hash();
            blocks.push(block);
        }
    }
    if expected_end.is_some_and(|hash| hash != parent) {
        return Err("sync history changed at requested end".into());
    }
    Ok(blocks)
}

fn remote_work(
    shared: &Shared,
    remote: &Tip,
    port: http::Peer,
    end: u32,
) -> Result<Option<BootstrapWork>> {
    let Some((work_height, advertised)) = &remote.retained_work else {
        return Ok(None);
    };
    let work_tip: H256 = account(advertised)?.into();
    let (boot, limit) = {
        let node = lock(shared);
        let chain = &node.chain;
        let boot = chain.config.bootstrap_height;
        if !chain.needs_bootstrap_work(*work_height, work_tip)
            || remote.finalized < boot.saturating_add(2)
            || (chain.finalized() == 0 && end < boot.saturating_add(2))
        {
            return Ok(None);
        }
        // Limit progress based on validated local history, rather than trusting
        // an advertised work height. A partial prefix still proves its own work.
        let known_height = chain.retained_work_hint().map_or(0, |(h, _)| h);
        (
            boot,
            chain
                .height()
                .max(boot)
                .max(known_height)
                .saturating_add(CATCHUP_BLOCKS),
        )
    };
    let stop = limit.min(*work_height);
    if stop <= boot {
        return Err("invalid detached work height".into());
    }
    let election = remote.hash_at(port, boot)?;
    let expected = (stop == *work_height).then_some(work_tip);
    let blocks = fetch_range(
        Range {
            after: boot,
            end: stop,
        },
        election,
        expected,
        |h, prev, n| {
            http::get(
                port,
                &format!("/sync/work/{advertised}/{h}/{}/{n}", hex::encode(prev)),
            )
        },
    )?;
    Ok(Some(BootstrapWork::from_blocks(
        remote.genesis.0,
        boot,
        election,
        blocks,
    )))
}

pub fn from_peer(shared: &Shared, peers: &[http::Peer], port: http::Peer) -> Result<()> {
    let response = match http::get(port, "/sync/tip") {
        Ok(v) => v,
        Err(e) if e == "peer declined request" => return legacy(shared, peers, port),
        Err(e) => return Err(e),
    };
    let remote = Tip::read(&response)?;
    let (local_height, pending, required, pin, timed_pow) = {
        let node = lock(shared);
        if remote.genesis.0 != node.chain.genesis {
            return Err("different sync genesis".into());
        }
        (
            node.chain.height(),
            node.chain.next_work_checkpoint(),
            node.chain.required_prefix(),
            node.chain
                .awaiting_trust()
                .map(|(h, hash)| (h, hash, node.chain.first_certificate_covering(h))),
            node.chain.config.mining_start_ms != 0,
        )
    };
    if let Some((h, expected, covers)) = pin {
        if remote.finalized < covers || remote.hash_at(port, h)? != expected {
            return Err("peer does not advertise the requested finalized checkpoint".into());
        }
    }
    let common = common_height(local_height.min(remote.height), |h| {
        let theirs = remote.hash_at(port, h)?;
        Ok(local_hash(&lock(shared).chain, h)? == theirs)
    })?;
    let mut r = import_range(
        local_height,
        remote.height,
        common,
        pending,
        remote.finalized,
    );
    if timed_pow && common < local_height.min(remote.height) {
        // A long low-difficulty prefix can precede a shorter, much heavier suffix.
        // Compare the complete verified competing tip under variable difficulty.
        r.end = remote.height;
    }
    if let Some((_, _, covers)) = pin {
        r.end = r.end.max(covers);
    }
    {
        let node = lock(shared);
        if let Some(limit) = node
            .chain
            .bootstrap_limit()
            .filter(|_| !node.chain.pos_active())
        {
            // Keep the last verifiable independent prefix even when an archive
            // already advertises a much later staking head.
            let stop = if node.chain.height() < limit {
                limit
            } else {
                limit.saturating_add(1)
            };
            r.end = r.end.min(stop);
        }
    }
    // During a pre-finality fork, replay can need both complete alternatives.
    // Bound the downloaded suffix for this host policy. A fresh node can stream
    // the winning branch incrementally from an archival peer.
    if let Some(depth) = lock(shared).chain.retention_depth() {
        if r.end.saturating_sub(r.after) > depth.max(CATCHUP_BLOCKS) {
            return Err(
                "fork exceeds this node's retained import window; use an archive peer for recovery"
                    .into(),
            );
        }
    }
    if r.after != r.end && r.after < required {
        return Err("peer history diverges before required common prefix".into());
    }
    let evidence = remote_work(shared, &remote, port, r.end)?;
    if r.after == r.end {
        if let Some(proof) = evidence {
            lock(shared).chain.learn_bootstrap_work(proof)?;
        }
        return Ok(());
    }
    let at = r.after;
    let parent = remote.hash_at(port, at)?;
    let end = remote.hash_at(port, r.end)?;
    let branch = fetch_range(r, parent, Some(end), |h, prev, n| {
        http::get(port, &format!("/sync/blocks/{h}/{}/{n}", hex::encode(prev)))
    })?;
    import_branch(
        shared,
        peers,
        port,
        at,
        &hex::encode(parent),
        branch,
        evidence,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::Header;
    use silt_consensus::{checkpoint::Certificate, Vote};
    use silt_runtime::Payload;

    fn envelope(number: u32, parent: H256, signature_bytes: usize) -> Envelope {
        // The sync transport is independent of the importer's consensus checks.
        // Construct the existing SCALE envelope without exposing fields for mutation.
        let header = Header::new(
            number,
            H256::zero(),
            H256::zero(),
            parent,
            Default::default(),
        );
        let votes = if signature_bytes == 0 {
            vec![]
        } else {
            vec![Vote {
                public_key: vec![],
                signature: vec![0; signature_bytes],
            }]
        };
        let bytes = (header, Payload::Pos, votes, Option::<Certificate>::None).encode();
        decode(&json!(hex::encode(bytes))).unwrap()
    }

    #[test]
    fn long_histories_only_probe_logarithmically_many_hashes() {
        for common in [0, 62_600, 99_999, 100_000, 400_001, 999_999, 1_000_000] {
            let mut lookups = 0;
            let found = common_height(1_000_000, |h| {
                lookups += 1;
                Ok(h <= common)
            })
            .unwrap();
            assert_eq!(found, common);
            assert!(lookups <= 21);
        }
        assert!(common_height(2, |_| Err("read failed".into())).is_err());
    }

    #[test]
    fn normal_catchup_is_paged_and_missing_certificates_are_backfilled() {
        let direct = import_range(20, 1_000_020, 20, None, 0);
        assert_eq!((direct.after, direct.end), (20, 148));
        let backfill = import_range(37, 37, 37, Some(22), 37);
        assert_eq!((backfill.after, backfill.end), (21, 37));
        let stale_hint = import_range(37, 37, 37, Some(22), 21);
        assert_eq!((stale_hint.after, stale_hint.end), (37, 37));
        let deep_fork = import_range(1_000_000, 2_000_000, 19, Some(22), 0);
        assert_eq!((deep_fork.after, deep_fork.end), (19, 1_000_001));
        let shorter_certified = import_range(380, 33, 19, Some(22), 33);
        assert_eq!((shorter_certified.after, shorter_certified.end), (19, 33));
    }

    #[test]
    fn pages_pin_parent_and_the_observed_end_across_peer_reorgs() {
        let genesis = H256::repeat_byte(7);
        let mut parent = genesis;
        let blocks = (1..=35)
            .map(|i| {
                let b = envelope(i, parent, 0);
                parent = b.header.hash();
                b
            })
            .collect::<Vec<_>>();
        let read = |h: u32, _parent, count| wire_page(&blocks[h as usize..], count);
        let r = || Range { after: 0, end: 35 };
        let good = fetch_range(r(), genesis, Some(parent), read).unwrap();
        assert_eq!(good.len(), 35);
        assert!(fetch_range(r(), genesis, Some(H256::repeat_byte(1)), read).is_err());
        assert!(fetch_range(r(), genesis, Some(parent), |h, p, n| {
            if h == PAGE_BLOCKS {
                return wire_page(&[envelope(h + 1, genesis, 0)], 1);
            }
            read(h, p, n)
        })
        .is_err());
        assert!(fetch_range(r(), genesis, Some(parent), |_, _, _| Ok(json!([]))).is_err());
    }

    #[test]
    fn server_caps_both_encoded_bytes_and_number_of_returned_blocks() {
        let block = envelope(1, H256::zero(), http::MAX_BODY / 3);
        let two = vec![block.clone(), block];
        let page = wire_page(&two, 2).unwrap();
        assert_eq!(page.as_array().unwrap().len(), 1);
        assert!(serde_json::to_vec(&page).unwrap().len() <= http::MAX_BODY);
        assert!(wire_page(&two, PAGE_BLOCKS + 1).is_err());
    }
}
