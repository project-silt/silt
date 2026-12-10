//! Runtime call inventory for proxy filters.
//!
//! Keep this file boring: one generated group per call-bearing runtime pallet.
//! Proxy-specific policy belongs in `mod.rs`.

// The Owner proxy keeps deprecated Subtensor tempo calls for encoded-call compatibility.
#![allow(deprecated)]

use frame_system::Call as SystemCall;
use pallet_admin_utils::Call as AdminUtilsCall;
use pallet_balances::Call as BalancesCall;
use pallet_commitments::Call as CommitmentsCall;
use pallet_contracts::Call as ContractsCall;
use pallet_drand::Call as DrandCall;
use pallet_hashed_accounts::Call as HashedAccountsCall;
use pallet_multisig::Call as MultisigCall;
use pallet_preimage::Call as PreimageCall;
use pallet_safe_mode::Call as SafeModeCall;
use pallet_scheduler::Call as SchedulerCall;
use pallet_shield::Call as MevShieldCall;
use pallet_silt_seats::Call as SeatsCall;
use pallet_session::Call as SessionCall;
use pallet_silt_autobuy::Call as AutoBuyCall;
use pallet_staking::Call as StakingCall;
use pallet_silt_orderbook::Call as OrderBookCall;
use pallet_subtensor::Call as SubtensorCall;
use pallet_subtensor_proxy::Call as ProxyCall;
use pallet_subtensor_utility::Call as UtilityCall;
use pallet_sudo::Call as SudoCall;
use pallet_timestamp::Call as TimestampCall;
use subtensor_macros::call_filter_group;
use subtensor_runtime_common::{SMALL_ALPHA_TRANSFER_LIMIT, SMALL_TRANSFER_LIMIT};

call_filter_group!(
    SystemCalls,
    [
        RuntimeCall::System(SystemCall::remark),
        RuntimeCall::System(SystemCall::remark_with_event),
        RuntimeCall::System(SystemCall::set_heap_pages),
        RuntimeCall::System(SystemCall::set_code),
        RuntimeCall::System(SystemCall::set_code_without_checks),
        RuntimeCall::System(SystemCall::set_storage),
        RuntimeCall::System(SystemCall::kill_storage),
        RuntimeCall::System(SystemCall::kill_prefix),
        RuntimeCall::System(SystemCall::authorize_upgrade),
        RuntimeCall::System(SystemCall::authorize_upgrade_without_checks),
        RuntimeCall::System(SystemCall::apply_authorized_upgrade),
    ]
);

call_filter_group!(
    TimestampCalls,
    [RuntimeCall::Timestamp(TimestampCall::set),]
);

// Silt: Silt finality, check-ins, equivocation reports and the emergency re-draw are
// unsigned (`ensure_none`), so granting them to a proxy gives it nothing (they replace
// the old `GrandpaCalls` group).
call_filter_group!(
    SeatsUnsignedCalls,
    [
        RuntimeCall::Seats(SeatsCall::check_in),
        RuntimeCall::Seats(SeatsCall::note_finality),
        RuntimeCall::Seats(SeatsCall::report_block_equivocation),
        RuntimeCall::Seats(SeatsCall::report_vote_equivocation),
        RuntimeCall::Seats(SeatsCall::emergency_redraw),
    ]
);

// Silt: bonding a seat locks 10 SILT for good, and rotating a seat key decides who
// signs for the account's seat. Inventory-only: only `Any` grants them.
call_filter_group!(
    SeatBondCalls,
    [
        RuntimeCall::Seats(SeatsCall::bond_seat),
        RuntimeCall::Seats(SeatsCall::rotate_seat_key),
    ]
);

