#![cfg_attr(not(feature = "std"), no_std)]

// FRAME
use frame_support::{
    pallet_prelude::*,
    storage::{TransactionOutcome, with_transaction},
    traits::{
        Imbalance, IsSubType, OnUnbalanced,
        fungible::{
            Balanced, Credit, Debt, DecreaseIssuance, Imbalance as FungibleImbalance,
            IncreaseIssuance, Inspect,
        },
        tokens::{Fortitude, Precision, Preservation},
    },
    weights::{WeightToFeeCoefficient, WeightToFeeCoefficients, WeightToFeePolynomial},
};

// Runtime
use sp_runtime::{
    PerThing, Perbill, Saturating,
    traits::{DispatchInfoOf, PostDispatchInfoOf},
    transaction_validity::{InvalidTransaction, TransactionValidityError},
};

// Pallets
use pallet_subtensor::Call as SubtensorCall;
use pallet_transaction_payment::Config as PTPConfig;
use pallet_transaction_payment::OnChargeTransaction;

// Misc
use core::marker::PhantomData;
use silt_market_interface::{AlphaPriceOracle, AlphaSource, FeeMarket};
use smallvec::smallvec;
use sp_std::vec::Vec;
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{NetUid, TaoBalance, Token};

// Tests
#[cfg(test)]
mod tests;

type AccountIdOf<T> = <T as frame_system::Config>::AccountId;
type CallOf<T> = <T as frame_system::Config>::RuntimeCall;

/// Rao charged per unit of declared `ref_time`, as a fraction. 0.00025 rao per
/// picosecond; spec 467 halved this from 0.0005.
pub const WEIGHT_FEE_PER_REF_TIME: Perbill = Perbill::from_parts(250_000);

/// Rao charged per encoded byte of the extrinsic, as a fraction. Half a rao per
/// byte; spec 467 halved this from `IdentityFee` (one rao per byte).
pub const LENGTH_FEE_PER_BYTE: Perbill = Perbill::from_parts(500_000_000);

fn linear_polynomial(coeff_frac: Perbill) -> WeightToFeeCoefficients<TaoBalance> {
    let coefficient: WeightToFeeCoefficient<TaoBalance> = WeightToFeeCoefficient {
        coeff_integer: TaoBalance::new(0),
        coeff_frac,
        negative: false,
        degree: 1,
    };

    smallvec![coefficient] as WeightToFeeCoefficients<TaoBalance>
}

pub struct LinearWeightToFee;
impl WeightToFeePolynomial for LinearWeightToFee {
    type Balance = TaoBalance;

    fn polynomial() -> WeightToFeeCoefficients<Self::Balance> {
        linear_polynomial(WEIGHT_FEE_PER_REF_TIME)
    }
}

pub struct LinearLengthToFee;
impl WeightToFeePolynomial for LinearLengthToFee {
    type Balance = TaoBalance;

    fn polynomial() -> WeightToFeeCoefficients<Self::Balance> {
        linear_polynomial(LENGTH_FEE_PER_BYTE)
    }
}

/// Silt: hands every charged fee and tip to `S`, the seat reward pot
/// (`pallet_silt_seats::RewardSink` in the runtime). Fees are no longer burned, so
/// `pallet_subtensor::TotalIssuance` is unchanged. With `S = ()` the credit is dropped
/// (burned) and `TotalIssuance` is lowered to match (tests that have no pot).
pub struct TransactionFeeHandler<T, S = ()>(core::marker::PhantomData<(T, S)>);
impl<T, S> Default for TransactionFeeHandler<T, S> {
    fn default() -> Self {
        Self(core::marker::PhantomData)
    }
}

type BalancesImbalanceOf<T> = FungibleImbalance<
    <T as pallet_balances::Config>::Balance,
    DecreaseIssuance<AccountIdOf<T>, pallet_balances::Pallet<T>>,
    IncreaseIssuance<AccountIdOf<T>, pallet_balances::Pallet<T>>,
>;

impl<T, S> OnUnbalanced<BalancesImbalanceOf<T>> for TransactionFeeHandler<T, S>
where
    T: frame_system::Config + pallet_balances::Config + pallet_subtensor::Config,
    <T as pallet_balances::Config>::Balance: Into<TaoBalance> + Copy,
    S: OnUnbalanced<BalancesImbalanceOf<T>> + 'static,
{
    fn on_nonzero_unbalanced(imbalance: BalancesImbalanceOf<T>) {
        if core::any::TypeId::of::<S>() == core::any::TypeId::of::<()>() {
            let amount = imbalance.peek().into();
            pallet_subtensor::TotalIssuance::<T>::mutate(|total| {
                *total = total.saturating_sub(amount);
            });
            drop(imbalance);
        } else {
            S::on_unbalanced(imbalance);
        }
    }
}

