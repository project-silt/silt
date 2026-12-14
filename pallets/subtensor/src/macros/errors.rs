use frame_support::pallet_macros::pallet_section;

/// A [`pallet_section`] that defines the errors for a pallet.
/// This can later be imported into the pallet using [`import_section`].
#[pallet_section]
mod errors {
    #[derive(PartialEq)]
    #[pallet::error]
    pub enum Error<T> {
        /// The root network does not exist.
        RootNetworkDoesNotExist,
        /// The user is trying to serve an axon which is not of type 4 (IPv4) or 6 (IPv6).
        InvalidIpType,
        /// An invalid IP address is passed to the serve function.
        InvalidIpAddress,
        /// An invalid port is passed to the serve function.
        InvalidPort,
        /// The hotkey is not registered in subnet
        HotKeyNotRegisteredInSubNet,
        /// The hotkey does not exists
        HotKeyAccountNotExists,
        /// The hotkey is not registered in any subnet.
        HotKeyNotRegisteredInNetwork,
        /// Request to stake, unstake or subscribe is made by a coldkey that is not associated with
        /// the hotkey account.
        NonAssociatedColdKey,
        // StakeToWithdrawIsZero (deprecated, kept commented out for historical reference).
        /// The caller does not have enought stake to perform this action.
        NotEnoughStake,
        /// The caller is requesting removing more stake than there exists in the staking account.
        /// See: "[remove_stake()]".
        NotEnoughStakeToWithdraw,
        /// The caller is requesting to set weights but the caller has less than minimum stake
        /// required to set weights (less than WeightsMinStake).
        NotEnoughStakeToSetWeights,
        /// The parent hotkey doesn't have enough own stake to set childkeys.
        NotEnoughStakeToSetChildkeys,
        /// The caller is requesting adding more stake than there exists in the coldkey account.
        /// See: "[add_stake()]"
        NotEnoughBalanceToStake,
        /// The caller is trying to add stake, but for some reason the requested amount could not be
        /// withdrawn from the coldkey account.
        BalanceWithdrawalError,
        /// Unsuccessfully withdraw, balance could be zero (can not make account exist) after
        /// withdrawal.
        ZeroBalanceAfterWithdrawn,
        /// The caller is setting non-self weights or a service without being a permitted validator.
        NeuronNoValidatorPermit,
        /// The caller is attempting to set the weight keys and values but these vectors have
        /// different size.
        WeightVecNotEqualSize,
        /// The caller is attempting to set weights with duplicate UIDs in the weight matrix.
        DuplicateUids,
        /// The caller is attempting to set weight to at least one UID that does not exist in the
        /// metagraph.
        UidVecContainInvalidOne,
        /// The dispatch is attempting to set weights on chain with fewer elements than are allowed.
        WeightVecLengthIsLow,
        /// Number of registrations in this block exceeds the allowed number (i.e., exceeds the
        /// subnet hyperparameter "max_regs_per_block").
        TooManyRegistrationsThisBlock,
        /// The caller is requesting registering a neuron which already exists in the active set.
        HotKeyAlreadyRegisteredInSubNet,
        /// The new hotkey is the same as old one
        NewHotKeyIsSameWithOld,
        /// The supplied PoW hash block is in the future or negative.
        InvalidWorkBlock,
        /// The supplied PoW hash block does not meet the network difficulty.
        InvalidDifficulty,
        /// The supplied PoW hash seal does not match the supplied work.
        InvalidSeal,
        /// The dispatch is attempting to set weights on chain with weight value exceeding the
        /// configured max weight limit (currently `u16::MAX`).
        MaxWeightExceeded,
        /// The hotkey is attempting to become a delegate when the hotkey is already a delegate.
        HotKeyAlreadyDelegate,
        /// A transactor exceeded the rate limit for setting weights.
        SettingWeightsTooFast,
        /// A validator is attempting to set weights from a validator with incorrect weight version.
        IncorrectWeightVersionKey,
        /// An axon or prometheus serving exceeded the rate limit for a registered neuron.
        ServingRateLimitExceeded,
        /// The caller is attempting to set weights with more UIDs than allowed.
        UidsLengthExceedUidsInSubNet, // 32
        /// A transactor exceeded the rate limit for add network transaction.
        NetworkTxRateLimitExceeded,
        /// A transactor exceeded the rate limit for delegate transaction.
        DelegateTxRateLimitExceeded,
        /// A transactor exceeded the rate limit for setting or swapping hotkey.
        HotKeySetTxRateLimitExceeded,
        /// A transactor exceeded the rate limit for staking.
        StakingRateLimitExceeded,
        /// Registration is disabled.
        SubNetRegistrationDisabled,
        /// The number of registration attempts exceeded the allowed number in the interval.
        TooManyRegistrationsThisInterval,
        /// The hotkey is required to be the origin.
        TransactorAccountShouldBeHotKey,
        /// Faucet is disabled.
        FaucetDisabled,
        /// Not a subnet owner.
        NotSubnetOwner,
        /// Operation is not permitted on the root subnet.
        RegistrationNotPermittedOnRootSubnet,
        /// A root registrant must hold at least as much root stake as the seat it
        /// would evict.
        StakeTooLowForRoot,
        /// All subnets are in the immunity period.
        AllNetworksInImmunity,
        /// Not enough balance to pay swapping hotkey.
        NotEnoughBalanceToPaySwapHotKey,
        /// Netuid does not match for setting root network weights.
        NotRootSubnet,
        /// Can not set weights for the root network.
        CanNotSetRootNetworkWeights,
        /// No neuron ID is available.
        NoNeuronIdAvailable,
        /// Delegate take is too low.
        DelegateTakeTooLow,
        /// Delegate take is too high.
        DelegateTakeTooHigh,
        /// No commit found for the provided hotkey+netuid combination when attempting to reveal the
        /// weights.
        NoWeightsCommitFound,
        /// Committed hash does not equal the hashed reveal data.
        InvalidRevealCommitHashNotMatch,
        /// Attempting to call set_weights when commit/reveal is enabled
        CommitRevealEnabled,
        /// Attemtping to commit/reveal weights when disabled.
        CommitRevealDisabled,
        /// Attempting to set alpha high/low while disabled
        LiquidAlphaDisabled,
        /// Alpha high is too low: alpha_high > 0.8
        AlphaHighTooLow,
        /// Alpha low is out of range: alpha_low > 0 && alpha_low < 0.8
        AlphaLowOutOfRange,
        /// Retired: coldkey swaps into an already-used destination now merge.
        /// Kept for SCALE error-index stability; never returned by current runtimes.
        ColdKeyAlreadyAssociated,
        /// The coldkey balance is not enough to pay for the swap
        NotEnoughBalanceToPaySwapColdKey,
        /// Attempting to set an invalid child for a hotkey on a network.
        InvalidChild,
        /// Duplicate child when setting children.
        DuplicateChild,
        /// Proportion overflow when setting children.
        ProportionOverflow,
        /// Too many children MAX 5.
        TooManyChildren,
        /// Default transaction rate limit exceeded.
        TxRateLimitExceeded,
        /// Coldkey swap announcement not found
        ColdkeySwapAnnouncementNotFound,
        /// Coldkey swap too early.
        ColdkeySwapTooEarly,
        /// Coldkey swap reannounced too early.
        ColdkeySwapReannouncedTooEarly,
        /// The announced coldkey hash does not match the new coldkey hash.
        AnnouncedColdkeyHashDoesNotMatch,
        /// Coldkey swap already disputed
        ColdkeySwapAlreadyDisputed,
        /// New coldkey is hotkey
        NewColdKeyIsHotkey,
        /// Childkey take is invalid.
        InvalidChildkeyTake,
        /// Childkey take rate limit exceeded.
        TxChildkeyTakeRateLimitExceeded,
        /// Invalid identity.
        InvalidIdentity,
        /// Subnet mechanism does not exist.
        MechanismDoesNotExist,
        /// Trying to unstake or re-lock the locked amount.
        StakeUnavailable,
        /// Trying to perform action on non-existent subnet.
        SubnetNotExists,
        /// Maximum commit limit reached
        TooManyUnrevealedCommits,
        /// Attempted to reveal weights that are expired.
        ExpiredWeightCommit,
        /// Attempted to reveal weights too early.
        RevealTooEarly,
        /// Attempted to batch reveal weights with mismatched vector input lenghts.
        InputLengthsUnequal,
        /// A transactor exceeded the rate limit for setting weights.
        CommittingWeightsTooFast,
        /// Stake amount is too low.
        AmountTooLow,
        /// Not enough liquidity.
        InsufficientLiquidity,
        /// Slippage is too high for the transaction.
        SlippageTooHigh,
        /// Subnet disallows transfer.
        TransferDisallowed,
        /// Activity cutoff is being set too low.
        ActivityCutoffTooLow,
        /// Call is disabled
        CallDisabled,
        /// FirstEmissionBlockNumber is already set.
        FirstEmissionBlockNumberAlreadySet,
        /// need wait for more blocks to accept the start call extrinsic.
        NeedWaitingMoreBlocksToStarCall,
        /// Not enough AlphaOut on the subnet to recycle
        NotEnoughAlphaOutToRecycle,
        /// Cannot burn or recycle TAO from root subnet
        CannotBurnOrRecycleOnRootSubnet,
        /// Public key cannot be recovered.
        UnableToRecoverPublicKey,
        /// Recovered public key is invalid.
        InvalidRecoveredPublicKey,
        /// SubToken disabled now
        SubtokenDisabled,
        /// Too frequent hotkey swap on subnet
        HotKeySwapOnSubnetIntervalNotPassed,
        /// Invalid netuid duplication
        SameNetuid,
        /// The caller does not have enough TAO balance for the operation.
        InsufficientTaoBalance,
        /// An overflow occurred.
        Overflow,
        /// Admin operation is prohibited during the protected weights window
        AdminActionProhibitedDuringWeightsWindow,
        /// Symbol does not exist.
        SymbolDoesNotExist,
        /// Symbol already in use.
        SymbolAlreadyInUse,
        /// Incorrect commit-reveal version.
        IncorrectCommitRevealVersion,
        /// Reveal round is older than the most recently stored DRAND round.
        InvalidRevealRound,
        /// Reveal period is too large.
        RevealPeriodTooLarge,
        /// Reveal period is too small.
        RevealPeriodTooSmall,
        /// Generic error for out-of-range parameter value
        InvalidValue,
        /// Insufficient funds to pay the subnet registration burn
        CannotAffordLockCost,
        /// Same auto stake hotkey already set
        SameAutoStakeHotkeyAlreadySet,
        /// The UID map for the subnet could not be cleared
        UidMapCouldNotBeCleared,
        /// Trimming would exceed the max immune neurons percentage
        TrimmingWouldExceedMaxImmunePercentage,
        /// Violating the rules of Childkey-Parentkey consistency
        ChildParentInconsistency,
        /// The maximum allowed UIDs times mechanism count should not exceed 256.
        TooManyUIDsPerMechanism,
        /// Voting power tracking is not enabled for this subnet.
        VotingPowerTrackingNotEnabled,
        /// Invalid voting power EMA alpha value (must be <= 10^18).
        InvalidVotingPowerEmaAlpha,
        /// Deprecated call.
        Deprecated,
        /// Subnet buyback exceeded the operation rate limit
        SubnetBuybackRateLimitExceeded,
        /// "Add stake and burn" exceeded the operation rate limit
        AddStakeBurnRateLimitExceeded,
        /// A coldkey swap has been announced for this account.
        ColdkeySwapAnnounced,
        /// A coldkey swap for this account is under dispute.
        ColdkeySwapDisputed,
        /// Coldkey swap clear too early.
        ColdkeySwapClearTooEarly,
        /// Disabled temporarily.
        DisabledTemporarily,
        /// Registration Price Limit Exceeded
        RegistrationPriceLimitExceeded,
        /// Lock hotkey mismatch: existing lock is for a different hotkey.
        LockHotkeyMismatch,
        /// Insufficient stake on subnet to cover the lock amount.
        InsufficientStakeForLock,
        /// No existing lock found for the given coldkey and subnet.
        NoExistingLock,
        /// There is already an active lock for the given coldkey.
        ActiveLockExists,
        /// A system account cannot be used in this operation
        CannotUseSystemAccount,
        /// Trying to unlock more than locked
        UnlockAmountTooHigh,
        /// The supplied tempo is outside the allowed range.
        TempoOutOfBounds,
        /// The supplied activity-cutoff factor is outside the allowed range.
        ActivityCutoffFactorMilliOutOfBounds,
        /// An epoch trigger is already pending for this subnet; wait for it to fire
        /// before triggering again.
        EpochTriggerAlreadyPending,
        /// The next automatic epoch is already imminent; a manual trigger would have
        /// no effect.
        AutoEpochAlreadyImminent,
        /// `trigger_epoch` is blocked because commit-reveal is enabled for this subnet:
        /// an out-of-band epoch would desync the CRv3 reveal window from the wall-clock
        /// Drand schedule and silently drop committed weights.
        DynamicTempoBlockedByCommitReveal,
        /// The destination coldkey rejects incoming locked alpha.
        AccountRejectsLockedAlpha,
        /// Need to wait more blocks to do the start call.
        StartCallNotReady,
        /// The caller does not have enough Alpha stake for the operation.
        InsufficientAlphaBalance,
        /// A per-subnet weight batch is empty or has more items than there are networks.
        InvalidBatchLength,
        /// The destination coldkey already stakes through the maximum number of hotkeys
        /// that third-party transfers may add, or the signer's own `StakingHotkeys` list is
        /// at its cap. Staking to a hotkey the coldkey already stakes through is still
        /// accepted.
        TooManyStakingHotkeys,
        /// The coldkey stakes through more hotkeys or holds more stake positions than a coldkey
        /// swap can move in one call. Consolidate first.
        ColdkeySwapTooHeavy,
        /// Ciphertext exceeds the selected consensus mode's payload limit.
        CommitPayloadTooLarge,
        /// The subnet's shared Null timelock queue has reached its byte or count budget.
        CommitQueueFull,
        /// The recipient refuses a new staking hotkey introduced by another account.
        AccountRejectsStakingHotkeyGrowth,
        /// `set_subnet_emission_weights`: `uids` and `values` must have the same length;
        /// each uid names the slot the matching value sets.
        EmissionWeightsLengthMismatch,
        /// `set_subnet_emission_weights`: valid slots are 0 burn, 1 recycle, 2 owner,
        /// 3 validator, 4 miner.
        EmissionWeightIndexOutOfRange,
        /// `set_subnet_emission_weights`: each slot may appear at most once per call.
        EmissionWeightIndexDuplicated,
        /// The five slots must sum to exactly one (`u64::MAX` parts): the merged vector for
        /// `set_subnet_emission_weights`, the split given for `_v2`. `btcli subnets emission set-value` renormalizes before submitting.
        EmissionWeightsDoNotSumToOne,
        /// Deprecated: burn may be non-zero; the combined burn+recycle cap is
        /// [`Error::BurnRecycleEmissionAboveMaximum`]. Kept so SCALE error indices stay stable.
        BurnEmissionMustBeZero,
        /// Deprecated: recycle may be non-zero; the combined burn+recycle cap is
        /// [`Error::BurnRecycleEmissionAboveMaximum`]. Kept so SCALE error indices stay stable.
        RecycleEmissionMustBeZero,
        /// `set_subnet_emission_weights`: the owner cut (slot 2) may be at most 33% of
        /// emission.
        OwnerEmissionAboveMaximum,
        /// `set_subnet_emission_weights`: the validator share (slot 3) may be at most 50% of
        /// emission.
        ValidatorEmissionAboveMaximum,
        /// `set_subnet_emission_weights`: the miner share (slot 4) must be at least 33% of
        /// emission.
        MinerEmissionBelowMinimum,
        /// `set_subnet_emission_weights`: the root subnet has no emission vector.
        EmissionWeightsNotSettableOnRoot,
        /// This account is reserved as the destination of an in-flight coldkey-swap
        /// announcement, so it cannot be registered as a hotkey (and another coldkey
        /// cannot announce to it) until that announcement is executed, cleared,
        /// released by the destination, reset, or the reservation TTL expires.
        /// Prevents recovery-delay griefing after announce reveals the dest.
        ColdkeySwapDestinationReserved,
        /// No live coldkey-swap destination reservation exists for this account.
        ColdkeySwapDestinationReservationNotFound,
        /// An ownership change would weaken a protected account's authorization.
        HotkeyOwnerPolicyViolation,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredPriceFeedUnavailable,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredCreditsDisabled,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredTooManyCreditDeposits,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredCreditDepositDoesNotExist,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredCreditDepositNotEmpty,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredCreditDepositSpenderMismatch,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredCreditDailySpendCapMismatch,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredNotCreditDepositSpender,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredInsufficientCreditBalance,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredCreditDailySpendCapExceeded,
        /// `set_subnet_emission_weights`: burn (slot 0) and recycle (slot 1) together may be
        /// at most 33% of emission.
        BurnRecycleEmissionAboveMaximum,
        /// `set_subnet_emission_weights_v2`: the split's slots are not in strictly ascending order.
        EmissionSlotsNotAscending,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredCreditEmissionAboveMaximum,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredCreditEmissionTargetNotWhitelisted,
        /// Retired Dec 10 with gamma credits (no gamma credits; nothing reads the alpha
        /// price). Never returned; kept so SCALE error indices stay stable.
        RetiredTooManyCreditShares,
        /// The hotkey has no service on this subnet.
        ServiceDoesNotExist,
        /// The signer is not the validator's delegate for this exact mechanism.
        NotMechWeightDelegate,
        /// A Null weight row exceeds the total row budget divided by mechanism count.
        TooManyWeightsForNullMechanism,
        /// The hotkey still has stake, a registration, a relationship or a position.
        HotkeyStillInUse,
        /// Silt: the coldkey holds less free alpha on the subnet than requested.
        NotEnoughFreeAlpha,
        /// Silt: stake can only move within one subnet; moving alpha to another subnet is a
        /// trade on the order book.
        CrossSubnetStakeMoveDisabled,
        /// Silt: the operation priced through a liquidity pool, and there are no pools.
        NoAlphaPool,
        /// Silt: subnet registration is not open yet (before `SubnetRegistrationStartBlock`).
        SubnetRegistrationNotOpen,
        /// Silt: a subnet was registered less than `NetworkRegistrationCooldown` blocks ago
        /// (one per 28,800 blocks, network-wide). Retry at the block that
        /// `SubnetRegistrationRuntimeApi::get_next_network_registration_block` returns.
        SubnetRegistrationCooldown,
        /// Silt FREE-1: this free commitment would fail at dispatch (for example, over the
        /// space allowed per epoch), so it is refused before it takes block space.
        CommitmentRefused,
        /// rc13 (C2-2): this epoch's timelocked commit queue for the mechanism is full
        /// (`MAX_TIMELOCKED_COMMITS_PER_QUEUE`).
        TimelockedCommitQueueFull,
        /// rc13 (C2-2): `reveal_round` is too far ahead of the chain's last drand round (more
        /// than the reveal epoch plus one epoch and 64 rounds). If the drand randomness
        /// service is behind, commits are accepted again once it catches up.
        RevealRoundTooFar,
        /// rc13 (C2-7): this hotkey already has `MAX_AUTO_STAKE_COLDKEYS` coldkeys auto-staking
        /// to it on this subnet.
        TooManyAutoStakeColdkeys,
        /// rc13 (C2-5): the hotkey swap would move more than 1,024 (`MAX_HOTKEY_SWAP_ITEMS`)
        /// stake positions, lockers and auto-stake coldkeys together. Swap with
        /// `keep_stake = true` (stake positions are then not moved or counted), or have
        /// stake moved off the hotkey first.
        HotkeySwapTooHeavy,
        /// rc13 (C2-3): the serving certificate is longer than 65 bytes (one algorithm byte
        /// and a 64-byte public key).
        CertificateTooLarge,
        /// rc13 (C2-5): 512 (`MAX_LOCKERS_PER_HOTKEY`) coldkeys already lock to this hotkey
        /// on this subnet. The hotkey's own coldkey can still lock to it.
        TooManyLockers,
    }
}
