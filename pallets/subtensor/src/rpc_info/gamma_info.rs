//! Gamma reads for `GammaRuntimeApi`.

use frame_support::pallet_prelude::{Decode, Encode};
use subtensor_runtime_common::{AlphaBalance, GammaBalance, NetUid, TaoBalance};

use super::*;

/// A gamma deposit and what its hotkey can spend from it now.
#[freeze_struct("668aa00c4a8f9a0a")]
#[derive(Decode, Encode, PartialEq, Eq, Clone, Debug, TypeInfo)]
pub struct GammaDepositInfo<AccountId: TypeInfo + Encode + Decode> {
    pub netuid: NetUid,
    pub hotkey: AccountId,
    pub deposit: GammaDeposit<AccountId>,
    /// The most a spend can burn now: the deposit's balance within what its daily spend cap
    /// allows, or 0 when that is below the spend minimum and short of the balance.
    pub spendable: GammaBalance,
}

impl<T: Config> Pallet<T> {
    fn gamma_deposit_info(
        netuid: NetUid,
        hotkey: T::AccountId,
        deposit: GammaDeposit<T::AccountId>,
    ) -> GammaDepositInfo<T::AccountId> {
        let spendable = Self::gamma_allowance(&deposit, Self::get_current_block_as_u64())
            .map_or(deposit.balance, |allowance| allowance.min(deposit.balance));
        // A spend below the minimum must empty the deposit.
        let spendable =
            if spendable.to_u64() < crate::MIN_GAMMA_AMOUNT && spendable != deposit.balance {
                GammaBalance::ZERO
            } else {
                spendable
            };
        GammaDepositInfo {
            netuid,
            hotkey,
            deposit,
            spendable,
        }
    }

    /// The deposit at `hotkey` on `netuid`.
    pub fn get_gamma_deposit(
        netuid: NetUid,
        hotkey: T::AccountId,
    ) -> Option<GammaDepositInfo<T::AccountId>> {
        let deposit = GammaDeposits::<T>::get(netuid, &hotkey)?;
        Some(Self::gamma_deposit_info(netuid, hotkey, deposit))
    }

    /// Every deposit `coldkey` owns, on every subnet.
    pub fn get_gamma_deposits_for_coldkey(
        coldkey: &T::AccountId,
    ) -> Vec<GammaDepositInfo<T::AccountId>> {
        Self::get_all_subnet_netuids()
            .into_iter()
            .flat_map(|netuid| {
                ColdkeyGammaHotkeys::<T>::get(netuid, coldkey)
                    .into_iter()
                    .filter_map(move |hotkey| Self::get_gamma_deposit(netuid, hotkey))
            })
            .collect()
    }

    /// The balance `coldkey` holds on every subnet where it has one.
    pub fn get_gamma_balances(coldkey: &T::AccountId) -> Vec<(NetUid, GammaBalance)> {
        Self::get_all_subnet_netuids()
            .into_iter()
            .filter_map(|netuid| {
                let balance = GammaBalances::<T>::get(netuid, coldkey);
                (!balance.is_zero()).then_some((netuid, balance))
            })
            .collect()
    }

    /// Silt: phase-2 `mint_gamma` (buying alpha with SILT through the pool) is removed, so
    /// this quote always fails. Kept for runtime-API compatibility.
    pub fn sim_mint_gamma(
        _netuid: NetUid,
        _amount: TaoBalance,
    ) -> Result<(AlphaBalance, TaoBalance, GammaBalance), DispatchError> {
        Err(Error::<T>::NoAlphaPool.into())
    }

    /// `alpha_amount` and the TAO value and gamma of burning it now, or the error that stops
    /// it; it reads no stake.
    pub fn sim_mint_gamma_with_stake(
        netuid: NetUid,
        alpha_amount: AlphaBalance,
    ) -> Result<(AlphaBalance, TaoBalance, GammaBalance), DispatchError> {
        Self::ensure_gamma_mintable(netuid)?;
        let mark = Self::gamma_mark(netuid);
        let (value, gamma) = Self::gamma_for_alpha(alpha_amount, mark)?;
        Ok((alpha_amount, value, gamma))
    }
}
