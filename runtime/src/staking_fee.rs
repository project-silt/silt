//! Fee discounts that leave admission and execution weight alone.
//!
//! Two subsidies, applied per fee-bearing leaf call (descending through batch and
//! proxy wrappers whose declared weight includes their inner calls):
//! 1. the `StakingHotkeys` scan is billed at [`STAKING_HOTKEYS_FEE_ALLOWANCE`] keys;
//! 2. every call whose declared weight grew after spec 459 is billed at most its 459
//!    declared weight ([`fee_weight_cap_459`]).

use crate::transaction_payment_wrapper::{FeeWeightDiscount, fee_dispatch_info};
use crate::{Balance, Runtime, RuntimeCall, TransactionPayment, Weight};
use frame_support::dispatch::{DispatchInfo, GetDispatchInfo};
use pallet_subtensor::Call as SubtensorCall;
use pallet_subtensor_proxy::Call as ProxyCall;
use pallet_subtensor_utility::Call as UtilityCall;
use pallet_transaction_payment::{FeeDetails, RuntimeDispatchInfo};
use sp_std::vec;
use sp_std::vec::Vec;
use subtensor_runtime_common::Token;

/// Fee allowance only. The admission cap and the execution scan remain 256 keys.
pub const STAKING_HOTKEYS_FEE_ALLOWANCE: u32 = 4;

/// Declared `call_weight` (ref_time) each call quoted on spec 459: `payment_queryInfo`
/// on finney at block 9 088 000 via the archive node, one unit of every argument.
/// `payment_queryInfo` reports the declared call weight, so these are the fee weights
/// users paid before the 464-466 benchmark regen and security envelopes. A call listed
/// here is never billed more than this (the 467 halving then applies on top). Calls
/// that did not exist on 459, or that got cheaper, are not listed.
pub fn fee_weight_cap_459(call: &RuntimeCall) -> Option<Weight> {
    let ref_time: u64 = match call {
        RuntimeCall::SubtensorModule(call) => match call {
            SubtensorCall::burned_register { .. } => 4_175_124_000,
            SubtensorCall::register_limit { .. } => 4_155_012_000,
            SubtensorCall::register { .. } => 4_174_683_000,
            SubtensorCall::swap_hotkey { .. } | SubtensorCall::swap_hotkey_v2 { .. } => {
                672_080_000_000
            }
            SubtensorCall::swap_coldkey { .. } => 27_790_000_000,
            SubtensorCall::swap_coldkey_announced { .. } => 26_760_000_000,
            SubtensorCall::unstake_all { .. } => 225_000_000,
            SubtensorCall::remove_stake { .. } => 2_409_000_000,
            SubtensorCall::remove_stake_limit { .. } => 2_472_000_000,
            SubtensorCall::remove_stake_full_limit { .. } => 2_500_000_000,
            SubtensorCall::move_stake { .. } => 1_370_000_000,
            SubtensorCall::move_stake_limit { .. } => 4_194_000_000,
            SubtensorCall::transfer_stake { .. } => 1_427_000_000,
            SubtensorCall::transfer_stake_and_hotkey { .. } => 1_506_000_000,
            SubtensorCall::swap_stake { .. } => 4_073_000_000,
            SubtensorCall::swap_stake_limit { .. } => 4_169_000_000,
            SubtensorCall::burn_alpha { .. } => 912_000_000,
            SubtensorCall::recycle_alpha { .. } => 1_133_000_000,
            SubtensorCall::set_min_collateral { .. } => 281_000_000,
            _ => return None,
        },
        _ => return None,
    };
    // Only ref_time prices; leave proof_size alone.
    Some(Weight::from_parts(ref_time, u64::MAX))
}

