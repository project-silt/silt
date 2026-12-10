mod call_groups;

use alloc::{format, vec::Vec};

use call_groups::*;
use frame_support::traits::{Contains, InstanceFilter};
use subtensor_runtime_common::{
    CallFilterMetadata, FilterMode, ProxyFilterInfo, ProxyType, ProxyTypeInfo,
};

use crate::RuntimeCall;

// ============================================================================
// Per-proxy allow-lists
//
// Each proxy type's permission set is an *additive* union of whole call groups
// from `call_groups`. A call a proxy does not list is denied. `Any` allows
// everything; the deprecated proxies allow nothing.
//
// `Contains` for a tuple is logical OR (any member matches), so these aliases
// read as "allow if the call is in any of these groups".
// ============================================================================

/// Admin-utils configuration granted to broad proxies. Root-only
/// (`RootConfigCalls`) calls are still inert (they need `ensure_root`).
/// Owner-key rotation is **not** inert: `sudo_set_sn_owner_hotkey` is
/// owner-or-root, so `OwnerKeyCalls` stays inventory-only.
type AdminAll = (SubnetManagementCalls, RootConfigCalls);

/// `Transfer`: liquid value movement.
type TransferAllowed = (BalanceTransferCalls, StakeTransferCalls, GammaTransferCalls);

/// `Staking`: stake position management, and withdrawing order-book offers.
type StakingAllowed = (StakeManagementCalls, OrderBookCancelCalls);

/// `Trading`: the order book (Silt). Trading at a price the delegate picks can hand value
/// to the counterparty, so this is its own grant.
type TradingAllowed = (OrderBookTradeCalls, OrderBookCancelCalls);

/// `Lock`: stake conviction-lock management and nothing else.
type LockAllowed = LockCalls;

/// `Registration`: acquire a slot (POW or by burn).
type RegistrationAllowed = (PowRegistrationCalls, BurnedRegistrationCalls);

/// `Owner`: run a subnet you own — subnet identity plus the owner-settable
/// admin config. Excludes root-only admin (it can't pass `ensure_root`) and
/// owner-key rotation.
type OwnerAllowed = (SubnetIdentityCalls, SubnetManagementCalls);

/// `Weights`: submit weights for the real hotkey and nothing else. The
/// least-privilege grant for a third-party weight setter: it cannot re-point
/// the axon, so it cannot redirect where the subnet reaches or
/// pays the neuron.
type WeightsAllowed = WeightCalls;

/// `Validate`: run a validator hotkey from an operations key. Weights, axon /
/// prometheus serving, and commitments. No stake, no
/// transfers, no key rotation, no child keys, no take changes, no wrappers
/// (`Utility`, `Proxy`, `Multisig`), so the delegate can never move or lock the
/// real's TAO or alpha. Carries forward `ProxyType::Validate` from PR #2543
/// (ppolewicz) and PR #3041 (cisterciansis).
type ValidateAllowed = (WeightCalls, NeuronServingCalls, CommitmentCalls);

/// `NonTransfer`: excludes liquid value movement, coldkey swaps, sudo,
/// Contracts calls that can move value indirectly, Multisig
/// wrappers (they re-dispatch on a fresh origin that drops this filter),
/// `MevShield::store_encrypted` (decrypt-and-dispatch drops the filter),
/// owner-key rotation, protected-account creation,
/// crediting gamma to a coldkey's balance or deposit, lifting a gamma
/// deposit's daily spend cap, or listing a service, and gamma spending (only `Any`).
/// Sudo is excluded because a sudo-key principal would otherwise hand the
/// delegate root, including forced transfers.
/// `SudoCalls` and `TaoUsdPriceFeedCalls` are inventory-only: no restricted
/// proxy grants them.
type NonTransferAllowed = (
    InfraCommonCalls,
    AdminAll,
    StakeManagementCalls,
    OrderBookCancelCalls,
    PowRegistrationCalls,
    BurnedRegistrationCalls,
    FaucetCalls,
    HotkeySwapCalls,
    ChildKeyCalls,
    SubnetIdentityCalls,
    SubnetActivationCalls,
    LockCalls,
    SubtensorValueCalls,
    WeightCalls,
    NeuronServingCalls,
    SubtensorCommonCalls,
);

/// `NonFungible`: nothing that moves, locks, burns or spends TAO/alpha, no key
/// swaps, no sudo, no Multisig wrappers (fresh-origin re-dispatch), no
/// `store_encrypted`, protected-account creation, and no owner-key rotation.
type NonFungibleAllowed = (
    InfraCommonCalls,
    AdminAll,
    PowRegistrationCalls,
    FaucetCalls,
    ChildKeyCalls,
    SubnetIdentityCalls,
    SubnetActivationCalls,
    WeightCalls,
    NeuronServingCalls,
    SubtensorCommonCalls,
);

/// `NonCritical`: day-to-day operations including value movement, but no sudo,
/// burned registration, coldkey swaps,
/// Multisig wrappers, `store_encrypted`, owner-key rotation,
/// protected-account creation, or gamma spending (only `Any`).
type NonCriticalAllowed = (
    InfraCommonCalls,
    ContractsCalls,
    AdminAll,
    BalanceTransferCalls,
    BalanceMaintenanceCalls,
    StakeManagementCalls,
    StakeTransferCalls,
    PowRegistrationCalls,
    FaucetCalls,
    HotkeySwapCalls,
    ChildKeyCalls,
    SubnetIdentityCalls,
    SubnetActivationCalls,
    LockCalls,
    SubtensorValueCalls,
    WeightCalls,
    NeuronServingCalls,
    GammaCreditCalls,
    GammaTransferCalls,
    GammaDepositAuthorityCalls,
    ServiceCalls,
    SubtensorCommonCalls,
    OrderBookTradeCalls,
    OrderBookCancelCalls,
);

fn supports_recipient_guards(proxy_type: &ProxyType) -> bool {
    // Hotkey-operation grants cannot move funds and deliberately exclude wrappers.
    !proxy_type.is_deprecated() && !matches!(proxy_type, ProxyType::Validate | ProxyType::Weights)
}

pub(crate) fn proxy_type_filter(proxy_type: &ProxyType, call: &RuntimeCall) -> bool {
    if supports_recipient_guards(proxy_type) && RecipientGuardCalls::contains(call) {
        return true;
    }
    match proxy_type {
        ProxyType::Any => true,
        ProxyType::Owner => OwnerAllowed::contains(call),
        ProxyType::NonCritical => NonCriticalAllowed::contains(call),
        ProxyType::NonTransfer => NonTransferAllowed::contains(call),
        ProxyType::NonFungible => NonFungibleAllowed::contains(call),
        ProxyType::Staking => StakingAllowed::contains(call),
        ProxyType::Registration => RegistrationAllowed::contains(call),
        ProxyType::Transfer => TransferAllowed::contains(call),
        ProxyType::SmallTransfer => SmallTransferCalls::contains(call),
        ProxyType::ChildKeys => ChildKeyCalls::contains(call),
        ProxyType::SwapHotkey => HotkeySwapCalls::contains(call),
        ProxyType::Validate => ValidateAllowed::contains(call),
        ProxyType::Weights => WeightsAllowed::contains(call),
        ProxyType::Lock => LockAllowed::contains(call),
        ProxyType::Trading => TradingAllowed::contains(call),
        ProxyType::SudoUncheckedSetCode => SudoSetCodeCalls::contains(call),
        ProxyType::Triumvirate
        | ProxyType::Senate
        | ProxyType::Governance
        | ProxyType::RootWeights
        | ProxyType::GammaSpend
        // Silt: leasing, root claims and baskets were removed.
        | ProxyType::SubnetLeaseBeneficiary
        | ProxyType::RootClaim
        | ProxyType::BasketTrading => false,
    }
}