/// The withdrawn transaction fee. It is always SILT: a fee paid with alpha is first raised
/// as SILT by selling the alpha into funded bids (see [`SubtensorTxFeeHandler`]).
pub enum WithdrawnFee<T: frame_system::Config, F: Balanced<AccountIdOf<T>>> {
    // Contains withdrawn TAO amount
    Tao(Credit<AccountIdOf<T>, F>),
}

/// Silt: the most bids one fee sale may visit.
pub const MAX_FEE_CROSSINGS: u32 = 8;

/// Silt: a fee sale fills only at or above `TWAP × (1 − MAX_FEE_SLIPPAGE)`.
pub const MAX_FEE_SLIPPAGE: Perbill = Perbill::from_percent(20);

/// Silt: the most alpha sources (netuid and free or staked) one fee payment tries.
pub const MAX_FEE_SOURCES: usize = 4;

/// The SILT transaction-fee handler.
///
/// The fee is withdrawn from the payer's spendable SILT. If that is short, the shortfall
/// is raised by selling the payer's alpha into resting bids through `M`
/// ([`FeeMarket`], the order book in the runtime), even for an account holding no SILT:
///
/// 1. When the call names a subnet (and a hotkey), the payer's free alpha on that subnet,
///    then its stake on that hotkey there (unstaked with the `unstake_alpha` rules, so at
///    least the minimum stake amount; alpha the sale does not use stays free).
/// 2. Otherwise the payer's free alpha, the subnet with the largest balance first (at most
///    [`MAX_FEE_SOURCES`] tries).
///
/// Each sale visits at most [`MAX_FEE_CROSSINGS`] bids and fills only at or above
/// `TWAP × (1 − MAX_FEE_SLIPPAGE)`. With no TWAP (no trade yet) there is no fee market. If
/// no source covers the fee, the transaction is invalid (`Payment`) and nothing changes.
/// Any SILT raised above the fee, and the post-dispatch refund, stay with the payer.
pub struct SubtensorTxFeeHandler<F, OU, M = ()>(PhantomData<(F, OU, M)>);

impl<F, OU, M> SubtensorTxFeeHandler<F, OU, M> {
    /// The alpha sources a call names: `(netuid, hotkey)`.
    fn call_alpha_target<T>(call: &CallOf<T>) -> Option<(NetUid, Option<AccountIdOf<T>>)>
    where
        T: frame_system::Config + pallet_subtensor::Config,
        CallOf<T>: IsSubType<SubtensorCall<T>>,
    {
        match call.is_sub_type() {
            Some(SubtensorCall::unstake_alpha { hotkey, netuid, .. })
            | Some(SubtensorCall::stake_alpha { hotkey, netuid, .. })
            | Some(SubtensorCall::recycle_alpha { hotkey, netuid, .. })
            | Some(SubtensorCall::burn_alpha { hotkey, netuid, .. }) => {
                Some((*netuid, Some(hotkey.clone())))
            }
            Some(SubtensorCall::move_stake {
                origin_hotkey,
                origin_netuid,
                ..
            })
            | Some(SubtensorCall::transfer_stake_and_hotkey {
                origin_hotkey,
                origin_netuid,
                ..
            }) => Some((*origin_netuid, Some(origin_hotkey.clone()))),
            Some(SubtensorCall::transfer_stake {
                hotkey,
                origin_netuid,
                ..
            }) => Some((*origin_netuid, Some(hotkey.clone()))),
            Some(SubtensorCall::transfer_alpha { netuid, .. }) => Some((*netuid, None)),
            _ => None,
        }
    }

    /// The alpha sources to try, in order.
    fn fee_sources<T>(
        who: &AccountIdOf<T>,
        call: &CallOf<T>,
    ) -> Vec<(NetUid, AlphaSource<AccountIdOf<T>>)>
    where
        T: frame_system::Config + pallet_subtensor::Config,
        CallOf<T>: IsSubType<SubtensorCall<T>>,
    {
        if let Some((netuid, hotkey)) = Self::call_alpha_target::<T>(call) {
            let mut sources = sp_std::vec![(netuid, AlphaSource::Free)];
            if let Some(hotkey) = hotkey {
                sources.push((netuid, AlphaSource::Stake(hotkey)));
            }
            return sources;
        }
        let mut free: Vec<(NetUid, u64)> = pallet_subtensor::FreeAlpha::<T>::iter_prefix(who)
            .map(|(netuid, alpha)| (netuid, u64::from(alpha)))
            .filter(|(_, alpha)| *alpha > 0)
            .collect();
        // Largest first; ties by netuid so the order is deterministic.
        free.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        free.into_iter()
            .take(MAX_FEE_SOURCES)
            .map(|(netuid, _)| (netuid, AlphaSource::Free))
            .collect()
    }
}