/// Number of `StakingHotkeys` walks the declaration of `call` includes.
fn staking_walks(call: &RuntimeCall) -> u64 {
    match call {
        RuntimeCall::SubtensorModule(
            SubtensorCall::remove_stake { .. }
            | SubtensorCall::remove_stake_limit { .. }
            | SubtensorCall::remove_stake_full_limit { .. }
            | SubtensorCall::move_stake { .. }
            | SubtensorCall::move_stake_limit { .. }
            | SubtensorCall::transfer_stake { .. }
            | SubtensorCall::transfer_stake_and_hotkey { .. }
            | SubtensorCall::swap_stake { .. }
            | SubtensorCall::swap_stake_limit { .. },
        ) => 1,
        RuntimeCall::SubtensorModule(SubtensorCall::unstake_all { .. }) => {
            // Match unstake_all_worst_case_work exactly, including small networks.
            u64::from(pallet_subtensor::TotalNetworks::<Runtime>::get())
                .min(u64::from(pallet_subtensor::MAX_UNSTAKE_ALL_LEGS))
        }
        _ => 0,
    }
}

fn is_bulk_unstake(call: &RuntimeCall) -> bool {
    matches!(
        call,
        RuntimeCall::SubtensorModule(SubtensorCall::unstake_all { .. })
    )
}

fn staking_scan_discount(call: &RuntimeCall) -> Weight {
    let subsidized_keys =
        pallet_subtensor::MAX_STAKING_HOTKEYS.saturating_sub(STAKING_HOTKEYS_FEE_ALLOWANCE);
    <Runtime as frame_system::Config>::DbWeight::get().reads(
        u64::from(subsidized_keys)
            .saturating_mul(pallet_subtensor::STAKING_HOTKEYS_WALK_READS_PER_ENTRY)
            .saturating_mul(staking_walks(call)),
    )
}

/// The weight one leaf call is billed for, given its declared `call_weight`.
pub fn leaf_fee_weight(call: &RuntimeCall, declared: Weight) -> Weight {
    let fee_weight = declared
        .saturating_sub(staking_scan_discount(call))
        // Fee-only legacy compatibility credits.
        .saturating_sub(match call {
            RuntimeCall::Proxy(ProxyCall::proxy_announced { .. }) => {
                <Runtime as frame_system::Config>::DbWeight::get().reads(1)
            }
            RuntimeCall::SubtensorModule(
                SubtensorCall::register_network { .. }
                | SubtensorCall::register_network_with_identity { .. },
            ) => {
                // Their historical snapshots are 25,000 rao below the unchanged
                // benchmark/guard model. Credit one DB-write-priced unit to honor
                // the owner's requested baseline, without changing that model.
                // This is a monetary subsidy, not an estimate of storage writes.
                <Runtime as frame_system::Config>::DbWeight::get().writes(1)
            }
            _ => Weight::zero(),
        });
    match fee_weight_cap_459(call) {
        Some(cap) => fee_weight.min(cap),
        None => fee_weight,
    }
}

/// Fee-bearing leaves and announcement wrappers with a compatibility discount.
/// Only descend through wrappers whose declared weight includes the inner calls;
/// in particular, never descend into `with_weight`.
fn leaves(call: &RuntimeCall) -> Vec<&RuntimeCall> {
    let mut pending = vec![call];
    let mut out = Vec::new();
    while let Some(call) = pending.pop() {
        match call {
            RuntimeCall::Utility(
                UtilityCall::batch { calls }
                | UtilityCall::batch_all { calls }
                | UtilityCall::force_batch { calls },
            ) => pending.extend(calls),
            RuntimeCall::Utility(UtilityCall::if_else { main, fallback }) => {
                pending.push(main);
                pending.push(fallback);
            }
            RuntimeCall::Utility(
                UtilityCall::as_derivative { call, .. }
                | UtilityCall::as_safe_derivative { call, .. }
                | UtilityCall::as_protected_derivative { call, .. }
                | UtilityCall::dispatch_as { call, .. }
                | UtilityCall::dispatch_as_fallible { call, .. },
            )
            | RuntimeCall::Proxy(ProxyCall::proxy { call, .. }) => pending.push(call),
            RuntimeCall::Proxy(ProxyCall::proxy_announced { call: inner, .. }) => {
                out.push(call);
                pending.push(inner);
            }
            _ => out.push(call),
        }
    }
    out
}