// Silt v2 (NPoS): staking, session keys, validator keys and auto-buy plans move or lock
// value or decide who signs. Inventory-only for now: only `Any` grants them (a Polkadot-style
// `Staking` proxy type can come later).
call_filter_group!(
    NposCalls,
    [
        RuntimeCall::AutoBuy(AutoBuyCall::set_plan),
        RuntimeCall::Seats(SeatsCall::end_guaranteed_seat),
        RuntimeCall::Seats(SeatsCall::set_validator_key),
        RuntimeCall::Session(SessionCall::purge_keys),
        RuntimeCall::Session(SessionCall::set_keys),
        RuntimeCall::Staking(StakingCall::bond),
        RuntimeCall::Staking(StakingCall::bond_extra),
        RuntimeCall::Staking(StakingCall::cancel_deferred_slash),
        RuntimeCall::Staking(StakingCall::chill),
        RuntimeCall::Staking(StakingCall::chill_other),
        RuntimeCall::Staking(StakingCall::deprecate_controller_batch),
        RuntimeCall::Staking(StakingCall::force_apply_min_commission),
        RuntimeCall::Staking(StakingCall::force_new_era),
        RuntimeCall::Staking(StakingCall::force_new_era_always),
        RuntimeCall::Staking(StakingCall::force_no_eras),
        RuntimeCall::Staking(StakingCall::force_unstake),
        RuntimeCall::Staking(StakingCall::increase_validator_count),
        RuntimeCall::Staking(StakingCall::kick),
        RuntimeCall::Staking(StakingCall::manual_slash),
        RuntimeCall::Staking(StakingCall::migrate_currency),
        RuntimeCall::Staking(StakingCall::nominate),
        RuntimeCall::Staking(StakingCall::payout_stakers),
        RuntimeCall::Staking(StakingCall::payout_stakers_by_page),
        RuntimeCall::Staking(StakingCall::reap_stash),
        RuntimeCall::Staking(StakingCall::rebond),
        RuntimeCall::Staking(StakingCall::restore_ledger),
        RuntimeCall::Staking(StakingCall::scale_validator_count),
        RuntimeCall::Staking(StakingCall::set_controller),
        RuntimeCall::Staking(StakingCall::set_invulnerables),
        RuntimeCall::Staking(StakingCall::set_min_commission),
        RuntimeCall::Staking(StakingCall::set_payee),
        RuntimeCall::Staking(StakingCall::set_staking_configs),
        RuntimeCall::Staking(StakingCall::set_validator_count),
        RuntimeCall::Staking(StakingCall::unbond),
        RuntimeCall::Staking(StakingCall::update_payee),
        RuntimeCall::Staking(StakingCall::validate),
        RuntimeCall::Staking(StakingCall::withdraw_unbonded),
    ]
);

call_filter_group!(
    SafeModeCalls,
    [
        RuntimeCall::SafeMode(SafeModeCall::enter),
        RuntimeCall::SafeMode(SafeModeCall::force_enter),
        RuntimeCall::SafeMode(SafeModeCall::extend),
        RuntimeCall::SafeMode(SafeModeCall::force_extend),
        RuntimeCall::SafeMode(SafeModeCall::force_exit),
        RuntimeCall::SafeMode(SafeModeCall::force_slash_deposit),
        RuntimeCall::SafeMode(SafeModeCall::release_deposit),
        RuntimeCall::SafeMode(SafeModeCall::force_release_deposit),
    ]
);

// Registration reserves the sponsor's funds and requires a direct outer signer.
// Keep it inventory-only; restricted proxy grants must not sponsor accounts.
call_filter_group!(
    HashedAccountsCalls,
    [
        RuntimeCall::HashedAccounts(HashedAccountsCall::register),
        RuntimeCall::HashedAccounts(HashedAccountsCall::register_derived),
        RuntimeCall::HashedAccounts(HashedAccountsCall::register_derived_sponsored),
    ]
);

call_filter_group!(
    HashedAccountChecks,
    [
        RuntimeCall::HashedAccounts(HashedAccountsCall::check_registration_deposit),
        RuntimeCall::HashedAccounts(HashedAccountsCall::check_registered),
        RuntimeCall::HashedAccounts(HashedAccountsCall::check_derived),
    ]
);

// These calls cannot create accounts or spend funds. batch_all retains the
// proxy origin's filter for every child and rolls back on a rejected child.
call_filter_group!(
    RecipientGuardCalls,
    [
        RuntimeCall::HashedAccounts(HashedAccountsCall::check_registration_deposit),
        RuntimeCall::HashedAccounts(HashedAccountsCall::check_registered),
        RuntimeCall::HashedAccounts(HashedAccountsCall::check_derived),
        RuntimeCall::Utility(UtilityCall::batch_all),
    ]
);

call_filter_group!(
    DrandCalls,
    [
        RuntimeCall::Drand(DrandCall::write_pulse),
        RuntimeCall::Drand(DrandCall::set_beacon_config),
        RuntimeCall::Drand(DrandCall::set_oldest_stored_round),
    ]
);

// Silt: phase-2 `SwapCalls` (Swap::set_fee_rate) removed with the swap pallet.

call_filter_group!(
    ContractsCalls,
    [
        RuntimeCall::Contracts(ContractsCall::call_old_weight),
        RuntimeCall::Contracts(ContractsCall::instantiate_with_code_old_weight),
        RuntimeCall::Contracts(ContractsCall::instantiate_old_weight),
        RuntimeCall::Contracts(ContractsCall::upload_code),
        RuntimeCall::Contracts(ContractsCall::remove_code),
        RuntimeCall::Contracts(ContractsCall::set_code),
        RuntimeCall::Contracts(ContractsCall::call),
        RuntimeCall::Contracts(ContractsCall::instantiate_with_code),
        RuntimeCall::Contracts(ContractsCall::instantiate),
        RuntimeCall::Contracts(ContractsCall::migrate),
    ]
);

call_filter_group!(
    MevShieldCalls,
    [
        RuntimeCall::MevShield(MevShieldCall::announce_next_key),
        RuntimeCall::MevShield(MevShieldCall::submit_encrypted),
        RuntimeCall::MevShield(MevShieldCall::set_max_pending_extrinsics_number),
        RuntimeCall::MevShield(MevShieldCall::set_on_initialize_weight),
        RuntimeCall::MevShield(MevShieldCall::set_stored_extrinsic_lifetime),
        RuntimeCall::MevShield(MevShieldCall::set_max_extrinsic_weight),
    ]
);

