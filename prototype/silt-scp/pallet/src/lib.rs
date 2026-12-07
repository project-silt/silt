#![cfg_attr(not(feature = "std"), no_std)]

//! Isolated bond registration for the SILT SCP prototype.
//! A successful registration qualifies the account to participate in the reward
//! protocol. It neither establishes attendance for a block nor changes a quorum set.

use frame_support::{dispatch::DispatchResult, weights::Weight};
pub use pallet::*;

/// SILT denominates its native currency in billionths of a coin.
pub const PERMANENT_BOND_GRAINS: u64 = 10_000_000_000;

/// Move existing free principal into this pallet's bond accounting. The runtime
/// adapter must debit the signer and update its native accounting in the same
/// storage transaction. This operation must preserve issuance and never burn.
pub trait NativeBondFunds<AccountId> {
    fn debit_for_bond(owner: &AccountId, grains: u64) -> DispatchResult;
}

pub trait WeightInfo {
    fn bond() -> Weight;
}

#[frame_support::pallet]
pub mod pallet {
    use super::*;
    use frame_support::{pallet_prelude::*, transactional};
    use frame_system::pallet_prelude::*;

    #[pallet::config]
    pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {
        type Funds: NativeBondFunds<Self::AccountId>;
        type WeightInfo: WeightInfo;
    }

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    /// One permanent bond per account. The value is the deposited principal in grains.
    #[pallet::storage]
    #[pallet::getter(fn bonded_grains)]
    pub type Bonds<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, u64, OptionQuery>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        Bonded { account: T::AccountId, grains: u64 },
    }

    #[pallet::error]
    pub enum Error<T> {
        AlreadyBonded,
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        #[pallet::call_index(0)]
        #[pallet::weight(T::WeightInfo::bond())]
        #[transactional]
        pub fn bond(origin: OriginFor<T>) -> DispatchResult {
            let account = ensure_signed(origin)?;
            ensure!(
                !Bonds::<T>::contains_key(&account),
                Error::<T>::AlreadyBonded
            );
            T::Funds::debit_for_bond(&account, PERMANENT_BOND_GRAINS)?;
            Bonds::<T>::insert(&account, PERMANENT_BOND_GRAINS);
            Self::deposit_event(Event::Bonded {
                account,
                grains: PERMANENT_BOND_GRAINS,
            });
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests;
