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
/// weight is capped (about 0.8 s of RocksDB reads and writes at the cap, in a 2.5 s block).
/// Only chains whose flags were set under the old rule need it, and the only one is the
/// rc6 testnet (no child relations). A chain born from rc7 or later code keeps its flags
/// under the new rule from the start, so on a fresh genesis this re-derives the same flags
/// (a no-op apart from the stamp).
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
    for (parent, _) in ChildKeys::<T>::iter_keys().take(MAX_RELATIONS) {
        relations = relations.saturating_add(1);
        parents.insert(parent);
    }
    // Flags left on hotkeys that no longer have any child relation are cleared too.
    for hotkey in ChildkeyThresholdSuspended::<T>::iter_keys().take(MAX_RELATIONS) {
        relations = relations.saturating_add(1);
        parents.insert(hotkey);
    }
    for parent in parents.iter() {
        Pallet::<T>::recheck_childkey_threshold(parent);
    }
    // Per relation: the key, the stake on its subnet and the subnet owner; per parent the
    // threshold read and one flag write.
    weight = weight.saturating_add(T::DbWeight::get().reads_writes(
        relations.saturating_mul(3).saturating_add(parents.len() as u64),
        parents.len() as u64,
    ));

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
