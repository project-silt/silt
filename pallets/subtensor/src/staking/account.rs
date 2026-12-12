use super::*;
use crate::migrations::migrate_alpha_v2::retired::{Alpha, TotalHotkeyShares};
use crate::weights::WeightInfo;
use frame_support::storage::{StorageDoubleMap as _, StorageNMap as _};

impl<T: Config> Pallet<T> {
    pub fn do_try_associate_hotkey(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
    ) -> DispatchResult {
        // Ensure the hotkey is not already associated with a coldkey
        Self::create_account_if_non_existent(coldkey, hotkey)?;

        Ok(())
    }

    pub fn do_disassociate_hotkey(coldkey: &T::AccountId, hotkey: &T::AccountId) -> DispatchResult {
        ensure!(
            Self::hotkey_account_exists(hotkey),
            Error::<T>::HotKeyAccountNotExists
        );
        ensure!(
            Self::coldkey_owns_hotkey(coldkey, hotkey),
            Error::<T>::NonAssociatedColdKey
        );
        // Prefix probes stop at the first key. A share can outlive its last whole rao.
        ensure!(
            !(T::LegacyAlphaCompatibility::get()
                && (Alpha::<T>::contains_prefix((hotkey,))
                    || TotalHotkeyShares::<T>::contains_prefix(hotkey)))
                && !AlphaV2::<T>::contains_prefix((hotkey,))
                && !TotalHotkeyAlpha::<T>::contains_prefix(hotkey)
                && !TotalHotkeySharesV2::<T>::contains_prefix(hotkey)
                && !Self::is_hotkey_registered_on_any_network(hotkey)
                && !Delegates::<T>::contains_key(hotkey)
                && !ChildkeyTake::<T>::contains_prefix(hotkey)
                && !ChildKeys::<T>::iter_prefix_values(hotkey).any(|c| !c.is_empty())
                && !ParentKeys::<T>::iter_prefix_values(hotkey).any(|p| !p.is_empty())
                && !AutoStakeDestinationColdkeys::<T>::iter_prefix_values(hotkey)
                    .any(|c| !c.is_empty()),
            Error::<T>::HotkeyStillInUse
        );
        ensure!(
            !NetworksAdded::<T>::iter_keys().any(|netuid| {
                SubnetOwnerHotkey::<T>::get(netuid) == *hotkey
                    || PendingChildKeys::<T>::contains_key(netuid, hotkey)
                    || Services::<T>::contains_key(netuid, hotkey)
                    || HotkeyLock::<T>::contains_key(netuid, hotkey)
                    || DecayingHotkeyLock::<T>::contains_key(netuid, hotkey)
                    || HotkeyRoot::<T>::contains_key(netuid, hotkey)
                    || HotkeySuccessor::<T>::contains_key(netuid, hotkey)
                    || VotingPower::<T>::contains_key(netuid, hotkey)
            }),
            Error::<T>::HotkeyStillInUse
        );

        Owner::<T>::remove(hotkey);
        HotkeyDisassociatedAt::<T>::insert(hotkey, Self::get_current_block_as_u64());
        OwnedHotkeys::<T>::mutate_exists(coldkey, |maybe_hotkeys| {
            if let Some(hotkeys) = maybe_hotkeys {
                hotkeys.retain(|owned_hotkey| owned_hotkey != hotkey);
                if hotkeys.is_empty() {
                    *maybe_hotkeys = None;
                }
            }
        });
        Self::maybe_remove_staking_hotkey(hotkey, coldkey);

        Self::deposit_event(Event::HotkeyDisassociated {
            coldkey: coldkey.clone(),
            hotkey: hotkey.clone(),
        });
        Ok(())
    }

    /// Hotkey-authorized release (R10-L1): `hotkey` itself drops `Owner[hotkey]`, with every
    /// check of [`Self::do_disassociate_hotkey`] applied for the current owner.
    pub fn do_release_hotkey_ownership(hotkey: &T::AccountId) -> DispatchResult {
        let owner = Owner::<T>::try_get(hotkey).map_err(|_| Error::<T>::HotKeyAccountNotExists)?;
        Self::do_disassociate_hotkey(&owner, hotkey)
    }

    /// Charges a read for each per-subnet check, hotkey row, signer auto-stake destination and
    /// lease that can exist on every subnet.
    pub fn disassociate_hotkey_weight() -> Weight {
        let subnets = u64::from(TotalNetworks::<T>::get());
        <T as Config>::WeightInfo::disassociate_hotkey()
            .saturating_add(T::DbWeight::get().reads(17).saturating_mul(subnets))
    }
}
