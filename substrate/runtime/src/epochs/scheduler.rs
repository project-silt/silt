//! Upcoming epoch windows, ordered by their original deadline. Work depends on
//! the per-block budget even when very many subnets are due at once.
use super::*;
use frame_support::weights::Weight;

const MAX_WINDOWS: usize = 16;
const MIGRATION_BATCH: usize = 8;
pub(crate) const MILLISECOND: u64 = 1_000_000_000;
pub(crate) const MAX_BUDGET: Weight = Weight::from_parts(800 * MILLISECOND, 10 * 1024 * 1024);
// One mature exit touches the queue, stake position, validator and holder balances.
// Use the existing delegation-call envelope, including proof bytes for the journal.
pub(crate) const EXIT_WEIGHT: Weight = Weight::from_parts(16 * MILLISECOND, 32 * 1024);

// Identity keeps the big-endian height in chronological trie order. The
// canonical bytes of a ticker are a deterministic tie-breaker at equal heights.
#[frame_support::storage_alias]
type Deadlines = StorageMap<SiltEpochs, Identity, ([u8; 4], AssetId), ()>;
#[frame_support::storage_alias]
type DeadlineCursor = StorageValue<SiltEpochs, AssetId>;
#[frame_support::storage_alias]
type DeadlinesIndexed = StorageValue<SiltEpochs, ()>;
#[frame_support::storage_alias]
type DeferredCursor = StorageValue<SiltEpochs, ([u8; 4], AssetId)>;

pub(super) fn reschedule(asset: &AssetId, next: Option<u32>) {
    if let Some(previous) = NextClose::get(asset) {
        Deadlines::remove((previous.to_be_bytes(), asset));
    }
    NextClose::set(asset, next);
    if let Some(next) = next {
        Deadlines::insert((next.to_be_bytes(), asset), ());
    }
}

/// The load reservation is shared by the signed and automatic settlement paths.
pub(crate) fn settlement(asset: &AssetId) -> Weight {
    let load = load(asset);
    let mechanisms = super::mechanisms::get(asset);
    let count = mechanisms.split.len() as u64;
    let removed = mechanisms.pending.as_ref()
        .map_or(0, |(split, _)| count.saturating_sub(split.len() as u64));
    let policy = commit_reveal::policy(asset);
    let exits = delegation::deferred::has_pending(asset);
    let weight = settlement_cost(load, count, removed, u64::from(super::children::edge_count(asset)),
                    super::children::pending_update(asset), policy.period != 0 && policy.pending.is_some(),
                    exits);
    #[cfg(feature = "serving-v36")]
    let weight = if removed > 0 { weight + Weight::from_parts(250_000_000, 4096) } else { weight };
    #[cfg(feature = "stake-layout-v25")]
    let weight = weight.saturating_add(delegation::member_layout::access_weight(2 * u64::from(load.slots) + u64::from(exits)));
    weight
}

fn settlement_cost(load: Load, mechanisms: u64, removed: u64, edges: u64,
                   graph_change: bool, reset_commits: bool, exits: bool) -> Weight {
    let n = u64::from(load.slots);
    let single = if load.null {
        n * 900_000_000
    } else {
        n * 750_000_000 + n * (n + 1) * 4_100_000
    };
    let extra = mechanisms.saturating_sub(1);
    // Retiring a mechanism also deletes its commitments and timed envelopes,
    // and removes its entry from each operator's grade-update list.
    let clearing = n * (if reset_commits { mechanisms } else { 0 } + removed);
    let pending_edges = if graph_change { 5 * n } else { 0 };
    let weight = Weight::from_parts(
        32 * MILLISECOND
            + single * mechanisms
            + (edges + pending_edges) * 15_000_000
            + clearing * 50_000_000,
        96 * 1024
            + u64::from(load.bytes)
            + n * 4096
            + extra * (4096 + n * (128 + (n + 1) * 8))
            + (edges + pending_edges) * 64
            + clearing * 8192,
    );
    if exits {
        weight.saturating_add(EXIT_WEIGHT)
    } else {
        weight
    }
}

fn index_pending() -> bool {
    !DeadlinesIndexed::exists()
}

