use super::*;
use frame_support::PalletId;
use pallet_alpha_assets::AlphaAssetsInterface;
use sp_core::Get;
use sp_runtime::traits::AccountIdConversion;
use subtensor_runtime_common::{NetUid, TaoBalance};

impl<T: Config> Pallet<T> {
    /// Returns true if the subnetwork exists.
    ///
    /// This function checks if a subnetwork with the given UID exists.
    ///
    /// # Returns
    /// * `bool`: Whether the subnet exists.
    ///
    pub fn if_subnet_exist(netuid: NetUid) -> bool {
        NetworksAdded::<T>::get(netuid)
    }

    /// Returns a list of subnet netuid equal to total networks.
    ///
    ///
    /// This iterates through all the networks and returns a list of netuids.
    /// Only keys with `added == true` are returned. Leftover `false` entries from upstream
    /// history must not inflate subnet counts or claim-fee quotes.
    ///
    /// # Returns
    /// * `Vec<NetUid>`: Netuids of all existing subnets.
    ///
    pub fn get_all_subnet_netuids() -> Vec<NetUid> {
        NetworksAdded::<T>::iter()
            .filter(|(_, added)| *added)
            .map(|(netuid, _)| netuid)
            .collect()
    }

    /// Returns every subnet that should remain visible to reporting APIs.
    ///
    /// Operational code must continue to use [`Self::get_all_subnet_netuids`].
    pub fn get_all_reportable_subnet_netuids() -> Vec<NetUid> {
        SubnetState::<T>::iter_keys().collect()
    }

    /// Returns whether reporting APIs should expose data for `netuid`.
    pub fn is_subnet_reportable(netuid: NetUid) -> bool {
        SubnetState::<T>::contains_key(netuid)
    }

    /// Returns whether a hotkey's stake should still be reported on a subnet.
    ///
    /// Silt: subnets are permanent, so stake is reported for every existing subnet.
    pub fn is_hotkey_stake_reportable(netuid: NetUid, _hotkey: &T::AccountId) -> bool {
        SubnetState::<T>::contains_key(netuid)
    }

    /// Returns the mechanism id for a subnet.
    ///
    ///
    /// This checks the Mechanism map for the value, defaults to 0.
    ///
    /// # Arguments
    /// * `NetUid`: The subnet netuid.
    ///
    /// # Returns
    /// * `u16`: The subnet mechanism
    ///
    pub fn get_subnet_mechanism(netuid: NetUid) -> u16 {
        SubnetMechanism::<T>::get(netuid)
    }

    /// Finds the next available subnet netuid.
    ///
    /// This function iterates through possible subnet netuids starting from 1
    /// until it finds an ID that is not currently in use.
    ///
    /// # Returns
    /// * `NetUid`: The next available subnet netuid.
    pub fn get_next_netuid() -> NetUid {
        let mut next_netuid = NetUid::from(1); // do not allow creation of root
        let netuids = Self::get_all_subnet_netuids();
        loop {
            if !netuids.contains(&next_netuid) {
                break next_netuid;
            }
            next_netuid = next_netuid.next();
        }
    }

    /// Checks if registrations are allowed for a given subnet.
    ///
    /// This function retrieves the subnet hyperparameters for the specified subnet and checks the
    /// `registration_allowed` flag. If the subnet doesn't exist or doesn't have hyperparameters
    /// defined, it returns `false`.
    ///
    /// # Arguments
    ///
    /// * `netuid`: The unique identifier of the subnet.
    ///
    /// # Returns
    ///
    /// * `bool`: `true` if registrations are allowed for the subnet, `false` otherwise.
    pub fn is_registration_allowed(netuid: NetUid) -> bool {
        Self::get_subnet_hyperparams(netuid)
            .map(|params| params.registration_allowed)
            .unwrap_or(false)
    }

