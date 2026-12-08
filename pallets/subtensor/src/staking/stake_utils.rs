use super::*;
use crate::migrations::migrate_alpha_v2::retired::{Alpha, TotalHotkeyShares};
use frame_support::dispatch::{
    DispatchErrorWithPostInfo, DispatchResultWithPostInfo, PostDispatchInfo,
};
use frame_support::storage::StorageNMap as _;
use frame_support::weights::Weight;
use safe_math::*;
use share_pool::{SafeFloat, SharePool, SharePoolDataOperations};
use silt_market_interface::AlphaPriceOracle;
use sp_core::Get;
use sp_std::{collections::btree_map::BTreeMap, ops::Neg};
use substrate_fixed::types::{I64F64, I96F32, U64F64, U96F32};
use subtensor_runtime_common::{AlphaBalance, NetUid, TaoBalance, Token};

impl<T: Config> Pallet<T> {
    /// Retrieves the total alpha issuance for a given subnet.
    ///
    /// Silt: there is no pool, so all alpha is outstanding: `SubnetAlphaOut` (free alpha,
    /// stake, and alpha escrowed by the order book).
    ///
    /// # Arguments
    /// * `netuid`: The unique identifier of the subnet.
    ///
    /// # Returns
    /// * `u64`: The total alpha issuance for the specified subnet.
    pub fn get_alpha_issuance(netuid: NetUid) -> AlphaBalance {
        SubnetAlphaOut::<T>::get(netuid)
    }

    pub fn get_moving_alpha_price(netuid: NetUid) -> U64F64 {
        let one = U64F64::saturating_from_num(1.0);
        if netuid.is_root() {
            // Root.
            one
        } else if SubnetMechanism::<T>::get(netuid) == 0 {
            // Stable
            one
        } else {
            U64F64::saturating_from_num(SubnetMovingPrice::<T>::get(netuid))
        }
    }

    pub fn update_moving_price(netuid: NetUid) {
        let Some(first_emission_block) = FirstEmissionBlockNumber::<T>::get(netuid) else {
            // Gamma price protection needs a live fast anchor even before start_call.
            // The slow emission/pruning EMA must not accumulate a pre-start history.
            Self::update_fast_moving_price(netuid);
            return;
        };
        let blocks_since_start_call = U64F64::saturating_from_num({
            // start_call records the following block as the first emission block.
            let start_call_block = first_emission_block.saturating_sub(1);

            Self::get_current_block_as_u64().saturating_sub(start_call_block)
        });

        // Use halving time hyperparameter. The meaning of this parameter can be best explained under
        // the assumption of a constant price and SubnetMovingAlpha == 0.5: It is how many blocks it
        // will take in order for the distance between current EMA of price and current price to shorten
        // by half.
        let halving_time = EMAPriceHalvingBlocks::<T>::get(netuid);
        let current_ma_unsigned = U64F64::saturating_from_num(SubnetMovingAlpha::<T>::get());
        let alpha: U64F64 = current_ma_unsigned.saturating_mul(blocks_since_start_call.safe_div(
            blocks_since_start_call.saturating_add(U64F64::saturating_from_num(halving_time)),
        ));
        // Because alpha = b / (b + h), where b and h > 0, alpha < 1, so 1 - alpha > 0.
        // We can use unsigned type here: U96F32
        let one_minus_alpha: U64F64 = U64F64::saturating_from_num(1.0).saturating_sub(alpha);
        let current_price: U64F64 = alpha.saturating_mul(U64F64::saturating_from_num(
            T::PriceOracle::alpha_price(netuid).min(U64F64::saturating_from_num(1.0)),
        ));
        let current_moving: U64F64 = one_minus_alpha.saturating_mul(U64F64::saturating_from_num(
            Self::get_moving_alpha_price(netuid),
        ));
        // Convert batch to signed I96F32 to avoid migration of SubnetMovingPrice for now``
        let new_moving: I96F32 =
            I96F32::saturating_from_num(current_price.saturating_add(current_moving));
        SubnetMovingPrice::<T>::insert(netuid, new_moving);

        Self::update_fast_moving_price(netuid);
    }

    /// Advance the fast spot-price EMA ([`SubnetFastMovingPrice`]) one block:
    /// `fast += (spot - fast) × (1 - 2^(-1/H))` with `H` =
    /// [`crate::BASKET_FAST_EMA_HALF_LIFE_BLOCKS`] (`ln 2 / H` to fixed-point precision).
    /// The first update seeds it at spot. The spot fed here is unclamped: this series
    /// anchors `swap_basket` price bounds and must track the price a pool actually trades
    /// at, above parity included (the slow EMA's 1.0 clamp is an emission concern).
    pub fn update_fast_moving_price(netuid: NetUid) {
        let spot: U64F64 = T::PriceOracle::alpha_price(netuid);
        let next = match SubnetFastMovingPrice::<T>::get(netuid) {
            None => spot,
            Some(fast) => {
                let alpha = Self::fast_moving_price_weight();
                if spot >= fast {
                    fast.saturating_add(spot.saturating_sub(fast).saturating_mul(alpha))
                } else {
                    fast.saturating_sub(fast.saturating_sub(spot).saturating_mul(alpha))
                }
            }
        };
        SubnetFastMovingPrice::<T>::insert(netuid, next);
    }

    /// ln 2 / H: the per-block weight that halves the distance to spot every H blocks.
    fn fast_moving_price_weight() -> U64F64 {
        U64F64::saturating_from_num(core::f64::consts::LN_2).safe_div(U64F64::saturating_from_num(
            crate::BASKET_FAST_EMA_HALF_LIFE_BLOCKS.max(1),
        ))
    }

    /// Steps [`SubnetGammaPrice`]: down to spot at once, up toward it by
    /// [`SubnetFastMovingPrice`]'s weight of the gap, at most of itself. An unset price starts
    /// at spot.
    pub fn update_gamma_price(netuid: NetUid) {
        let spot: U64F64 = T::PriceOracle::alpha_price(netuid);
        let alpha = Self::fast_moving_price_weight();
        SubnetGammaPrice::<T>::mutate(netuid, |price| {
            let rise = spot.saturating_sub(*price).min(*price);
            *price = if *price == U64F64::from_num(0) {
                spot
            } else {
                price.saturating_add(rise.saturating_mul(alpha)).min(spot)
            };
        });
    }