// Re-dispatches the decrypted inner call on a freshly built Signed origin
// once a decryptor is wired. Keep it off every restricted proxy grant
// (inventory-only, `Any` still reaches it).
call_filter_group!(
    MevShieldStoreEncryptedCalls,
    [RuntimeCall::MevShield(MevShieldCall::store_encrypted)]
);

// These wrappers install permanent authority records and reserve the principal's
// registration deposit. Restricted grants cannot acquire that spending power
// merely because ordinary utility/proxy administration is allowed.
call_filter_group!(
    ProtectedAccountCreationCalls,
    [
        RuntimeCall::Utility(UtilityCall::as_protected_derivative),
        RuntimeCall::Proxy(ProxyCall::create_protected_pure),
    ]
);

call_filter_group!(
    UtilityCalls,
    [
        RuntimeCall::Utility(UtilityCall::batch),
        RuntimeCall::Utility(UtilityCall::as_derivative),
        RuntimeCall::Utility(UtilityCall::as_safe_derivative),
        RuntimeCall::Utility(UtilityCall::batch_all),
        RuntimeCall::Utility(UtilityCall::dispatch_as),
        RuntimeCall::Utility(UtilityCall::force_batch),
        RuntimeCall::Utility(UtilityCall::with_weight),
        RuntimeCall::Utility(UtilityCall::if_else),
        RuntimeCall::Utility(UtilityCall::dispatch_as_fallible),
    ]
);

call_filter_group!(
    SudoCalls,
    [
        RuntimeCall::Sudo(SudoCall::sudo),
        RuntimeCall::Sudo(SudoCall::sudo_unchecked_weight),
        RuntimeCall::Sudo(SudoCall::set_key),
        RuntimeCall::Sudo(SudoCall::sudo_as),
        RuntimeCall::Sudo(SudoCall::remove_key),
    ]
);

call_filter_group!(
    MultisigCalls,
    [
        RuntimeCall::Multisig(MultisigCall::as_multi_threshold_1),
        RuntimeCall::Multisig(MultisigCall::as_multi),
        RuntimeCall::Multisig(MultisigCall::approve_as_multi),
        RuntimeCall::Multisig(MultisigCall::cancel_as_multi),
        RuntimeCall::Multisig(MultisigCall::poke_deposit),
        RuntimeCall::Multisig(MultisigCall::as_multi_threshold_1_safe),
        RuntimeCall::Multisig(MultisigCall::as_multi_safe),
        RuntimeCall::Multisig(MultisigCall::approve_as_multi_safe),
        RuntimeCall::Multisig(MultisigCall::cancel_as_multi_safe),
        RuntimeCall::Multisig(MultisigCall::poke_deposit_safe),
    ]
);

call_filter_group!(
    PreimageCalls,
    [
        RuntimeCall::Preimage(PreimageCall::note_preimage),
        RuntimeCall::Preimage(PreimageCall::unnote_preimage),
        RuntimeCall::Preimage(PreimageCall::request_preimage),
        RuntimeCall::Preimage(PreimageCall::unrequest_preimage),
        RuntimeCall::Preimage(PreimageCall::ensure_updated),
    ]
);

call_filter_group!(
    SchedulerCalls,
    [
        RuntimeCall::Scheduler(SchedulerCall::schedule),
        RuntimeCall::Scheduler(SchedulerCall::cancel),
        RuntimeCall::Scheduler(SchedulerCall::schedule_named),
        RuntimeCall::Scheduler(SchedulerCall::cancel_named),
        RuntimeCall::Scheduler(SchedulerCall::schedule_after),
        RuntimeCall::Scheduler(SchedulerCall::schedule_named_after),
        RuntimeCall::Scheduler(SchedulerCall::set_retry),
        RuntimeCall::Scheduler(SchedulerCall::set_retry_named),
        RuntimeCall::Scheduler(SchedulerCall::cancel_retry),
        RuntimeCall::Scheduler(SchedulerCall::cancel_retry_named),
    ]
);

// Proxy calls broad restricted grants may execute. `announce` is deliberately inventory-only:
// the proxy pallet rejects it for every non-Any proxy because a hash cannot prove the deferred
// payload satisfies the current origin filter.
call_filter_group!(
    RestrictedProxyCalls,
    [
        RuntimeCall::Proxy(ProxyCall::proxy),
        RuntimeCall::Proxy(ProxyCall::add_proxy),
        RuntimeCall::Proxy(ProxyCall::remove_proxy),
        RuntimeCall::Proxy(ProxyCall::remove_proxies),
        RuntimeCall::Proxy(ProxyCall::create_pure),
        RuntimeCall::Proxy(ProxyCall::kill_pure),
        RuntimeCall::Proxy(ProxyCall::create_safe_pure),
        RuntimeCall::Proxy(ProxyCall::kill_safe_pure),
        RuntimeCall::Proxy(ProxyCall::remove_announcement),
        RuntimeCall::Proxy(ProxyCall::reject_announcement),
        RuntimeCall::Proxy(ProxyCall::proxy_announced),
        RuntimeCall::Proxy(ProxyCall::poke_deposit),
        RuntimeCall::Proxy(ProxyCall::set_real_pays_fee),
    ]
);