impl FeeWeightDiscount<RuntimeCall> for Runtime {
    fn fee_weight_discount(call: &RuntimeCall, info: &DispatchInfo) -> Weight {
        let leaves = leaves(call);
        if let [leaf] = leaves.as_slice()
            && core::ptr::eq(*leaf, call)
        {
            return info
                .call_weight
                .saturating_sub(leaf_fee_weight(call, info.call_weight));
        }
        // Wrapped leaves: their declared weight is re-derived here. This repeats the
        // computation FRAME already did for the wrapper's own weight, so every storage
        // read hits the overlay cache.
        leaves.iter().fold(Weight::zero(), |discount, leaf| {
            let declared = leaf.get_dispatch_info().call_weight;
            discount.saturating_add(declared.saturating_sub(leaf_fee_weight(leaf, declared)))
        })
    }

    fn fee_discount_overhead(call: &RuntimeCall) -> Weight {
        // One TotalNetworks read in validation and another in preparation. The
        // declaration already prices the scan itself at the full execution cap.
        // The 459 caps are pure arithmetic on the declared weights.
        if leaves(call).into_iter().any(is_bulk_unstake) {
            <Runtime as frame_system::Config>::DbWeight::get().reads(2)
        } else {
            Weight::zero()
        }
    }

    fn fee_refund_discount(call: &RuntimeCall) -> Weight {
        // The announcement-validity read is included in the proxy's actual
        // weight too. Keep its legacy fee credit when the inner call refunds.
        leaves(call)
            .into_iter()
            .fold(Weight::zero(), |credit, leaf| {
                if matches!(leaf, RuntimeCall::Proxy(ProxyCall::proxy_announced { .. })) {
                    credit
                        .saturating_add(<Runtime as frame_system::Config>::DbWeight::get().reads(1))
                } else {
                    credit
                }
            })
    }
}

pub fn query_fee_details(
    call: &RuntimeCall,
    info: &DispatchInfo,
    len: u32,
    is_bare: bool,
) -> FeeDetails<Balance> {
    if is_bare {
        FeeDetails {
            inclusion_fee: None,
            tip: Balance::ZERO,
        }
    } else {
        TransactionPayment::compute_fee_details(
            len,
            &fee_dispatch_info(info, Runtime::fee_weight_discount(call, info)),
            Balance::ZERO,
        )
    }
}