    /// Facilitates user registration of a new subnetwork.
    ///
    /// Silt: subnets are permanent and unlimited. Registration burns SILT (see
    /// [`Self::get_network_burn_cost`]); nothing is locked and nothing is ever refunded. It
    /// opens at `SubnetRegistrationStartBlock`, and at most one subnet is registered per
    /// `NetworkRegistrationCooldown` blocks (28,800), network-wide.
    ///
    /// # Arguments
    /// * **`origin`** – `T::RuntimeOrigin` &nbsp;Must be **signed** by the coldkey.
    /// * **`hotkey`** – `&T::AccountId` &nbsp;First neuron of the new subnet.
    /// * **`mechid`** – `u16` &nbsp;Only the dynamic mechanism (`1`) is currently supported.
    /// * **`identity`** – `Option<SubnetIdentityOfV3>` &nbsp;Optional metadata for the subnet.
    ///
    /// # Events
    /// * `NetworkAdded(netuid, mechid)` – always.
    /// * `SubnetIdentitySet(netuid)`   – when a custom identity is supplied.
    ///
    /// # Errors
    /// * `NonAssociatedColdKey`            – `hotkey` already belongs to another coldkey.
    /// * `MechanismDoesNotExist`           – unsupported `mechid`.
    /// * `SubnetRegistrationNotOpen`       – before `SubnetRegistrationStartBlock`.
    /// * `SubnetRegistrationCooldown`      – a subnet was registered under 28,800 blocks ago.
    /// * `CannotAffordLockCost`            – caller cannot pay the burn.
    /// * `InvalidIdentity`                 – supplied `identity` failed validation.
    ///
    #[frame_support::transactional]
    pub fn do_register_network(
        origin: OriginFor<T>,
        hotkey: &T::AccountId,
        mechid: u16,
        identity: Option<SubnetIdentityOfV3>,
    ) -> DispatchResult {
        // --- 1. Ensure the caller is a signed user.
        let coldkey = ensure_signed(origin)?;

        // --- 2. Ensure the hotkey does not exist or is owned by the coldkey.
        ensure!(
            !Self::hotkey_account_exists(hotkey) || Self::coldkey_owns_hotkey(&coldkey, hotkey),
            Error::<T>::NonAssociatedColdKey
        );

        // Ensure that hotkey is not a special account
        ensure!(
            Self::is_subnet_account_id(hotkey).is_none(),
            Error::<T>::CannotUseSystemAccount
        );

        // --- 3. Ensure the mechanism is Dynamic.
        ensure!(mechid == 1, Error::<T>::MechanismDoesNotExist);

        // --- 4. Registration opens at the consensus-switch height.
        ensure!(
            Self::get_current_block_as_u64() >= SubnetRegistrationStartBlock::<T>::get(),
            Error::<T>::SubnetRegistrationNotOpen
        );

        // --- 4b. One subnet registration per `NetworkRegistrationCooldown` blocks, network-wide.
        ensure!(
            TransactionType::RegisterNetwork.passes_rate_limit::<T>(&coldkey),
            Error::<T>::SubnetRegistrationCooldown
        );

        if let Some(identity_value) = identity.clone() {
            ensure!(
                Self::is_valid_subnet_identity(&identity_value),
                Error::<T>::InvalidIdentity
            );
        }

        // --- 5. Price the burn and check the caller can pay it.
        let burn_amount = Self::get_network_burn_cost();
        log::debug!("network burn_amount: {burn_amount:?}");
        ensure!(
            burn_amount <= Self::get_keep_alive_balance(&coldkey),
            Error::<T>::CannotAffordLockCost
        );

        // --- 6. Set the new network state.
        Self::set_new_network_state(
            &coldkey,
            hotkey,
            mechid,
            identity,
            burn_amount,
        )
        .map(|_| ())
        .map_err(|e| e.error)
    }