#[cfg(test)]
call_filter_group!(
    ProxyAnnouncementCalls,
    [RuntimeCall::Proxy(ProxyCall::announce),]
);

/// Complete proxy-pallet inventory for deny proofs and metadata coverage.
#[cfg(test)]
pub(super) type ProxyCalls = (RestrictedProxyCalls, ProxyAnnouncementCalls);

// A neuron publishing its own commitment. Deposit-free on this runtime
// (`CommitmentInitialDeposit` / `CommitmentFieldDeposit` are zero), so it
// neither moves nor locks value; granted to `Validate`.
call_filter_group!(
    CommitmentCalls,
    [RuntimeCall::Commitments(CommitmentsCall::set_commitment),]
);

// Root-only commitment admin (inert on a proxy's signed origin).
call_filter_group!(
    CommitmentsAdminCalls,
    [RuntimeCall::Commitments(CommitmentsCall::set_max_space),]
);

// Ordinary balance transfers.
call_filter_group!(
    BalanceTransferCalls,
    [
        RuntimeCall::Balances(BalancesCall::transfer_keep_alive),
        RuntimeCall::Balances(BalancesCall::transfer_allow_death),
        RuntimeCall::Balances(BalancesCall::transfer_all),
    ]
);

// Privileged, root-only balance operations (force transfer/unreserve, burn,
// issuance adjustment).
call_filter_group!(
    BalanceMaintenanceCalls,
    [
        RuntimeCall::Balances(BalancesCall::force_transfer),
        RuntimeCall::Balances(BalancesCall::force_unreserve),
        RuntimeCall::Balances(BalancesCall::upgrade_accounts),
        RuntimeCall::Balances(BalancesCall::force_set_balance),
        RuntimeCall::Balances(BalancesCall::force_adjust_total_issuance),
        RuntimeCall::Balances(BalancesCall::burn),
    ]
);

// Managing your own stake: stake and unstake free alpha, and move stake between hotkeys
// within one subnet. (Silt: the pool-priced stake calls are removed.)
call_filter_group!(
    StakeManagementCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::stake_alpha),
        RuntimeCall::SubtensorModule(SubtensorCall::unstake_alpha),
        RuntimeCall::SubtensorModule(SubtensorCall::move_stake),
    ]
);

// Moving staked value to another coldkey — the stake analogue of a transfer.
call_filter_group!(
    StakeTransferCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::transfer_stake),
        RuntimeCall::SubtensorModule(SubtensorCall::transfer_stake_and_hotkey),
        RuntimeCall::SubtensorModule(SubtensorCall::transfer_alpha),
    ]
);

// Silt: trading on the order book. Placing or changing an offer swaps SILT and alpha at a
// price the delegate chooses, so a bad price moves value to the counterparty.
call_filter_group!(
    OrderBookTradeCalls,
    [
        RuntimeCall::OrderBook(OrderBookCall::place_offer),
        RuntimeCall::OrderBook(OrderBookCall::update_offer),
    ]
);

// Silt: cancelling an offer only returns its escrow and deposit to the owner.
call_filter_group!(
    OrderBookCancelCalls,
    [RuntimeCall::OrderBook(OrderBookCall::cancel_offer),]
);

// Permissionless proof-of-work registration (costs no TAO).
call_filter_group!(
    PowRegistrationCalls,
    [RuntimeCall::SubtensorModule(SubtensorCall::pow_register),]
);

// Registration paid by burning TAO (spends value, unlike POW registration).
call_filter_group!(
    BurnedRegistrationCalls,
    [
        // These legacy calls now use burn registration despite their old names.
        RuntimeCall::SubtensorModule(SubtensorCall::register),
        RuntimeCall::SubtensorModule(SubtensorCall::register_limit),
        RuntimeCall::SubtensorModule(SubtensorCall::burned_register),
    ]
);

// Development/testnet faucet. This call only exists when the runtime is built
// with `pow-faucet`, so the group is empty in production-feature builds.
#[cfg(feature = "pow-faucet")]
call_filter_group!(
    FaucetCalls,
    [RuntimeCall::SubtensorModule(SubtensorCall::faucet),]
);

#[cfg(not(feature = "pow-faucet"))]
pub(super) struct FaucetCalls;

#[cfg(not(feature = "pow-faucet"))]
impl frame_support::traits::Contains<crate::RuntimeCall> for FaucetCalls {
    fn contains(_call: &crate::RuntimeCall) -> bool {
        false
    }
}

#[cfg(not(feature = "pow-faucet"))]
impl subtensor_runtime_common::CallFilterMetadata for FaucetCalls {
    fn call_infos() -> ::alloc::vec::Vec<subtensor_runtime_common::CallInfo> {
        ::alloc::vec::Vec::new()
    }
}

