//! Subtensor storage layouts consumed by the stock Bittensor SDK.
use crate::{subnets, Runtime};

#[frame_support::pallet]
pub mod pallet {
    use alloc::vec::Vec;
    use frame_support::pallet_prelude::*;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config: frame_system::Config {
        #[pallet::constant]
        type InitialStartCallDelay: Get<u64>;
    }

    #[pallet::type_value]
    pub fn DefaultSymbol() -> Vec<u8> {
        b"SILT".to_vec()
    }

    /// Bittensor looks up every registered ticker using an identity-hashed u16 key.
    #[pallet::storage]
    #[pallet::unbounded]
    pub type TokenSymbol<T> = StorageMap<_, Identity, u16, Vec<u8>, ValueQuery, DefaultSymbol>;

    #[pallet::storage]
    pub type NetworkRegisteredAt<T> = StorageMap<_, Identity, u16, u64, ValueQuery>;

    #[pallet::storage]
    #[pallet::unbounded]
    pub type SubnetIdentitiesV3<T> =
        StorageMap<_, Blake2_128Concat, u16, crate::subnets::identity::Identity, OptionQuery>;
}

impl pallet::Config for Runtime {
    type InitialStartCallDelay =
        frame_support::traits::ConstU64<{ subnets::lifecycle::START_DELAY as u64 }>;
}

// Keep migration bookkeeping outside the compatibility pallet's public metadata.
#[frame_support::storage_alias]
type SymbolBackfill = StorageValue<SiltSubnets, (u16, u16)>;
#[frame_support::storage_alias]
type IdentityLayout = StorageValue<SiltSubnets, ()>;

pub(crate) fn record_network(netuid: u64, id: &subnets::AssetId, born: Option<u32>) {
    if let Ok(netuid) = u16::try_from(netuid) {
        pallet::TokenSymbol::<Runtime>::insert(netuid, id.as_slice());
        if let Some(height) = born.or_else(|| subnets::get(id).map(|subnet| subnet.born)) {
            pallet::NetworkRegisteredAt::<Runtime>::insert(netuid, u64::from(height));
        }
    }
}

pub(crate) fn initialize_symbols() {
    if IdentityLayout::exists() {
        return;
    }
    pallet::TokenSymbol::<Runtime>::insert(0, b"SILT".as_slice());
    let last = subnets::LastNetuid::get().min(u64::from(u16::MAX)) as u16;
    if last != 0 {
        SymbolBackfill::put((1, last));
    }
    IdentityLayout::put(());
}

pub(crate) fn backfill_pending() -> bool {
    SymbolBackfill::exists()
}

pub(crate) fn backfill_step() {
    let Some((first, last)) = SymbolBackfill::get() else {
        return;
    };
    let end = first.saturating_add(7).min(last);
    for netuid in first..=end {
        if let Some(id) = subnets::Symbols::get(u64::from(netuid)) {
            record_network(u64::from(netuid), &id, None);
            subnets::identity::migrate_identity(netuid);
        }
    }
    if end == last {
        SymbolBackfill::kill();
    } else {
        SymbolBackfill::put((end + 1, last));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_height_is_available_immediately_and_recovered_on_upgrade() {
        sp_io::TestExternalities::default().execute_with(|| {
            let cold = [25; 32];
            crate::add_balance(&cold, 2 * subnets::GRAIN_UNIT).unwrap();
            subnets::dispatch(
                &cold,
                &[0; 32],
                73,
                &subnets::SubnetCall::RegisterNetwork {
                    hotkey: [26; 32],
                    max_burn: subnets::GRAIN_UNIT,
                },
            )
            .unwrap();
            assert_eq!(pallet::NetworkRegisteredAt::<Runtime>::get(1), 73);
            pallet::TokenSymbol::<Runtime>::remove(1);
            pallet::NetworkRegisteredAt::<Runtime>::remove(1);
            initialize_symbols();
            backfill_step();
            assert_eq!(pallet::NetworkRegisteredAt::<Runtime>::get(1), 73);
            assert_eq!(pallet::TokenSymbol::<Runtime>::get(1), b"SN-1");
        });
    }

    #[test]
    fn symbols_use_the_upstream_key_and_backfill_in_bounded_batches() {
        sp_io::TestExternalities::default().execute_with(|| {
            let mut key = sp_io::hashing::twox_128(b"SubtensorModule").to_vec();
            key.extend(sp_io::hashing::twox_128(b"TokenSymbol"));
            key.extend(42_u16.to_le_bytes());
            assert_eq!(pallet::TokenSymbol::<Runtime>::hashed_key_for(42), key);

            let id: subnets::AssetId = b"CUSTOM".to_vec().try_into().unwrap();
            subnets::LastNetuid::put(9);
            subnets::Symbols::insert(1, &id);
            subnets::Symbols::insert(9, &id);
            initialize_symbols();
            assert_eq!(pallet::TokenSymbol::<Runtime>::get(0), b"SILT");
            backfill_step();
            assert_eq!(pallet::TokenSymbol::<Runtime>::get(1), b"CUSTOM");
            assert!(!pallet::TokenSymbol::<Runtime>::contains_key(9));
            initialize_symbols(); // A later runtime upgrade cannot restart the cursor.
            assert_eq!(SymbolBackfill::get(), Some((9, 9)));
            backfill_step();
            assert_eq!(pallet::TokenSymbol::<Runtime>::get(9), b"CUSTOM");
            assert!(!backfill_pending());

            // Silt netuids extend beyond the SDK key width without wrapping to root.
            record_network(u64::from(u16::MAX), &id, Some(19));
            record_network(u64::from(u16::MAX) + 1, &id, Some(21));
            assert_eq!(pallet::TokenSymbol::<Runtime>::get(u16::MAX), b"CUSTOM");
            assert_eq!(pallet::TokenSymbol::<Runtime>::get(0), b"SILT");
            assert_eq!(pallet::NetworkRegisteredAt::<Runtime>::get(u16::MAX), 19);
            assert_eq!(pallet::NetworkRegisteredAt::<Runtime>::get(0), 0);
        });
    }
}