pub fn query_info(
    call: &RuntimeCall,
    info: &DispatchInfo,
    len: u32,
    is_bare: bool,
) -> RuntimeDispatchInfo<Balance> {
    RuntimeDispatchInfo {
        // RPC callers still need the real weight for block capacity estimates.
        weight: info.total_weight(),
        class: info.class,
        partial_fee: query_fee_details(call, info, len, is_bare).final_fee(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::transaction_payment_wrapper::ChargeTransactionPaymentWrapper;
    use crate::{
        Balances, BuildStorage, RuntimeGenesisConfig, RuntimeOrigin, SubtensorModule, System,
    };
    use frame_support::{
        assert_ok,
        dispatch::{GetDispatchInfo, Pays, PostDispatchInfo},
    };
    use pallet_subtensor::weights::WeightInfo;
    use sp_runtime::traits::{DispatchTransaction, TransactionExtension};
    use subtensor_runtime_common::{AccountId, AlphaBalance, NetUid};

    fn signer() -> AccountId {
        AccountId::from([1_u8; 32])
    }

    fn new_test_ext() -> sp_io::TestExternalities {
        let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig {
            balances: pallet_balances::GenesisConfig {
                balances: vec![(signer(), Balance::new(1_000_000_000))],
                dev_accounts: None,
            },
            ..Default::default()
        }
        .build_storage()
        .unwrap()
        .into();
        ext.execute_with(|| System::set_block_number(1));
        ext
    }

    fn remove_stake() -> RuntimeCall {
        RuntimeCall::SubtensorModule(SubtensorCall::remove_stake {
            hotkey: AccountId::from([2_u8; 32]),
            netuid: NetUid::from(1),
            amount_unstaked: AlphaBalance::new(1_000_000),
        })
    }

    /// Discount for a call priced from its own dispatch info.
    fn discount(call: &RuntimeCall) -> Weight {
        Runtime::fee_weight_discount(call, &call.get_dispatch_info())
    }

    /// Cap every listed call's fee weight at its 459 declaration.
    fn capped(call: &RuntimeCall, fee_weight: Weight) -> Weight {
        match fee_weight_cap_459(call) {
            Some(cap) => fee_weight.min(cap),
            None => fee_weight,
        }
    }

    fn remove_base() -> Weight {
        <Runtime as pallet_subtensor::Config>::WeightInfo::remove_stake().saturating_add(
            <Runtime as pallet_subtensor::Config>::WeightInfo::check_coldkey_swap_extension(),
        )
    }

    fn scan(keys: u64) -> Weight {
        <Runtime as frame_system::Config>::DbWeight::get()
            .reads(keys.saturating_mul(14).saturating_add(1))
    }

    #[test]
    fn announced_proxy_refunds_preserve_the_legacy_validity_read_credit() {
        use sp_runtime::traits::{Dispatchable, Hash};
        use subtensor_runtime_common::ProxyType;

        for batched in [false, true] {
            new_test_ext().execute_with(|| {
                let real = AccountId::from([3_u8; 32]);
                // The real account can reserve its proxy deposit but cannot pay
                // this transfer. Batch stops before the expensive second call.
                assert_ok!(Balances::force_set_balance(
                    RuntimeOrigin::root(),
                    real.clone().into(),
                    Balance::new(1_000_000_000),
                ));
                let inner = RuntimeCall::Utility(UtilityCall::batch {
                    calls: vec![
                        RuntimeCall::Balances(pallet_balances::Call::transfer_allow_death {
                            dest: signer().into(),
                            value: Balance::new(1_000_000_000_000),
                        }),
                        RuntimeCall::System(frame_system::Call::remark {
                            remark: vec![0; 1024],
                        }),
                    ],
                });
                assert_ok!(crate::Proxy::add_proxy(
                    RuntimeOrigin::signed(real.clone()),
                    signer().into(),
                    ProxyType::Any,
                    1,
                ));
                let hash = <Runtime as frame_system::Config>::Hashing::hash_of(&inner);
                assert_ok!(crate::Proxy::announce(
                    RuntimeOrigin::signed(signer()),
                    real.clone().into(),
                    hash
                ));
                System::set_block_number(2);
                let announced = RuntimeCall::Proxy(ProxyCall::proxy_announced {
                    delegate: signer().into(),
                    real: real.into(),
                    force_proxy_type: None,
                    call: Box::new(inner),
                });
                let call = if batched {
                    RuntimeCall::Utility(UtilityCall::batch_all {
                        calls: vec![announced],
                    })
                } else {
                    announced
                };
                let payment = ChargeTransactionPaymentWrapper::<Runtime>::new(Balance::new(123));
                let info = DispatchInfo {
                    extension_weight: payment.weight(&call),
                    ..call.get_dispatch_info()
                };
                let credit = <Runtime as frame_system::Config>::DbWeight::get().reads(1);
                assert_eq!(Runtime::fee_refund_discount(&call), credit);
                let fee_info = fee_dispatch_info(&info, discount(&call));
                // Executing an announcement releases its reserved deposit;
                // count it as owned balance on both sides of the fee debit.
                let before = Balances::free_balance(signer())
                    .saturating_add(Balances::reserved_balance(signer()));
                let post = payment
                    .test_run(
                        RuntimeOrigin::signed(signer()),
                        &call,
                        &info,
                        100,
                        0,
                        |_| call.clone().dispatch(RuntimeOrigin::signed(signer())),
                    )
                    .unwrap()
                    .unwrap();
                let actual = post.calc_actual_weight(&info);
                assert!(
                    actual.ref_time() < fee_info.total_weight().ref_time(),
                    "exercise a real inner refund below the fee cap"
                );
                let expected_post = PostDispatchInfo {
                    actual_weight: Some(actual.saturating_sub(credit)),
                    pays_fee: Pays::Yes,
                };
                let expected = TransactionPayment::compute_actual_fee(
                    100,
                    &fee_info,
                    &expected_post,
                    Balance::new(123),
                );
                let after = Balances::free_balance(signer())
                    .saturating_add(Balances::reserved_balance(signer()));
                let charged = before.saturating_sub(after);
                assert_eq!(
                    charged, expected,
                    "the validity read must remain subsidized after refunds"
                );
                assert!(
                    charged
                        < TransactionPayment::compute_actual_fee(
                            100,
                            &fee_info,
                            &post,
                            Balance::new(123)
                        )
                );
            });
        }
    }

    #[test]
    fn fee_estimate_prices_four_keys_and_reports_full_execution_weight() {
        new_test_ext().execute_with(|| {
            let call = remove_stake();
            let info = call.get_dispatch_info();
            assert_eq!(pallet_subtensor::MAX_STAKING_HOTKEYS, 256);
            assert_eq!(info.call_weight, remove_base().saturating_add(scan(256)));
            let expected_info = DispatchInfo {
                call_weight: capped(&call, remove_base().saturating_add(scan(4))),
                ..info
            };
            assert_eq!(
                discount(&call),
                info.call_weight.saturating_sub(expected_info.call_weight)
            );
            let quote = query_info(&call, &info, 100, false);
            assert_eq!(quote.weight, info.total_weight());
            assert_eq!(
                quote.partial_fee,
                TransactionPayment::compute_fee(100, &expected_info, Balance::ZERO)
            );
            assert_eq!(
                query_info(&call, &info, 100, true).partial_fee,
                Balance::ZERO
            );
            assert!(
                query_fee_details(&call, &info, 100, true)
                    .inclusion_fee
                    .is_none()
            );
        });
    }

    #[test]
    fn payment_caps_fees_without_refunding_execution_weight_or_tips() {
        for keys in [1_u64, 4, 256] {
            new_test_ext().execute_with(|| {
                let call = remove_stake();
                let tip = Balance::new(1_000_000);
                let payment = ChargeTransactionPaymentWrapper::<Runtime>::new(tip);
                let info = DispatchInfo {
                    extension_weight: payment.weight(&call),
                    ..call.get_dispatch_info()
                };
                let expected_info = DispatchInfo {
                    call_weight: capped(&call, remove_base().saturating_add(scan(keys.min(4)))),
                    ..info
                };
                let before = Balances::free_balance(signer());
                let execution_weight = remove_base().saturating_add(scan(keys));
                let post = payment
                    .test_run(
                        RuntimeOrigin::signed(signer()),
                        &call,
                        &info,
                        100,
                        0,
                        |_| {
                            Ok(PostDispatchInfo {
                                actual_weight: Some(execution_weight),
                                pays_fee: Pays::Yes,
                            })
                        },
                    )
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    before.saturating_sub(Balances::free_balance(signer())),
                    TransactionPayment::compute_fee(100, &expected_info, tip)
                );
                assert_eq!(
                    post.actual_weight,
                    Some(execution_weight.saturating_add(info.extension_weight)),
                    "fee discount must not reclaim block execution capacity"
                );
            });
        }
    }

    #[test]
    fn failed_calls_still_pay_only_the_discounted_declaration() {
        new_test_ext().execute_with(|| {
            let call = remove_stake();
            let info = call.get_dispatch_info();
            let expected = query_info(&call, &info, 100, false).partial_fee;
            let before = Balances::free_balance(signer());
            let result = ChargeTransactionPaymentWrapper::<Runtime>::new(Balance::ZERO).test_run(
                RuntimeOrigin::signed(signer()),
                &call,
                &info,
                100,
                0,
                |_| Err(sp_runtime::DispatchError::Other("failed").into()),
            );
            assert!(result.unwrap().is_err());
            assert_eq!(
                before.saturating_sub(Balances::free_balance(signer())),
                expected
            );
        });
    }

    #[test]
    fn zero_fee_post_dispatch_is_preserved() {
        new_test_ext().execute_with(|| {
            let call = remove_stake();
            let info = call.get_dispatch_info();
            let before = Balances::free_balance(signer());
            assert_ok!(
                ChargeTransactionPaymentWrapper::<Runtime>::new(Balance::ZERO).test_run(
                    RuntimeOrigin::signed(signer()),
                    &call,
                    &info,
                    100,
                    0,
                    |_| Ok(PostDispatchInfo {
                        actual_weight: None,
                        pays_fee: Pays::No
                    })
                )
            );
            assert_eq!(before, Balances::free_balance(signer()));
        });
    }

    #[test]
    fn nested_batches_and_proxies_receive_each_inner_discount() {
        new_test_ext().execute_with(|| {
            let inner = remove_stake();
            let one = discount(&inner);
            let call = RuntimeCall::Proxy(ProxyCall::proxy {
                real: signer().into(),
                force_proxy_type: None,
                call: Box::new(RuntimeCall::Utility(UtilityCall::batch_all {
                    calls: vec![inner.clone(), inner.clone()],
                })),
            });
            assert_eq!(discount(&call), one.saturating_mul(2));
            let info = call.get_dispatch_info();
            let fee_info = fee_dispatch_info(&info, discount(&call));
            assert_eq!(
                fee_info.call_weight,
                info.call_weight.saturating_sub(one.saturating_mul(2))
            );

            let overridden = RuntimeCall::Utility(UtilityCall::with_weight {
                call: Box::new(inner),
                weight: Weight::from_parts(1, 0),
            });
            assert_eq!(discount(&overridden), Weight::zero());
        });
    }

    #[test]
    fn bulk_discount_matches_the_declared_network_envelope() {
        new_test_ext().execute_with(|| {
            let call =
                RuntimeCall::SubtensorModule(SubtensorCall::unstake_all { hotkey: signer() });
            let per_walk = scan(256).saturating_sub(scan(4));
            for networks in [0_u16, 1, 2, 16, 100] {
                pallet_subtensor::TotalNetworks::<Runtime>::put(networks);
                let legs = u64::from(networks).min(16);
                let declared = call.get_dispatch_info().call_weight;
                let fee_weight = capped(&call, declared.saturating_sub(per_walk.saturating_mul(legs)));
                assert_eq!(discount(&call), declared.saturating_sub(fee_weight));
                assert!(fee_weight.ref_time() <= 225_000_000, "unstake_all bills at most its 459 weight");
                assert_eq!(
                    call.get_dispatch_info().call_weight,
                    SubtensorModule::unstake_all_declared_weight_for(&signer()).saturating_add(
                        <Runtime as pallet_subtensor::Config>::WeightInfo::check_coldkey_swap_extension(),
                    )
                );
            }
        });
    }

    /// Calls whose declared weight grew after 459 (benchmark regen or security envelopes).
    fn regressed_calls() -> Vec<RuntimeCall> {
        let other = AccountId::from([2_u8; 32]);
        vec![
            RuntimeCall::SubtensorModule(SubtensorCall::burned_register {
                netuid: NetUid::from(1),
                hotkey: other.clone(),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::register_limit {
                netuid: NetUid::from(1),
                hotkey: other.clone(),
                limit_price: 1,
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::swap_hotkey {
                hotkey: other.clone(),
                new_hotkey: signer(),
                netuid: None,
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::swap_coldkey {
                old_coldkey: other.clone(),
                new_coldkey: signer(),
                swap_cost: Balance::new(1),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::recycle_alpha {
                hotkey: other.clone(),
                amount: AlphaBalance::new(1),
                netuid: NetUid::from(1),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::burn_alpha {
                hotkey: other.clone(),
                amount: AlphaBalance::new(1),
                netuid: NetUid::from(1),
            }),
            RuntimeCall::SubtensorModule(SubtensorCall::set_min_collateral {
                netuid: NetUid::from(1),
                hotkey: other,
                min_locked: AlphaBalance::new(1),
            }),
            remove_stake(),
        ]
    }

    #[test]
    fn regressed_calls_bill_at_most_their_459_weight() {
        new_test_ext().execute_with(|| {
            pallet_subtensor::TotalNetworks::<Runtime>::put(100);
            for call in regressed_calls() {
                let info = call.get_dispatch_info();
                let cap = fee_weight_cap_459(&call).unwrap();
                let fee_weight = info.call_weight.saturating_sub(discount(&call));
                assert!(
                    fee_weight.ref_time() <= cap.ref_time(),
                    "{call:?} bills {} > 459 cap {}",
                    fee_weight.ref_time(),
                    cap.ref_time()
                );
                assert_eq!(cap.proof_size(), u64::MAX, "the cap prices ref_time only");
                let expected_info = DispatchInfo {
                    call_weight: fee_weight,
                    ..info
                };
                let quote = query_info(&call, &info, 100, false);
                assert_eq!(quote.weight, info.total_weight());
                assert_eq!(
                    quote.partial_fee,
                    TransactionPayment::compute_fee(100, &expected_info, Balance::ZERO)
                );
            }
        });
    }

    #[test]
    fn batched_regressed_calls_are_capped_leaf_by_leaf() {
        new_test_ext().execute_with(|| {
            let calls = regressed_calls();
            let expected = calls.iter().fold(Weight::zero(), |acc, call| {
                acc.saturating_add(discount(call))
            });
            let batch = RuntimeCall::Utility(UtilityCall::batch_all { calls });
            let info = batch.get_dispatch_info();
            let batch_discount = Runtime::fee_weight_discount(&batch, &info);
            assert_eq!(batch_discount, expected);
            assert!(batch_discount.all_lt(info.call_weight));
        });
    }

    #[test]
    fn safe_and_protected_derivatives_preserve_leaf_fee_discounts() {
        new_test_ext().execute_with(|| {
            let inner = remove_stake();
            let expected = discount(&inner);
            assert!(expected.ref_time() > 0);
            for wrapped in [
                RuntimeCall::Utility(UtilityCall::as_safe_derivative {
                    index: 1,
                    call: alloc::boxed::Box::new(inner.clone()),
                }),
                RuntimeCall::Utility(UtilityCall::as_protected_derivative {
                    index: 1,
                    call: alloc::boxed::Box::new(inner),
                }),
            ] {
                assert_eq!(discount(&wrapped), expected);
                let nested = RuntimeCall::Utility(UtilityCall::batch_all {
                    calls: vec![wrapped],
                });
                assert_eq!(discount(&nested), expected);
            }
        });
    }

    #[test]
    fn safe_derivative_validation_charges_each_additional_account_derivation() {
        new_test_ext().execute_with(|| {
            let old = crate::hashed_auth::TestVerificationWeight::get();
            let derivation = Weight::from_parts(10_000_000, 128);
            crate::hashed_auth::TestVerificationWeight::set(derivation);
            let extension = pallet_subtensor::SubtensorTransactionExtension::<Runtime>::new();
            let inner = RuntimeCall::System(frame_system::Call::remark { remark: vec![] });
            let base = extension.weight(&inner);
            let once = RuntimeCall::Utility(UtilityCall::as_safe_derivative {
                index: 1,
                call: alloc::boxed::Box::new(inner),
            });
            let twice = RuntimeCall::Utility(UtilityCall::as_safe_derivative {
                index: 2,
                call: alloc::boxed::Box::new(once.clone()),
            });
            assert_eq!(extension.weight(&once), base.saturating_add(derivation));
            assert_eq!(
                extension.weight(&twice),
                base.saturating_add(derivation.saturating_mul(2))
            );
            crate::hashed_auth::TestVerificationWeight::set(old);
        });
    }

    #[test]
    fn add_stake_and_unrelated_fees_are_unchanged() {
        new_test_ext().execute_with(|| {
            let calls = [
                RuntimeCall::SubtensorModule(SubtensorCall::add_stake {
                    hotkey: signer(),
                    netuid: NetUid::from(1),
                    amount_staked: Balance::new(1_000_000),
                }),
                RuntimeCall::System(frame_system::Call::remark { remark: vec![] }),
            ];
            for call in calls {
                let info = call.get_dispatch_info();
                assert_eq!(discount(&call), Weight::zero());
                assert_eq!(Runtime::fee_discount_overhead(&call), Weight::zero());
                assert_eq!(
                    query_info(&call, &info, 100, false).partial_fee,
                    TransactionPayment::compute_fee(100, &info, Balance::ZERO)
                );
            }
        });
    }
}
