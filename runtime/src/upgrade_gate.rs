//! Spec-gated runtime migrations (R10-L2, rc11).
//!
//! `FromSpecBelow<SPEC, M>` runs `M` only when the chain is upgrading from a runtime whose
//! spec_version is below `SPEC`. A one-shot cleanup then runs exactly once, on the upgrade
//! that introduced it, and never again: not on later upgrades, and not on a chain born with
//! a newer runtime (a fresh v2 genesis records its own spec in `LastRuntimeUpgrade`).
//!
//! WHY `LastRuntimeUpgrade`: `frame_executive` writes the new version there only after the
//! migrations ran, so during `on_runtime_upgrade` it still holds the previous runtime's spec.
//! A chain with no record at all is skipped: every Silt v2 chain has one from genesis.

use core::marker::PhantomData;
use frame_support::{
    traits::{Get, OnRuntimeUpgrade},
    weights::Weight,
};

pub struct FromSpecBelow<const SPEC: u32, M, T>(PhantomData<(M, T)>);

impl<const SPEC: u32, M: OnRuntimeUpgrade, T: frame_system::Config> FromSpecBelow<SPEC, M, T> {
    /// The spec the chain is upgrading from, if it is below `SPEC`.
    pub fn applies() -> bool {
        frame_system::LastRuntimeUpgrade::<T>::get().is_some_and(|v| v.spec_version.0 < SPEC)
    }
}

impl<const SPEC: u32, M: OnRuntimeUpgrade, T: frame_system::Config> OnRuntimeUpgrade
    for FromSpecBelow<SPEC, M, T>
{
    fn on_runtime_upgrade() -> Weight {
        let read = T::DbWeight::get().reads(1);
        if Self::applies() {
            M::on_runtime_upgrade().saturating_add(read)
        } else {
            log::info!(target: "runtime::silt", "migration for specs below {SPEC} skipped");
            read
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frame_support::storage::unhashed;

    struct Mark;
    impl OnRuntimeUpgrade for Mark {
        fn on_runtime_upgrade() -> Weight {
            unhashed::put_raw(b"mark", &[1]);
            Weight::zero()
        }
    }

    fn from(spec: Option<u32>) -> bool {
        let mut ran = false;
        sp_io::TestExternalities::default().execute_with(|| {
            if let Some(spec) = spec {
                frame_system::LastRuntimeUpgrade::<crate::Runtime>::put(
                    frame_system::LastRuntimeUpgradeInfo {
                        spec_version: spec.into(),
                        spec_name: "node-subtensor".into(),
                    },
                );
            }
            FromSpecBelow::<504, Mark, crate::Runtime>::on_runtime_upgrade();
            ran = unhashed::exists(b"mark");
        });
        ran
    }

    #[test]
    fn runs_only_when_upgrading_from_an_older_spec() {
        assert!(from(Some(502)));
        assert!(from(Some(503)));
        assert!(!from(Some(504)), "the upgrade that already ran it");
        assert!(!from(Some(505)), "any later upgrade");
        assert!(!from(None), "no record: not a Silt v2 chain");
    }
}
