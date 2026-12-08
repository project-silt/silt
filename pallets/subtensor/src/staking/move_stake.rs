use super::*;
use subtensor_runtime_common::{AlphaBalance, NetUid, TaoBalance, Token};

impl<T: Config> Pallet<T> {
    /// Moves stake from one hotkey to another within one subnet (Silt: `origin_netuid` must
    /// equal `destination_netuid`).
    ///
    /// # Arguments
    /// * `origin`: The origin of the transaction, which must be signed by the `origin_hotkey`.
    /// * `origin_hotkey`: The account ID of the hotkey from which the stake is being moved.
    /// * `destination_hotkey`: The account ID of the hotkey to which the stake is being moved.
    /// * `origin_netuid`: The network ID of the origin subnet.
    /// * `destination_netuid`: The network ID of the destination subnet.
    ///
    /// # Returns
    /// * `DispatchResult`: Indicates the success or failure of the operation.
    ///
    /// # Errors
    /// This function will return an error if:
    /// * The origin is not signed by the `origin_hotkey`.
    /// * Either the origin or destination subnet does not exist.
    /// * The `origin_hotkey` or `destination_hotkey` does not exist.
    /// * There are locked funds that cannot be moved across subnets.
    ///
    /// # Events
    /// Emits a `StakeMoved` event upon successful completion of the stake movement.
    pub fn do_move_stake(
        origin: OriginFor<T>,
        origin_hotkey: T::AccountId,
        destination_hotkey: T::AccountId,
        origin_netuid: NetUid,
        destination_netuid: NetUid,
        alpha_amount: AlphaBalance,
    ) -> dispatch::DispatchResult {
        // Check that the origin is signed by the origin_hotkey.
        let coldkey = ensure_signed(origin)?;
        let alpha_amount = Self::cap_move_all_to_live_origin(
            &origin_hotkey,
            &coldkey,
            origin_netuid,
            alpha_amount,
        );

        // Validate input and move stake
        let tao_moved = Self::transition_stake_internal(
            &coldkey,
            &coldkey,
            &origin_hotkey,
            &destination_hotkey,
            origin_netuid,
            destination_netuid,
            alpha_amount,
            false,
        )?;

        // Log the event.
        log::debug!(
            "StakeMoved( coldkey:{:?}, origin_hotkey:{:?}, origin_netuid:{:?}, destination_hotkey:{:?}, destination_netuid:{:?} )",
            coldkey.clone(),
            origin_hotkey.clone(),
            origin_netuid,
            destination_hotkey.clone(),
            destination_netuid
        );
        Self::deposit_event(Event::StakeMoved(
            coldkey,
            origin_hotkey,
            origin_netuid,
            destination_hotkey,
            destination_netuid,
            tao_moved,
        ));

        // Ok and return.
        Ok(())
    }

    /// `AlphaBalance::MAX` means "the live origin position", on every call that debits a
    /// position: `move_stake` and `transfer_stake*`.
    ///
    /// A position is stored as pool shares, and reading it back
    /// truncates, so the alpha a `StakeAdded` event reports can read one rao above what the
    /// position returns; a client that replays that figure into `transfer_stake` would fail
    /// (spec 469, v468 defect 1). The sentinel resolves the whole position against live
    /// state at execution instead. Other oversize amounts still fail
    /// `NotEnoughStakeToWithdraw`.
    fn cap_move_all_to_live_origin(
        origin_hotkey: &T::AccountId,
        origin_coldkey: &T::AccountId,
        origin_netuid: NetUid,
        alpha_amount: AlphaBalance,
    ) -> AlphaBalance {
        if alpha_amount != AlphaBalance::MAX {
            return alpha_amount;
        }
        Self::get_stake_for_hotkey_and_coldkey_on_subnet(
            origin_hotkey,
            origin_coldkey,
            origin_netuid,
        )
    }