fn legacy_batch() -> Vec<(AssetId, u32)> {
    if !index_pending() {
        return Vec::new();
    }
    let iter = match DeadlineCursor::get() {
        Some(previous) => NextClose::iter_from(NextClose::hashed_key_for(previous)),
        None => NextClose::iter(),
    };
    iter.take(MIGRATION_BATCH).collect()
}

pub(crate) struct Plan {
    pub assets: Vec<AssetId>,
    pub weight: Weight,
    legacy: Vec<(AssetId, u32)>,
    deferred: Option<([u8; 4], AssetId)>,
}

pub(crate) fn plan(height: u32, budget: Weight) -> Plan {
    let legacy = legacy_batch();
    let mut candidates = Vec::with_capacity(2 * MAX_WINDOWS + legacy.len());
    for (end, asset) in Deadlines::iter_keys().take(MAX_WINDOWS) {
        let end = u32::from_be_bytes(end);
        if end > height {
            break;
        }
        candidates.push((end, asset));
    }
    let mut deferred = None;
    if candidates.len() == MAX_WINDOWS {
        let (end, asset) = candidates.last().expect("inspected a full page");
        let last = (end.to_be_bytes(), asset.clone());
        let start = DeferredCursor::get()
            .filter(|p| p.encode() > last.encode())
            .unwrap_or(last);
        let mut following = Deadlines::iter_keys_from_key(start);
        for _ in 0..MAX_WINDOWS {
            let Some((end, asset)) = following.next() else {
                deferred = None;
                break;
            };
            if u32::from_be_bytes(end) > height {
                deferred = None;
                break;
            }
            deferred = Some((end, asset.clone()));
            candidates.push((u32::from_be_bytes(end), asset));
        }
    }
    for (asset, end) in &legacy {
        if *end <= height && !candidates.iter().any(|(_, a)| a == asset) {
            candidates.push((*end, asset.clone()));
        }
    }
    candidates.sort_by_cached_key(|(end, a)| (*end, a.encode()));
    // Include both passes over the bounded index (FRAME weight and dispatch).
    // Every candidate can need multiple separate mode, row and child-policy keys.
    let probes = probe_weight(candidates.len() as u64, legacy.len() as u64);
    let budget = budget.saturating_sub(probes);
    let mut assets = Vec::with_capacity(candidates.len().min(MAX_WINDOWS));
    let mut used = Weight::zero();
    let mut blocked = false;
    for (_, asset) in candidates {
        if assets.len() == MAX_WINDOWS {
            break;
        }
        // A mature exit belongs between these two windows. The durable exit queue
        // drains independently; keep looking for another runnable subnet meanwhile.
        if delegation::deferred::ready(&asset) {
            blocked = true;
            continue;
        }
        let cost = settlement(&asset);
        if cost.any_gt(budget) {
            // Other mandatory chain work may leave a small budget this block.
            // The oldest window keeps its priority when it fits again.
            blocked = true;
            continue;
        }
        if used.saturating_add(cost).any_gt(budget) {
            // Preserve a large oldest remaining job's priority on the next block.
            break;
        }
        used = used.saturating_add(cost);
        assets.push(asset);
    }
    Plan {
        assets,
        weight: used.saturating_add(probes),
        legacy,
        deferred: if blocked { deferred } else { None },
    }
}

fn probe_weight(visited: u64, migration: u64) -> Weight {
    Weight::from_parts(
        (4 + visited + 2 * migration) * MILLISECOND,
        (16 + 8 * visited + 8 * migration) * 1024,
    )
}

pub(crate) fn execute(height: u32, plan: Plan) -> Result<()> {
    DeferredCursor::set(plan.deferred);
    if index_pending() {
        let complete = plan.legacy.len() < MIGRATION_BATCH;
        if let Some((last, _)) = plan.legacy.last() {
            DeadlineCursor::put(last);
        }
        for (asset, end) in plan.legacy {
            Links::remove(&asset);
            Deadlines::insert((end.to_be_bytes(), asset), ());
        }
        if complete {
            Head::kill();
            DeadlinesIndexed::put(());
            DeadlineCursor::kill();
        }
    }
    for asset in plan.assets {
        settle(&asset, height)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/scheduler.rs"]
mod tests;