    /// Gets the Median Subnet Alpha Price
    pub fn get_median_subnet_alpha_price() -> U64F64 {
        let default_price = U64F64::saturating_from_num(1_u64);
        let zero_price = U64F64::saturating_from_num(0_u64);
        let two = U64F64::saturating_from_num(2_u64);

        let mut price_counts: BTreeMap<U64F64, usize> = BTreeMap::new();
        let mut total_prices: usize = 0;

        for (netuid, added) in NetworksAdded::<T>::iter() {
            if !added || netuid == NetUid::ROOT {
                continue;
            }

            let price = T::PriceOracle::alpha_price(netuid);
            if price <= zero_price {
                continue;
            }

            total_prices = total_prices.saturating_add(1);

            if let Some(count) = price_counts.get_mut(&price) {
                *count = count.saturating_add(1);
            } else {
                price_counts.insert(price, 1usize);
            }
        }

        if total_prices == 0 {
            return default_price;
        }

        let Some(last_index) = total_prices.checked_sub(1) else {
            return default_price;
        };
        let Some(lower_target) = last_index.checked_div(2) else {
            return default_price;
        };
        let Some(upper_target) = total_prices.checked_div(2) else {
            return default_price;
        };

        let mut cumulative: usize = 0;
        let mut lower_price: Option<U64F64> = None;
        let mut upper_price: Option<U64F64> = None;

        for (price, count) in price_counts.into_iter() {
            let next_cumulative = cumulative.saturating_add(count);

            if lower_price.is_none() && lower_target < next_cumulative {
                lower_price = Some(price);
            }

            if upper_price.is_none() && upper_target < next_cumulative {
                upper_price = Some(price);
            }

            if lower_price.is_some() && upper_price.is_some() {
                break;
            }

            cumulative = next_cumulative;
        }

        match (lower_price, upper_price) {
            (Some(_), Some(upper)) if lower_target == upper_target => upper,
            (Some(lower), Some(upper)) => lower.saturating_add(upper).safe_div(two),
            _ => default_price,
        }
    }

    pub fn get_ck_burn() -> U96F32 {
        let stored_weight = CKBurn::<T>::get();
        let weight_fixed = U96F32::saturating_from_num(stored_weight);
        weight_fixed.safe_div(U96F32::saturating_from_num(u64::MAX))
    }

    // Set the amount burned on non owned CK
    pub fn set_ck_burn(weight: u64) {
        // Update the ck burn value.
        CKBurn::<T>::set(weight);
    }

    /// Stake weight of a single hotkey on a subnet: its inherited alpha.
    /// Silt: stake weight is alpha only; there is no root/TAO-weighted term.
    pub fn get_stake_weights_for_hotkey_on_subnet(hotkey: &T::AccountId, netuid: NetUid) -> I64F64 {
        I64F64::saturating_from_num(Self::get_inherited_for_hotkey_on_subnet(hotkey, netuid))
    }

    /// Stake weights (inherited alpha) of every UID on a subnet, ordered by uid.
    /// Silt: stake weight is alpha only; there is no root/TAO-weighted term.
    pub fn get_stake_weights_for_network(netuid: NetUid) -> Vec<I64F64> {
        let n: u16 = Self::get_subnetwork_n(netuid);
        let alpha_stake: Vec<I64F64> = (0..n)
            .map(|uid| {
                if Keys::<T>::contains_key(netuid, uid) {
                    let hotkey: T::AccountId = Keys::<T>::get(netuid, uid);
                    I64F64::saturating_from_num(Self::get_inherited_for_hotkey_on_subnet(
                        &hotkey, netuid,
                    ))
                } else {
                    I64F64::saturating_from_num(0)
                }
            })
            .collect();
        log::debug!("alpha_stake: {alpha_stake:?}");
        alpha_stake
    }

    /// Reporting-only stake weights (hotkeys on existing subnets).
    pub fn get_reported_stake_weights_for_network(netuid: NetUid) -> Vec<I64F64> {
        let n = Self::get_subnetwork_n(netuid);

        (0..n)
            .map(|uid| {
                Keys::<T>::try_get(netuid, uid)
                    .ok()
                    .filter(|hotkey| Self::is_hotkey_stake_reportable(netuid, hotkey))
                    .map(|hotkey| {
                        I64F64::saturating_from_num(
                            Self::get_reported_inherited_for_hotkey_on_subnet(&hotkey, netuid),
                        )
                    })
                    .unwrap_or_else(|| I64F64::from_num(0))
            })
            .collect()
    }

    /// Reporting-only hotkey stake, zero on a netuid that is not a subnet.
    pub fn get_reported_stake_for_hotkey_on_subnet(
        hotkey: &T::AccountId,
        netuid: NetUid,
    ) -> AlphaBalance {
        if Self::is_hotkey_stake_reportable(netuid, hotkey) {
            Self::get_stake_for_hotkey_on_subnet(hotkey, netuid)
        } else {
            AlphaBalance::ZERO
        }
    }