    /// Toggles the atomic alpha transfers for a specific subnet.
    ///
    /// # Arguments
    /// * `netuid`: The network ID (subnet) for which the transfer functionality is being toggled.
    /// * `toggle`: A boolean value indicating whether to enable (true) or disable (false) transfers.
    ///
    /// # Returns
    /// * `DispatchResult`: Indicates success or failure of the operation.
    ///
    /// # Events
    /// Emits a `TransferToggle` event upon successful completion.
    pub fn toggle_transfer(netuid: NetUid, toggle: bool) -> dispatch::DispatchResult {
        TransferToggle::<T>::insert(netuid, toggle);
        log::debug!("TransferToggle( netuid: {netuid:?}, toggle: {toggle:?} ) ");
        Self::deposit_event(Event::TransferToggle(netuid, toggle));
        Ok(())
    }

    /// Transfers stake from one coldkey to another, optionally moving from one subnet to another,
    /// while keeping the same hotkey.
    ///
    /// # Arguments
    /// * `origin`: The origin of the transaction, which must be signed by the `origin_coldkey`.
    /// * `destination_coldkey`: The account ID of the coldkey to which the stake is being transferred.
    /// * `hotkey`: The account ID of the hotkey associated with this stake.
    /// * `origin_netuid`: The network ID (subnet) from which the stake is being transferred.
    /// * `destination_netuid`: The network ID (subnet) to which the stake is being transferred.
    /// * `alpha_amount`: The amount of stake to transfer.
    ///
    /// # Returns
    /// * `DispatchResult`: Indicates success or failure.
    ///
    /// # Errors
    /// This function will return an error if:
    /// * The transaction is not signed by the `origin_coldkey`.
    /// * The subnet (`origin_netuid` or `destination_netuid`) does not exist.
    /// * The `hotkey` does not exist.
    /// * The `(origin_coldkey, hotkey, origin_netuid)` does not have enough stake for `alpha_amount`.
    /// * The amount to be transferred is below the minimum stake requirement.
    /// * There is a failure in staking or unstaking logic.
    ///
    /// # Events
    /// Emits a `StakeTransferred` event upon successful completion of the transfer.
    pub fn do_transfer_stake(
        origin: OriginFor<T>,
        destination_coldkey: T::AccountId,
        hotkey: T::AccountId,
        origin_netuid: NetUid,
        destination_netuid: NetUid,
        alpha_amount: AlphaBalance,
    ) -> dispatch::DispatchResult {
        // Ensure the extrinsic is signed by the origin_coldkey.
        let coldkey = ensure_signed(origin)?;
        let alpha_amount =
            Self::cap_move_all_to_live_origin(&hotkey, &coldkey, origin_netuid, alpha_amount);

        // Validate input and move stake
        let tao_moved = Self::transition_stake_internal(
            &coldkey,
            &destination_coldkey,
            &hotkey,
            &hotkey,
            origin_netuid,
            destination_netuid,
            alpha_amount,
            true,
        )?;

        // 9. Emit an event for logging/monitoring.
        log::debug!(
            "StakeTransferred(origin_coldkey: {coldkey:?}, destination_coldkey: {destination_coldkey:?}, hotkey: {hotkey:?}, origin_netuid: {origin_netuid:?}, destination_netuid: {destination_netuid:?}, amount: {tao_moved:?})"
        );
        Self::deposit_event(Event::StakeTransferred(
            coldkey,
            destination_coldkey,
            hotkey,
            origin_netuid,
            destination_netuid,
            tao_moved,
        ));

        // 10. Return success.
        Ok(())
    }