    #[frame_support::transactional]
    pub fn set_new_network_state(
        coldkey: &T::AccountId,
        hotkey: &T::AccountId,
        mechid: u16,
        identity: Option<SubnetIdentityOfV3>,
        burn_amount: TaoBalance,
    ) -> DispatchResultWithPostInfo {
        let db_weight = T::DbWeight::get();
        let mut weight = Weight::from_parts(0, 0);

        // --- 1. Burn the registration cost first, so a failed burn writes nothing. It
        // leaves issuance; nobody receives it.
        Self::recycle_tao(coldkey, burn_amount)?;
        weight.saturating_accrue(db_weight.reads(2));
        weight.saturating_accrue(db_weight.writes(3));
        log::debug!("burned for subnet registration: {burn_amount:?}");

        // --- 2. Determine netuid to register. Subnets are unlimited.
        let current_block = Self::get_current_block_as_u64();
        weight.saturating_accrue(db_weight.reads(1));

        let networks_added_reads: u64 = NetworksAdded::<T>::iter().count() as u64;
        // `get_next_netuid` scans `NetworksAdded`.
        weight.saturating_accrue(db_weight.reads(networks_added_reads.saturating_add(1)));
        let netuid_to_register = Self::get_next_netuid();

        // Clear any legacy counters defensively before creating the alpha asset.
        T::AlphaAssets::clear_alpha_counters(netuid_to_register);
        weight.saturating_accrue(db_weight.writes(3));

        let default_tempo = DefaultTempo::<T>::get();
        weight.saturating_accrue(db_weight.reads(1));

        Self::init_new_network(netuid_to_register, default_tempo);
        // SubnetworkN, NetworksAdded, Tempo, TotalNetworks, default hyperparams, and
        // explicit default-value inserts in `init_new_network`.
        weight.saturating_accrue(db_weight.reads(5));
        weight.saturating_accrue(db_weight.writes(15));
        log::debug!("init_new_network: {netuid_to_register:?}");

        // --- 3. Record the burn and block for pricing the next registration.
        Self::set_network_last_burn(burn_amount);
        Self::set_network_last_registered_block(current_block);
        weight.saturating_accrue(db_weight.writes(2));

        // --- 4. Add the caller to the neuron set.
        let hotkey_is_new = !Self::hotkey_account_exists(hotkey);
        Self::create_account_if_non_existent(coldkey, hotkey)?;
        if hotkey_is_new {
            weight.saturating_accrue(db_weight.reads(4));
            weight.saturating_accrue(db_weight.writes(3));
        } else {
            weight.saturating_accrue(db_weight.reads(2));
        }

        Self::append_neuron(netuid_to_register, hotkey, current_block);
        weight.saturating_accrue(db_weight.reads(10));
        weight.saturating_accrue(db_weight.writes(13));
        log::debug!("Appended neuron for netuid {netuid_to_register:?}, hotkey: {hotkey:?}");

        // --- 5. Set the mechanism.
        SubnetMechanism::<T>::insert(netuid_to_register, mechid);
        weight.saturating_accrue(db_weight.writes(1));
        log::debug!("SubnetMechanism for netuid {netuid_to_register:?} set to: {mechid:?}");

        // --- 6. Set the creation terms.
        NetworkRegisteredAt::<T>::insert(netuid_to_register, current_block);
        RegisteredSubnetCounter::<T>::mutate(netuid_to_register, |c| *c = c.saturating_add(1));
        weight.saturating_accrue(db_weight.reads(1));
        weight.saturating_accrue(db_weight.writes(2));

        // --- 7. Set the symbol.
        let symbol = Self::get_next_available_symbol(netuid_to_register);
        TokenSymbol::<T>::insert(netuid_to_register, symbol);
        // `get_next_available_symbol` scans all assigned symbols once.
        weight.saturating_accrue(db_weight.reads(networks_added_reads.max(1)));
        weight.saturating_accrue(db_weight.writes(1));

        // Silt: no pool and no lock. Subnet alpha starts at zero.
        // Silt (Dec 10): no gamma price is seeded; registration reads no alpha price.
        SubnetOwner::<T>::insert(netuid_to_register, coldkey.clone());
        Self::set_subnet_owner_hotkey(netuid_to_register, hotkey)?;
        SubnetAlphaOut::<T>::insert(netuid_to_register, AlphaBalance::ZERO);
        SubnetVolume::<T>::insert(netuid_to_register, 0u128);
        RAORecycledForRegistration::<T>::insert(netuid_to_register, TaoBalance::ZERO);
        weight.saturating_accrue(db_weight.reads(2));
        weight.saturating_accrue(db_weight.writes(6));

        // --- 8. Add the identity if it exists
        if let Some(identity_value) = identity {
            SubnetIdentitiesV3::<T>::insert(netuid_to_register, identity_value);
            Self::deposit_event(Event::SubnetIdentitySet(netuid_to_register));
            weight.saturating_accrue(db_weight.writes(1));
        }

        // Silt: root validators are no longer auto-parented to new subnet owners.

        // --- 9. Subnet emission starts enabled. `init_new_network` already writes `true`;
        // re-assert here so registration does not depend on that call remaining the last
        // writer. Owner `start_call` / `StartCallDelay` still gate epoch activation and
        // subtoken trading; root can still flip this flag off.
        SubnetEmissionEnabled::<T>::insert(netuid_to_register, true);
        weight.saturating_accrue(db_weight.writes(1));

        // --- 10. Emit the NetworkAdded event.
        log::info!("NetworkAdded( netuid:{netuid_to_register:?}, mechanism:{mechid:?} )");
        Self::deposit_event(Event::NetworkAdded(netuid_to_register, mechid));

        // --- 11. Return success.
        Ok(Some(weight).into())
    }

