//! A replacement committee must remain fundable even if every nominator exits.
//! A release does not rewrite the current session's vote weights. Each boundary
//! installs fresh exposures, including when suspension forces a fallback.
use super::*;
use crate::Exposures;
use alloc::collections::BTreeSet;
use core::cmp::Reverse;

type Stashes = BoundedVec<Account, ConstU32<64>>;

/// Present only after a funded bootstrap or successor election. The stored
/// stashes guarantee a self-backed fallback if reports suspend too many
/// candidates for a normal election. Keep only funded keys in that fallback.
#[frame_support::storage_alias(verbatim)]
type ExitReserve = StorageValue<SiltStake, Stashes>;

#[frame_support::storage_alias(verbatim)]
type SigningStashes = StorageValue<SiltStake, Stashes, ValueQuery>;

#[frame_support::storage_alias(verbatim)]
type RetainingCommittee = StorageValue<SiltStake, bool, ValueQuery>;

pub(super) fn retaining_committee() -> bool {
    RetainingCommittee::get()
}

pub(super) fn currently_signs(stash: &Account) -> bool {
    SigningStashes::get().contains(stash)
}

// Only the genesis builder sets this marker. An in-place upgrade from v28
// therefore preserves old exits until a genuinely self-funded session begins.
#[frame_support::storage_alias(verbatim)]
type MiningExits = StorageValue<SiltStake, (), OptionQuery>;

// Up to two founding snapshots of at most MAX_SEATS each. Keep the largest
// self bond actually committed by each signer across the two certificates.
#[frame_support::storage_alias(verbatim)]
type FoundingBonds =
    StorageValue<SiltStake, BoundedBTreeMap<Account, u64, ConstU32<128>>, ValueQuery>;

pub(crate) fn initialize_genesis() {
    MiningExits::put(());
}

pub(crate) fn mining() -> bool {
    MiningExits::exists() && !crate::TerminalPow::<Runtime>::exists()
}

pub(crate) fn active() -> bool {
    #[cfg(feature = "private-scp-v40")]
    if crate::sdk::scp::migrated() && MiningExits::exists() { return true; }
    mining() || ExitReserve::exists()
}

pub(crate) fn mining_call(action: &crate::Action) -> bool {
    #[cfg(feature = "staking-payee-v34")]
    if matches!(action, crate::Action::Paid {
        fee: crate::economy::FeePayment::Native,
        call: crate::economy::EconomicCall::Stake(StakeCall::SetPayee { .. } | StakeCall::NominateWithPayee { .. })
    }) {
        return true;
    }
    #[cfg(feature = "key-migration-v31")]
    if matches!(
        action,
        crate::Action::Paid {
            fee: crate::economy::FeePayment::Native,
            call: crate::economy::EconomicCall::Stake(StakeCall::BondWithSigner { .. })
        }
    ) {
        return true;
    }
    matches!(
        action,
        crate::Action::Paid {
            fee: crate::economy::FeePayment::Native,
            call: crate::economy::EconomicCall::Stake(
                StakeCall::UnbondSelf { .. } | StakeCall::UnbondNomination { .. }
            )
        }
    )
}

pub(crate) fn record_founding(elected: &Exposures) -> Result<()> {
    if !mining() {
        return Ok(());
    }
    FoundingBonds::try_mutate(|bonds| {
        for stash in elected.keys() {
            let bonded = Bonds::<Runtime>::get(stash);
            let previous = bonds.get(stash).copied().unwrap_or(0);
            bonds
                .try_insert(*stash, bonded.max(previous))
                .map_err(|_| "too many founding validators")?;
        }
        Ok(())
    })
}

fn own_exposures(spec: &Genesis, stashes: impl IntoIterator<Item = Account>) -> Exposures {
    stashes
        .into_iter()
        .filter_map(|stash| {
            let bond = Bonds::<Runtime>::get(stash);
            (bond > 0 && bond >= spec.min_self_bond)
                .then(|| (stash, [(stash, bond)].into_iter().collect()))
        })
        .collect()
}

pub(crate) fn independently_funded(
    spec: &Genesis,
    minimum: u32,
    stashes: impl IntoIterator<Item = Account>,
) -> bool {
    crate::funded(
        &own_exposures(spec, stashes),
        minimum,
        spec.min_signing_stake,
    )
}

fn remember(elected: &Exposures, installing: bool) -> Result<()> {
    let stashes: Stashes = elected
        .keys()
        .copied()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "too many reserve validators")?;
    if installing {
        SigningStashes::put(&stashes);
    }
    ExitReserve::put(stashes);
    Ok(())
}