// Rotating a neuron's hotkey.
call_filter_group!(
    HotkeySwapCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::swap_hotkey),
        RuntimeCall::SubtensorModule(SubtensorCall::swap_hotkey_v2),
    ]
);

// Rotating a coldkey — the full account-takeover surface.
call_filter_group!(
    ColdkeySwapCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::schedule_swap_coldkey),
        RuntimeCall::SubtensorModule(SubtensorCall::swap_coldkey),
        RuntimeCall::SubtensorModule(SubtensorCall::announce_coldkey_swap),
        RuntimeCall::SubtensorModule(SubtensorCall::announce_coldkey_swap_v2),
        RuntimeCall::SubtensorModule(SubtensorCall::swap_coldkey_announced),
        RuntimeCall::SubtensorModule(SubtensorCall::clear_coldkey_swap_announcement),
        RuntimeCall::SubtensorModule(SubtensorCall::dispute_coldkey_swap),
        RuntimeCall::SubtensorModule(SubtensorCall::reset_coldkey_swap),
        RuntimeCall::SubtensorModule(SubtensorCall::reset_coldkey_swap_keep_locked),
        // Destination-authorized release of an announce reservation — same
        // coldkey-swap surface as the rest of this group.
        RuntimeCall::SubtensorModule(
            SubtensorCall::release_own_coldkey_swap_destination_reservation
        ),
    ]
);

// Silt: `CriticalNetworkCalls` (dissolve_network, root_dissolve_network) removed: subnets
// are permanent.

// Delegating a hotkey's work to child keys.
call_filter_group!(
    ChildKeyCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::set_children),
        RuntimeCall::SubtensorModule(SubtensorCall::set_childkey_take),
    ]
);

// Spending gamma deposits; only `Any` grants it.
call_filter_group!(
    GammaSpendCalls,
    [RuntimeCall::SubtensorModule(SubtensorCall::spend_gamma),]
);

// Crediting gamma to a deposit at any hotkey, which hands its use to that hotkey, or taking it
// out of one; granted only to proxies that may transfer.
call_filter_group!(
    GammaCreditCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::mint_gamma_with_stake),
        RuntimeCall::SubtensorModule(SubtensorCall::move_gamma),
        RuntimeCall::SubtensorModule(SubtensorCall::deposit_gamma),
        RuntimeCall::SubtensorModule(SubtensorCall::withdraw_gamma),
    ]
);

// Sending gamma to another coldkey — the gamma analogue of a transfer.
call_filter_group!(
    GammaTransferCalls,
    [RuntimeCall::SubtensorModule(SubtensorCall::transfer_gamma),]
);

// Weakening or removing the daily limit on what a gamma deposit's hotkey may
// spend. Kept apart so `NonTransfer` cannot lift it.
call_filter_group!(
    GammaDepositAuthorityCalls,
    [RuntimeCall::SubtensorModule(
        SubtensorCall::set_gamma_deposit_daily_spend_cap
    ),]
);

// Listing the service hotkeys spend gamma at; granted to proxies that may transfer.
call_filter_group!(
    ServiceCalls,
    [RuntimeCall::SubtensorModule(SubtensorCall::set_service),]
);

// A subnet's public identity and token symbol.
call_filter_group!(
    SubnetIdentityCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::set_subnet_identity),
        RuntimeCall::SubtensorModule(SubtensorCall::update_symbol),
    ]
);

// Starting a subnet's emission schedule (start_call).
call_filter_group!(
    SubnetActivationCalls,
    [RuntimeCall::SubtensorModule(SubtensorCall::start_call),]
);

// Stake conviction-lock lifecycle. Kept separate from general stake management
// so it can be delegated through the least-privilege `Lock` proxy type.
call_filter_group!(
    LockCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::lock_stake),
        RuntimeCall::SubtensorModule(SubtensorCall::move_lock),
        RuntimeCall::SubtensorModule(SubtensorCall::set_perpetual_lock),
    ]
);

// pallet-subtensor calls that spend or destroy the signer's TAO or alpha
// without being a transfer or a stake-position change: recycling/burning
// alpha, burning SILT to register a subnet, and closing gamma deposits.
// Granted to the broad value-capable proxies, never to `NonFungible`.
call_filter_group!(
    SubtensorValueCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::recycle_alpha),
        RuntimeCall::SubtensorModule(SubtensorCall::burn_alpha),
        RuntimeCall::SubtensorModule(SubtensorCall::register_network),
        RuntimeCall::SubtensorModule(SubtensorCall::register_network_with_identity),
        RuntimeCall::SubtensorModule(SubtensorCall::close_gamma_deposit),
        // Coldkey-paid channel commitments spend TAO and must never use the free
        // hotkey commitment proxy permission.
        RuntimeCall::Commitments(CommitmentsCall::set_commitment_to),
    ]
);

