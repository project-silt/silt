#![allow(clippy::crate_in_macro_def)]
use frame_support::pallet_macros::pallet_section;

/// A [`pallet_section`] that defines the events for a pallet.
/// This can later be imported into the pallet using [`import_section`].
#[pallet_section]
mod hooks {
    // ================
    // ==== Hooks =====
    // ================
    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        // ---- Called on the initialization of this pallet. (the order of on_finalize calls is determined in the runtime)
        //
        // # Args:
        // 	* 'n': (BlockNumberFor<T>):
        // 		- The number of the block we are initializing.
        fn on_initialize(block_number: BlockNumberFor<T>) -> Weight {
            let hotkey_swap_clean_up_weight = Self::clean_up_hotkey_swap_records(block_number);

            let block_step_result = Self::block_step();
            // Reserve the larger measured hook envelope once per block. The
            // existing MaxEpochsPerBlock scheduler bounds both consensus modes.
            let null_weight =
                <<T as Config>::WeightInfo as crate::weights::WeightInfo>::block_step();
            let yuma_weight =
                <<T as Config>::WeightInfo as crate::weights::WeightInfo>::block_step_yuma();
            let block_step_weight = Weight::from_parts(
                null_weight.ref_time().max(yuma_weight.ref_time()),
                null_weight.proof_size().max(yuma_weight.proof_size()),
            );
            match block_step_result {
                // Each Null epoch reports its own weight:
                // a Null epoch's work depends on its mechanism and UID counts.
                Ok(metered_weight) => {
                    // --- If the block step was successful, return the weight.
                    log::debug!("Successfully ran block step.");
                    block_step_weight
                        .saturating_add(metered_weight)
                        .saturating_add(hotkey_swap_clean_up_weight)
                }
                Err(e) => {
                    // --- If the block step was unsuccessful, return the weight anyway.
                    log::error!("Error while stepping block: {:?}", e);
                    block_step_weight.saturating_add(hotkey_swap_clean_up_weight)
                }
            }
        }

        fn on_runtime_upgrade() -> frame_support::weights::Weight {
            // Silt v2: only Silt's own migrations run here. Every Silt v2 chain starts from a
            // fresh genesis written by v2 code, already in the current storage format, so no
            // upstream Bittensor migration ever applies to one. They used to be listed here,
            // guarded only by `HasMigrationRun` stamps that a v2 genesis never writes, so the
            // FIRST set_code on a v2 chain would have run all of them against live v2 state
            // (starting subnet emissions, moving ownership to a hard-coded Bittensor
            // foundation key, deleting netuids 3 and 21, ...). Found by the rc7 upgrade
            // rehearsal (runtime/tests/upgrade_from_spec.rs). Add a Silt migration here only
            // with a test that applies it to a copy of a real v2 chain's state.
            let mut weight = frame_support::weights::Weight::from_parts(0, 0);
            weight = weight
                // R-M4 (rc7): re-derive the child-key suspension flags under the per-subnet rule.
                .saturating_add(migrations::migrate_recheck_child_thresholds::migrate_recheck_child_thresholds::<T>());
            weight
        }

        #[cfg(feature = "try-runtime")]
        fn try_state(_n: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
            // Childkey dividend normalization still pays the original budget after recycling.
            // Read storage because AdminUtils::sudo_set_ck_burn can override the default.
            ensure!(
                CKBurn::<T>::get() == 0,
                "CKBurn is nonzero: childkey dividend payouts must conserve alpha before enabling burn"
            );
            migrations::migrate_subnet_state::subnet_state::try_state::<T>()
        }