pub(super) fn activate_founders(
    spec: &Genesis,
    stashes: impl IntoIterator<Item = Account>,
) -> Result<()> {
    let own = own_exposures(spec, stashes);
    if crate::funded(&own, spec.min_signers, spec.min_signing_stake) {
        remember(&own, true)?;
        FoundingBonds::kill();
        MiningExits::kill();
    }
    Ok(())
}

// With only self votes the largest bonds give the greatest backing available
// in the configured seats. A lexicographic stash tie-break is deterministic.
fn eligible_reserve(spec: &Genesis, excluded: &BTreeSet<Account>) -> Exposures {
    let mut top = BTreeSet::new();
    for (stash, bond) in Bonds::<Runtime>::iter() {
        if bond == 0 || bond < spec.min_self_bond || excluded.contains(&stash) || !eligible(&stash)
        {
            continue;
        }
        top.insert((Reverse(bond), stash));
        if top.len() > usize::from(spec.seats) {
            top.pop_last();
        }
    }
    top.into_iter()
        .map(|(Reverse(bond), stash)| (stash, [(stash, bond)].into_iter().collect()))
        .collect()
}

pub(crate) fn founding_candidates(spec: &Genesis, required: u32, ordinary: Exposures) -> Exposures {
    if independently_funded(spec, required, ordinary.keys().copied()) {
        ordinary
    } else {
        eligible_reserve(spec, &BTreeSet::new())
    }
}

// A previously active standby may still have valid evidence reported against
// it before the next election. It can stand in a normal election now, but
// cannot become indispensable to an emergency reserve before that window ends.
fn recently_retired(height: u32) -> BTreeSet<Account> {
    let current = SigningStashes::get();
    let mut retired = BTreeSet::new();
    for h in height.saturating_sub(EVIDENCE_WINDOW)..height {
        if let Some((at, _, voters)) = VotingHistory::get(h % EVIDENCE_WINDOW) {
            if at == h {
                retired.extend(voters.into_iter().map(|(stash, _)| stash));
            }
        }
    }
    for stash in current {
        retired.remove(&stash);
    }
    retired
}

pub(super) fn protect_exit(spec: &Genesis, height: u32, stash: &Account) -> Result<()> {
    if mining() {
        if Bonds::<Runtime>::get(stash) < FoundingBonds::get().get(stash).copied().unwrap_or(0) {
            return Err(
                "this self bond is committed to the PoW handoff until the first NPoS block".into(),
            );
        }
        return Ok(());
    }
    let reserve = ExitReserve::get().ok_or("instant exit is inactive")?;
    if independently_funded(
        spec,
        spec.min_signers,
        reserve.iter().copied().filter(eligible),
    ) {
        return Ok(());
    }
    // The exiting validator can be replaced by a funded standby. Only scan
    // candidates when the previous reserve cannot meet the quorum on its own.
    if retaining_committee() && !independently_funded(spec, spec.min_signers, reserve) {
        return Err(
            "the retained committee needs this self bond until its funded successor takes over"
                .into(),
        );
    }
    let next = eligible_reserve(spec, &recently_retired(height));
    if !crate::funded(&next, spec.min_signers, spec.min_signing_stake) {
        return Err("validator exit would leave too few independently funded validators or insufficient self-bonded SILT for a signing quorum".into());
    }
    // While a fallback is retaining authority, keep its own independent
    // reserve. Ordinary elections can still install any eligible successor.
    if !retaining_committee() {
        remember(&next, false)?;
    }
    Ok(())
}

pub(super) fn successor(spec: &Genesis, ordinary: Exposures) -> Result<Exposures> {
    if crate::funded(&ordinary, spec.min_signers, spec.min_signing_stake)
        && independently_funded(spec, spec.min_signers, ordinary.keys().copied())
    {
        RetainingCommittee::kill();
        remember(&ordinary, true)?;
        return Ok(ordinary);
    }
    let self_backed = eligible_reserve(spec, &BTreeSet::new());
    if crate::funded(&self_backed, spec.min_signers, spec.min_signing_stake) {
        RetainingCommittee::kill();
        remember(&self_backed, true)?;
        return Ok(self_backed);
    }
    let Some(reserve) = ExitReserve::get() else {
        // A v28 upgrade may inherit a committee supported by nominations or
        // queued principal. Preserve v28 custody until activation can succeed.
        return Ok(ordinary);
    };
    let incumbents = SigningStashes::get();
    let fallback = own_exposures(
        spec,
        reserve
            .into_iter()
            .filter(|s| eligible(s) || incumbents.contains(s)),
    );
    if !crate::funded(&fallback, spec.min_signers, spec.min_signing_stake) {
        return Err("self-backed reserve is underfunded".into());
    }
    RetainingCommittee::put(true);
    remember(&fallback, true)?;
    Ok(fallback)
}
