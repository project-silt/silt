use super::*;
use subtensor_runtime_common::NetUid;

impl<T: Config + pallet_drand::Config> Pallet<T> {
    /// Executes the necessary operations for each block.
    pub fn block_step() -> Result<Weight, &'static str> {
        let block_number: u64 = Self::get_current_block_as_u64();

        // --- 1. Update registration burn prices.
        Self::update_registration_prices_for_networks();

        // --- 2. Get the current coinbase emission.
        let block_emission = Self::get_block_emission();
        log::debug!("Block emission: {block_emission:?}");

        // --- 3. Reveal matured weights.
        let reveal_weight = Self::reveal_crv3_commits();
        // --- 4. Run emission through network. A Null epoch reports its own weight,
        // which depends on the subnet's mechanism and UID counts.
        let null_epoch_weight = Self::run_coinbase_weighing_null_epochs(block_emission);
        // --- 5. Silt: the gamma price step is removed (gamma credits removed Dec 10: no gamma credits, nothing reads the alpha price; see silt/AUTOBUY-REMOVAL.md).
        // Silt: root proportion (RootProp) removed with root.
        // --- 6. Set pending children on the epoch; but only after the coinbase has been run.
        Self::try_set_pending_children(block_number);

        // Return the weight that the fixed block-step envelope does not include.
        Ok(null_epoch_weight.saturating_add(reveal_weight))
    }

    fn try_set_pending_children(block_number: u64) {
        // Called *after* `run_coinbase` has advanced `LastEpochBlock` for any
        // subnet whose epoch slot fired this block — `should_run_epoch` is no
        // longer true. Detect "epoch just fired" by `LastEpochBlock == block`.
        for netuid in Self::get_all_subnet_netuids() {
            if LastEpochBlock::<T>::get(netuid) == block_number {
                Self::do_set_pending_children(netuid);
            }
        }
    }

    /// rc13 (C2-2): returns the weight of the reveals, which share one per-block budget.
    /// The walk starts after the subnet where the last block's budget ran out
    /// (`TimelockRevealCursor`), so subnets take turns and none is starved.
    pub fn reveal_crv3_commits() -> Weight {
        let mut budget = crate::coinbase::reveal_commits::MAX_TIMELOCK_REVEALS_PER_BLOCK;
        let mut weight = Weight::zero();
        let current_block = Self::get_current_block_as_u64();
        let mut subnets: Vec<NetUid> = Self::get_all_subnet_netuids()
            .into_iter()
            .filter(|netuid| *netuid != NetUid::ROOT)
            .collect();
        // Subnets whose epoch is due this block but deferred by the per-block cap.
        let deferred = Self::epochs_deferred_this_block(&subnets, current_block);

        let cursor = TimelockRevealCursor::<T>::get();
        if let Some(start) = cursor {
            subnets.sort();
            let first = subnets.iter().position(|netuid| *netuid > start).unwrap_or(0);
            subnets.rotate_left(first);
        }
        let mut stopped_at: Option<NetUid> = None;
        for netuid in subnets.into_iter() {
            if deferred.contains(&netuid) {
                continue;
            }
            // Reveal matured weights.
            if let Err(e) =
                Self::reveal_crv3_commits_for_subnet_bounded(netuid, &mut budget, &mut weight)
            {
                log::warn!("Failed to reveal commits for subnet {netuid} due to error: {e:?}");
            };
            if budget == 0 && stopped_at.is_none() {
                stopped_at = Some(netuid);
            }
        }
        if stopped_at != cursor {
            TimelockRevealCursor::<T>::set(stopped_at);
            weight.saturating_accrue(T::DbWeight::get().writes(1));
        }
        weight
    }
}
