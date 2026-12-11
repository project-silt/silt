use super::*;
use frame_support::{traits::Get, weights::Weight};
use scale_info::prelude::string::String;
use sp_std::collections::btree_set::BTreeSet;

/// R-M4 (W7 re-check): the child-key threshold now counts a parent's stake on the child's own
/// subnet, not its stake summed across subnets. `ChildkeyThresholdSuspended` was set under the
/// old rule, so a parent that passed on the sum but is short on one subnet would keep live
/// children there until its stake next changed. This re-derives the flag once for every
/// parent with child relations. One-shot, stamped in `HasMigrationRun`.
///
/// Bounded: at most [`MAX_RELATIONS`] relations and flags are read, so the upgrade block's
/// weight is capped. Past the cap it is not stamped and runs again at the next upgrade (about 0.8 s of RocksDB reads and writes at the cap, in a 2.5 s block).
/// Only chains whose flags were set under the old rule need it, and the only one is the
/// rc6 testnet (no child relations). A chain born from rc7 or later code keeps its flags
/// under the new rule from the start, so on a fresh genesis this re-derives the same flags
/// (a no-op apart from the stamp).
///
/// No cursor (W7 low 1, Dec 10): past the cap the next upgrade starts again from the first
/// relation, so on a chain with more than 4,096 entries it would never finish. No chain is
/// near that today. If this migration is ever reused on a larger chain, give it a cursor
/// (like `ChildkeyThresholdChecks`, drained in `on_idle`) instead of raising the cap.
pub const MAX_RELATIONS: usize = 4096;

pub fn migrate_recheck_child_thresholds<T: Config>() -> Weight {
    let migration_name = b"migrate_recheck_child_thresholds_r_m4".to_vec();
    let mut weight = T::DbWeight::get().reads(1);
    if HasMigrationRun::<T>::get(&migration_name) {
        log::info!(
            "Migration '{}' already executed - skipping",
            String::from_utf8_lossy(&migration_name)
        );
        return weight;
    }

    let mut relations: u64 = 0;
    let mut parents = BTreeSet::new();
    let mut keys = ChildKeys::<T>::iter_keys();
    for (parent, _) in keys.by_ref().take(MAX_RELATIONS) {
        relations = relations.saturating_add(1);
        parents.insert(parent);
    }
    let mut truncated = keys.next().is_some();
    // Flags left on hotkeys that no longer have any child relation are cleared too.
    let mut flags = ChildkeyThresholdSuspended::<T>::iter_keys();
    for hotkey in flags.by_ref().take(MAX_RELATIONS) {
        relations = relations.saturating_add(1);
        parents.insert(hotkey);
    }
    truncated = truncated || flags.next().is_some();
    // Per parent, recheck_childkey_threshold reads the threshold, then per subnet it has
    // children on: the relation key, the threshold again, its stake there and the subnet
    // owner. Counting those subnets here costs one more read each.
    let mut recheck_reads: u64 = 0;
    for parent in parents.iter() {
        let subnets = ChildKeys::<T>::iter_key_prefix(parent).count() as u64;
        recheck_reads = recheck_reads
            .saturating_add(1)
            .saturating_add(subnets.saturating_mul(5));
        Pallet::<T>::recheck_childkey_threshold(parent);
    }
    weight = weight.saturating_add(T::DbWeight::get().reads_writes(
        relations.saturating_add(recheck_reads),
        parents.len() as u64,
    ));

    if truncated {
        // More than the cap: the parents read are re-checked, but the migration is NOT
        // stamped, so the next runtime upgrade runs it again (re-checking is idempotent).
        // No chain is expected to reach this (W7 note 1, Dec 10).
        log::error!(
            "Migration '{}' hit its cap of {} entries; re-checked {} parents, not stamped",
            String::from_utf8_lossy(&migration_name),
            MAX_RELATIONS,
            parents.len()
        );
        return weight;
    }

    HasMigrationRun::<T>::insert(&migration_name, true);
    weight = weight.saturating_add(T::DbWeight::get().writes(1));
    log::info!(
        "Migration '{}' re-checked {} parents ({} relations)",
        String::from_utf8_lossy(&migration_name),
        parents.len(),
        relations
    );
    weight
}
