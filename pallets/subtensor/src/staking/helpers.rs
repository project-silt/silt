use crate::migrations::migrate_alpha_v2::retired::Alpha;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use safe_math::*;
use share_pool::SafeFloat;
use sp_runtime::PerU16;
use substrate_fixed::types::U96F32;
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

    /// The hotkey's total alpha stake, summed across subnets in raw alpha rao. No price is
    /// read (Silt, Dec 10: nothing in the protocol reads the alpha price), so one subnet's
    /// alpha counts the same as another's. For display and tests only: the child-key
    /// `StakeThreshold` counts stake on the subnet itself (R-M4).
    pub fn get_total_alpha_stake_for_hotkey(hotkey: &T::AccountId) -> AlphaBalance {
        Self::get_all_subnet_netuids()
            .into_iter()
            .fold(AlphaBalance::ZERO, |total, netuid| {
                total.saturating_add(Self::get_stake_for_hotkey_on_subnet(hotkey, netuid))
            })
    }

    /// [`Self::get_total_alpha_stake_for_hotkey`] in a `TaoBalance` wrapper, kept for callers
    /// and tests written against the old signature. It is raw alpha rao summed across
    /// subnets, not a SILT value: Silt reads no alpha price (Dec 10).
    pub fn get_total_stake_for_hotkey(hotkey: &T::AccountId) -> TaoBalance {
        Self::get_total_alpha_stake_for_hotkey(hotkey)
            .to_u64()
            .into()
    }

    /// The coldkey's total alpha stake, summed across hotkeys and subnets in raw alpha rao.
    /// Silt (Dec 10): no price is read; this was a SILT valuation at the order-book price.
    pub fn get_total_stake_for_coldkey(coldkey: &T::AccountId) -> TaoBalance {
        let hotkeys = StakingHotkeys::<T>::get(coldkey);
        hotkeys
            .iter()
            .map(|hotkey| {
                Self::alpha_iter_prefix((hotkey, coldkey))
                    .map(|(netuid, _)| {
                        Self::get_stake_for_hotkey_and_coldkey_on_subnet(hotkey, coldkey, netuid)
                            .to_u64()
                    })
                    .fold(0u64, |total, alpha| total.saturating_add(alpha))
            })
            .fold(0u64, |total, alpha| total.saturating_add(alpha))
            .into()
    }

    /// The coldkey's total alpha stake on `netuid`, in raw alpha rao. Silt (Dec 10): no
    /// price is read; this was a SILT valuation at the order-book price.
    pub fn get_total_stake_for_coldkey_on_subnet(
        coldkey: &T::AccountId,
        netuid: NetUid,
    ) -> TaoBalance {
        let hotkeys = StakingHotkeys::<T>::get(coldkey);
        hotkeys
            .iter()
            .map(|hotkey| {
                Self::get_stake_for_hotkey_and_coldkey_on_subnet(hotkey, coldkey, netuid).to_u64()
            })
            .fold(0u64, |total, alpha| total.saturating_add(alpha))
            .into()
    }

    // Silt: `alpha_value_in_tao` removed (Dec 10). It valued alpha at the order book's TWAP,
    // and nothing in the protocol may read the alpha price.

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
            // Silt (Dec 10): the minimum is read directly in alpha rao. It used to be the SILT
            // minimum divided by the order book's TWAP, which a tiny self-trade could push
            // toward 0 and so make every nomination "small" (audit O-H1).
            let min_alpha_stake = Self::get_nominator_min_required_stake();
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

    /// Starts (or restarts) the sweep that clears nominations below the minimum.
    ///
    /// R-L3 (W7): this used to walk every alpha position inside the sudo call under a fixed
    /// weight. It now only sets a cursor; `on_idle` checks positions with spare block weight
    /// (`continue_small_nomination_sweep`). The sweep reads `AlphaV2`, the only position map
    /// a production runtime has.
    pub fn clear_small_nominations() {
        SmallNominationSweep::<T>::put(Vec::<u8>::new());
    }

    /// Weight of checking (and possibly clearing) one position: ownership, the stake and the
    /// minimum, then the stake decrease, free alpha, staking-hotkey index and lock writes.
    fn small_nomination_check_weight() -> Weight {
        T::DbWeight::get().reads_writes(10, 8)
    }

    /// Checks positions from the sweep cursor while `limit` allows; removes the cursor at the
    /// end of `AlphaV2`. Returns the weight used.
    pub fn continue_small_nomination_sweep(limit: Weight) -> Weight {
        let overhead = T::DbWeight::get().reads_writes(1, 1);
        let per = Self::small_nomination_check_weight();
        if !overhead.saturating_add(per).all_lte(limit) {
            return Weight::zero();
        }
        let Some(cursor) = SmallNominationSweep::<T>::get() else {
            return T::DbWeight::get().reads(1);
        };
        let room = limit.saturating_sub(overhead);
        let max = room
            .ref_time()
            .checked_div(per.ref_time().max(1))
            .unwrap_or(0)
            .min(room.proof_size().checked_div(per.proof_size().max(1)).unwrap_or(u64::MAX))
            .clamp(1, 1024) as usize;
        // Read the next batch of keys first, then act on them: clearing may remove entries.
        let mut keys = Vec::with_capacity(max);
        let mut more = false;
        {
            let mut iter = if cursor.is_empty() {
                AlphaV2::<T>::iter_keys()
            } else {
                AlphaV2::<T>::iter_keys_from(cursor)
            };
            for key in iter.by_ref() {
                if keys.len() == max {
                    more = true;
                    break;
                }
                keys.push(key);
            }
        }
        let mut weight = overhead;
        let mut last = None;
        for (hotkey, coldkey, netuid) in keys {
            Self::clear_small_nomination_if_required(&hotkey, &coldkey, netuid);
            weight.saturating_accrue(per);
            last = Some(AlphaV2::<T>::hashed_key_for((hotkey, coldkey, netuid)));
        }
        match (more, last) {
            (true, Some(raw)) => SmallNominationSweep::<T>::put(raw),
            _ => SmallNominationSweep::<T>::kill(),
        }
        weight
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