impl InstanceFilter<RuntimeCall> for ProxyType {
    fn filter(&self, call: &RuntimeCall) -> bool {
        proxy_type_filter(self, call)
    }

    fn is_superset(&self, other: &Self) -> bool {
        match (self, other) {
            (x, y) if x == y => true,
            (ProxyType::Any, _) => true,
            (_, ProxyType::Any) => false,
            // Keep this positive list explicit. A future proxy type that can
            // move value must not become addable through `NonTransfer` by
            // default. `SudoUncheckedSetCode` is not listed: `NonTransfer`
            // no longer reaches Sudo.
            (
                ProxyType::NonTransfer,
                ProxyType::Owner
                | ProxyType::Senate
                | ProxyType::NonFungible
                | ProxyType::Triumvirate
                | ProxyType::Governance
                | ProxyType::Staking
                | ProxyType::Registration
                | ProxyType::RootWeights
                | ProxyType::ChildKeys
                | ProxyType::SwapHotkey
                | ProxyType::Validate
                | ProxyType::Weights
                | ProxyType::Lock,
            ) => true,
            (ProxyType::Transfer, ProxyType::SmallTransfer) => true,
            (ProxyType::Validate, ProxyType::Weights) => true,
            _ => false,
        }
    }
}

// ============================================================================
// Runtime API metadata
//
// The client-facing allowlist view is derived from the same call groups the
// filter uses, so the two cannot drift.
// ============================================================================

/// The filter mode (allow-all or an explicit allowlist) for one proxy type.
fn proxy_filter_mode(proxy_type: ProxyType) -> FilterMode {
    let mut mode = match proxy_type {
        ProxyType::Any => FilterMode::AllowAll,
        ProxyType::Owner => FilterMode::Allow(OwnerAllowed::call_infos()),
        ProxyType::NonCritical => FilterMode::Allow(NonCriticalAllowed::call_infos()),
        ProxyType::NonTransfer => FilterMode::Allow(NonTransferAllowed::call_infos()),
        ProxyType::NonFungible => FilterMode::Allow(NonFungibleAllowed::call_infos()),
        ProxyType::Staking => FilterMode::Allow(StakingAllowed::call_infos()),
        ProxyType::Registration => FilterMode::Allow(RegistrationAllowed::call_infos()),
        ProxyType::Transfer => FilterMode::Allow(TransferAllowed::call_infos()),
        ProxyType::SmallTransfer => FilterMode::Allow(SmallTransferCalls::call_infos()),
        ProxyType::ChildKeys => FilterMode::Allow(ChildKeyCalls::call_infos()),
        ProxyType::SwapHotkey => FilterMode::Allow(HotkeySwapCalls::call_infos()),
        ProxyType::Validate => FilterMode::Allow(ValidateAllowed::call_infos()),
        ProxyType::Weights => FilterMode::Allow(WeightsAllowed::call_infos()),
        ProxyType::Lock => FilterMode::Allow(LockAllowed::call_infos()),
        ProxyType::Trading => FilterMode::Allow(TradingAllowed::call_infos()),
        ProxyType::SudoUncheckedSetCode => FilterMode::Allow(SudoSetCodeCalls::call_infos()),
        ProxyType::Triumvirate
        | ProxyType::Senate
        | ProxyType::Governance
        | ProxyType::RootWeights
        | ProxyType::GammaSpend
        | ProxyType::SubnetLeaseBeneficiary
        | ProxyType::RootClaim
        | ProxyType::BasketTrading => FilterMode::Allow(Vec::new()),
    };
    if supports_recipient_guards(&proxy_type)
        && let FilterMode::Allow(ref mut calls) = mode
    {
        for call in RecipientGuardCalls::call_infos() {
            if !calls.contains(&call) {
                calls.push(call);
            }
        }
    }
    mode
}

/// Every proxy type with its on-chain index and deprecation flag.
pub fn get_all_proxy_type_infos() -> Vec<ProxyTypeInfo> {
    (0u8..=u8::MAX)
        .filter_map(|index| {
            ProxyType::try_from(index)
                .ok()
                .map(|proxy_type| ProxyTypeInfo {
                    name: format!("{:?}", proxy_type).into_bytes(),
                    index,
                    deprecated: proxy_type.is_deprecated(),
                })
        })
        .collect()
}