    /// Transfers stake from one coldkey to another, landing it on a different hotkey,
    /// optionally moving from one subnet to another.
    ///
    /// This is `do_transfer_stake` generalized to a destination hotkey: it transfers
    /// ownership of the position (like `transfer_stake`) and re-delegates it (like
    /// `move_stake`) in one atomic operation.
    ///
    /// # Arguments
    /// * `origin`: The origin of the transaction, which must be signed by the `origin_coldkey`.
    /// * `destination_coldkey`: The account ID of the coldkey to which the stake is being transferred.
    /// * `origin_hotkey`: The account ID of the hotkey the stake currently sits on.
    /// * `destination_hotkey`: The account ID of the hotkey the stake lands on.
    /// * `origin_netuid`: The network ID (subnet) from which the stake is being transferred.
    /// * `destination_netuid`: The network ID (subnet) to which the stake is being transferred.
    /// * `alpha_amount`: The amount of stake to transfer.
    ///
    /// # Returns
    /// * `DispatchResult`: Indicates success or failure.
    ///
    /// # Errors
    /// This function will return an error if:
    /// * The transaction is not signed by the `origin_coldkey`.
    /// * The subnet (`origin_netuid` or `destination_netuid`) does not exist.
    /// * The `origin_hotkey` or `destination_hotkey` does not exist.
    /// * The `(origin_coldkey, origin_hotkey, origin_netuid)` does not have enough stake for `alpha_amount`.
    /// * The amount to be transferred is below the minimum stake requirement.
    /// * Transfers are disabled on the origin or destination subnet.
    /// * There is a failure in staking or unstaking logic.
    ///
    /// # Events
    /// Emits a `StakeAndHotkeyTransferred` event upon successful completion of the transfer.
    pub fn do_transfer_stake_and_hotkey(
        origin: OriginFor<T>,
        destination_coldkey: T::AccountId,
        origin_hotkey: T::AccountId,
        destination_hotkey: T::AccountId,
        origin_netuid: NetUid,
        destination_netuid: NetUid,
        alpha_amount: AlphaBalance,
    ) -> dispatch::DispatchResult {
        // Ensure the extrinsic is signed by the origin_coldkey.
        let coldkey = ensure_signed(origin)?;
        let alpha_amount = Self::cap_move_all_to_live_origin(
            &origin_hotkey,
            &coldkey,
            origin_netuid,
            alpha_amount,
        );

        // Validate input and move stake
        let tao_moved = Self::transition_stake_internal(
            &coldkey,
            &destination_coldkey,
            &origin_hotkey,
            &destination_hotkey,
            origin_netuid,
            destination_netuid,
            alpha_amount,
            true,
        )?;

        // Emit an event for logging/monitoring.
        log::debug!(
            "StakeAndHotkeyTransferred(origin_coldkey: {coldkey:?}, destination_coldkey: {destination_coldkey:?}, origin_hotkey: {origin_hotkey:?}, destination_hotkey: {destination_hotkey:?}, origin_netuid: {origin_netuid:?}, destination_netuid: {destination_netuid:?}, amount: {tao_moved:?})"
        );
        Self::deposit_event(Event::StakeAndHotkeyTransferred {
            origin_coldkey: coldkey,
            destination_coldkey,
            origin_hotkey,
            destination_hotkey,
            origin_netuid,
            destination_netuid,
            amount: tao_moved,
        });

        // Return success.
        Ok(())
    }

    /// Silt: validate and execute a stake transition inside one subnet. Moving alpha to
    /// another subnet is a trade and goes through the order book, so `origin_netuid` must
    /// equal `destination_netuid` (the calls keep both arguments for wire compatibility).
    fn transition_stake_internal(
        origin_coldkey: &T::AccountId,
        destination_coldkey: &T::AccountId,
        origin_hotkey: &T::AccountId,
        destination_hotkey: &T::AccountId,
        origin_netuid: NetUid,
        destination_netuid: NetUid,
        alpha_amount: AlphaBalance,
        check_transfer_toggle: bool,
    ) -> Result<TaoBalance, DispatchError> {
        ensure!(
            origin_netuid == destination_netuid,
            Error::<T>::CrossSubnetStakeMoveDisabled
        );

        // Validate user input
        Self::validate_stake_transition(
            origin_coldkey,
            destination_coldkey,
            origin_hotkey,
            destination_hotkey,
            origin_netuid,
            alpha_amount,
            check_transfer_toggle,
        )?;

        let moved = Self::transfer_stake_within_subnet(
            origin_coldkey,
            origin_hotkey,
            destination_coldkey,
            destination_hotkey,
            origin_netuid,
            alpha_amount,
        )?;

        // Stake left the origin hotkey: queue its child relations for the threshold re-check.
        if origin_hotkey != destination_hotkey {
            Self::queue_childkey_threshold_check(origin_hotkey);
        }

        Ok(moved)
    }
}