// Submitting weights from a validator hotkey: plain, commit-reveal, timelocked,
// CRv3, per-mechanism and batched variants. Hotkey-signed; nothing here moves,
// locks or destroys value. The whole group is `ProxyType::Weights`.
call_filter_group!(
    WeightCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::set_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::set_mechanism_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::batch_set_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::commit_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::commit_mechanism_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::batch_commit_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::commit_crv3_mechanism_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::commit_timelocked_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::commit_timelocked_mechanism_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::reveal_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::reveal_mechanism_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::batch_reveal_weights),
        RuntimeCall::SubtensorModule(SubtensorCall::set_mechanism_weights_for),
        RuntimeCall::SubtensorModule(SubtensorCall::commit_mechanism_weights_for),
        RuntimeCall::SubtensorModule(SubtensorCall::reveal_mechanism_weights_for),
        RuntimeCall::SubtensorModule(SubtensorCall::commit_timelocked_mechanism_weights_for),
    ]
);

// A neuron's network presence: axon / prometheus endpoints. Hotkey-signed, no value. These re-point where a subnet reaches
// (and may pay) the neuron, so they stay out of `Weights` and belong to
// `Validate` only.
call_filter_group!(
    NeuronServingCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::serve_axon),
        RuntimeCall::SubtensorModule(SubtensorCall::serve_axon_tls),
        RuntimeCall::SubtensorModule(SubtensorCall::serve_prometheus),
    ]
);

// Mechanism weight delegation grants a persistent independent weight-setting
// authority that survives proxy revocation and bypasses `Proxy::add_proxy`'s
// superset and delay checks. Keep it inventory-only (`ProxyType::Any` and direct
// hotkey signing only).
#[cfg(test)]
call_filter_group!(
    MechWeightDelegateCalls,
    [RuntimeCall::SubtensorModule(
        SubtensorCall::set_mech_weight_delegate
    ),]
);

// Residual pallet-subtensor calls that no proxy needs to grant on their own:
// delegate-take, alpha preferences, childkey admin, account association,
// tempo control, and voting power.
// Nothing here moves, locks or destroys value.
call_filter_group!(
    SubtensorCommonCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::set_reject_locked_alpha),
        RuntimeCall::SubtensorModule(SubtensorCall::set_reject_staking_hotkey_growth),
        RuntimeCall::SubtensorModule(SubtensorCall::decrease_take),
        RuntimeCall::SubtensorModule(SubtensorCall::increase_take),
        RuntimeCall::SubtensorModule(SubtensorCall::set_identity),
        RuntimeCall::SubtensorModule(SubtensorCall::try_associate_hotkey),
        RuntimeCall::SubtensorModule(SubtensorCall::set_coldkey_auto_stake_hotkey),
        RuntimeCall::SubtensorModule(SubtensorCall::set_pending_childkey_cooldown),
        RuntimeCall::SubtensorModule(SubtensorCall::sudo_set_tx_childkey_take_rate_limit),
        RuntimeCall::SubtensorModule(SubtensorCall::sudo_set_min_childkey_take),
        RuntimeCall::SubtensorModule(SubtensorCall::sudo_set_max_childkey_take),
        RuntimeCall::SubtensorModule(SubtensorCall::trigger_epoch),
        RuntimeCall::SubtensorModule(SubtensorCall::enable_voting_power_tracking),
        RuntimeCall::SubtensorModule(SubtensorCall::disable_voting_power_tracking),
        RuntimeCall::SubtensorModule(SubtensorCall::sudo_set_voting_power_ema_alpha),
    ]
);

// Subnet parameters a subnet owner may set directly. This includes deprecated
// Subtensor compatibility calls plus AdminUtils calls guarded by
// `ensure_sn_owner_or_root`, as opposed to the root-only `RootConfigCalls`.
call_filter_group!(
    SubnetManagementCalls,
    [
        RuntimeCall::SubtensorModule(SubtensorCall::set_tempo),
        RuntimeCall::SubtensorModule(SubtensorCall::set_activity_cutoff_factor),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_serving_rate_limit),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_max_difficulty),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_network_pow_registration_allowed),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_difficulty),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_min_difficulty),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_weights_version_key),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_adjustment_alpha),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_immunity_period),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_min_allowed_weights),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_rho),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_activity_cutoff),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_activity_cutoff_factor),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_tempo),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_min_burn),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_max_burn),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_bonds_moving_average),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_bonds_penalty),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_min_childkey_take_per_subnet),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_commit_reveal_weights_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_liquid_alpha_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_alpha_values),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_liquid_alpha_consensus_mode),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_commit_reveal_weights_interval),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_toggle_transfer),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_recycle_or_burn),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_alpha_sigmoid_steepness),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_yuma3_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_bonds_reset_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_owner_immune_neuron_limit),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_mechanism_count),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_epoch_consensus),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_mechanism_emission_split),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_subnet_emission_weights),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_subnet_emission_weights_v2),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_subnet_emission_weights_rate_limit),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_trim_to_max_allowed_uids),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_trim_null_uids_batch),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_max_allowed_uids),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_burn_half_life),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_burn_increase_mult),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_owner_cut_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_owner_cut_auto_lock_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_subnet_gamma_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_commit_burn_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_commit_burn_min),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_commit_burn_max),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_commit_burn_half_life),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_commit_burn_increase_mult),
    ]
);