    /// Sets initial and custom parameters for a new network.
    pub fn init_new_network(netuid: NetUid, tempo: u16) {
        // --- 1. Set network to 0 size.
        SubnetworkN::<T>::insert(netuid, 0);

        // --- 2. Set this network uid to alive.
        NetworksAdded::<T>::insert(netuid, true);
        SubnetState::<T>::insert(netuid, SubnetLifecycleState::Registered);

        // --- 3. Fill tempo memory item.
        Tempo::<T>::insert(netuid, tempo);

        // --- 3.0. Seed the canonical emission weight vector. Owners may change the vector
        // once registration is done.
        Self::seed_subnet_emission_weights(netuid);

        // --- 3.1. Initialise `LastEpochBlock` with a per-netuid stagger
        let now = Self::get_current_block_as_u64();
        let period = (tempo as u64).max(1);
        let stagger = (u16::from(netuid) as u64).checked_rem(period).unwrap_or(0);
        LastEpochBlock::<T>::insert(netuid, now.saturating_sub(stagger));

        // --- 4. Increase total network count.
        TotalNetworks::<T>::mutate(|n| *n = n.saturating_add(1));

        // --- 5. Set all default values **explicitly**.
        Self::set_network_registration_allowed(netuid, true);
        Self::set_max_allowed_uids(netuid, 256);
        Self::set_max_allowed_validators(netuid, 64);
        Self::set_min_allowed_weights(netuid, 1);
        // rc13 (Lee, Dec 14): 20,000 blocks (16.7 h at 3 s); was 5,000 (4.2 h).
        Self::set_immunity_period(netuid, 20_000);
        Self::set_yuma3_enabled(netuid, true);
        Self::set_burn(netuid, DefaultNeuronBurnCost::<T>::get());

        // New subnets start with emission enabled. `set_new_network_state` re-asserts
        // `true` after this; root may still disable via `sudo_set_subnet_emission_enabled`.
        SubnetEmissionEnabled::<T>::insert(netuid, true);

        // Make network parameters explicit.
        if !Tempo::<T>::contains_key(netuid) {
            Tempo::<T>::insert(netuid, Tempo::<T>::get(netuid));
        }
        if !Kappa::<T>::contains_key(netuid) {
            Kappa::<T>::insert(netuid, Kappa::<T>::get(netuid));
        }
        if !MaxAllowedUids::<T>::contains_key(netuid) {
            MaxAllowedUids::<T>::insert(netuid, MaxAllowedUids::<T>::get(netuid));
        }
        if !ImmunityPeriod::<T>::contains_key(netuid) {
            ImmunityPeriod::<T>::insert(netuid, ImmunityPeriod::<T>::get(netuid));
        }
        if !ActivityCutoff::<T>::contains_key(netuid) {
            ActivityCutoff::<T>::insert(netuid, ActivityCutoff::<T>::get(netuid));
        }
        if !MinAllowedWeights::<T>::contains_key(netuid) {
            MinAllowedWeights::<T>::insert(netuid, MinAllowedWeights::<T>::get(netuid));
        }
        if !RegistrationsThisInterval::<T>::contains_key(netuid) {
            RegistrationsThisInterval::<T>::insert(
                netuid,
                RegistrationsThisInterval::<T>::get(netuid),
            );
        }
    }