/// `TWAP × (1 − MAX_FEE_SLIPPAGE)`.
pub fn fee_price_floor(twap: U64F64) -> U64F64 {
    let parts = U64F64::from_num(MAX_FEE_SLIPPAGE.deconstruct());
    let accuracy = U64F64::from_num(Perbill::ACCURACY);
    let cut = twap
        .checked_mul(parts)
        .map(|x| x.saturating_div(accuracy))
        .unwrap_or_else(|| twap.saturating_div(accuracy).saturating_mul(parts));
    twap.saturating_sub(cut)
}

/// The fee withdrawal steps, generic over the runtime.
struct FeeOps<T, F, M>(PhantomData<(T, F, M)>);

impl<T, F, M> FeeOps<T, F, M>
where
    T: PTPConfig + pallet_subtensor::Config,
    CallOf<T>: IsSubType<SubtensorCall<T>>,
    F: Balanced<T::AccountId>,
    M: FeeMarket<T::AccountId>,
    <F as Inspect<AccountIdOf<T>>>::Balance: Into<TaoBalance> + From<TaoBalance>,
{
    fn withdraw_silt(
        who: &AccountIdOf<T>,
        fee: <F as Inspect<AccountIdOf<T>>>::Balance,
    ) -> Result<Credit<T::AccountId, F>, DispatchError> {
        F::withdraw(
            who,
            fee,
            Precision::Exact,
            Preservation::Preserve,
            Fortitude::Polite,
        )
    }

    /// The SILT a fee sale must raise so that `fee` can then be withdrawn while keeping
    /// the account alive: the shortfall of spendable SILT, plus the existential deposit
    /// for an account that holds no SILT yet.
    fn silt_to_raise(
        who: &AccountIdOf<T>,
        fee: <F as Inspect<AccountIdOf<T>>>::Balance,
    ) -> TaoBalance {
        let fee: TaoBalance = fee.into();
        let spendable: TaoBalance =
            F::reducible_balance(who, Preservation::Preserve, Fortitude::Polite).into();
        let mut need = fee.saturating_sub(spendable);
        if F::total_balance(who).is_zero() {
            need = need.saturating_add(F::minimum_balance().into());
        }
        need
    }

    /// For a stake source, unstake (with the `unstake_alpha` rules) enough alpha to cover
    /// the sale at the floor price: `min(stake, max(need / price_floor + MAX_FEE_CROSSINGS,
    /// DefaultMinStake))`. What the sale does not use stays with the payer as free alpha.
    fn free_up_stake(
        who: &AccountIdOf<T>,
        netuid: NetUid,
        source: &AlphaSource<AccountIdOf<T>>,
        need: TaoBalance,
        price_floor: U64F64,
    ) -> Result<(), DispatchError> {
        let AlphaSource::Stake(hotkey) = source else {
            return Ok(());
        };
        let stake = pallet_subtensor::Pallet::<T>::get_stake_for_hotkey_and_coldkey_on_subnet(
            hotkey, who, netuid,
        )
        .to_u64();
        let at_floor = U64F64::from_num(need.to_u64())
            .checked_div(price_floor)
            .map(|alpha| alpha.ceil().saturating_to_num::<u64>())
            .unwrap_or(u64::MAX)
            .saturating_add(u64::from(MAX_FEE_CROSSINGS));
        let min_stake = pallet_subtensor::DefaultMinStake::<T>::get().to_u64();
        let amount = stake.min(at_floor.max(min_stake));
        pallet_subtensor::Pallet::<T>::do_unstake_alpha(who, hotkey, netuid, amount.into())
    }

    /// Withdraw `fee`, raising the SILT by selling alpha when spendable SILT is short.
    /// All or nothing: a failure changes no state.
    fn withdraw_with_alpha(
        who: &AccountIdOf<T>,
        call: &CallOf<T>,
        fee: <F as Inspect<AccountIdOf<T>>>::Balance,
    ) -> Result<Credit<T::AccountId, F>, TransactionValidityError> {
        let need = Self::silt_to_raise(who, fee);
        for (netuid, source) in SubtensorTxFeeHandler::<F, (), M>::fee_sources::<T>(who, call) {
            let twap =
                <<T as pallet_subtensor::Config>::PriceOracle as AlphaPriceOracle>::alpha_price(
                    netuid,
                );
            if twap == U64F64::from_num(0) {
                // No trade yet: no fee market on this subnet.
                continue;
            }
            let price_floor = fee_price_floor(twap);
            let paid = with_transaction(|| {
                let result = Self::free_up_stake(who, netuid, &source, need, price_floor)
                    .and_then(|_| {
                        M::sell_alpha_for_silt(
                            who,
                            netuid,
                            AlphaSource::Free,
                            need,
                            MAX_FEE_CROSSINGS,
                            price_floor,
                        )
                    })
                    .and_then(|_| Self::withdraw_silt(who, fee));
                match result {
                    Ok(credit) => TransactionOutcome::Commit(Ok(credit)),
                    Err(e) => TransactionOutcome::Rollback(Err(e)),
                }
            });
            if let Ok(credit) = paid {
                return Ok(credit);
            }
        }
        Err(InvalidTransaction::Payment.into())
    }
}