// Admin parameters that require root (set via sudo / governance). A subnet
// owner cannot call these; they reach the broad proxies only as inert grants
// (the dispatch's `ensure_root` rejects a proxy's signed origin). Includes the
// two deprecated extrinsics that always error.
call_filter_group!(
    RootConfigCalls,
    [
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_default_take),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_tx_rate_limit),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_weights_set_rate_limit),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_max_timelocked_commits_per_hotkey),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_adjustment_interval),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_kappa),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_network_registration_allowed),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_target_registrations_per_interval),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_max_allowed_validators),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_max_registrations_per_block),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_subnet_owner_cut),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_total_issuance),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_lock_reduction_interval),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_rao_recycled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_stake_threshold),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_nominator_min_required_stake),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_tx_delegate_take_rate_limit),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_min_delegate_take),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_subtoken_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_commit_reveal_version),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_ck_burn),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_admin_freeze_window),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_owner_hparam_rate_limit),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_min_allowed_uids),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_min_non_immune_uids),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_max_mechanism_count),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_start_call_delay),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_coldkey_swap_announcement_delay),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_coldkey_swap_reannouncement_delay),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_subnet_emission_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_max_epochs_per_block),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_hashed_accounts_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_hashed_account_registration_deposit),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_tao_usd_price_oracle),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_gamma_enabled),
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_subnet_gamma_emission_whitelisted),
    ]
);

// Rotating a subnet owner key or releasing a hotkey changes who can control it.
// Only an unrestricted proxy may exercise those powers.
call_filter_group!(
    OwnerKeyCalls,
    [
        RuntimeCall::AdminUtils(AdminUtilsCall::sudo_set_sn_owner_hotkey),
        RuntimeCall::SubtensorModule(SubtensorCall::disassociate_hotkey),
    ]
);

// The oracle's TAO/USD price feed, which every gamma mint reads. Kept off every
// restricted proxy grant, as for Sudo (inventory-only, `Any` still reaches it).
call_filter_group!(
    TaoUsdPriceFeedCalls,
    [RuntimeCall::SubtensorModule(
        SubtensorCall::feed_tao_usd_price
    ),]
);

// ============================================================================
// Conditional, proxy-specific groups
//
// These carry amount / nested-call constraints, so they overlap the inventory
// groups above (e.g. `transfer_keep_alive` is also in `BalanceTransferCalls`).
// They are deliberately excluded from `AllCalls` to keep that a non-overlapping
// partition. Generating them with the same macro keeps the executable filter
// and the client-facing metadata in lockstep.
// ============================================================================

// `SmallTransfer`: amount-bounded balance and stake transfers.
call_filter_group!(SmallTransferCalls, [
    RuntimeCall::Balances(BalancesCall::transfer_keep_alive)
        where value < SMALL_TRANSFER_LIMIT,
    RuntimeCall::Balances(BalancesCall::transfer_allow_death)
        where value < SMALL_TRANSFER_LIMIT,
    RuntimeCall::SubtensorModule(SubtensorCall::transfer_stake)
        where alpha_amount < SMALL_ALPHA_TRANSFER_LIMIT,
    RuntimeCall::SubtensorModule(SubtensorCall::transfer_stake_and_hotkey)
        where alpha_amount < SMALL_ALPHA_TRANSFER_LIMIT,
    RuntimeCall::SubtensorModule(SubtensorCall::transfer_alpha)
        where amount < SMALL_ALPHA_TRANSFER_LIMIT,
]);

// `SudoUncheckedSetCode`: a single sudo call, only when it wraps
// `System::set_code`.
call_filter_group!(SudoSetCodeCalls, [
    RuntimeCall::Sudo(SudoCall::sudo_unchecked_weight)
        where nested(call) == RuntimeCall::System(SystemCall::set_code),
]);

// Full inventory of every runtime call, used only by the coverage test that
// checks it against `RuntimeCall` metadata. Nested in three blocks so the
// flattened tuple stays within the `CallFilterMetadata` tuple-impl arity;
// `call_infos()` recurses regardless.
// Infrastructure pallets granted wholesale to the broad proxies, excluding
// sudo, pallets that can move value indirectly, and wrapper pallets that
// re-dispatch a caller-supplied inner call on a freshly built origin
// (`MultisigCalls`: `as_multi_threshold_1` drops the proxy filter;
// `MevShieldStoreEncryptedCalls`: decrypt-and-dispatch drops the filter).
// Deferred approvals and protected-account creation also stay inventory-only:
// they grant future spending or permanently reserve registration deposits.
// Shared by the proxy policy in `mod.rs` and by the `WholesalePalletCalls`
// inventory below so the list lives in one place.
pub(super) type InfraCommonCalls = (
    SystemCalls,
    TimestampCalls,
    SeatsUnsignedCalls,
    UtilityCalls,
    PreimageCalls,
    SchedulerCalls,
    RestrictedProxyCalls,
    CommitmentCalls,
    CommitmentsAdminCalls,
    SafeModeCalls,
    DrandCalls,
    MevShieldCalls,
);

