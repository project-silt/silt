//! rc11 (spec 504, Lee Dec 11): the subnet registration cooldown and burn decay interval are
//! fixed runtime constants, so their old storage items go. The testnet holds
//! `NetworkBurnDecayInterval` (9_600); `NetworkRateLimit` was dropped earlier and is cleared
//! too in case a chain still has it. Without this the keys would stay in the state for ever,
//! undecodable and unreachable. Gated by `upgrade_gate::FromSpecBelow<504, ..>`.
//!
//! [`SetNetworkBurnFloor`] (Lee, Dec 11) writes the per-chain registration floor once: 0.01
//! SILT on the public testnet, picked by its genesis hash, and 1 SILT on every other chain.
//! Mainnet never upgrades through this (its v2 genesis writes 1 SILT and verify_v2 checks it),
//! and the testnet runs byte-for-byte the mainnet wasm.

use frame_support::{
    storage::{storage_prefix, unhashed},
    traits::{Get, OnRuntimeUpgrade},
    weights::Weight,
};

/// (pallet, item) of every storage item rc11 dropped.
pub const REMOVED_ITEMS: &[(&[u8], &[u8])] = &[
    (b"SubtensorModule", b"NetworkBurnDecayInterval"),
    (b"SubtensorModule", b"NetworkRateLimit"),
];

pub struct RemoveRegistrationSettings<T>(core::marker::PhantomData<T>);

impl<T: frame_system::Config> OnRuntimeUpgrade for RemoveRegistrationSettings<T> {
    fn on_runtime_upgrade() -> Weight {
        let db = T::DbWeight::get();
        let mut weight = Weight::zero();
        for (p, i) in REMOVED_ITEMS {
            let r = unhashed::clear_prefix(&storage_prefix(p, i), None, None);
            weight = weight
                .saturating_add(db.reads_writes(u64::from(r.loops).max(1), u64::from(r.unique)));
        }
        log::info!(target: "runtime::silt", "removed the registration cooldown and decay settings");
        weight
    }
}

/// Writes `NetworkBurnFloor` for a chain born before spec 504 (gate it on `FromSpecBelow<504>`).
pub struct SetNetworkBurnFloor;

impl SetNetworkBurnFloor {
    /// The floor for the chain whose block 0 has this hash.
    pub fn floor_for(genesis: &[u8]) -> u64 {
        if genesis == pallet_subtensor::TESTNET_GENESIS_HASH.as_slice() {
            pallet_subtensor::TESTNET_NETWORK_BURN_FLOOR
        } else {
            pallet_subtensor::NETWORK_BURN_FLOOR
        }
    }
}

impl OnRuntimeUpgrade for SetNetworkBurnFloor {
    fn on_runtime_upgrade() -> Weight {
        let genesis = frame_system::BlockHash::<crate::Runtime>::get(0);
        let floor = Self::floor_for(genesis.as_ref());
        pallet_subtensor::NetworkBurnFloor::<crate::Runtime>::put(
            subtensor_runtime_common::TaoBalance::from(floor),
        );
        log::info!(target: "runtime::silt", "subnet registration floor set to {floor} rao");
        <crate::Runtime as frame_system::Config>::DbWeight::get().reads_writes(1, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor_after_upgrade_on(genesis: [u8; 32]) -> u64 {
        let mut floor = 0;
        sp_io::TestExternalities::default().execute_with(|| {
            frame_system::BlockHash::<crate::Runtime>::insert(0, sp_core::H256::from(genesis));
            SetNetworkBurnFloor::on_runtime_upgrade();
            floor = subtensor_runtime_common::Token::to_u64(&pallet_subtensor::NetworkBurnFloor::<crate::Runtime>::get());
        });
        floor
    }

    #[test]
    fn the_testnet_gets_one_hundredth_of_a_silt() {
        assert_eq!(floor_after_upgrade_on(pallet_subtensor::TESTNET_GENESIS_HASH), 10_000_000);
    }

    #[test]
    fn every_other_chain_gets_one_silt() {
        let mut other = pallet_subtensor::TESTNET_GENESIS_HASH;
        other[31] ^= 1;
        assert_eq!(floor_after_upgrade_on(other), 1_000_000_000);
        assert_eq!(floor_after_upgrade_on([0; 32]), 1_000_000_000);
    }

    #[test]
    fn the_old_settings_are_deleted_and_nothing_else_moves() {
        sp_io::TestExternalities::default().execute_with(|| {
            for (p, i) in REMOVED_ITEMS {
                unhashed::put_raw(&storage_prefix(p, i), &9_600u64.to_le_bytes());
            }
            let kept = storage_prefix(b"SubtensorModule", b"NetworkLastBurnCost").to_vec();
            unhashed::put_raw(&kept, &[4]);

            RemoveRegistrationSettings::<crate::Runtime>::on_runtime_upgrade();

            for (p, i) in REMOVED_ITEMS {
                assert!(!unhashed::exists(&storage_prefix(p, i)));
            }
            assert_eq!(unhashed::get_raw(&kept), Some(alloc::vec![4]));
        });
    }
}