    /// Reporting-only coldkey total on a subnet.
    pub fn get_reported_total_coldkey_alpha_on_subnet(
        coldkey: &T::AccountId,
        netuid: NetUid,
    ) -> AlphaBalance {
        StakingHotkeys::<T>::get(coldkey)
            .into_iter()
            .filter(|hotkey| Self::is_hotkey_stake_reportable(netuid, hotkey))
            .map(|hotkey| {
                Self::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, coldkey, netuid)
            })
            .fold(AlphaBalance::ZERO, |total, stake| {
                total.saturating_add(stake)
            })
    }

    /// Null stake election uses the same inherited-stake arithmetic as Yuma,
    /// but loads registered balances once and shares them between delegation
    /// inputs. The cache is bounded by the registered population; external
    /// parents are read directly rather than retained in the cache.
    pub(crate) fn get_null_stake_weights_for_network(netuid: NetUid) -> Vec<I64F64> {
        let n = Self::get_subnetwork_n(netuid);
        let hotkeys: Vec<Option<T::AccountId>> = (0..n)
            .map(|uid| Keys::<T>::try_get(netuid, uid).ok())
            .collect();
        let balances: BTreeMap<T::AccountId, U96F32> = hotkeys
            .iter()
            .flatten()
            .map(|hotkey| {
                (
                    hotkey.clone(),
                    U96F32::saturating_from_num(Self::get_stake_for_hotkey_on_subnet(
                        hotkey, netuid,
                    )),
                )
            })
            .collect();
        let mut alpha_stake = Vec::with_capacity(n as usize);
        for maybe_hotkey in &hotkeys {
            let Some(hotkey) = maybe_hotkey else {
                alpha_stake.push(I64F64::saturating_from_num(0));
                continue;
            };
            let initial_alpha = balances.get(hotkey).copied().unwrap_or_default();
            let mut alpha_to_children = U96F32::saturating_from_num(0);
            for (proportion, _) in Self::get_children(hotkey, netuid) {
                let fraction = U96F32::saturating_from_num(proportion)
                    .safe_div(U96F32::saturating_from_num(u64::MAX));
                alpha_to_children =
                    alpha_to_children.saturating_add(initial_alpha.saturating_mul(fraction));
            }
            let mut alpha_from_parents = U96F32::saturating_from_num(0);
            for (proportion, parent) in Self::get_parents(hotkey, netuid) {
                let parent_alpha = balances.get(&parent).copied().unwrap_or_else(|| {
                    U96F32::saturating_from_num(Self::get_stake_for_hotkey_on_subnet(
                        &parent, netuid,
                    ))
                });
                let fraction = U96F32::saturating_from_num(proportion)
                    .safe_div(U96F32::saturating_from_num(u64::MAX));
                alpha_from_parents =
                    alpha_from_parents.saturating_add(parent_alpha.saturating_mul(fraction));
            }
            let alpha = initial_alpha
                .saturating_sub(alpha_to_children)
                .saturating_add(alpha_from_parents);
            alpha_stake.push(I64F64::saturating_from_num(
                alpha.saturating_to_num::<u64>(),
            ));
        }
        alpha_stake
    }

    pub fn get_inherited_for_hotkey_on_subnet(
        hotkey: &T::AccountId,
        netuid: NetUid,
    ) -> AlphaBalance {
        Self::get_inherited_for_hotkey_on_subnet_with(hotkey, netuid, |hotkey, netuid| {
            Self::get_stake_for_hotkey_on_subnet(hotkey, netuid)
        })
    }

    fn get_reported_inherited_for_hotkey_on_subnet(
        hotkey: &T::AccountId,
        netuid: NetUid,
    ) -> AlphaBalance {
        Self::get_inherited_for_hotkey_on_subnet_with(hotkey, netuid, |hotkey, netuid| {
            Self::get_reported_stake_for_hotkey_on_subnet(hotkey, netuid)
        })
    }

    fn get_inherited_for_hotkey_on_subnet_with<F>(
        hotkey: &T::AccountId,
        netuid: NetUid,
        stake_for_hotkey: F,
    ) -> AlphaBalance
    where
        F: Fn(&T::AccountId, NetUid) -> AlphaBalance,
    {
        // Step 1: Retrieve the initial total stake (alpha) for the hotkey on the specified subnet.
        let initial_alpha = U96F32::saturating_from_num(stake_for_hotkey(hotkey, netuid));
        log::debug!("Initial alpha for hotkey {hotkey:?} on subnet {netuid}: {initial_alpha:?}");

        // Initialize variables to track alpha allocated to children and inherited from parents.
        let mut alpha_to_children: U96F32 = U96F32::saturating_from_num(0);
        let mut alpha_from_parents: U96F32 = U96F32::saturating_from_num(0);

        // Step 2: Retrieve the lists of parents and children for the hotkey on the subnet.
        let parents: Vec<(u64, T::AccountId)> = Self::get_parents(hotkey, netuid);
        let children: Vec<(u64, T::AccountId)> = Self::get_children(hotkey, netuid);
        log::debug!("Parents for hotkey {hotkey:?} on subnet {netuid}: {parents:?}");
        log::debug!("Children for hotkey {hotkey:?} on subnet {netuid}: {children:?}");

        // Step 3: Calculate the total alpha allocated to children.
        for (proportion, _) in children {
            // Convert the proportion to a normalized value between 0 and 1.
            let normalized_proportion: U96F32 = U96F32::saturating_from_num(proportion)
                .safe_div(U96F32::saturating_from_num(u64::MAX));
            log::trace!("Normalized proportion for child: {normalized_proportion:?}");

            // Calculate the amount of alpha to be allocated to this child.
            let alpha_proportion_to_child: U96F32 =
                U96F32::saturating_from_num(initial_alpha).saturating_mul(normalized_proportion);
            log::trace!("Alpha proportion to child: {alpha_proportion_to_child:?}");

            // Add this child's allocation to the total alpha allocated to children.
            alpha_to_children = alpha_to_children.saturating_add(alpha_proportion_to_child);
        }
        log::debug!("Total alpha allocated to children: {alpha_to_children:?}");

        // Step 4: Calculate the total alpha inherited from parents.
        for (proportion, parent) in parents {
            // Retrieve the parent's total stake on this subnet.
            let parent_alpha = U96F32::saturating_from_num(stake_for_hotkey(&parent, netuid));
            log::trace!("Parent alpha for parent {parent:?} on subnet {netuid}: {parent_alpha:?}");

            // Convert the proportion to a normalized value between 0 and 1.
            let normalized_proportion: U96F32 = U96F32::saturating_from_num(proportion)
                .safe_div(U96F32::saturating_from_num(u64::MAX));
            log::trace!("Normalized proportion from parent: {normalized_proportion:?}");

            // Calculate the amount of alpha to be inherited from this parent.
            let alpha_proportion_from_parent: U96F32 =
                U96F32::saturating_from_num(parent_alpha).saturating_mul(normalized_proportion);
            log::trace!("Alpha proportion from parent: {alpha_proportion_from_parent:?}");

            // Add this parent's contribution to the total alpha inherited from parents.
            alpha_from_parents = alpha_from_parents.saturating_add(alpha_proportion_from_parent);
        }
        log::debug!("Total alpha inherited from parents: {alpha_from_parents:?}");

        // Step 5: Calculate the final inherited alpha for the hotkey.
        let finalized_alpha: U96F32 = initial_alpha
            .saturating_sub(alpha_to_children) // Subtract alpha allocated to children
            .saturating_add(alpha_from_parents); // Add alpha inherited from parents
        log::trace!(
            "Finalized alpha for hotkey {hotkey:?} on subnet {netuid}: {finalized_alpha:?}"
        );

        // Step 6: Return the final inherited alpha value.
        finalized_alpha.saturating_to_num::<u64>().into()
    }

    /// Checks if a specific hotkey-coldkey pair has enough stake on a subnet to fulfill a given decrement.
    ///
    /// This function performs the following steps:
    /// 1. Retrieves the current stake for the hotkey-coldkey pair on the specified subnet.
    /// 2. Compares this stake with the requested decrement amount.
    ///
    /// # Arguments
    /// * `hotkey`: The account ID of the hotkey.
    /// * `coldkey`: The account ID of the coldkey.
    /// * `netuid`: The unique identifier of the subnet.
    /// * `decrement`: The amount of stake to be potentially decremented.
    ///
    /// # Returns
    /// * `bool`: True if the account has enough stake to fulfill the decrement, false otherwise.
    ///
    /// # Note
    /// This function only checks the stake for the specific hotkey-coldkey pair, not the total stake of the hotkey or coldkey individually.
    pub fn calculate_reduced_stake_on_subnet(
        hotkey: &T::AccountId,
        coldkey: &T::AccountId,
        netuid: NetUid,
        decrement: AlphaBalance,
    ) -> Result<AlphaBalance, Error<T>> {
        // Retrieve the current stake for this hotkey-coldkey pair on the subnet
        let current_stake =
            Self::get_stake_for_hotkey_and_coldkey_on_subnet(hotkey, coldkey, netuid);

        // Compare the current stake with the requested decrement
        // Return true if the current stake is greater than or equal to the decrement
        if current_stake >= decrement {
            Ok(current_stake.saturating_sub(decrement))
        } else {
            Err(Error::<T>::NotEnoughStakeToWithdraw)
        }
    }

    /// Retrieves the alpha (stake) value for a given hotkey and coldkey pair on a specific subnet.
    ///
    /// This function performs the following steps:
    /// 1. Takes the hotkey, coldkey, and subnet ID as input parameters.
    /// 2. Accesses the Alpha storage map to retrieve the stake value.
    /// 3. Returns the retrieved stake value as a u64.
    ///
    /// # Arguments
    /// * `hotkey`: The account ID of the hotkey (neuron).
    /// * `coldkey`: The account ID of the coldkey (owner).
    /// * `netuid`: The unique identifier of the subnet.
    ///
    /// # Returns
    /// * `u64`: The alpha (stake) value for the specified hotkey-coldkey pair on the given subnet.
    ///
    /// # Note
    /// This function retrieves the stake specific to the hotkey-coldkey pair, not the total stake of the hotkey or coldkey individually.
    pub fn get_stake_for_hotkey_and_coldkey_on_subnet(
        hotkey: &T::AccountId,
        coldkey: &T::AccountId,
        netuid: NetUid,
    ) -> AlphaBalance {
        let alpha_share_pool = Self::get_alpha_share_pool(hotkey.clone(), netuid);
        alpha_share_pool.try_get_value(coldkey).unwrap_or(0).into()
    }

    /// Retrieves the total stake (alpha) for a given hotkey on a specific subnet.
    ///
    /// This function performs the following step:
    /// 1. Retrieves and returns the total alpha value associated with the hotkey on the specified subnet.
    ///
    /// # Arguments
    /// * `hotkey`: The account ID of the hotkey.
    /// * `netuid`: The unique identifier of the subnet.
    ///
    /// # Returns
    /// * `u64`: The total alpha value for the hotkey on the specified subnet.
    ///
    /// # Note
    /// This function returns the cumulative stake across all coldkeys associated with this hotkey on the subnet.
    pub fn get_stake_for_hotkey_on_subnet(hotkey: &T::AccountId, netuid: NetUid) -> AlphaBalance {
        // Retrieve and return the total alpha this hotkey owns on this subnet.
        // This value represents the sum of stakes from all coldkeys associated with this hotkey.
        TotalHotkeyAlpha::<T>::get(hotkey, netuid)
    }

    /// Increase hotkey stake on a subnet.
    ///
    /// The function updates share totals given current prices.
    ///
    /// # Arguments
    /// * `hotkey`: The account ID of the hotkey.
    /// * `netuid`: The unique identifier of the subnet.
    /// * `amount`: The amount of alpha to be added.
    ///
    pub fn increase_stake_for_hotkey_on_subnet(
        hotkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) {
        let mut alpha_share_pool = Self::get_alpha_share_pool(hotkey.clone(), netuid);
        alpha_share_pool.update_value_for_all(amount.to_u64() as i64);
    }

    /// Decrease hotkey stake on a subnet.
    ///
    /// The function updates share totals given current prices.
    ///
    /// # Arguments
    /// * `hotkey`: The account ID of the hotkey.
    /// * `netuid`: The unique identifier of the subnet.
    /// * `amount`: The amount of alpha to be added.
    ///
    pub fn decrease_stake_for_hotkey_on_subnet(hotkey: &T::AccountId, netuid: NetUid, amount: u64) {
        let mut alpha_share_pool = Self::get_alpha_share_pool(hotkey.clone(), netuid);
        alpha_share_pool.update_value_for_all((amount as i64).neg());
    }

    /// True when the hotkey's share pool on `netuid` has a non-zero denominator, i.e. at
    /// least one coldkey holds shares that a pool-wide credit would be distributed to.
    pub fn hotkey_share_pool_has_members(hotkey: &T::AccountId, netuid: NetUid) -> bool {
        Self::get_alpha_share_pool(hotkey.clone(), netuid).has_members()
    }

    /// Buys shares in the hotkey on a given subnet
    ///
    /// The function updates share totals given current prices.
    ///
    /// # Arguments
    /// * `hotkey`: The account ID of the hotkey.
    /// * `coldkey`: The account ID of the coldkey (owner).
    /// * `netuid`: The unique identifier of the subnet.
    /// * `amount`: The amount of alpha to be added.
    ///
    pub fn increase_stake_for_hotkey_and_coldkey_on_subnet(
        hotkey: &T::AccountId,
        coldkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) {
        if !amount.is_zero() {
            let mut staking_hotkeys = StakingHotkeys::<T>::get(coldkey);
            if !staking_hotkeys.contains(hotkey) {
                staking_hotkeys.push(hotkey.clone());
                StakingHotkeys::<T>::insert(coldkey, staking_hotkeys.clone());
            }
        }

        let mut alpha_share_pool = Self::get_alpha_share_pool(hotkey.clone(), netuid);
        // We expect to add a positive amount here.
        let amount = amount.to_u64() as i64;
        alpha_share_pool.update_value_for_one(coldkey, amount);
    }

    /// Credit a Null owner reward using an existing sole-owner pool when possible.
    /// Shared pools, first deposits and missing staking associations retain the
    /// general deposit path. Yuma accounting is unchanged.
    pub(crate) fn credit_epoch_owner_emission(
        hotkey: &T::AccountId,
        coldkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) {
        if amount.is_zero() {
            return;
        }
        if Self::get_epoch_consensus(netuid) == EpochConsensus::Null
            && (!T::LegacyAlphaCompatibility::get()
                || (!TotalHotkeyShares::<T>::contains_key(hotkey, netuid)
                    && !Alpha::<T>::contains_key((hotkey, coldkey, netuid))))
            && StakingHotkeys::<T>::get(coldkey).contains(hotkey)
        {
            let mut pool = Self::get_alpha_share_pool(hotkey.clone(), netuid);
            if pool.try_credit_sole_member(coldkey, amount.to_u64()) {
                return;
            }
        }
        Self::increase_stake_for_hotkey_and_coldkey_on_subnet(hotkey, coldkey, netuid, amount);
    }

    pub fn try_increase_stake_for_hotkey_and_coldkey_on_subnet(
        hotkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> bool {
        let mut alpha_share_pool = Self::get_alpha_share_pool(hotkey.clone(), netuid);
        let amount = amount.to_u64() as i64;
        alpha_share_pool.sim_update_value_for_one(amount)
    }

    /// Sell shares in the hotkey on a given subnet
    ///
    /// The function updates share totals given current prices.
    ///
    /// # Arguments
    /// * `hotkey`: The account ID of the hotkey.
    /// * `coldkey`: The account ID of the coldkey (owner).
    /// * `netuid`: The unique identifier of the subnet.
    /// * `amount`: The amount of alpha to be removed.
    ///
    /// # Returns
    /// The alpha actually removed from the hotkey's pool, measured as the real change in the
    /// pool's shared value. This is zero when the coldkey's quoted position cannot cover
    /// `amount`, and can be below `amount` if the pool holds less than the quote implied.
    /// Callers that credit or settle a destination must use this value, never `amount`,
    /// so that alpha is conserved.
    pub fn decrease_stake_for_hotkey_and_coldkey_on_subnet(
        hotkey: &T::AccountId,
        coldkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> AlphaBalance {
        let mut alpha_share_pool = Self::get_alpha_share_pool(hotkey.clone(), netuid);
        let amount = amount.to_u64();

        // We expect a negative value here
        let Ok(value) = alpha_share_pool.try_get_value(coldkey) else {
            return AlphaBalance::ZERO;
        };
        if value < amount {
            return AlphaBalance::ZERO;
        }

        let pool_before = Self::get_stake_for_hotkey_on_subnet(hotkey, netuid);
        alpha_share_pool.update_value_for_one(coldkey, (amount as i64).neg());
        let pool_after = Self::get_stake_for_hotkey_on_subnet(hotkey, netuid);

        pool_before.saturating_sub(pool_after)
    }

    /// Take an entire position for a hotkey rename. A quoted balance is floored;
    /// withdrawing just that integer can leave fractional shares behind, resurrect
    /// the old entry on a later dividend, and turn a rename into unchecked growth.
    /// Burn the complete share, carrying exactly the debited integer value to the
    /// new pool. Sub-rao residue stays with the old pool's remaining holders.
    pub(crate) fn take_stake_position_for_hotkey_swap(
        hotkey: &T::AccountId,
        coldkey: &T::AccountId,
        netuid: NetUid,
    ) -> AlphaBalance {
        let amount = Self::get_stake_for_hotkey_and_coldkey_on_subnet(hotkey, coldkey, netuid);
        let mut ops = HotkeyAlphaSharePoolDataOperations::<T>::new(hotkey.clone(), netuid);
        let share = ops.get_share(coldkey);
        let denominator = ops.get_denominator();
        ops.set_shared_value(ops.get_shared_value().saturating_sub(amount.to_u64()));
        ops.set_share(coldkey, SafeFloat::zero());
        ops.set_denominator(denominator.sub(&share).unwrap_or_default());
        amount
    }

    /// Keep the index until all AlphaV2 keys have been removed across every subnet.
    /// Even a zero-valued share can grow with pool-wide dividends, which do not recreate
    /// the index. Exact-zero rows are removed by storage GC.
    /// Each prefix probe visits at most one key; no relationship-wide scan is needed.
    pub(crate) fn staking_hotkey_must_remain(
        hotkey: &T::AccountId,
        coldkey: &T::AccountId,
    ) -> bool {
        (T::LegacyAlphaCompatibility::get() && Alpha::<T>::contains_prefix((hotkey, coldkey)))
            || AlphaV2::<T>::contains_prefix((hotkey, coldkey))
            || AutoStakeDestination::<T>::iter_prefix(coldkey).any(|(_, target)| target == *hotkey)
    }

    /// Remove a staking-hotkey association once the pair has no alpha keys left anywhere.
    pub(crate) fn maybe_remove_staking_hotkey(hotkey: &T::AccountId, coldkey: &T::AccountId) {
        if Self::staking_hotkey_must_remain(hotkey, coldkey) {
            return;
        }

        StakingHotkeys::<T>::mutate_exists(coldkey, |maybe_hotkeys| {
            if let Some(hotkeys) = maybe_hotkeys {
                hotkeys.retain(|staking_hotkey| staking_hotkey != hotkey);
                if hotkeys.is_empty() {
                    *maybe_hotkeys = None;
                }
            }
        });
    }

    /// Transfers stake between coldkeys and/or hotkey within one subnet without running it
    /// through swap.
    ///
    /// Does not incur any swapping nor fees
    pub fn transfer_stake_within_subnet(
        origin_coldkey: &T::AccountId,
        origin_hotkey: &T::AccountId,
        destination_coldkey: &T::AccountId,
        destination_hotkey: &T::AccountId,
        netuid: NetUid,
        alpha: AlphaBalance,
    ) -> Result<TaoBalance, DispatchError> {
        Self::transfer_stake_within_subnet_impl(
            origin_coldkey,
            origin_hotkey,
            destination_coldkey,
            destination_hotkey,
            netuid,
            alpha,
        )
    }

    fn transfer_stake_within_subnet_impl(
        origin_coldkey: &T::AccountId,
        origin_hotkey: &T::AccountId,
        destination_coldkey: &T::AccountId,
        destination_hotkey: &T::AccountId,
        netuid: NetUid,
        alpha: AlphaBalance,
    ) -> Result<TaoBalance, DispatchError> {
        // Transfer lock (may fail if destination coldkey has a conflicting lock).
        // The lock must follow the stake to the destination hotkey, otherwise a
        // hotkey-changing transfer would leave the recipient's lock and conviction
        // stranded on the origin hotkey.
        Self::transfer_lock(
            origin_coldkey,
            destination_coldkey,
            destination_hotkey,
            netuid,
            alpha,
        )?;

        // Decrease alpha on origin keys. The destination is credited only with what was
        // really debited; a transfer that cannot debit the full amount is refused so that
        // alpha is conserved across the two positions.
        let alpha_removed = Self::decrease_stake_for_hotkey_and_coldkey_on_subnet(
            origin_hotkey,
            origin_coldkey,
            netuid,
            alpha,
        );
        ensure!(alpha_removed == alpha, Error::<T>::NotEnoughStakeToWithdraw);

        // If the destination coldkey does not own the destination hotkey, make the
        // hotkey a delegate, matching the cross-subnet transfer path.
        if Self::get_owning_coldkey_for_hotkey(destination_hotkey) != *destination_coldkey {
            Self::maybe_become_delegate(destination_hotkey);
        }

        // Increase alpha on destination keys by exactly what the origin lost
        Self::increase_stake_for_hotkey_and_coldkey_on_subnet(
            destination_hotkey,
            destination_coldkey,
            netuid,
            alpha_removed,
        );

        // Calculate TAO equivalent based on current price (it is accurate because
        // there's no slippage in this move)
        let current_price = T::PriceOracle::alpha_price(netuid);
        let tao_equivalent: TaoBalance = current_price
            .saturating_mul(U64F64::saturating_from_num(alpha))
            .saturating_to_num::<u64>()
            .into();

        // Silt: with no pool there is no reliable SILT value for alpha, so the transfer
        // minimum is enforced in alpha rao.
        ensure!(
            alpha.to_u64() >= DefaultMinTransfer::<T>::get().to_u64(),
            Error::<T>::AmountTooLow
        );

        Self::maybe_remove_staking_hotkey(origin_hotkey, origin_coldkey);

        // Deposit and log the unstaking event.
        Self::deposit_event(Event::StakeRemoved(
            origin_coldkey.clone(),
            origin_hotkey.clone(),
            tao_equivalent,
            alpha,
            netuid,
            0_u64, // 0 fee
        ));
        Self::deposit_event(Event::StakeAdded(
            destination_coldkey.clone(),
            destination_hotkey.clone(),
            tao_equivalent,
            alpha,
            netuid,
            0_u64, // 0 fee
        ));

        Ok(tao_equivalent)
    }

    /// Refuse to add `hotkey` to `coldkey`'s `StakingHotkeys` when the list is already at
    /// [`crate::MAX_STAKING_HOTKEYS`]. Staking to a hotkey already on the list is always
    /// allowed. Protocol credits (dividends, collateral capture) never call this: they only
    /// touch hotkeys the coldkey already stakes to.
    pub fn ensure_staking_hotkeys_can_grow(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
    ) -> Result<(), Error<T>> {
        let staking_hotkeys = StakingHotkeys::<T>::get(coldkey);
        ensure!(
            staking_hotkeys.contains(hotkey)
                || staking_hotkeys.len() < crate::MAX_STAKING_HOTKEYS as usize,
            Error::<T>::TooManyStakingHotkeys
        );
        Ok(())
    }

    pub fn account_rejects_staking_hotkey_growth(coldkey: &T::AccountId) -> bool {
        AccountFlags::<T>::get(coldkey) & crate::ACCOUNT_FLAGS_REJECT_STAKING_HOTKEY_GROWTH != 0
    }

    /// A subnet rename needs a second list entry only if another position survives.
    pub(crate) fn hotkey_swap_needs_split(
        coldkey: &T::AccountId,
        old_hotkey: &T::AccountId,
        netuid: NetUid,
    ) -> bool {
        Self::alpha_iter_prefix((old_hotkey, coldkey))
            .any(|(other, shares)| other != netuid && !shares.is_zero())
            || AutoStakeDestination::<T>::iter_prefix(coldkey)
                .any(|(other, target)| other != netuid && target == *old_hotkey)
    }

    pub(crate) fn hotkey_swap_stake_can_follow(
        coldkey: &T::AccountId,
        old_hotkey: &T::AccountId,
        new_hotkey: &T::AccountId,
        netuid: NetUid,
        swapping_coldkey: &T::AccountId,
    ) -> bool {
        let hotkeys = StakingHotkeys::<T>::get(coldkey);
        if hotkeys.contains(new_hotkey)
            || (hotkeys.contains(old_hotkey)
                && !Self::hotkey_swap_needs_split(coldkey, old_hotkey, netuid))
        {
            return true;
        }
        if coldkey == swapping_coldkey {
            return hotkeys.len() < crate::MAX_STAKING_HOTKEYS as usize;
        }
        !Self::account_rejects_staking_hotkey_growth(coldkey)
            && hotkeys.len() < crate::MAX_THIRD_PARTY_STAKING_HOTKEYS as usize
    }

    /// Third-party deposits obey both the recipient's opt-out and the smaller cap.
    pub fn ensure_third_party_staking_hotkeys_can_grow(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
    ) -> Result<(), Error<T>> {
        let hotkeys = StakingHotkeys::<T>::get(coldkey);
        if hotkeys.contains(hotkey) {
            return Ok(());
        }
        ensure!(
            !Self::account_rejects_staking_hotkey_growth(coldkey)
                || Self::coldkey_owns_hotkey(coldkey, hotkey),
            Error::<T>::AccountRejectsStakingHotkeyGrowth
        );
        ensure!(
            hotkeys.len() < crate::MAX_THIRD_PARTY_STAKING_HOTKEYS as usize,
            Error::<T>::TooManyStakingHotkeys
        );
        Ok(())
    }

    /// Weight of walking a `StakingHotkeys` list of `entries` on an unstake-side call.
    fn staking_hotkeys_walk_weight(entries: u64) -> Weight {
        T::DbWeight::get().reads(
            entries
                .saturating_mul(crate::STAKING_HOTKEYS_WALK_READS_PER_ENTRY)
                .saturating_add(1),
        )
    }

    /// Pre-dispatch allowance for the `StakingHotkeys` walk every unstake-side call performs
    /// (lock and collateral availability): the longest list the cap admits. Refunded to
    /// [`Self::staking_hotkeys_walk_actual`] post-dispatch.
    pub fn staking_hotkeys_walk_bound() -> Weight {
        Self::staking_hotkeys_walk_weight(u64::from(crate::MAX_STAKING_HOTKEYS))
    }

    /// Post-dispatch weight of the `StakingHotkeys` walk for `coldkey`'s actual list.
    pub fn staking_hotkeys_walk_actual(coldkey: &T::AccountId) -> Weight {
        let entries = StakingHotkeys::<T>::decode_len(coldkey).unwrap_or(0) as u64;
        Self::staking_hotkeys_walk_weight(entries)
    }

    /// Walk allowance for a stake exit signed by `coldkey` that is dispatched immediately,
    /// against the current state, with nothing executing in between.
    ///
    /// Transaction weights must keep [`Self::staking_hotkeys_walk_bound`]: they are fixed
    /// before earlier extrinsics in the block can grow the list. A caller that reads the list
    /// and dispatches synchronously (a contract chain extension) can
    /// size the walk to the list as it stands. The call adds at most one hotkey to its
    /// signer's list (a move to a new hotkey), so the walk it performs and the
    /// [`Self::staking_hotkeys_walk_actual`] it reports never exceed the current length plus
    /// one. Never above the declared bound. The caller pays the length read.
    pub fn staking_hotkeys_walk_immediate_bound(coldkey: &T::AccountId) -> Weight {
        let entries =
            (StakingHotkeys::<T>::decode_len(coldkey).unwrap_or(0) as u64).saturating_add(1);
        Self::staking_hotkeys_walk_weight(entries).min(Self::staking_hotkeys_walk_bound())
    }

    /// How many [`Self::staking_hotkeys_walk_bound`] walks `call`'s declared weight
    /// includes; each reports the signer's [`Self::staking_hotkeys_walk_actual`]
    /// post-dispatch. Zero for calls that declare no walk.
    ///
    /// The contracts chain extension drops the unused part
    /// of every declared walk (see [`Self::staking_hotkeys_walk_unused`]). Keep this in
    /// sync with the weight declarations in `dispatches.rs`: a count above what a call
    /// declares would under-reserve the call's own benchmarked weight instead.
    pub fn declared_staking_hotkeys_walks(call: &Call<T>) -> u64 {
        match call {
            Call::unstake_alpha { .. }
            | Call::move_stake { .. }
            | Call::transfer_stake { .. }
            | Call::transfer_stake_and_hotkey { .. } => 1,
            _ => 0,
        }
    }

    /// Declared walk weight a stake exit signed by `coldkey`, dispatched immediately, can
    /// never use: `walks` times the gap between [`Self::staking_hotkeys_walk_bound`] and
    /// [`Self::staking_hotkeys_walk_immediate_bound`]. Zero for a list at the cap.
    pub fn staking_hotkeys_walk_unused(coldkey: &T::AccountId, walks: u64) -> Weight {
        Self::staking_hotkeys_walk_bound()
            .saturating_sub(Self::staking_hotkeys_walk_immediate_bound(coldkey))
            .saturating_mul(walks)
    }

    /// Attach `weight` as the actual weight of `result`, on success and on failure alike.
    /// A failed call is otherwise charged its full declared envelope (a plain
    /// `DispatchError` carries no post-dispatch info), which for the wide stake-exit
    /// declarations is many times the work a failing call did.
    pub fn with_actual_weight(
        result: DispatchResult,
        weight: Weight,
    ) -> DispatchResultWithPostInfo {
        let post_info: PostDispatchInfo = (Some(weight), Pays::Yes).into();
        match result {
            Ok(()) => Ok(post_info),
            Err(error) => Err(DispatchErrorWithPostInfo { post_info, error }),
        }
    }

    /// `error` as a failed dispatch charged `weight` instead of the declared envelope.
    pub fn fail_with_weight(
        error: impl Into<DispatchError>,
        weight: Weight,
    ) -> DispatchErrorWithPostInfo {
        DispatchErrorWithPostInfo {
            post_info: (Some(weight), Pays::Yes).into(),
            error: error.into(),
        }
    }

    pub fn get_alpha_share_pool(
        hotkey: <T as frame_system::Config>::AccountId,
        netuid: NetUid,
    ) -> SharePool<AlphaShareKey<T>, HotkeyAlphaSharePoolDataOperations<T>> {
        let ops = HotkeyAlphaSharePoolDataOperations::new(hotkey, netuid);
        SharePool::<AlphaShareKey<T>, HotkeyAlphaSharePoolDataOperations<T>>::new(ops)
    }

    /// True when a stored share row belongs to a pool epoch that has since been closed.
    /// Such rows are worth nothing and must be skipped by every path that would otherwise
    /// value the raw share directly (for example a settlement fallback).
    pub fn alpha_share_is_retired(
        hotkey: &T::AccountId,
        coldkey: &T::AccountId,
        netuid: NetUid,
    ) -> bool {
        let pool_epoch = AlphaSharePoolEpoch::<T>::get(hotkey, netuid);
        // A pool that has never been closed has no stamped rows; skip the row read.
        pool_epoch != 0 && AlphaShareEpoch::<T>::get((hotkey, coldkey, netuid)) != pool_epoch
    }

    /// Validate remove_stake user input
    ///
    pub fn validate_unstake_alpha(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
        netuid: NetUid,
        alpha_unstaked: AlphaBalance,
    ) -> Result<(), Error<T>> {
        // Ensure that the subnet exists.
        ensure!(Self::if_subnet_exist(netuid), Error::<T>::SubnetNotExists);

        // Ensure that the subnet is enabled.
        // Self::ensure_subtoken_enabled(netuid)?;

        // Do not allow zero unstake amount
        ensure!(!alpha_unstaked.is_zero(), Error::<T>::AmountTooLow);

        // Ensure that the stake amount to be removed is above the minimum in tao equivalent.
        // Bypass this check if the user unstakes full amount
        let remaining_alpha_stake =
            Self::calculate_reduced_stake_on_subnet(hotkey, coldkey, netuid, alpha_unstaked)?;
        // Silt: with no pool, the minimum is enforced in alpha rao.
        if !remaining_alpha_stake.is_zero() {
            ensure!(
                alpha_unstaked.to_u64() >= DefaultMinStake::<T>::get().to_u64(),
                Error::<T>::AmountTooLow
            );
        }

        // Ensure that the hotkey account exists this is only possible through registration.
        ensure!(
            Self::hotkey_account_exists(hotkey),
            Error::<T>::HotKeyAccountNotExists
        );

        // Ensure that unstaked amount is not greater than available to unstake (due to locks)
        Self::ensure_available_to_unstake(coldkey, netuid, alpha_unstaked)?;
        // Collateral is per-hotkey: free stake on a sibling hotkey must not cover
        // stripping the bonded position.
        Self::ensure_hotkey_covers_collateral(coldkey, hotkey, netuid, alpha_unstaked)?;

        Ok(())
    }

    /// Validate stake transition user input for `move_stake`, `transfer_stake` and
    /// `transfer_stake_and_hotkey`.
    ///
    /// Silt: stake moves stay inside one subnet. Moving alpha to another subnet is a trade,
    /// and trades go through the order book.
    pub fn validate_stake_transition(
        origin_coldkey: &T::AccountId,
        destination_coldkey: &T::AccountId,
        origin_hotkey: &T::AccountId,
        destination_hotkey: &T::AccountId,
        netuid: NetUid,
        alpha_amount: AlphaBalance,
        check_transfer_toggle: bool,
    ) -> Result<(), Error<T>> {
        // A V2 coldkey-swap announcement reserves the destination so third parties
        // cannot grow its staking associations / locks during the delay and force
        // `ColdkeySwapTooHeavy` or dest opt-out failures at execute. Same-coldkey
        // moves (and the destination acting on itself) are unaffected.
        if origin_coldkey != destination_coldkey {
            Self::ensure_account_not_reserved_as_coldkey_swap_destination(destination_coldkey)?;
        }

        // Ensure stake transition is actually happening
        ensure!(
            origin_coldkey != destination_coldkey || origin_hotkey != destination_hotkey,
            Error::<T>::SameNetuid
        );

        ensure!(Self::if_subnet_exist(netuid), Error::<T>::SubnetNotExists);

        ensure!(
            SubtokenEnabled::<T>::get(netuid),
            Error::<T>::SubtokenDisabled
        );

        // Ensure that the origin hotkey account exists
        ensure!(
            Self::hotkey_account_exists(origin_hotkey),
            Error::<T>::HotKeyAccountNotExists
        );

        // Ensure that the destination hotkey account exists
        ensure!(
            Self::hotkey_account_exists(destination_hotkey),
            Error::<T>::HotKeyAccountNotExists
        );

        // Ensure there is enough stake in the origin position.
        let origin_alpha =
            Self::get_stake_for_hotkey_and_coldkey_on_subnet(origin_hotkey, origin_coldkey, netuid);
        ensure!(
            alpha_amount <= origin_alpha,
            Error::<T>::NotEnoughStakeToWithdraw
        );

        if check_transfer_toggle {
            // Ensure transfer is toggled.
            ensure!(
                TransferToggle::<T>::get(netuid),
                Error::<T>::TransferDisallowed
            );
        }

        // A transfer to another coldkey appends `destination_hotkey` to that coldkey's
        // `StakingHotkeys` without its consent. Every stake exit of the destination walks
        // that list, so third parties may only grow it up to a fixed bound. The coldkey's own
        // moves are bounded by the larger overall cap.
        if origin_coldkey != destination_coldkey {
            Self::ensure_third_party_staking_hotkeys_can_grow(
                destination_coldkey,
                destination_hotkey,
            )?;
            // Same-subnet, ownership-changing transfer. Conviction locks follow the
            // stake to the destination coldkey via `transfer_lock`, but miner
            // registration collateral has no transfer exit and does not follow — its
            // `MinerCollateral(netuid, hotkey, coldkey)` stays on the origin. Require the
            // origin coldkey to retain enough alpha on the subnet to still cover it.
            Self::ensure_transfer_respects_collateral(origin_coldkey, netuid, alpha_amount)?;
        } else {
            Self::ensure_staking_hotkeys_can_grow(destination_coldkey, destination_hotkey)?;
        }
        // Always keep bonded alpha on the origin hotkey itself (same-subnet moves
        // to a sibling hotkey would otherwise leave a ghost metagraph bond).
        Self::ensure_hotkey_covers_collateral(origin_coldkey, origin_hotkey, netuid, alpha_amount)?;

        Ok(())
    }
}

///////////////////////////////////////////
// Alpha share pool chain data layer

#[derive(Debug)]
pub struct HotkeyAlphaSharePoolDataOperations<T: frame_system::Config> {
    netuid: NetUid,
    hotkey: <T as frame_system::Config>::AccountId,
    _marker: sp_std::marker::PhantomData<T>,
}

impl<T: Config> HotkeyAlphaSharePoolDataOperations<T> {
    pub(crate) fn new(hotkey: <T as frame_system::Config>::AccountId, netuid: NetUid) -> Self {
        HotkeyAlphaSharePoolDataOperations {
            netuid,
            hotkey,
            _marker: sp_std::marker::PhantomData,
        }
    }

    /// Raw stored AlphaV2 share for `key`. Does not apply the pool-epoch check.
    fn raw_share(&self, key: &AlphaShareKey<T>) -> Result<SafeFloat, ()> {
        if T::LegacyAlphaCompatibility::get()
            && let Ok(share) = Alpha::<T>::try_get((&self.hotkey, key, self.netuid))
        {
            return Ok(SafeFloat::from(share));
        }
        AlphaV2::<T>::try_get((&(self.hotkey), key, self.netuid))
    }

    /// True when the share row for `key` was written in the pool's current epoch. Rows from
    /// an earlier epoch belong to a pool that has since been closed and read as absent.
    fn share_is_current(&self, key: &AlphaShareKey<T>) -> bool {
        !Pallet::<T>::alpha_share_is_retired(&self.hotkey, key, self.netuid)
    }
}

// Alpha share key is coldkey because the HotkeyAlphaSharePoolDataOperations struct already has hotkey and netuid
type AlphaShareKey<T> = <T as frame_system::Config>::AccountId;

impl<T: Config> SharePoolDataOperations<AlphaShareKey<T>>
    for HotkeyAlphaSharePoolDataOperations<T>
{
    fn get_shared_value(&self) -> u64 {
        u64::from(TotalHotkeyAlpha::<T>::get(&self.hotkey, self.netuid))
    }

    fn get_share(&self, key: &AlphaShareKey<T>) -> SafeFloat {
        self.try_get_share(key)
            .unwrap_or_else(|_| SafeFloat::zero())
    }

    fn try_get_share(&self, key: &AlphaShareKey<T>) -> Result<SafeFloat, ()> {
        let share = self.raw_share(key)?;
        if share.is_zero() || self.share_is_current(key) {
            Ok(share)
        } else {
            // Left over from a closed pool: worth nothing and not a position.
            Err(())
        }
    }

    fn get_denominator(&self) -> SafeFloat {
        if T::LegacyAlphaCompatibility::get()
            && let Ok(denominator) = TotalHotkeyShares::<T>::try_get(&self.hotkey, self.netuid)
        {
            return SafeFloat::from(denominator);
        }
        TotalHotkeySharesV2::<T>::get(&(self.hotkey), self.netuid)
    }

    fn set_shared_value(&mut self, value: u64) {
        let previous = TotalHotkeyAlpha::<T>::get(&self.hotkey, self.netuid);
        let value = AlphaBalance::from(value);
        crate::migrations::migrate_total_alpha_staked::apply_live_delta::<T>(
            &self.hotkey,
            self.netuid,
            previous,
            value,
        );

        if !value.is_zero() {
            TotalHotkeyAlpha::<T>::insert(&(self.hotkey), self.netuid, value);
        } else {
            TotalHotkeyAlpha::<T>::remove(&(self.hotkey), self.netuid);
        }
    }

    fn set_share(&mut self, key: &AlphaShareKey<T>, share: SafeFloat) {
        if T::LegacyAlphaCompatibility::get() {
            Alpha::<T>::remove((&self.hotkey, key, self.netuid));
        }
        let pool_epoch = AlphaSharePoolEpoch::<T>::get(&self.hotkey, self.netuid);
        if !share.is_zero() {
            AlphaV2::<T>::insert((&self.hotkey, key, self.netuid), share);
            // Stamp the row with the pool's epoch so it stays readable until the pool is
            // next closed. Epoch 0 is the default: a never-closed pool has no stamped rows,
            // so nothing needs writing.
            if pool_epoch != 0
                && AlphaShareEpoch::<T>::get((&self.hotkey, key, self.netuid)) != pool_epoch
            {
                AlphaShareEpoch::<T>::insert((&self.hotkey, key, self.netuid), pool_epoch);
            }
        } else {
            AlphaV2::<T>::remove((&self.hotkey, key, self.netuid));
            if pool_epoch != 0 {
                AlphaShareEpoch::<T>::remove((&self.hotkey, key, self.netuid));
            }
        }
    }

    fn set_denominator(&mut self, update: SafeFloat) {
        let previous = self.get_denominator();
        if T::LegacyAlphaCompatibility::get() {
            TotalHotkeyShares::<T>::remove(&self.hotkey, self.netuid);
        }
        // Both denominator transitions start a new epoch, so every share row written
        // before the transition reads as absent. Closing retires the leftovers at once (a
        // dividend can give a closed pool value again before anyone re-opens it); opening
        // also retires rows left by pools that were drained before epochs existed. Rows
        // cannot be enumerated per pool, so they are retired lazily instead of deleted.
        if previous.is_zero() != update.is_zero() {
            AlphaSharePoolEpoch::<T>::mutate(&self.hotkey, self.netuid, |epoch| {
                *epoch = epoch.saturating_add(1);
            });
        }

        if !update.is_zero() {
            TotalHotkeySharesV2::<T>::insert(&self.hotkey, self.netuid, update);
        } else {
            TotalHotkeySharesV2::<T>::remove(&self.hotkey, self.netuid);
        }
    }
}