/// Filter metadata for the requested proxy types (all of them when `None`).
pub fn get_proxy_filters(proxy_types: Option<Vec<u8>>) -> Vec<ProxyFilterInfo> {
    (0u8..=u8::MAX)
        .filter_map(|index| {
            ProxyType::try_from(index)
                .ok()
                .map(|proxy_type| (index, proxy_type))
        })
        .filter(|(index, _)| {
            proxy_types
                .as_ref()
                .is_none_or(|selected| selected.contains(index))
        })
        .map(|(index, proxy_type)| ProxyFilterInfo {
            proxy_type: index,
            name: format!("{:?}", proxy_type).into_bytes(),
            deprecated: proxy_type.is_deprecated(),
            filter_mode: proxy_filter_mode(proxy_type),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use alloc::{
        collections::BTreeSet,
        string::{String, ToString},
        vec,
    };
    use frame_support::traits::GetCallMetadata;
    use subtensor_runtime_common::CallInfo;

    fn call_name(info: &CallInfo) -> String {
        format!(
            "{}::{}",
            String::from_utf8_lossy(&info.pallet_name),
            String::from_utf8_lossy(&info.call_name)
        )
    }

    /// All `pallet::call` names in the runtime, straight from `RuntimeCall`
    /// metadata.
    fn all_runtime_calls() -> BTreeSet<String> {
        RuntimeCall::get_module_names()
            .iter()
            .flat_map(|module| {
                RuntimeCall::get_call_names(module)
                    .iter()
                    .map(move |call| format!("{}::{}", module, call))
            })
            .collect()
    }

    fn group_calls<G: CallFilterMetadata>() -> BTreeSet<String> {
        G::call_infos().iter().map(call_name).collect()
    }

    /// The set of calls a proxy type allows, taken from its metadata view.
    fn allowed_calls(proxy_type: ProxyType) -> BTreeSet<String> {
        match proxy_filter_mode(proxy_type) {
            FilterMode::AllowAll => all_runtime_calls(),
            FilterMode::Allow(infos) => infos.iter().map(call_name).collect(),
        }
    }

    fn expected_calls(calls: &[&str]) -> BTreeSet<String> {
        calls.iter().copied().map(str::to_string).collect()
    }

    fn expected(calls: &[&str]) -> BTreeSet<String> {
        calls
            .iter()
            .copied()
            .chain([
                "HashedAccounts::check_registration_deposit",
                "HashedAccounts::check_registered",
                "HashedAccounts::check_derived",
                "Utility::batch_all",
            ])
            .map(str::to_string)
            .collect()
    }

    fn all_proxy_types() -> Vec<ProxyType> {
        (0u8..=u8::MAX)
            .filter_map(|index| ProxyType::try_from(index).ok())
            .collect()
    }

    #[test]
    fn any_allows_everything_and_deprecated_allow_nothing() {
        assert_eq!(allowed_calls(ProxyType::Any), all_runtime_calls());
        for deprecated in [
            ProxyType::Triumvirate,
            ProxyType::Senate,
            ProxyType::Governance,
            ProxyType::RootWeights,
            ProxyType::GammaSpend,
            ProxyType::SubnetLeaseBeneficiary,
            ProxyType::RootClaim,
            ProxyType::BasketTrading,
        ] {
            assert!(allowed_calls(deprecated).is_empty());
        }
    }

    // Broad proxies are specified subtractively here (all calls minus a few
    // denied groups) and checked against the additive composition in the filter.
    // Because the inventory groups partition every runtime call, the two must
    // agree exactly; a missing or extra group in the filter shows up as a diff.
    #[test]
    fn non_transfer_excludes_transfers_coldkey_swaps_sudo_and_indirect_value_pallets() {
        let denied = &(&group_calls::<BalanceTransferCalls>()
            | &group_calls::<BalanceMaintenanceCalls>())
            | &(&group_calls::<StakeTransferCalls>() | &group_calls::<ColdkeySwapCalls>());
        let denied = &denied | &group_calls::<ContractsCalls>();
        let denied = &denied | &group_calls::<(SudoCalls, MultisigCalls)>();
        let denied = &denied
            | &group_calls::<(
                GammaSpendCalls,
                GammaCreditCalls,
                GammaTransferCalls,
                GammaDepositAuthorityCalls,
                ServiceCalls,
            )>();
        let denied = &denied | &group_calls::<ProxyAnnouncementCalls>();
        let denied = &denied
            | &group_calls::<(
                MevShieldStoreEncryptedCalls,
                OwnerKeyCalls,
                HashedAccountsCalls,
                ProtectedAccountCreationCalls,
                MechWeightDelegateCalls,
                SeatBondCalls,
                NposCalls,
            )>();
        let denied = &denied | &group_calls::<TaoUsdPriceFeedCalls>();
        // Silt: trading on the order book can move value; cancelling an offer stays.
        let denied = &denied | &group_calls::<OrderBookTradeCalls>();
        assert_eq!(
            allowed_calls(ProxyType::NonTransfer),
            &all_runtime_calls() - &denied
        );
    }

    #[test]
    fn non_fungible_is_everything_but_value_movement_key_swaps_and_sudo() {
        let denied = &(&(&group_calls::<BalanceTransferCalls>()
            | &group_calls::<BalanceMaintenanceCalls>())
            | &(&group_calls::<StakeManagementCalls>() | &group_calls::<StakeTransferCalls>()))
            | &(&group_calls::<BurnedRegistrationCalls>()
                | &(&group_calls::<HotkeySwapCalls>() | &group_calls::<ColdkeySwapCalls>()));
        let denied = &denied | &group_calls::<ContractsCalls>();
        let denied = &denied | &group_calls::<(LockCalls, SubtensorValueCalls, SudoCalls)>();
        let denied = &denied | &group_calls::<MultisigCalls>();
        let denied = &denied
            | &group_calls::<(
                GammaSpendCalls,
                GammaCreditCalls,
                GammaTransferCalls,
                GammaDepositAuthorityCalls,
                ServiceCalls,
            )>();
        let denied = &denied | &group_calls::<ProxyAnnouncementCalls>();
        let denied = &denied
            | &group_calls::<(
                MevShieldStoreEncryptedCalls,
                OwnerKeyCalls,
                HashedAccountsCalls,
                ProtectedAccountCreationCalls,
                MechWeightDelegateCalls,
                SeatBondCalls,
                NposCalls,
            )>();
        let denied = &denied | &group_calls::<TaoUsdPriceFeedCalls>();
        let denied = &denied | &group_calls::<(OrderBookTradeCalls, OrderBookCancelCalls)>();
        assert_eq!(
            allowed_calls(ProxyType::NonFungible),
            &all_runtime_calls() - &denied
        );
    }

    /// Executable-filter proof (the pallet mock allows everything, so this must live in
    /// the runtime): `NonFungible` cannot dispatch the calls that spend, lock or destroy the
    /// principal's TAO/alpha, neither `NonTransfer` nor `NonFungible` can reach Sudo, and
    /// ordinary non-fungible operations still pass. Sudo-capable value-moving delegation
    /// also stays refused through the metadata the runtime API advertises.
    #[test]
    fn non_fungible_cannot_move_value_and_no_non_financial_proxy_reaches_sudo() {
        use subtensor_runtime_common::{AccountId, AlphaBalance, NetUid, TaoBalance};

        let hotkey = AccountId::new([7; 32]);
        let netuid = NetUid::from(1);
        let value_calls = [
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::stake_alpha {
                hotkey: hotkey.clone(),
                netuid,
                amount: AlphaBalance::from(1),
            }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::lock_stake {
                hotkey: hotkey.clone(),
                netuid,
                amount: AlphaBalance::from(1),
            }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::move_lock {
                destination_hotkey: hotkey.clone(),
                netuid,
            }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_perpetual_lock {
                netuid,
                enabled: true,
            }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::recycle_alpha {
                hotkey: hotkey.clone(),
                amount: AlphaBalance::from(1),
                netuid,
            }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::burn_alpha {
                hotkey: hotkey.clone(),
                amount: AlphaBalance::from(1),
                netuid,
            }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::register_network {
                hotkey: hotkey.clone(),
            }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::register_network_with_identity {
                hotkey: hotkey.clone(),
                identity: None,
            }),
        ];
        let sudo_calls = [
            RuntimeCall::Sudo(pallet_sudo::Call::sudo {
                call: alloc::boxed::Box::new(RuntimeCall::Balances(
                    pallet_balances::Call::force_transfer {
                        source: hotkey.clone().into(),
                        dest: hotkey.clone().into(),
                        value: TaoBalance::from(1),
                    },
                )),
            }),
            RuntimeCall::Sudo(pallet_sudo::Call::set_key {
                new: hotkey.clone().into(),
            }),
        ];
        let non_fungible_calls = [
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_weights {
                netuid,
                dests: vec![0],
                weights: vec![1],
                version_key: 0,
            }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::serve_axon {
                netuid,
                version: 1,
                ip: 1,
                port: 1,
                ip_type: 4,
                protocol: 0,
                placeholder1: 0,
                placeholder2: 0,
            }),
            RuntimeCall::SubtensorModule(pallet_subtensor::Call::set_reject_locked_alpha {
                enabled: true,
            }),
        ];

        for call in &value_calls {
            let name = call.get_call_metadata().function_name;
            assert!(
                !ProxyType::NonFungible.filter(call),
                "NonFungible must not dispatch {name}"
            );
            assert!(
                ProxyType::NonTransfer.filter(call),
                "NonTransfer keeps {name}"
            );
            assert!(
                ProxyType::NonCritical.filter(call),
                "NonCritical keeps {name}"
            );
        }
        for call in &sudo_calls {
            let name = call.get_call_metadata().function_name;
            for proxy_type in [
                ProxyType::NonTransfer,
                ProxyType::NonFungible,
                ProxyType::NonCritical,
            ] {
                assert!(
                    !proxy_type.filter(call),
                    "{proxy_type:?} must not dispatch Sudo::{name}"
                );
            }
            assert!(ProxyType::Any.filter(call));
        }
        for call in &non_fungible_calls {
            let name = call.get_call_metadata().function_name;
            assert!(
                ProxyType::NonFungible.filter(call),
                "NonFungible still dispatches {name}"
            );
        }

        // The advertised allowlist agrees with the executable filter.
        for proxy_type in [ProxyType::NonTransfer, ProxyType::NonFungible] {
            let advertised = allowed_calls(proxy_type);
            for call in value_calls.iter().chain(sudo_calls.iter()) {
                let metadata = call.get_call_metadata();
                let name = format!("{}::{}", metadata.pallet_name, metadata.function_name);
                assert_eq!(
                    advertised.contains(&name),
                    proxy_type.filter(call),
                    "{name}"
                );
            }
        }
    }

    /// A `NonTransfer` delegate must not be able to lift the daily spend cap
    /// that limits what a gamma deposit's hotkey may spend.
    // PROTECTED_REGRESSION: non transfer cannot grant itself gamma spending authority; changes require explicit human approval.
    #[test]
    fn non_transfer_cannot_grant_itself_gamma_spending_authority() {
        use subtensor_runtime_common::{AccountId, NetUid};

        let hotkey = AccountId::new([7; 32]);
        let authority_changes = [RuntimeCall::SubtensorModule(
            pallet_subtensor::Call::set_gamma_deposit_daily_spend_cap {
                hotkey,
                netuid: NetUid::from(1),
                daily_spend_cap: None,
            },
        )];

        for call in &authority_changes {
            let metadata = call.get_call_metadata();
            let name = format!("{}::{}", metadata.pallet_name, metadata.function_name);
            assert!(GammaDepositAuthorityCalls::contains(call));
            assert!(
                !ProxyType::NonTransfer.filter(call),
                "NonTransfer must not dispatch {name}"
            );
            assert!(!allowed_calls(ProxyType::NonTransfer).contains(&name));
            assert!(
                ProxyType::NonCritical.filter(call),
                "NonCritical keeps {name}"
            );
        }
    }

    /// Multisig wrappers re-dispatch the inner call on a fresh `Signed(multisig)`
    /// origin that does not carry the proxy filter. Restricted proxies must not
    /// reach them; `Any` still can.
    #[test]
    fn restricted_proxies_cannot_reach_multisig_wrappers() {
        use subtensor_runtime_common::AccountId;

        let other = AccountId::new([3; 32]);
        let inner = RuntimeCall::System(frame_system::Call::remark { remark: vec![] });
        let wrappers = [
            RuntimeCall::Multisig(pallet_multisig::Call::as_multi_threshold_1 {
                other_signatories: vec![other.clone()],
                call: alloc::boxed::Box::new(inner.clone()),
            }),
            RuntimeCall::Multisig(pallet_multisig::Call::as_multi {
                threshold: 2,
                other_signatories: vec![other.clone()],
                maybe_timepoint: None,
                call: alloc::boxed::Box::new(inner.clone()),
                max_weight: frame_support::weights::Weight::from_parts(1, 1),
            }),
            RuntimeCall::Multisig(pallet_multisig::Call::as_multi_threshold_1_safe {
                other_signatories: vec![other.clone()],
                call: alloc::boxed::Box::new(inner.clone()),
            }),
            RuntimeCall::Multisig(pallet_multisig::Call::as_multi_safe {
                threshold: 2,
                other_signatories: vec![other],
                maybe_timepoint: None,
                call: alloc::boxed::Box::new(inner),
                max_weight: frame_support::weights::Weight::from_parts(1, 1),
            }),
        ];
        for call in &wrappers {
            let name = call.get_call_metadata().function_name;
            for proxy_type in [
                ProxyType::NonTransfer,
                ProxyType::NonFungible,
                ProxyType::NonCritical,
            ] {
                assert!(
                    !proxy_type.filter(call),
                    "{proxy_type:?} must not dispatch Multisig::{name}"
                );
            }
            assert!(ProxyType::Any.filter(call));
        }
    }

    #[test]
    fn safe_derivative_and_pure_calls_retain_ordinary_proxy_policy() {
        use alloc::boxed::Box;
        let calls = [
            RuntimeCall::Utility(pallet_subtensor_utility::Call::as_safe_derivative {
                index: 0,
                call: Box::new(RuntimeCall::System(frame_system::Call::remark {
                    remark: vec![],
                })),
            }),
            RuntimeCall::Proxy(pallet_subtensor_proxy::Call::create_safe_pure {
                proxy_type: ProxyType::Any,
                delay: 0,
                index: 0,
            }),
            RuntimeCall::Proxy(pallet_subtensor_proxy::Call::kill_safe_pure {
                spawner: subtensor_runtime_common::AccountId::new([1; 32]).into(),
                proxy_type: ProxyType::Any,
                index: 0,
                height: 1,
                ext_index: 0,
            }),
        ];
        for call in calls {
            let metadata = call.get_call_metadata();
            let name = format!("{}::{}", metadata.pallet_name, metadata.function_name);
            for proxy_type in all_proxy_types() {
                let expected = matches!(
                    proxy_type,
                    ProxyType::Any
                        | ProxyType::NonTransfer
                        | ProxyType::NonFungible
                        | ProxyType::NonCritical
                );
                assert_eq!(proxy_type.filter(&call), expected, "{proxy_type:?}: {name}");
                assert_eq!(allowed_calls(proxy_type).contains(&name), expected);
            }
        }
    }

    #[test]
    fn non_critical_is_everything_but_sudo_and_critical_ops() {
        let denied = &(&group_calls::<SudoCalls>() | &group_calls::<BurnedRegistrationCalls>())
            | &group_calls::<ColdkeySwapCalls>();
        let denied = &denied | &group_calls::<MultisigCalls>();
        let denied = &denied | &group_calls::<GammaSpendCalls>();
        let denied = &denied | &group_calls::<ProxyAnnouncementCalls>();
        let denied = &denied
            | &group_calls::<(
                MevShieldStoreEncryptedCalls,
                OwnerKeyCalls,
                HashedAccountsCalls,
                ProtectedAccountCreationCalls,
                MechWeightDelegateCalls,
                SeatBondCalls,
                NposCalls,
            )>();
        let denied = &denied | &group_calls::<TaoUsdPriceFeedCalls>();
        assert_eq!(
            allowed_calls(ProxyType::NonCritical),
            &all_runtime_calls() - &denied
        );
    }

    #[test]
    fn indirect_value_calls_match_proxy_permissions_and_runtime_api_metadata() {
        use frame_support::weights::Weight;
        use subtensor_runtime_common::{AccountId, TaoBalance};

        let dest = AccountId::new([2; 32]);
        let calls = [RuntimeCall::Contracts(pallet_contracts::Call::call {
            dest: dest.clone().into(),
            value: TaoBalance::from(1),
            gas_limit: Weight::from_parts(100_000, 0),
            storage_deposit_limit: None,
            data: vec![],
        })];

        for proxy_type in [
            ProxyType::Any,
            ProxyType::NonCritical,
            ProxyType::NonTransfer,
            ProxyType::NonFungible,
        ] {
            // This is the metadata provider exposed by ProxyFilterRuntimeApi.
            let infos = get_proxy_filters(Some(vec![proxy_type as u8]));
            assert_eq!(infos.len(), 1);
            let info = infos.first().unwrap();
            assert_eq!(info.proxy_type, proxy_type as u8);
            for call in &calls {
                let metadata = call.get_call_metadata();
                let expected = match proxy_type {
                    ProxyType::Any => true,
                    ProxyType::NonCritical => true,
                    ProxyType::NonTransfer | ProxyType::NonFungible => false,
                    _ => false,
                };
                let executable = proxy_type.filter(call);
                let advertised = match &info.filter_mode {
                    FilterMode::AllowAll => true,
                    FilterMode::Allow(allowed) => allowed.iter().any(|info| {
                        info.pallet_name == metadata.pallet_name.as_bytes()
                            && info.call_name == metadata.function_name.as_bytes()
                    }),
                };
                assert_eq!(
                    executable, expected,
                    "{proxy_type:?}: {}::{} executable filter",
                    metadata.pallet_name, metadata.function_name,
                );
                assert_eq!(
                    advertised, executable,
                    "{proxy_type:?}: {}::{} runtime API metadata",
                    metadata.pallet_name, metadata.function_name,
                );
            }
        }
    }

    #[test]
    fn superset_relations_match_allowed_call_sets() {
        let proxy_types = all_proxy_types();
        let mut violations = Vec::new();

        for parent in &proxy_types {
            let parent_calls = allowed_calls(*parent);
            for child in &proxy_types {
                if !parent.is_superset(child) {
                    continue;
                }

                let child_calls = allowed_calls(*child);
                let missing = child_calls
                    .difference(&parent_calls)
                    .cloned()
                    .collect::<Vec<_>>();

                if !missing.is_empty() {
                    violations.push(format!(
                        "{:?}.is_superset({:?}) is missing:\n{}",
                        parent,
                        child,
                        missing
                            .iter()
                            .map(|call| format!("  {}", call))
                            .collect::<Vec<_>>()
                            .join("\n")
                    ));
                }
            }
        }

        assert!(
            violations.is_empty(),
            "is_superset claims proxy permissions that the parent filter does not allow:\n{}",
            violations.join("\n\n")
        );
    }

    #[test]
    fn non_transfer_superset_is_explicit_allowlist() {
        let actual = all_proxy_types()
            .into_iter()
            .filter(|proxy_type| ProxyType::NonTransfer.is_superset(proxy_type))
            .collect::<BTreeSet<_>>();
        let expected = [
            ProxyType::Owner,
            ProxyType::NonTransfer,
            ProxyType::Senate,
            ProxyType::NonFungible,
            ProxyType::Triumvirate,
            ProxyType::Governance,
            ProxyType::Staking,
            ProxyType::Registration,
            ProxyType::RootWeights,
            ProxyType::ChildKeys,
            ProxyType::SwapHotkey,
            ProxyType::Validate,
            ProxyType::Weights,
            ProxyType::Lock,
        ]
        .into_iter()
        .collect::<BTreeSet<_>>();

        assert_eq!(actual, expected);
    }

    /// `Weights` sits strictly inside `Validate`, and `NonTransfer` covers both.
    /// `is_superset` governs onward `add_proxy` grants: only `Any` and
    /// `NonTransfer` can actually hand out either type, since neither `Validate`
    /// nor `Weights` reaches `Proxy::add_proxy`; the `Validate` ⊇ `Weights` arm
    /// records the call-set containment.
    #[test]
    fn validate_and_weights_superset_ordering() {
        let supersets = |child: ProxyType| {
            all_proxy_types()
                .into_iter()
                .filter(|parent| parent.is_superset(&child))
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            supersets(ProxyType::Weights),
            [
                ProxyType::Any,
                ProxyType::NonTransfer,
                ProxyType::Validate,
                ProxyType::Weights,
            ]
            .into_iter()
            .collect::<BTreeSet<_>>()
        );
        assert_eq!(
            supersets(ProxyType::Validate),
            [ProxyType::Any, ProxyType::NonTransfer, ProxyType::Validate]
                .into_iter()
                .collect::<BTreeSet<_>>()
        );
        assert!(!ProxyType::Weights.is_superset(&ProxyType::Validate));
        assert!(allowed_calls(ProxyType::Weights).is_subset(&allowed_calls(ProxyType::Validate)));
        assert!(allowed_calls(ProxyType::Validate).len() > allowed_calls(ProxyType::Weights).len());
    }

    #[test]
    fn owner_allows_only_owner_settable_config() {
        let owner = allowed_calls(ProxyType::Owner);
        // Owner-settable subnet params + subnet identity.
        assert!(owner.contains("AdminUtils::sudo_set_serving_rate_limit"));
        assert!(owner.contains("AdminUtils::sudo_set_max_difficulty"));
        assert!(owner.contains("AdminUtils::sudo_set_min_difficulty"));
        assert!(owner.contains("AdminUtils::sudo_set_difficulty"));
        assert!(owner.contains("AdminUtils::sudo_set_network_pow_registration_allowed"));
        assert!(owner.contains("SubtensorModule::set_subnet_identity"));
        // Canonical owner-or-root tempo control lives in AdminUtils; deprecated
        // Subtensor entry points remain available for encoded-call compatibility.
        assert!(owner.contains("AdminUtils::sudo_set_tempo"));
        assert!(owner.contains("AdminUtils::sudo_set_activity_cutoff_factor"));
        assert!(owner.contains("SubtensorModule::set_tempo"));
        assert!(owner.contains("SubtensorModule::set_activity_cutoff_factor"));
        // Root-only admin is not owner-settable (gated by `ensure_root`).
        assert!(!owner.contains("AdminUtils::sudo_set_kappa"));
        assert!(!owner.contains("AdminUtils::sudo_set_total_issuance"));
        assert!(!owner.contains("AdminUtils::swap_authorities"));
        // Never owner-key rotation.
        assert!(!owner.contains("AdminUtils::sudo_set_sn_owner_hotkey"));
        // Exactly subnet identity plus the owner-settable management config.
        let expected =
            &group_calls::<SubnetIdentityCalls>() | &group_calls::<SubnetManagementCalls>();
        assert_eq!(owner, &expected | &group_calls::<RecipientGuardCalls>());
    }

    #[test]
    fn narrow_proxies_have_exact_allow_lists() {
        assert_eq!(
            allowed_calls(ProxyType::Transfer),
            expected(&[
                "Balances::transfer_keep_alive",
                "Balances::transfer_allow_death",
                "Balances::transfer_all",
                "SubtensorModule::transfer_stake",
                "SubtensorModule::transfer_stake_and_hotkey",
                "SubtensorModule::transfer_gamma",
                "SubtensorModule::transfer_alpha",
            ])
        );
        assert_eq!(
            allowed_calls(ProxyType::SmallTransfer),
            expected(&[
                "Balances::transfer_keep_alive",
                "Balances::transfer_allow_death",
                "SubtensorModule::transfer_stake",
                "SubtensorModule::transfer_stake_and_hotkey",
                "SubtensorModule::transfer_alpha",
            ])
        );
        assert_eq!(
            allowed_calls(ProxyType::Staking),
            expected(&[
                "SubtensorModule::stake_alpha",
                "SubtensorModule::unstake_alpha",
                "SubtensorModule::move_stake",
                "OrderBook::cancel_offer",
            ])
        );
        assert_eq!(
            allowed_calls(ProxyType::Trading),
            expected(&[
                "OrderBook::place_offer",
                "OrderBook::update_offer",
                "OrderBook::cancel_offer",
            ])
        );
        assert_eq!(
            allowed_calls(ProxyType::Lock),
            expected(&[
                "SubtensorModule::lock_stake",
                "SubtensorModule::move_lock",
                "SubtensorModule::set_perpetual_lock",
            ])
        );
        assert_eq!(
            allowed_calls(ProxyType::Registration),
            expected(&[
                "SubtensorModule::register",
                "SubtensorModule::register_limit",
                "SubtensorModule::burned_register",
                "SubtensorModule::pow_register",
            ])
        );
        assert_eq!(
            allowed_calls(ProxyType::ChildKeys),
            expected(&[
                "SubtensorModule::set_children",
                "SubtensorModule::set_childkey_take",
            ])
        );
        assert_eq!(
            allowed_calls(ProxyType::SwapHotkey),
            expected(&[
                "SubtensorModule::swap_hotkey",
                "SubtensorModule::swap_hotkey_v2",
            ])
        );
        assert_eq!(
            allowed_calls(ProxyType::SudoUncheckedSetCode),
            expected(&["Sudo::sudo_unchecked_weight"])
        );
        assert_eq!(
            allowed_calls(ProxyType::Weights),
            expected_calls(&[
                "SubtensorModule::batch_commit_weights",
                "SubtensorModule::batch_reveal_weights",
                "SubtensorModule::batch_set_weights",
                "SubtensorModule::commit_crv3_mechanism_weights",
                "SubtensorModule::commit_mechanism_weights",
                "SubtensorModule::commit_mechanism_weights_for",
                "SubtensorModule::commit_timelocked_mechanism_weights",
                "SubtensorModule::commit_timelocked_mechanism_weights_for",
                "SubtensorModule::commit_timelocked_weights",
                "SubtensorModule::commit_weights",
                "SubtensorModule::reveal_mechanism_weights",
                "SubtensorModule::reveal_mechanism_weights_for",
                "SubtensorModule::reveal_weights",
                "SubtensorModule::set_mechanism_weights",
                "SubtensorModule::set_mechanism_weights_for",
                "SubtensorModule::set_weights",
            ])
        );
        assert_eq!(
            allowed_calls(ProxyType::Validate),
            expected_calls(&[
                "Commitments::set_commitment",
                "SubtensorModule::batch_commit_weights",
                "SubtensorModule::batch_reveal_weights",
                "SubtensorModule::batch_set_weights",
                "SubtensorModule::commit_crv3_mechanism_weights",
                "SubtensorModule::commit_mechanism_weights",
                "SubtensorModule::commit_mechanism_weights_for",
                "SubtensorModule::commit_timelocked_mechanism_weights",
                "SubtensorModule::commit_timelocked_mechanism_weights_for",
                "SubtensorModule::commit_timelocked_weights",
                "SubtensorModule::commit_weights",
                "SubtensorModule::reveal_mechanism_weights",
                "SubtensorModule::reveal_mechanism_weights_for",
                "SubtensorModule::reveal_weights",
                "SubtensorModule::serve_axon",
                "SubtensorModule::serve_axon_tls",
                "SubtensorModule::serve_prometheus",
                "SubtensorModule::set_mechanism_weights",
                "SubtensorModule::set_mechanism_weights_for",
                "SubtensorModule::set_weights",
            ])
        );
    }

    /// Per-type deny proof for the `Validate` / `Weights` hotkey-operations grants. Every
    /// inventory group that moves, locks, burns or spends value, rotates a key,
    /// changes take or child keys, or re-dispatches on a fresh / inherited origin
    /// (`Utility`, `Proxy`, `Multisig`, `Sudo`, `MevShield::store_encrypted`,
    /// Contracts) is disjoint from both allow-lists. Because the
    /// inventory groups partition every runtime call, a new value-moving call
    /// that lands in one of these groups is covered without editing this test.
    #[test]
    fn validate_and_weights_reach_no_value_key_or_wrapper_call() {
        let forbidden = group_calls::<(
            BalanceTransferCalls,
            BalanceMaintenanceCalls,
            StakeManagementCalls,
            StakeTransferCalls,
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
            LockCalls,
            SubtensorValueCalls,
            OwnerKeyCalls,
        )>();
        let forbidden = &forbidden
            | &group_calls::<(
                SudoCalls,
                MultisigCalls,
                MevShieldStoreEncryptedCalls,
                MevShieldCalls,
                ContractsCalls,
                UtilityCalls,
                ProxyCalls,
                SchedulerCalls,
                PreimageCalls,
                SubnetManagementCalls,
                RootConfigCalls,
            )>();
        // `SubtensorCommonCalls` still holds take changes, identity, and the
        // coldkey-side association calls; none of them belong to a hotkey grant.
        let forbidden =
            &forbidden | &group_calls::<(SubtensorCommonCalls, MechWeightDelegateCalls)>();
        let forbidden = &forbidden | &group_calls::<(OrderBookTradeCalls, OrderBookCancelCalls)>();

        for proxy_type in [ProxyType::Validate, ProxyType::Weights] {
            let leaked = allowed_calls(proxy_type)
                .intersection(&forbidden)
                .cloned()
                .collect::<Vec<_>>();
            assert!(
                leaked.is_empty(),
                "{proxy_type:?} reaches forbidden calls: {leaked:?}"
            );
        }
    }

    /// `Validate` reaches `Commitments::set_commitment`, which reserves
    /// `InitialDeposit + fields * FieldDeposit` from the real. The "no value
    /// movement" claim for `Validate` holds only while both are zero, so raising
    /// either constant must force this grant to be re-evaluated.
    #[test]
    fn validate_commitment_grant_relies_on_zero_commitment_deposit() {
        use subtensor_runtime_common::{TaoBalance, Token};

        assert_eq!(crate::CommitmentInitialDeposit::get(), TaoBalance::ZERO);
        assert_eq!(crate::CommitmentFieldDeposit::get(), TaoBalance::ZERO);
    }

    /// Executable-filter proof for `Validate` / `Weights`: value-moving, key, and
    /// wrapper calls are refused at dispatch (not only in the advertised
    /// metadata); `Weights` also refuses the serving / association / commitment
    /// calls that `Validate` admits; and the advertised allow-lists agree with the
    /// filter for every call checked.
    #[test]
    fn validate_and_weights_executable_filter_denies_value_moves() {
        use alloc::boxed::Box;
        use frame_support::weights::Weight;
        use frame_system::Call as SystemCall;
        use pallet_balances::Call as BalancesCall;
        use pallet_subtensor::Call as SubtensorCall;
        use pallet_subtensor_proxy::Call as ProxyCall;
        use pallet_subtensor_utility::Call as UtilityCall;
        use subtensor_runtime_common::{AccountId, AlphaBalance, NetUid, TaoBalance};

        let hotkey = AccountId::new([7u8; 32]);
        let other = AccountId::new([3u8; 32]);
        let netuid = NetUid::from(1);
        let set_weights = RuntimeCall::SubtensorModule(SubtensorCall::set_weights {
            netuid,
            dests: vec![0],
            weights: vec![1],
            version_key: 0,
        });

        let value_or_wrapper_calls = [
            RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
                dest: other.clone().into(),
                value: TaoBalance::from(1),
            }),
            RuntimeCall::Balances(BalancesCall::transfer_all {
                dest: other.clone().into(),
                keep_alive: false,
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::stake_alpha {
                hotkey: hotkey.clone(),
                netuid,
                amount: AlphaBalance::from(1),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::unstake_alpha {
                hotkey: hotkey.clone(),
                netuid,
                amount: AlphaBalance::from(1),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::transfer_alpha {
                dest_coldkey: other.clone(),
                netuid,
                amount: AlphaBalance::from(1),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::transfer_stake {
                destination_coldkey: other.clone(),
                hotkey: hotkey.clone(),
                origin_netuid: netuid,
                destination_netuid: netuid,
                alpha_amount: AlphaBalance::from(1),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::move_stake {
                origin_hotkey: hotkey.clone(),
                destination_hotkey: other.clone(),
                origin_netuid: netuid,
                destination_netuid: netuid,
                alpha_amount: AlphaBalance::from(1),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::burned_register {
                netuid,
                hotkey: hotkey.clone(),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::swap_hotkey {
                hotkey: hotkey.clone(),
                new_hotkey: other.clone(),
                netuid: None,
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::set_children {
                hotkey: hotkey.clone(),
                netuid,
                children: vec![],
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::increase_take {
                hotkey: hotkey.clone(),
                take: sp_runtime::PerU16::from_percent(1),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::burn_alpha {
                hotkey: hotkey.clone(),
                amount: AlphaBalance::from(1),
                netuid,
            }),
            RuntimeCall::Utility(UtilityCall::batch {
                calls: vec![set_weights.clone()],
            }),
            RuntimeCall::Utility(UtilityCall::batch_all {
                calls: vec![set_weights.clone()],
            }),
            RuntimeCall::Utility(UtilityCall::with_weight {
                call: Box::new(set_weights.clone()),
                weight: Weight::zero(),
            }),
            RuntimeCall::Proxy(ProxyCall::add_proxy {
                delegate: other.clone().into(),
                proxy_type: ProxyType::Weights,
                delay: 0,
            }),
            RuntimeCall::Proxy(ProxyCall::set_real_pays_fee {
                delegate: other.clone().into(),
                pays_fee: true,
            }),
            RuntimeCall::Multisig(pallet_multisig::Call::as_multi_threshold_1 {
                other_signatories: vec![other.clone()],
                call: Box::new(set_weights.clone()),
            }),
            RuntimeCall::Sudo(pallet_sudo::Call::sudo {
                call: Box::new(set_weights.clone()),
            }),
            RuntimeCall::MevShield(pallet_shield::Call::store_encrypted {
                encrypted_call: Default::default(),
            }),
            RuntimeCall::System(SystemCall::remark { remark: vec![] }),
        ];
        let validate_only_calls = [
            RuntimeCall::SubtensorModule(SubtensorCall::serve_axon {
                netuid,
                version: 1,
                ip: 1,
                port: 1,
                ip_type: 4,
                protocol: 0,
                placeholder1: 0,
                placeholder2: 0,
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::serve_prometheus {
                netuid,
                version: 1,
                ip: 1,
                port: 1,
                ip_type: 4,
            }),
            RuntimeCall::Commitments(pallet_commitments::Call::set_commitment {
                netuid,
                info: Box::default(),
            }),
        ];
        let weight_calls = [
            set_weights.clone(),
            RuntimeCall::SubtensorModule(SubtensorCall::commit_weights {
                netuid,
                commit_hash: Default::default(),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::reveal_weights {
                netuid,
                uids: vec![0],
                values: vec![1],
                salt: vec![],
                version_key: 0,
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::batch_set_weights {
                netuids: vec![codec::Compact(netuid)],
                weights: vec![vec![(codec::Compact(0u16), codec::Compact(1u16))]],
                version_keys: vec![codec::Compact(0u64)],
            }),
        ];

        let advertised = |proxy_type: ProxyType, call: &RuntimeCall| {
            let metadata = call.get_call_metadata();
            allowed_calls(proxy_type).contains(&format!(
                "{}::{}",
                metadata.pallet_name, metadata.function_name
            ))
        };

        for call in &value_or_wrapper_calls {
            let name = call.get_call_metadata().function_name;
            for proxy_type in [ProxyType::Validate, ProxyType::Weights] {
                assert!(
                    !proxy_type.filter(call),
                    "{proxy_type:?} must not dispatch {name}"
                );
                assert!(
                    !advertised(proxy_type, call),
                    "{proxy_type:?} advertises {name}"
                );
            }
        }
        for call in &validate_only_calls {
            let name = call.get_call_metadata().function_name;
            assert!(
                ProxyType::Validate.filter(call),
                "Validate dispatches {name}"
            );
            assert!(
                !ProxyType::Weights.filter(call),
                "Weights must not dispatch {name}"
            );
            assert!(advertised(ProxyType::Validate, call));
            assert!(!advertised(ProxyType::Weights, call));
        }
        for call in &weight_calls {
            let name = call.get_call_metadata().function_name;
            for proxy_type in [ProxyType::Validate, ProxyType::Weights] {
                assert!(proxy_type.filter(call), "{proxy_type:?} dispatches {name}");
                assert!(advertised(proxy_type, call));
            }
        }
        // The broad grants that already covered these hotkey operations keep them.
        for call in weight_calls.iter().chain(validate_only_calls.iter()) {
            let name = call.get_call_metadata().function_name;
            for proxy_type in [
                ProxyType::NonTransfer,
                ProxyType::NonFungible,
                ProxyType::NonCritical,
            ] {
                assert!(proxy_type.filter(call), "{proxy_type:?} keeps {name}");
            }
        }
    }

    // The newer calls that leaked through `main`'s denylists must stay denied
    // for every broad proxy.
    #[test]
    fn tightened_denylist_leaks_stay_denied() {
        for proxy_type in [
            ProxyType::NonTransfer,
            ProxyType::NonFungible,
            ProxyType::NonCritical,
        ] {
            let allowed = allowed_calls(proxy_type);
            assert!(!allowed.contains("SubtensorModule::reset_coldkey_swap"));
            assert!(!allowed.contains("SubtensorModule::reset_coldkey_swap_keep_locked"));
            assert!(!allowed.contains("SubtensorModule::swap_coldkey"));
            assert!(!allowed.contains("SubtensorModule::schedule_swap_coldkey"));
            assert!(!allowed.contains("Multisig::as_multi_threshold_1"));
            assert!(!allowed.contains("Multisig::as_multi"));
            assert!(!allowed.contains("Multisig::as_multi_threshold_1_safe"));
            assert!(!allowed.contains("Multisig::as_multi_safe"));
            assert!(!allowed.contains("Sudo::sudo"));
            assert!(!allowed.contains("MevShield::store_encrypted"));
            assert!(!allowed.contains("Utility::as_protected_derivative"));
            assert!(!allowed.contains("Proxy::create_protected_pure"));
            assert!(!allowed.contains("Proxy::announce"));
            assert!(!allowed.contains("AdminUtils::sudo_set_sn_owner_hotkey"));
        }
    }

    // The SmallTransfer / SudoUncheckedSetCode metadata must carry their
    // amount / nested-call constraints.
    #[test]
    fn conditional_proxies_expose_constraints() {
        use subtensor_runtime_common::CallConstraint;

        let small = match proxy_filter_mode(ProxyType::SmallTransfer) {
            FilterMode::Allow(infos) => infos,
            FilterMode::AllowAll => vec![],
        };
        assert!(
            small
                .iter()
                .filter(|info| !RecipientGuardCalls::call_infos().contains(info))
                .all(|info| matches!(info.constraint, Some(CallConstraint::ParamLessThan { .. })))
        );

        let set_code = match proxy_filter_mode(ProxyType::SudoUncheckedSetCode) {
            FilterMode::Allow(infos) => infos,
            FilterMode::AllowAll => vec![],
        };
        assert!(set_code.iter().any(|info| matches!(
            &info.constraint,
            Some(CallConstraint::NestedCallMustBe { pallet_name, call_name, .. })
            if pallet_name == b"System" && call_name == b"set_code"
        )));
    }

    // The name-based golden tests above don't exercise the amount / nested-call
    // predicates, so check them directly through the filter.
    #[test]
    fn small_transfer_enforces_amount_limits() {
        use frame_system::Call as SystemCall;
        use pallet_balances::Call as BalancesCall;
        use pallet_subtensor::Call as SubtensorCall;
        use subtensor_runtime_common::{
            AccountId, AlphaBalance, NetUid, SMALL_ALPHA_TRANSFER_LIMIT, SMALL_TRANSFER_LIMIT,
            TaoBalance,
        };

        let dest = AccountId::new([2u8; 32]);

        let balance_transfer = |value: TaoBalance| {
            RuntimeCall::Balances(BalancesCall::transfer_allow_death {
                dest: dest.clone().into(),
                value,
            })
        };
        let stake_transfer = |alpha_amount: AlphaBalance| {
            RuntimeCall::SubtensorModule(SubtensorCall::transfer_stake {
                destination_coldkey: dest.clone(),
                hotkey: dest.clone(),
                origin_netuid: NetUid::from(1),
                destination_netuid: NetUid::from(1),
                alpha_amount,
            })
        };

        // Strictly-below the limit is allowed; at the limit is denied.
        assert!(proxy_type_filter(
            &ProxyType::SmallTransfer,
            &balance_transfer(TaoBalance::from(1))
        ));
        assert!(!proxy_type_filter(
            &ProxyType::SmallTransfer,
            &balance_transfer(SMALL_TRANSFER_LIMIT)
        ));
        assert!(proxy_type_filter(
            &ProxyType::SmallTransfer,
            &stake_transfer(AlphaBalance::from(1))
        ));
        assert!(!proxy_type_filter(
            &ProxyType::SmallTransfer,
            &stake_transfer(SMALL_ALPHA_TRANSFER_LIMIT)
        ));

        // A non-transfer call is never a small transfer.
        let remark = RuntimeCall::System(SystemCall::remark { remark: vec![] });
        assert!(!proxy_type_filter(&ProxyType::SmallTransfer, &remark));

        // `Transfer` is unconditional: the at-limit amount still passes.
        assert!(proxy_type_filter(
            &ProxyType::Transfer,
            &balance_transfer(SMALL_TRANSFER_LIMIT)
        ));
    }

    #[test]
    fn sudo_unchecked_set_code_only_matches_set_code() {
        use alloc::boxed::Box;
        use frame_support::weights::Weight;
        use frame_system::Call as SystemCall;
        use pallet_sudo::Call as SudoCall;

        let unchecked = |inner: RuntimeCall| {
            RuntimeCall::Sudo(SudoCall::sudo_unchecked_weight {
                call: Box::new(inner),
                weight: Weight::zero(),
            })
        };
        let set_code = RuntimeCall::System(SystemCall::set_code { code: vec![] });
        let remark = RuntimeCall::System(SystemCall::remark { remark: vec![] });

        // Allowed only when wrapping `System::set_code`.
        assert!(proxy_type_filter(
            &ProxyType::SudoUncheckedSetCode,
            &unchecked(set_code.clone())
        ));
        assert!(!proxy_type_filter(
            &ProxyType::SudoUncheckedSetCode,
            &unchecked(remark)
        ));
        // `Sudo::sudo` (checked) never matches, even wrapping set_code.
        let checked = RuntimeCall::Sudo(SudoCall::sudo {
            call: Box::new(set_code),
        });
        assert!(!proxy_type_filter(
            &ProxyType::SudoUncheckedSetCode,
            &checked
        ));
    }
}

#[cfg(test)]
mod pow_proxy_tests {
    use super::*;
    use pallet_subtensor::Call;
    use subtensor_runtime_common::{AccountId, NetUid};

    #[test]
    fn pow_and_legacy_burn_registration_have_distinct_proxy_permissions() {
        let hotkey = AccountId::new([7; 32]);
        let coldkey = AccountId::new([8; 32]);
        let netuid = NetUid::from(1);
        let pow = RuntimeCall::SubtensorModule(Call::pow_register {
            netuid,
            work_block: 1,
            nonce: 0,
            work: [0; 32],
            hotkey: hotkey.clone(),
        });
        let legacy = RuntimeCall::SubtensorModule(Call::register {
            netuid,
            block_number: 1,
            nonce: 0,
            work: vec![],
            hotkey,
            coldkey,
        });
        assert!(ProxyType::Registration.filter(&pow));
        assert!(ProxyType::Registration.filter(&legacy));
        assert!(ProxyType::NonFungible.filter(&pow));
        assert!(!ProxyType::NonFungible.filter(&legacy));
        assert!(ProxyType::NonCritical.filter(&pow));
        assert!(!ProxyType::NonCritical.filter(&legacy));
        assert!(!ProxyType::Staking.filter(&pow));
    }

    #[test]
    fn restricted_proxies_cannot_set_mech_weight_delegate() {
        let delegate = AccountId::new([9; 32]);
        let call = RuntimeCall::SubtensorModule(Call::set_mech_weight_delegate {
            netuid: NetUid::from(1),
            mecid: subtensor_runtime_common::MechId::MAIN,
            delegate: Some(delegate),
        });
        assert!(ProxyType::Any.filter(&call));
        for restricted in [
            ProxyType::NonTransfer,
            ProxyType::NonFungible,
            ProxyType::NonCritical,
            ProxyType::Validate,
            ProxyType::Weights,
        ] {
            assert!(
                !restricted.filter(&call),
                "{restricted:?} must not dispatch set_mech_weight_delegate"
            );
        }
    }
}
