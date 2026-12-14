//! Silt: free alpha.
//!
//! Alpha is held either **free** ([`FreeAlpha`], per coldkey and subnet) or **staked** (the
//! per-hotkey share pools). There are no protocol liquidity pools: alpha changes hands for
//! SILT only on the native order book, which uses the [`AlphaLedger`] implementation below.
//! Alpha is staked by default: emissions credit stake, and alpha bought on the book is staked
//! unless the buyer has no usable hotkey.
//!
//! Moving alpha between free and staked never changes [`SubnetAlphaOut`]: both are
//! outstanding alpha.

use super::*;
use silt_market_interface::AlphaLedger;
use subtensor_runtime_common::{AlphaBalance, NetUid, Token};

impl<T: Config> Pallet<T> {
    /// Free alpha that `coldkey` holds on `netuid`.
    pub fn get_free_alpha(coldkey: &T::AccountId, netuid: NetUid) -> AlphaBalance {
        FreeAlpha::<T>::get(coldkey, netuid)
    }

    /// Credit free alpha. Removes nothing; never fails.
    pub fn increase_free_alpha(coldkey: &T::AccountId, netuid: NetUid, amount: AlphaBalance) {
        if amount.is_zero() {
            return;
        }
        FreeAlpha::<T>::mutate(coldkey, netuid, |balance| {
            *balance = balance.saturating_add(amount)
        });
    }

