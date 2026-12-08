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
        Self::reveal_crv3_commits();
        // --- 4. Run emission through network. A Null epoch reports its own weight,
        // which depends on the subnet's mechanism and UID counts.
        let null_epoch_weight = Self::run_coinbase_weighing_null_epochs(block_emission);
        // --- 5. Update moving prices AFTER using them for emissions.
        Self::update_moving_prices();
        // Silt: root proportion (RootProp) removed with root.
        // --- 6. Set pending children on the epoch; but only after the coinbase has been run.
        Self::try_set_pending_children(block_number);

        // Return the weight that the fixed block-step envelope does not include.
        Ok(null_epoch_weight)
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
    pub fn update_moving_prices() {
        let netuids = Self::get_all_subnet_netuids();
        // Price anchors protect basket valuation and trading even when a subnet is not
        // currently eligible for emission (for example, registration was disabled). Keep
        // every live dynamic subnet's EMA moving so governance cannot freeze its anchor.
        for netuid in netuids.iter().copied() {
            if !netuid.is_root() && SubnetMechanism::<T>::get(netuid) == 1 {
                Self::update_moving_price(netuid);
            }
        }
        for netuid in netuids.into_iter().filter(|netuid| !netuid.is_root()) {
            Self::update_gamma_price(netuid);
        }
    }

    pub fn reveal_crv3_commits() {
        let current_block = Self::get_current_block_as_u64();
        let subnets: Vec<NetUid> = Self::get_all_subnet_netuids()
            .into_iter()
            .filter(|netuid| *netuid != NetUid::ROOT)
            .collect();
        // Subnets whose epoch is due this block but deferred by the per-block cap.
        let deferred = Self::epochs_deferred_this_block(&subnets, current_block);

        for netuid in subnets.into_iter() {
            if deferred.contains(&netuid) {
                continue;
            }
            // Reveal matured weights.
            if let Err(e) = Self::reveal_crv3_commits_for_subnet(netuid) {
                log::warn!("Failed to reveal commits for subnet {netuid} due to error: {e:?}");
            };
        }
    }
}