impl<T, F, OU, M> OnChargeTransaction<T> for SubtensorTxFeeHandler<F, OU, M>
where
    T: PTPConfig + pallet_subtensor::Config,
    CallOf<T>: IsSubType<pallet_subtensor::Call<T>>,
    F: Balanced<T::AccountId>,
    OU: OnUnbalanced<Credit<T::AccountId, F>>,
    M: FeeMarket<T::AccountId>,
    <F as Inspect<AccountIdOf<T>>>::Balance: Into<TaoBalance> + From<TaoBalance>,
{
    type LiquidityInfo = Option<WithdrawnFee<T, F>>;
    type Balance = <F as Inspect<<T as frame_system::Config>::AccountId>>::Balance;

    fn withdraw_fee(
        who: &AccountIdOf<T>,
        call: &CallOf<T>,
        _dispatch_info: &DispatchInfoOf<CallOf<T>>,
        fee: Self::Balance,
        _tip: Self::Balance,
    ) -> Result<Self::LiquidityInfo, TransactionValidityError> {
        if fee.is_zero() {
            return Ok(None);
        }

        // SILT first; if spendable SILT is short, raise it by selling alpha.
        let credit = match FeeOps::<T, F, M>::withdraw_silt(who, fee) {
            Ok(credit) => credit,
            Err(_) => FeeOps::<T, F, M>::withdraw_with_alpha(who, call, fee)?,
        };
        Ok(Some(WithdrawnFee::Tao(credit)))
    }

    fn can_withdraw_fee(
        who: &AccountIdOf<T>,
        call: &CallOf<T>,
        dispatch_info: &DispatchInfoOf<CallOf<T>>,
        fee: Self::Balance,
        tip: Self::Balance,
    ) -> Result<(), TransactionValidityError> {
        if fee.is_zero() {
            return Ok(());
        }

        // Run the same withdrawal as `withdraw_fee` (including any alpha sale) and roll it
        // back, so validation and dispatch see the same result.
        with_transaction(|| {
            let result =
                <Self as OnChargeTransaction<T>>::withdraw_fee(who, call, dispatch_info, fee, tip)
                    .map(|credit| {
                        // Dropping the credit inside the rolled-back layer changes nothing.
                        drop(credit);
                    });
            TransactionOutcome::Rollback(Ok::<_, DispatchError>(result))
        })
        .unwrap_or_else(|_| Err(InvalidTransaction::Payment.into()))
    }

    fn correct_and_deposit_fee(
        who: &AccountIdOf<T>,
        _dispatch_info: &DispatchInfoOf<CallOf<T>>,
        _post_info: &PostDispatchInfoOf<CallOf<T>>,
        corrected_fee: Self::Balance,
        tip: Self::Balance,
        already_withdrawn: Self::LiquidityInfo,
    ) -> Result<(), TransactionValidityError> {
        if let Some(withdrawn) = already_withdrawn {
            match withdrawn {
                WithdrawnFee::Tao(paid) => {
                    // Calculate how much refund we should return
                    let refund_amount = paid.peek().saturating_sub(corrected_fee);
                    // refund to the account that paid the fees if it exists. otherwise, don't refund
                    // anything.
                    let refund_imbalance = if F::total_balance(who) > F::Balance::zero() {
                        F::deposit(who, refund_amount, Precision::BestEffort)
                            .unwrap_or_else(|_| Debt::<T::AccountId, F>::zero())
                    } else {
                        Debt::<T::AccountId, F>::zero()
                    };
                    // merge the imbalance caused by paying the fees and refunding parts of it again.
                    let adjusted_paid: Credit<T::AccountId, F> =
                        paid.offset(refund_imbalance).same().map_err(|_| {
                            TransactionValidityError::Invalid(InvalidTransaction::Payment)
                        })?;
                    // Call someone else to handle the imbalance (fee and tip separately)
                    let (tip, fee) = adjusted_paid.split(tip);
                    OU::on_unbalanceds(Some(fee).into_iter().chain(Some(tip)));
                }
            }
        }

        Ok(())
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn endow_account(who: &AccountIdOf<T>, amount: Self::Balance) {
        let _ = F::deposit(who, amount, Precision::BestEffort);
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn minimum_balance() -> Self::Balance {
        F::minimum_balance()
    }
}