        fn on_idle(_block: BlockNumberFor<T>, limit: Weight) -> Weight {
            // Silt: subnets are permanent, so there is no dissolution cleanup and no deferred
            // registration queue to drain here.
            let mut weight = T::DbWeight::get().reads(1);
            let alpha_in_progress = migrations::migrate_alpha_v2::in_progress::<T>();

            if weight.all_lt(limit) {
                let mut meter = WeightMeter::with_limit(limit.saturating_sub(weight));
                Self::drain_mech_weight_delegate_lifecycle(&mut meter);
                weight.saturating_accrue(meter.consumed());
            }

            // Parents whose stake just changed: re-check the childkey threshold here, metered,
            // instead of inside the stake extrinsics, and suspend or resume their relations.
            if weight.all_lt(limit) {
                weight.saturating_accrue(Self::process_childkey_threshold_checks(
                    limit.saturating_sub(weight),
                ));
            }

            // R-L3: nominations below a raised minimum are cleared here, a batch per block.
            if weight.all_lt(limit) {
                weight.saturating_accrue(Self::continue_small_nomination_sweep(
                    limit.saturating_sub(weight),
                ));
            }

            // Storage GC consumes only otherwise-unused block weight, so normal extrinsics
            // retain priority.
            if weight.all_lt(limit) {
                weight.saturating_accrue(
                    migrations::migrate_total_alpha_staked::continue_total_alpha_staked::<T>(
                        limit.saturating_sub(weight),
                    ),
                );
            }

            if alpha_in_progress && weight.all_lt(limit) {
                weight.saturating_accrue(migrations::migrate_alpha_v2::continue_migration::<T>(
                    limit.saturating_sub(weight),
                ));
            }

            if !alpha_in_progress && weight.all_lt(limit) {
                weight.saturating_accrue(
                    migrations::migrate_storage_bloat_v2::continue_storage_bloat_cleanup::<T>(
                        limit.saturating_sub(weight),
                    ),
                );
            }

            // StakingHotkeys cleanup depends on storage GC having completed all of its targets.
            // Gate on the positive completion marker rather than cursor absence so an absent or
            // unexpectedly removed cursor cannot start the dependent cleanup early.
            let storage_bloat_completion_read = T::DbWeight::get().reads(1);
            let storage_bloat_complete = if !alpha_in_progress
                && weight
                    .saturating_add(storage_bloat_completion_read)
                    .all_lt(limit)
            {
                weight.saturating_accrue(storage_bloat_completion_read);
                migrations::migrate_storage_bloat_v2::storage_bloat_cleanup_complete::<T>()
            } else {
                false
            };
            if storage_bloat_complete && weight.all_lt(limit) {
                weight.saturating_accrue(
                    migrations::migrate_cleanup_staking_hotkeys::continue_staking_hotkeys_cleanup::<
                        T,
                    >(limit.saturating_sub(weight)),
                );
            }

            // Repair historical omissions only after conversion and destructive
            // index cleanup finish. Normal deposits maintain their own associations.
            let repair_status = T::DbWeight::get().reads(1);
            if !alpha_in_progress
                && storage_bloat_complete
                && weight.saturating_add(repair_status).all_lte(limit)
            {
                let cleanup_done = HasMigrationRun::<T>::get(
                    migrations::migrate_cleanup_staking_hotkeys::MIGRATION_NAME,
                );
                weight.saturating_accrue(repair_status);
                if cleanup_done {
                    weight.saturating_accrue(
                        migrations::migrate_restore_staking_hotkeys::continue_restore::<T>(
                            limit.saturating_sub(weight),
                        ),
                    );
                }
            }

            weight
        }
    }

    impl<T: Config> Pallet<T> {
        // This function is to clean up the old hotkey swap records
        // It just clean up for one subnet at a time, according to the block number.
        // rc13 (C1-2): at most `MAX_SWAP_RECORDS_CLEANED_PER_BLOCK` rows are read per block;
        // an unfinished subnet continues next block from `HotkeySwapCleanupCursor`. Expiry
        // is also checked where the rows are read, so a later delete changes nothing.
        pub(crate) fn clean_up_hotkey_swap_records(block_number: BlockNumberFor<T>) -> Weight {
            let mut weight = Weight::from_parts(0, 0);
            let hotkey_swap_on_subnet_interval = T::HotkeySwapOnSubnetInterval::get();
            let block_number: u64 = TryInto::try_into(block_number)
                .ok()
                .expect("blockchain will not exceed 2^64 blocks; QED.");
            weight.saturating_accrue(T::DbWeight::get().reads(2_u64));
            let mut budget: u32 = crate::MAX_SWAP_RECORDS_CLEANED_PER_BLOCK;

            // Finish the subnet an earlier block started.
            if let Some((netuid, phase, cursor)) = HotkeySwapCleanupCursor::<T>::take() {
                weight.saturating_accrue(T::DbWeight::get().writes(1_u64));
                if let Some(rest) = Self::clean_swap_records_from(
                    netuid,
                    phase,
                    cursor.into_inner(),
                    block_number,
                    &mut budget,
                    &mut weight,
                ) {
                    HotkeySwapCleanupCursor::<T>::put(rest);
                    return weight;
                }
            }

            let netuids = Self::get_all_subnet_netuids();
            weight.saturating_accrue(T::DbWeight::get().reads(netuids.len() as u64));

            if let Some(slot) = block_number.checked_rem(hotkey_swap_on_subnet_interval) {
                // only handle the subnet with the same residue as current block number by HotkeySwapOnSubnetInterval
                for netuid in netuids.iter().filter(|netuid| {
                    (u16::from(**netuid) as u64).checked_rem(hotkey_swap_on_subnet_interval)
                        == Some(slot)
                }) {
                    // Out of budget: this subnet waits for its next slot.
                    if budget == 0 {
                        break;
                    }
                    if let Some(rest) = Self::clean_swap_records_from(
                        *netuid,
                        0,
                        Vec::new(),
                        block_number,
                        &mut budget,
                        &mut weight,
                    ) {
                        HotkeySwapCleanupCursor::<T>::put(rest);
                        weight.saturating_accrue(T::DbWeight::get().writes(1_u64));
                        break;
                    }
                }
            }
            weight
        }

        /// Read at most `budget` swap-record rows of `netuid` from `phase` (0:
        /// `LastHotkeySwapOnNetuid`, 1: `StakeMoveCooldownUntil`) after raw key `cursor`
        /// (empty: the first row) and delete the expired ones. Returns where to continue
        /// when the budget ran out.
        fn clean_swap_records_from(
            netuid: NetUid,
            phase: u8,
            cursor: Vec<u8>,
            block_number: u64,
            budget: &mut u32,
            weight: &mut Weight,
        ) -> Option<(NetUid, u8, BoundedVec<u8, ConstU32<256>>)> {
            let interval = T::HotkeySwapOnSubnetInterval::get();
            let mut cursor = cursor;
            if phase == 0 {
                let mut iter = if cursor.is_empty() {
                    LastHotkeySwapOnNetuid::<T>::iter_prefix(netuid)
                } else {
                    LastHotkeySwapOnNetuid::<T>::iter_prefix_from(netuid, cursor)
                };
                let mut expired = Vec::new();
                while *budget > 0 {
                    let Some((coldkey, swap_block_number)) = iter.next() else {
                        break;
                    };
                    *budget = budget.saturating_sub(1);
                    weight.saturating_accrue(T::DbWeight::get().reads(1_u64));
                    // Clean up out of date swap records
                    if swap_block_number.saturating_add(interval) < block_number {
                        expired.push(coldkey);
                    }
                }
                let next = (*budget == 0).then(|| iter.last_raw_key().to_vec());
                for coldkey in expired {
                    LastHotkeySwapOnNetuid::<T>::remove(netuid, coldkey);
                    weight.saturating_accrue(T::DbWeight::get().writes(1_u64));
                }
                if let Some(key) = next {
                    return Some((netuid, 0, BoundedVec::truncate_from(key)));
                }
                cursor = Vec::new();
            }

            let mut iter = if cursor.is_empty() {
                StakeMoveCooldownUntil::<T>::iter_prefix(netuid)
            } else {
                StakeMoveCooldownUntil::<T>::iter_prefix_from(netuid, cursor)
            };
            let mut expired = Vec::new();
            while *budget > 0 {
                let Some((hotkey, cooldown_until)) = iter.next() else {
                    break;
                };
                *budget = budget.saturating_sub(1);
                weight.saturating_accrue(T::DbWeight::get().reads(1_u64));
                if cooldown_until <= block_number {
                    expired.push(hotkey);
                }
            }
            let next = (*budget == 0).then(|| iter.last_raw_key().to_vec());
            for hotkey in expired {
                StakeMoveCooldownUntil::<T>::remove(netuid, hotkey);
                weight.saturating_accrue(T::DbWeight::get().writes(1_u64));
            }
            next.map(|key| (netuid, 1, BoundedVec::truncate_from(key)))
        }
    }
}