    /// Execute the start call for a subnet.
    ///
    /// This function is used to trigger the start call process for a subnet identified by `netuid`.
    /// It ensures that the subnet exists, the caller is the subnet owner,
    /// and the last emission block number has not been set yet.
    /// It then sets the last emission block number to the current block number.
    ///
    /// # Arguments
    ///
    /// * `origin`: The origin of the call, which is used to ensure the caller is the subnet owner.
    /// * `netuid`: The unique identifier of the subnet for which the start call process is being initiated.
    ///
    /// # Errors
    ///
    /// * `Error::<T>::SubnetNotExists`: If the subnet does not exist.
    /// * `DispatchError::BadOrigin`: If the caller is not the subnet owner.
    /// * `Error::<T>::FirstEmissionBlockNumberAlreadySet`: If the last emission block number has already been set.
    ///
    /// # Returns
    ///
    /// * `DispatchResult`: A result indicating the success or failure of the operation.
    pub fn do_start_call(origin: OriginFor<T>, netuid: NetUid) -> DispatchResult {
        ensure!(Self::if_subnet_exist(netuid), Error::<T>::SubnetNotExists);
        Self::ensure_subnet_owner(origin, netuid)?;
        ensure!(
            FirstEmissionBlockNumber::<T>::get(netuid).is_none(),
            Error::<T>::FirstEmissionBlockNumberAlreadySet
        );

        let registration_block_number = NetworkRegisteredAt::<T>::get(netuid);
        let current_block_number = Self::get_current_block_as_u64();

        ensure!(
            current_block_number
                >= registration_block_number.saturating_add(StartCallDelay::<T>::get()),
            Error::<T>::StartCallNotReady
        );
        let next_block_number = current_block_number.saturating_add(1);

        FirstEmissionBlockNumber::<T>::insert(netuid, next_block_number);
        SubtokenEnabled::<T>::insert(netuid, true);
        SubnetState::<T>::insert(netuid, SubnetLifecycleState::Started);
        Self::deposit_event(Event::FirstEmissionBlockNumberSet(
            netuid,
            next_block_number,
        ));
        Ok(())
    }

