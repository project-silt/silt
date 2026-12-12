//! rc12 (spec 506): put every existing voter into the new bags-list voter list (silt/NPOS.md
//! deviation 24, day-90 gate 3). Gated by `upgrade_gate::FromSpecBelow<506, ..>`, so it runs
//! once, on the upgrade that adds the list. A chain born with spec 506 or later fills the
//! list at genesis instead (staking's genesis inserts each staker).
//!
//! Every validator and nominator goes in exactly once, scored by its active stake, using
//! `SortedListProvider::unsafe_regenerate`, which first clears the list. If the list is
//! already filled (it can't be before 506), nothing happens.

use frame_election_provider_support::SortedListProvider;
use frame_support::{traits::OnRuntimeUpgrade, weights::Weight};

use crate::{Runtime, Staking, VoterList};

pub struct PopulateVoterList;

impl PopulateVoterList {
    /// Every voter, validators first, each once.
    pub fn voters() -> alloc::vec::Vec<crate::AccountId> {
        let mut all: alloc::vec::Vec<crate::AccountId> =
            pallet_staking::Validators::<Runtime>::iter_keys().collect();
        all.extend(pallet_staking::Nominators::<Runtime>::iter_keys());
        all.sort();
        all.dedup();
        all
    }
}

impl OnRuntimeUpgrade for PopulateVoterList {
    fn on_runtime_upgrade() -> Weight {
        let db = <Runtime as frame_system::Config>::DbWeight::get();
        if VoterList::count() > 0 {
            log::warn!(target: "runtime::silt", "voter list already filled: not regenerated");
            return db.reads(1);
        }
        let voters = Self::voters();
        let n = voters.len() as u64;
        let score = alloc::boxed::Box::new(|who: &crate::AccountId| Some(Staking::weight_of(who)));
        let inserted = <VoterList as SortedListProvider<crate::AccountId>>::unsafe_regenerate(voters, score);
        log::info!(target: "runtime::silt", "voter list filled with {inserted} voters");
        // Per voter: the Validators/Nominators key, Bonded and Ledger reads for the score, and
        // the node, its bag and the counter written (Polkadot's regenerate cost).
        db.reads_writes(n.saturating_mul(5).saturating_add(2), n.saturating_mul(3).saturating_add(2))
    }

    #[cfg(feature = "try-runtime")]
    fn post_upgrade(_state: alloc::vec::Vec<u8>) -> Result<(), sp_runtime::TryRuntimeError> {
        let expected = pallet_staking::Validators::<Runtime>::count()
            .saturating_add(pallet_staking::Nominators::<Runtime>::count());
        frame_support::ensure!(VoterList::count() == expected, "voter list count != validators + nominators");
        <VoterList as SortedListProvider<crate::AccountId>>::try_state()
    }
}