#[cfg(test)]
pub(super) type AllCalls = (
    WholesalePalletCalls,
    SubtensorSplitCalls,
    AdminUtilsSplitCalls,
    OrderBookSplitCalls,
);

// Silt: the order book, split into trading and cancelling.
#[cfg(test)]
type OrderBookSplitCalls = (OrderBookTradeCalls, OrderBookCancelCalls);

// Pallets every granting proxy grants in full.
#[cfg(test)]
type WholesalePalletCalls = (
    InfraCommonCalls,
    ProxyAnnouncementCalls,
    HashedAccountsCalls,
    HashedAccountChecks,
    SudoCalls,
    MultisigCalls,
    MevShieldStoreEncryptedCalls,
    ProtectedAccountCreationCalls,
    ContractsCalls,
    SeatBondCalls,
    NposCalls,
);

// Balances + pallet-subtensor, split by proxy membership.
#[cfg(test)]
type SubtensorSplitCalls = (
    BalanceTransferCalls,
    BalanceMaintenanceCalls,
    StakeManagementCalls,
    StakeTransferCalls,
    PowRegistrationCalls,
    BurnedRegistrationCalls,
    FaucetCalls,
    HotkeySwapCalls,
    ColdkeySwapCalls,
    ChildKeyCalls,
    GammaSpendCalls,
    GammaCreditCalls,
    GammaTransferCalls,
    GammaDepositAuthorityCalls,
    ServiceCalls,
    SubnetIdentityCalls,
    SubnetActivationCalls,
    LockCalls,
    SubtensorValueCalls,
    WeightCalls,
    NeuronServingCalls,
    MechWeightDelegateCalls,
    SubtensorCommonCalls,
    TaoUsdPriceFeedCalls,
);

// AdminUtils calls and deprecated owner-call shims, split for owner proxies.
#[cfg(test)]
type AdminUtilsSplitCalls = (SubnetManagementCalls, RootConfigCalls, OwnerKeyCalls);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RuntimeCall;
    use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
    use frame_support::traits::GetCallMetadata;
    use subtensor_runtime_common::{CallFilterMetadata, CallInfo};

    #[test]
    fn all_call_groups_cover_runtime_call_metadata() {
        let groups_call_infos = AllCalls::call_infos();
        let groups_call_names = call_names_from_group_infos(&groups_call_infos);
        let runtime_call_names = call_names_from_runtime_metadata();
        let duplicate_group_calls = duplicate_call_names(&groups_call_infos);

        let missing_from_groups = runtime_call_names
            .difference(&groups_call_names)
            .cloned()
            .collect::<Vec<_>>();
        let extra_in_groups = groups_call_names
            .difference(&runtime_call_names)
            .cloned()
            .collect::<Vec<_>>();

        assert!(
            missing_from_groups.is_empty()
                && extra_in_groups.is_empty()
                && duplicate_group_calls.is_empty(),
            "AllCalls inventory does not match RuntimeCall metadata.\n\
             call_infos: {}\n\
             runtime calls: {}\n\
             missing from AllCalls ({}):\n{}\n\
             extra in AllCalls ({}):\n{}\n\
             duplicates in AllCalls ({}):\n{}",
            groups_call_names.len(),
            runtime_call_names.len(),
            missing_from_groups.len(),
            format_call_list(&missing_from_groups),
            extra_in_groups.len(),
            format_call_list(&extra_in_groups),
            duplicate_group_calls.len(),
            format_call_list(&duplicate_group_calls),
        );
    }

    fn call_names_from_group_infos(call_infos: &[CallInfo]) -> BTreeSet<String> {
        call_infos.iter().map(format_call_info).collect()
    }

    fn call_names_from_runtime_metadata() -> BTreeSet<String> {
        RuntimeCall::get_module_names()
            .iter()
            .flat_map(|module| {
                RuntimeCall::get_call_names(module)
                    .iter()
                    .map(move |call| format!("{}::{}", module, call))
            })
            .collect()
    }

    fn duplicate_call_names(call_infos: &[CallInfo]) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut duplicates = Vec::new();

        for call_info in call_infos {
            let call_name = format_call_info(call_info);
            if !seen.insert(call_name.clone()) {
                duplicates.push(call_name);
            }
        }

        duplicates
    }

    fn format_call_info(call_info: &CallInfo) -> String {
        format!(
            "{}::{}",
            String::from_utf8_lossy(&call_info.pallet_name),
            String::from_utf8_lossy(&call_info.call_name)
        )
    }

    fn format_call_list(calls: &[String]) -> String {
        if calls.is_empty() {
            return "  <none>".into();
        }

        calls
            .iter()
            .map(|call| format!("  {}", call))
            .collect::<Vec<_>>()
            .join("\n")
    }
}
