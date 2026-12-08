use crate::migrations::migrate_alpha_v2::retired::Alpha;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use safe_math::*;
use share_pool::SafeFloat;
use silt_market_interface::AlphaPriceOracle;
use sp_runtime::PerU16;
use substrate_fixed::types::{U64F64, U96F32};
use subtensor_runtime_common::{NetUid, TaoBalance};

use super::*;

impl<T: Config> Pallet<T> {
    // Returns true if the passed hotkey allow delegative staking.
    //
    pub fn hotkey_is_delegate(hotkey: &T::AccountId) -> bool {
        Delegates::<T>::contains_key(hotkey)
    }

    // Sets the hotkey as a delegate with take.
    //
    pub fn delegate_hotkey(hotkey: &T::AccountId, take: u16) {
        Delegates::<T>::insert(hotkey, PerU16::from_parts(take));
    }

    /// Returns the total amount of stake (in TAO) under a hotkey (delegative or otherwise)
    pub fn get_total_stake_for_hotkey(hotkey: &T::AccountId) -> TaoBalance {
        Self::get_all_subnet_netuids()
            .into_iter()
            .map(|netuid| {
                let alpha = U64F64::saturating_from_num(Self::get_stake_for_hotkey_on_subnet(
                    hotkey, netuid,
                ));
                let alpha_price = T::PriceOracle::alpha_price(netuid);
                alpha.saturating_mul(alpha_price)
            })
            .sum::<U64F64>()
            .saturating_to_num::<u64>()
            .into()
    }

    // Returns the total amount of stake under a coldkey, valued in SILT at the order-book
    // price (Silt: 0 for a subnet without a price).
    //
    pub fn get_total_stake_for_coldkey(coldkey: &T::AccountId) -> TaoBalance {
        let hotkeys = StakingHotkeys::<T>::get(coldkey);
        hotkeys
            .iter()
            .map(|hotkey| {
                Self::alpha_iter_prefix((hotkey, coldkey))
                    .map(|(netuid, _)| {
                        Self::alpha_value_in_tao(
                            netuid,
                            Self::get_stake_for_hotkey_and_coldkey_on_subnet(
                                hotkey, coldkey, netuid,
                            ),
                        )
                    })
                    .sum::<u64>()
            })
            .sum::<u64>()
            .into()
    }

    // Returns the total amount of stake under a coldkey on a subnet, valued in SILT at the
    // order-book price.
    //
    pub fn get_total_stake_for_coldkey_on_subnet(
        coldkey: &T::AccountId,
        netuid: NetUid,
    ) -> TaoBalance {
        let hotkeys = StakingHotkeys::<T>::get(coldkey);
        hotkeys
            .iter()
            .map(|hotkey| {
                Self::alpha_iter_prefix((hotkey, coldkey))
                    .map(|(netuid_on_storage, _)| {
                        if netuid_on_storage == netuid {
                            Self::alpha_value_in_tao(
                                netuid,
                                Self::get_stake_for_hotkey_and_coldkey_on_subnet(
                                    hotkey, coldkey, netuid,
                                ),
                            )
                        } else {
                            0
                        }
                    })
                    .sum::<u64>()
            })
            .sum::<u64>()
            .into()
    }

    /// SILT value of `alpha` on `netuid` at the order-book price (floor).
    pub fn alpha_value_in_tao(netuid: NetUid, alpha: AlphaBalance) -> u64 {
        U64F64::saturating_from_num(alpha.to_u64())
            .saturating_mul(T::PriceOracle::alpha_price(netuid))
            .saturating_to_num::<u64>()
    }

    // Creates a cold - hot pairing account if the hotkey is not already an active account.
    //
    pub fn create_account_if_non_existent(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
    ) -> DispatchResult {
        Self::ensure_hotkey_owner_policy(coldkey, hotkey)?;
        // Only allow to register non-system hotkeys
        ensure!(
            Self::is_subnet_account_id(hotkey).is_none(),
            Error::<T>::CannotUseSystemAccount
        );
        // An in-flight coldkey-swap announcement reserves its destination so a
        // third party cannot register that address as a hotkey during the delay
        // and force NewColdKeyIsHotkey at execute (recovery-denial griefing).
        Self::ensure_account_not_reserved_as_coldkey_swap_destination(hotkey)?;

        if !Self::hotkey_account_exists(hotkey) {
            Self::ensure_staking_hotkeys_can_grow(coldkey, hotkey)?;
            Owner::<T>::insert(hotkey, coldkey);
            // Update OwnedHotkeys map
            let mut hotkeys = OwnedHotkeys::<T>::get(coldkey);
            if !hotkeys.contains(hotkey) {
                hotkeys.push(hotkey.clone());
                OwnedHotkeys::<T>::insert(coldkey, hotkeys);
            }

            // Update StakingHotkeys map
            let mut staking_hotkeys = StakingHotkeys::<T>::get(coldkey);
            if !staking_hotkeys.contains(hotkey) {
                staking_hotkeys.push(hotkey.clone());
                StakingHotkeys::<T>::insert(coldkey, staking_hotkeys);
            }
        }
        Ok(())
    }