    /// Debit free alpha, failing without side effects when the balance is too small.
    pub fn decrease_free_alpha(
        coldkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> DispatchResult {
        FreeAlpha::<T>::try_mutate_exists(coldkey, netuid, |maybe_balance| {
            let balance = maybe_balance.unwrap_or(AlphaBalance::ZERO);
            ensure!(balance >= amount, Error::<T>::NotEnoughFreeAlpha);
            let remaining = balance.saturating_sub(amount);
            *maybe_balance = if remaining.is_zero() {
                None
            } else {
                Some(remaining)
            };
            Ok(())
        })
    }

    /// Whether `amount` alpha can be staked to `hotkey` for `coldkey` on `netuid` right now:
    /// the hotkey exists, the coldkey's `StakingHotkeys` list may grow to include it, and the
    /// hotkey's share pool is precise enough.
    fn can_stake_to(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> Result<(), DispatchError> {
        ensure!(
            Self::hotkey_account_exists(hotkey),
            Error::<T>::HotKeyAccountNotExists
        );
        Self::ensure_staking_hotkeys_can_grow(coldkey, hotkey)?;
        ensure!(
            Self::try_increase_stake_for_hotkey_and_coldkey_on_subnet(hotkey, netuid, amount),
            Error::<T>::InsufficientLiquidity
        );
        Ok(())
    }

    /// Stake `amount` alpha (already taken from free alpha or the order book) to `hotkey`.
    /// The caller has checked [`Self::can_stake_to`].
    fn credit_stake(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) {
        Self::increase_stake_for_hotkey_and_coldkey_on_subnet(hotkey, coldkey, netuid, amount);

        StakingHotkeys::<T>::mutate(coldkey, |staking_hotkeys| {
            if !staking_hotkeys.contains(hotkey) {
                staking_hotkeys.push(hotkey.clone());
            }
        });

        Self::cleanup_lock_if_zero(coldkey, netuid);

        // A suspended parent may qualify again: queue the metered re-check (one read).
        if ChildkeyThresholdSuspended::<T>::contains_key(hotkey) {
            ChildkeyThresholdChecks::<T>::insert(hotkey, ());
        }
    }

    /// Move `amount` of `coldkey`'s free alpha on `netuid` into stake on `hotkey`.
    pub fn do_stake_alpha(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> DispatchResult {
        ensure!(!netuid.is_root(), Error::<T>::SubnetNotExists);
        ensure!(Self::if_subnet_exist(netuid), Error::<T>::SubnetNotExists);
        Self::ensure_subtoken_enabled(netuid)?;
        ensure!(!amount.is_zero(), Error::<T>::AmountTooLow);
        // Same minimum as unstaking: enforced in alpha rao (there is no pool price).
        ensure!(
            amount.to_u64() >= DefaultMinStake::<T>::get().to_u64(),
            Error::<T>::AmountTooLow
        );
        ensure!(
            Self::get_free_alpha(coldkey, netuid) >= amount,
            Error::<T>::NotEnoughFreeAlpha
        );
        Self::can_stake_to(coldkey, hotkey, netuid, amount)?;

        Self::decrease_free_alpha(coldkey, netuid, amount)?;
        Self::credit_stake(coldkey, hotkey, netuid, amount);

        Self::deposit_event(Event::AlphaStaked {
            coldkey: coldkey.clone(),
            hotkey: hotkey.clone(),
            netuid,
            amount,
        });
        Ok(())
    }

    /// Move `amount` of `coldkey`'s stake on `hotkey` to free alpha. Subject to the locks
    /// and minimum-stake rules of [`Self::validate_unstake_alpha`].
    pub fn do_unstake_alpha(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> DispatchResult {
        ensure!(!netuid.is_root(), Error::<T>::SubnetNotExists);
        Self::ensure_subtoken_enabled(netuid)?;
        Self::validate_unstake_alpha(coldkey, hotkey, netuid, amount)?;

        // Only alpha that really left the position may be credited.
        let removed =
            Self::decrease_stake_for_hotkey_and_coldkey_on_subnet(hotkey, coldkey, netuid, amount);
        ensure!(removed == amount, Error::<T>::NotEnoughStakeToWithdraw);
        Self::increase_free_alpha(coldkey, netuid, removed);

        Self::maybe_remove_staking_hotkey(hotkey, coldkey);
        Self::cleanup_lock_if_zero(coldkey, netuid);

        // A stake below the nominator minimum is moved to free alpha as well.
        Self::clear_small_nomination_if_required(hotkey, coldkey, netuid);

        // Queue the live child relations for the threshold re-check in on_idle.
        Self::queue_childkey_threshold_check(hotkey);

        Self::deposit_event(Event::AlphaUnstaked {
            coldkey: coldkey.clone(),
            hotkey: hotkey.clone(),
            netuid,
            amount: removed,
        });
        Ok(())
    }

    /// Transfer `amount` free alpha on `netuid` from `origin_coldkey` to `destination_coldkey`.
    pub fn do_transfer_alpha(
        origin_coldkey: &T::AccountId,
        destination_coldkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> DispatchResult {
        ensure!(!netuid.is_root(), Error::<T>::SubnetNotExists);
        ensure!(Self::if_subnet_exist(netuid), Error::<T>::SubnetNotExists);
        Self::ensure_subtoken_enabled(netuid)?;
        ensure!(
            TransferToggle::<T>::get(netuid),
            Error::<T>::TransferDisallowed
        );
        ensure!(!amount.is_zero(), Error::<T>::AmountTooLow);
        ensure!(
            origin_coldkey != destination_coldkey,
            Error::<T>::SameNetuid
        );
        // A coldkey reserved as a coldkey-swap destination cannot receive new holdings.
        Self::ensure_account_not_reserved_as_coldkey_swap_destination(destination_coldkey)?;

        Self::decrease_free_alpha(origin_coldkey, netuid, amount)?;
        Self::increase_free_alpha(destination_coldkey, netuid, amount);

        Self::deposit_event(Event::AlphaTransferred {
            from: origin_coldkey.clone(),
            to: destination_coldkey.clone(),
            netuid,
            amount,
        });
        Ok(())
    }

    /// The hotkey that alpha bought by `coldkey` on `netuid` is staked to: `stake_to` when
    /// usable, else the coldkey's [`AutoStakeDestination`] when usable, else `None` (free).
    pub fn bought_alpha_destination(
        coldkey: &T::AccountId,
        stake_to: Option<&T::AccountId>,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> Option<T::AccountId> {
        if let Some(hotkey) = stake_to
            && Self::can_stake_to(coldkey, hotkey, netuid, amount).is_ok()
        {
            return Some(hotkey.clone());
        }
        AutoStakeDestination::<T>::get(coldkey, netuid)
            .filter(|hotkey| Self::can_stake_to(coldkey, hotkey, netuid, amount).is_ok())
    }
}

impl<T: Config> AlphaLedger<T::AccountId> for Pallet<T> {
    fn unstake_walk_bound() -> Weight {
        Self::staking_hotkeys_walk_bound()
    }

    fn unstake_walk_actual(coldkey: &T::AccountId) -> Weight {
        Self::staking_hotkeys_walk_actual(coldkey)
    }

    fn free_alpha(coldkey: &T::AccountId, netuid: NetUid) -> AlphaBalance {
        Self::get_free_alpha(coldkey, netuid)
    }

    fn withdraw_free(
        coldkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> DispatchResult {
        Self::decrease_free_alpha(coldkey, netuid, amount)
    }

    fn deposit_free(
        coldkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> DispatchResult {
        ensure!(Self::if_subnet_exist(netuid), Error::<T>::SubnetNotExists);
        Self::increase_free_alpha(coldkey, netuid, amount);
        Ok(())
    }

    fn unstake_to_free(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> DispatchResult {
        Self::do_unstake_alpha(coldkey, hotkey, netuid, amount)
    }

    fn credit_bought(
        coldkey: &T::AccountId,
        stake_to: Option<&T::AccountId>,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> Result<Option<T::AccountId>, DispatchError> {
        ensure!(Self::if_subnet_exist(netuid), Error::<T>::SubnetNotExists);
        if amount.is_zero() {
            return Ok(None);
        }
        match Self::bought_alpha_destination(coldkey, stake_to, netuid, amount) {
            Some(hotkey) => {
                Self::credit_stake(coldkey, &hotkey, netuid, amount);
                Self::deposit_event(Event::AlphaStaked {
                    coldkey: coldkey.clone(),
                    hotkey: hotkey.clone(),
                    netuid,
                    amount,
                });
                Ok(Some(hotkey))
            }
            None => {
                Self::increase_free_alpha(coldkey, netuid, amount);
                Ok(None)
            }
        }
    }

    fn subnet_tradable(netuid: NetUid) -> bool {
        !netuid.is_root() && Self::if_subnet_exist(netuid) && SubtokenEnabled::<T>::get(netuid)
    }
}
