//! One-shot storage cleanup for a chain that ran gamma credits and the order-book TWAP
//! (removed Dec 10; silt/AUTOBUY-REMOVAL.md). The new runtime no longer declares these items,
//! so without this their keys would stay in the state for ever, undecodable and unreachable.
//! A bare `set_code` is never enough (W7 re-check).
//!
//! It clears every key under each removed item's prefix, and the prefix of the removed
//! auto-buy pallet (index 40, `AutoBuy`) in case a chain ran it. It is idempotent: on a chain
//! that never had them each prefix costs one read and changes nothing. Since rc11 (R10-L2) it
//! is also gated by `upgrade_gate::FromSpecBelow<503, ..>`, so it runs only on the upgrade to
//! spec 503 and can never delete a later item that reuses one of these names.

use frame_support::{
    storage::{storage_prefix, unhashed},
    traits::{Get, OnRuntimeUpgrade},
    weights::Weight,
};

/// (pallet, item) of every storage item the removal dropped.
pub const REMOVED_ITEMS: &[(&[u8], &[u8])] = &[
    (b"SubtensorModule", b"GammaEnabled"),
    (b"SubtensorModule", b"SubnetGammaEnabled"),
    (b"SubtensorModule", b"GammaDeposits"),
    (b"SubtensorModule", b"ColdkeyGammaHotkeys"),
    (b"SubtensorModule", b"GammaSpent"),
    (b"SubtensorModule", b"GammaBalances"),
    (b"SubtensorModule", b"SubnetGammaPrice"),
    (b"SubtensorModule", b"SubnetGammaEmission"),
    (b"SubtensorModule", b"PendingGammaEmission"),
    (b"SubtensorModule", b"UnconvertedGammaEmission"),
    (b"SubtensorModule", b"SubnetGammaEmissionWhitelisted"),
    (b"SubtensorModule", b"TaoUsdPriceOracle"),
    (b"SubtensorModule", b"TaoUsdPrice"),
    (b"OrderBook", b"PriceCumulative"),
    (b"OrderBook", b"TwapCheckpoints"),
];

/// Whole-pallet prefixes of removed pallets: the auto-buy pallet (index 40).
pub const REMOVED_PALLETS: &[&[u8]] = &[b"AutoBuy"];

pub struct RemoveGammaAndTwapStorage<T>(core::marker::PhantomData<T>);

impl<T: frame_system::Config> OnRuntimeUpgrade for RemoveGammaAndTwapStorage<T> {
    fn on_runtime_upgrade() -> Weight {
        let db = T::DbWeight::get();
        let mut weight = Weight::zero();
        let prefixes = REMOVED_ITEMS
            .iter()
            .map(|(p, i)| storage_prefix(p, i).to_vec())
            .chain(REMOVED_PALLETS.iter().map(|p| sp_io::hashing::twox_128(p).to_vec()));
        for prefix in prefixes {
            let r = unhashed::clear_prefix(&prefix, None, None);
            weight = weight.saturating_add(db.reads_writes(u64::from(r.loops).max(1), u64::from(r.unique)));
        }
        log::info!(target: "runtime::silt", "removed gamma, TWAP and auto-buy storage");
        weight
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_removed_prefix_is_empty_after_the_upgrade_and_nothing_else_moves() {
        sp_io::TestExternalities::default().execute_with(|| {
            let mut planted = alloc::vec::Vec::new();
            for (p, i) in REMOVED_ITEMS {
                let mut k = storage_prefix(p, i).to_vec();
                unhashed::put_raw(&k, &[1]);
                k.extend_from_slice(&[9; 40]);
                unhashed::put_raw(&k, &[2]);
                planted.push(k);
            }
            let mut pot = sp_io::hashing::twox_128(b"AutoBuy").to_vec();
            pot.extend_from_slice(&[7; 32]);
            unhashed::put_raw(&pot, &[3]);
            let kept = storage_prefix(b"OrderBook", b"Offers").to_vec();
            unhashed::put_raw(&kept, &[4]);

            RemoveGammaAndTwapStorage::<crate::Runtime>::on_runtime_upgrade();

            for (p, i) in REMOVED_ITEMS {
                let prefix = storage_prefix(p, i);
                assert!(sp_io::storage::next_key(&prefix).is_none_or(|k| !k.starts_with(&prefix)));
            }
            assert!(!unhashed::exists(&pot));
            assert_eq!(unhashed::get_raw(&kept), Some(alloc::vec![4]));
            // Idempotent: a second run changes nothing.
            RemoveGammaAndTwapStorage::<crate::Runtime>::on_runtime_upgrade();
            assert_eq!(unhashed::get_raw(&kept), Some(alloc::vec![4]));
        });
    }
}
