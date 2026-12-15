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
    Perbill, Saturating,
    traits::{DispatchInfoOf, PostDispatchInfoOf},
    transaction_validity::{InvalidTransaction, TransactionValidityError},
};

// Pallets
use pallet_transaction_payment::Config as PTPConfig;
use pallet_transaction_payment::OnChargeTransaction;

// Misc
use core::marker::PhantomData;
use smallvec::smallvec;
use subtensor_runtime_common::TaoBalance;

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

/// Silt (rc13, large-transaction price): encoded bytes up to this length are priced at
/// [`LENGTH_FEE_PER_BYTE`] (half a rao per byte), as before.
pub const LENGTH_FEE_TIER_BYTES: u64 = 16_384;

/// Silt (rc13, large-transaction price): rao charged for every encoded byte above
/// [`LENGTH_FEE_TIER_BYTES`].
pub const LENGTH_FEE_PER_BYTE_ABOVE_TIER: u64 = 25;

/// Silt (rc13): the length fee. The first [`LENGTH_FEE_TIER_BYTES`] bytes cost what
/// [`LinearLengthToFee`] charges (half a rao per byte, unchanged); every byte above costs
/// [`LENGTH_FEE_PER_BYTE_ABOVE_TIER`] rao. A block-sized transaction now pays for the space it
/// takes. Weight fees are unchanged.
pub struct TieredLengthToFee;
impl frame_support::weights::WeightToFee for TieredLengthToFee {
    type Balance = TaoBalance;

    fn weight_to_fee(length: &Weight) -> Self::Balance {
        use frame_support::weights::WeightToFee as _;
        let len = length.ref_time();
        let tier = len.min(LENGTH_FEE_TIER_BYTES);
        let above = len.saturating_sub(LENGTH_FEE_TIER_BYTES);
        LinearLengthToFee::weight_to_fee(&Weight::from_parts(tier, 0))
            .saturating_add(TaoBalance::new(above.saturating_mul(LENGTH_FEE_PER_BYTE_ABOVE_TIER)))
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

/// The withdrawn transaction fee. It is always SILT.
pub enum WithdrawnFee<T: frame_system::Config, F: Balanced<AccountIdOf<T>>> {
    // Contains withdrawn TAO amount
    Tao(Credit<AccountIdOf<T>, F>),
}

/// The SILT transaction-fee handler.
///
/// Silt: the fee is withdrawn from the payer's spendable SILT only (DESIGN.md, Dec 8). A payer
/// short of SILT cannot pay (`Payment`); alpha is never sold for fees.
pub struct SubtensorTxFeeHandler<F, OU>(PhantomData<(F, OU)>);

impl<T, F, OU> OnChargeTransaction<T> for SubtensorTxFeeHandler<F, OU>
where
    T: PTPConfig + pallet_subtensor::Config,
    CallOf<T>: IsSubType<pallet_subtensor::Call<T>>,
    F: Balanced<T::AccountId>,
    OU: OnUnbalanced<Credit<T::AccountId, F>>,
    <F as Inspect<AccountIdOf<T>>>::Balance: Into<TaoBalance> + From<TaoBalance>,
{
    type LiquidityInfo = Option<WithdrawnFee<T, F>>;
    type Balance = <F as Inspect<<T as frame_system::Config>::AccountId>>::Balance;

    fn withdraw_fee(
        who: &AccountIdOf<T>,
        _call: &CallOf<T>,
        _dispatch_info: &DispatchInfoOf<CallOf<T>>,
        fee: Self::Balance,
        _tip: Self::Balance,
    ) -> Result<Self::LiquidityInfo, TransactionValidityError> {
        if fee.is_zero() {
            return Ok(None);
        }

        let credit = F::withdraw(
            who,
            fee,
            Precision::Exact,
            Preservation::Preserve,
            Fortitude::Polite,
        )
        .map_err(|_| TransactionValidityError::Invalid(InvalidTransaction::Payment))?;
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

        // Run the same withdrawal as `withdraw_fee` and roll it back, so validation and dispatch see the same result.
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