    pub fn set_hotkey_owner(coldkey: &T::AccountId, hotkey: &T::AccountId) -> DispatchResult {
        Self::ensure_hotkey_owner_policy(coldkey, hotkey)?;
        // Only allow to register non-system hotkeys
        ensure!(
            Self::is_subnet_account_id(hotkey).is_none(),
            Error::<T>::CannotUseSystemAccount
        );
        // Same reservation guard as create_account: hotkey-swap must not assign
        // Owner to a reserved coldkey-swap destination during the announce delay.
        Self::ensure_account_not_reserved_as_coldkey_swap_destination(hotkey)?;
        Owner::<T>::insert(hotkey, coldkey);
        Ok(())
    }

    pub fn ensure_hotkey_owner_policy(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
    ) -> DispatchResult {
        ensure!(
            T::HotkeyOwnerPolicy::allows_owner(coldkey, hotkey),
            Error::<T>::HotkeyOwnerPolicyViolation
        );
        Ok(())
    }

    pub fn hotkey_owner_policy_weight() -> Weight {
        T::HotkeyOwnerPolicy::weight()
    }

    //// If the hotkey is not a delegate, make it a delegate.
    pub fn maybe_become_delegate(hotkey: &T::AccountId) {
        if !Self::hotkey_is_delegate(hotkey) {
            Self::delegate_hotkey(hotkey, Self::get_hotkey_take(hotkey));
        }
    }

    /// Returns the coldkey owning this hotkey. This function should only be called for active accounts.
    ///
    /// # Arguments
    /// * `hotkey`: The hotkey account ID.
    ///
    /// # Returns
    /// The coldkey account ID that owns the hotkey.
    pub fn get_owning_coldkey_for_hotkey(hotkey: &T::AccountId) -> T::AccountId {
        Owner::<T>::get(hotkey)
    }

    /// Returns the hotkey take.
    ///
    /// # Arguments
    /// * `hotkey`: The hotkey account ID.
    ///
    /// # Returns
    /// The take value of the hotkey.
    pub fn get_hotkey_take(hotkey: &T::AccountId) -> u16 {
        Delegates::<T>::get(hotkey).deconstruct()
    }
    pub fn get_hotkey_take_float(hotkey: &T::AccountId) -> U96F32 {
        U96F32::saturating_from_num(Self::get_hotkey_take(hotkey))
            .safe_div(U96F32::saturating_from_num(u16::MAX))
    }

    /// Returns true if the hotkey account has been created.
    ///
    /// # Arguments
    /// * `hotkey`: The hotkey account ID.
    ///
    /// # Returns
    /// True if the hotkey account exists, false otherwise.
    pub fn hotkey_account_exists(hotkey: &T::AccountId) -> bool {
        Owner::<T>::contains_key(hotkey)
    }

    /// Returns true if the passed coldkey owns the hotkey.
    ///
    /// # Arguments
    /// * `coldkey`: The coldkey account ID.
    /// * `hotkey`: The hotkey account ID.
    ///
    /// # Returns
    /// True if the coldkey owns the hotkey, false otherwise.
    pub fn coldkey_owns_hotkey(coldkey: &T::AccountId, hotkey: &T::AccountId) -> bool {
        if Self::hotkey_account_exists(hotkey) {
            Owner::<T>::get(hotkey) == *coldkey
        } else {
            false
        }
    }