    /// Sets or updates the hotkey account associated with the owner of a specific subnet.
    ///
    /// This function allows either the root origin or the current subnet owner to set or update
    /// the hotkey for a given subnet. The subnet must already exist. To prevent abuse, the call is
    /// rate-limited to once per configured interval (default: one week) per subnet.
    ///
    /// # Arguments
    /// * `origin`: The dispatch origin of the call. Must be either root or the current owner of the subnet.
    /// * `netuid`: The unique identifier of the subnet whose owner hotkey is being set.
    /// * `hotkey`: The new hotkey account to associate with the subnet owner.
    ///
    /// # Returns
    /// * `DispatchResult`: Returns `Ok(())` if the hotkey was successfully set, or an appropriate error otherwise.
    ///
    /// # Errors
    /// * `Error::SubnetNotExists`: If the specified subnet does not exist.
    /// * `Error::TxRateLimitExceeded`: If the function is called more frequently than the allowed rate limit.
    ///
    /// # Access Control
    /// Only callable by:
    /// * Root origin, or
    /// * The coldkey account that owns the subnet.
    ///
    /// # Storage
    /// * Updates [`SubnetOwnerHotkey`] for the given `netuid`.
    /// * Reads and updates [`LastRateLimitedBlock`] for rate-limiting.
    /// * Reads [`DefaultSetSNOwnerHotkeyRateLimit`] to determine the interval between allowed updates.
    ///
    /// # Rate Limiting
    /// This function is rate-limited to one call per subnet per interval (e.g., one week).
    pub fn do_set_sn_owner_hotkey(
        origin: OriginFor<T>,
        netuid: NetUid,
        hotkey: &T::AccountId,
    ) -> DispatchResult {
        // Ensure the caller is either root or subnet owner.
        let maybe_owner = Self::ensure_subnet_owner_or_root(origin, netuid)?;

        // Ensure that the subnet exists.
        ensure!(Self::if_subnet_exist(netuid), Error::<T>::SubnetNotExists);

        // Silt C2-8: the owner may only name a hotkey its own coldkey owns. Coinbase burns
        // the owner hotkey's miner reward, so naming someone else's hotkey would burn theirs.
        if let Some(owner) = maybe_owner.as_ref() {
            ensure!(
                Self::coldkey_owns_hotkey(owner, hotkey),
                Error::<T>::NonAssociatedColdKey
            );
        }

        // Rate limit: 1 call per week
        ensure!(
            TransactionType::SetSNOwnerHotkey.passes_rate_limit_on_subnet::<T>(
                hotkey, // ignored
                netuid, // Specific to a subnet.
            ),
            Error::<T>::TxRateLimitExceeded
        );

        // Set last transaction block
        let current_block = Self::get_current_block_as_u64();
        TransactionType::SetSNOwnerHotkey.set_last_block_on_subnet::<T>(
            hotkey,
            netuid,
            current_block,
        );

        // Insert/update the hotkey
        Self::set_subnet_owner_hotkey(netuid, hotkey)?;

        // Return success.
        Ok(())
    }

    pub fn is_valid_subnet_for_emission(netuid: NetUid) -> bool {
        FirstEmissionBlockNumber::<T>::get(netuid).is_some()
    }

    pub fn get_subnet_account_id(netuid: NetUid) -> Option<T::AccountId> {
        if NetworksAdded::<T>::contains_key(netuid) || netuid == NetUid::ROOT {
            Some(T::SubtensorPalletId::get().into_sub_account_truncating(u16::from(netuid)))
        } else {
            None
        }
    }

    pub fn is_subnet_account_id(account: &T::AccountId) -> Option<NetUid> {
        let pallet_id = T::SubtensorPalletId::get();

        match PalletId::try_from_sub_account::<NetUid>(account) {
            Some((decoded_pallet_id, netuid)) if decoded_pallet_id == pallet_id => Some(netuid),
            _ => None,
        }
    }

    /// Returns whether owner cut auto-locking is enabled for the given subnet.
    pub fn get_owner_cut_auto_lock_enabled(netuid: NetUid) -> bool {
        OwnerCutAutoLockEnabled::<T>::get(netuid)
    }

    /// Sets whether owner cut should be auto-locked for the given subnet.
    pub fn set_owner_cut_auto_lock_enabled(netuid: NetUid, value: bool) {
        OwnerCutAutoLockEnabled::<T>::insert(netuid, value);
    }
}