    /// Clears the nomination for an account, if it is a nominator account and the stake is below the minimum required threshold.
    pub fn clear_small_nomination_if_required(
        hotkey: &T::AccountId,
        coldkey: &T::AccountId,
        netuid: NetUid,
    ) {
        // Verify if the account is a nominator account by checking ownership of the hotkey by the coldkey.
        if !Self::coldkey_owns_hotkey(coldkey, hotkey) {
            // If the stake is non-zero and below the minimum required, it's considered a small nomination and needs to be cleared.
            // Log if the stake is below the minimum required
            let alpha_stake =
                Self::get_stake_for_hotkey_and_coldkey_on_subnet(hotkey, coldkey, netuid);
            let min_alpha_stake =
                U64F64::saturating_from_num(Self::get_nominator_min_required_stake())
                    .safe_div(T::PriceOracle::alpha_price(netuid))
                    .saturating_to_num::<u64>();
            if alpha_stake > 0.into() && alpha_stake < min_alpha_stake.into() {
                // Silt: there is no pool to sell into, so the small nomination is moved to
                // the nominator's free alpha.
                let removed = Self::decrease_stake_for_hotkey_and_coldkey_on_subnet(
                    hotkey,
                    coldkey,
                    netuid,
                    alpha_stake,
                );
                Self::increase_free_alpha(coldkey, netuid, removed);
                Self::maybe_remove_staking_hotkey(hotkey, coldkey);

                // Reduce lock (if exists) by the cleaned stake amount
                Self::force_reduce_lock(coldkey, netuid, alpha_stake);
            }
        }
    }

    /// Clears small nominations for all accounts.
    ///
    /// WARN: This is an O(N) operation, where N is the number of staking accounts. It should be
    /// used with caution.
    pub fn clear_small_nominations() {
        // Loop through all staking accounts to identify and clear nominations below the minimum stake.
        for ((hotkey, coldkey, netuid), _) in Self::alpha_iter() {
            Self::clear_small_nomination_if_required(&hotkey, &coldkey, netuid);
        }
    }

    /// Alpha position iteration helpers. Production runtimes use AlphaV2 only; the
    /// legacy merge exists solely for migration test runtimes.
    pub fn alpha_iter() -> impl Iterator<Item = ((T::AccountId, T::AccountId, NetUid), SafeFloat)> {
        if !T::LegacyAlphaCompatibility::get() {
            return AlphaV2::<T>::iter().collect::<Vec<_>>().into_iter();
        }
        let merged: BTreeMap<_, SafeFloat> = Alpha::<T>::iter()
            .map(|(key, value)| (key, SafeFloat::from(value)))
            .chain(AlphaV2::<T>::iter())
            .collect();
        merged.into_iter().collect::<Vec<_>>().into_iter()
    }

    pub fn alpha_iter_prefix(
        prefix: (&T::AccountId, &T::AccountId),
    ) -> impl Iterator<Item = (NetUid, SafeFloat)>
    where
        T::AccountId: Clone,
    {
        if !T::LegacyAlphaCompatibility::get() {
            return AlphaV2::<T>::iter_prefix(prefix)
                .filter(|(_, alpha_share)| !alpha_share.is_zero())
                .collect::<Vec<_>>()
                .into_iter();
        }
        let merged: BTreeMap<NetUid, SafeFloat> = Alpha::<T>::iter_prefix(prefix)
            .map(|(netuid, value)| (netuid, SafeFloat::from(value)))
            .chain(AlphaV2::<T>::iter_prefix(prefix))
            .collect();
        merged
            .into_iter()
            .filter(|(_, alpha_share)| !alpha_share.is_zero())
            .collect::<Vec<_>>()
            .into_iter()
    }

    pub fn alpha_iter_single_prefix(
        prefix: &T::AccountId,
    ) -> impl Iterator<Item = (T::AccountId, NetUid, SafeFloat)>
    where
        T::AccountId: Clone,
    {
        if !T::LegacyAlphaCompatibility::get() {
            return AlphaV2::<T>::iter_prefix((prefix,))
                .map(|((coldkey, netuid), sf)| (coldkey, netuid, sf))
                .collect::<Vec<_>>()
                .into_iter();
        }
        let merged: BTreeMap<(T::AccountId, NetUid), SafeFloat> =
            Alpha::<T>::iter_prefix((prefix.clone(),))
                .map(|((coldkey, netuid), value)| ((coldkey, netuid), SafeFloat::from(value)))
                .chain(AlphaV2::<T>::iter_prefix((prefix,)))
                .collect();
        merged
            .into_iter()
            .map(|((coldkey, netuid), sf)| (coldkey, netuid, sf))
            .collect::<Vec<_>>()
            .into_iter()
    }
}
