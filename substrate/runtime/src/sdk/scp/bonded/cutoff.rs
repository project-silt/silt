//! A quorum certificate opens a reward round. Its finalized child gives every
//! verifier the same starting set. The following block can include omitted ballots.
use super::*;

#[frame_support::storage_alias(verbatim)]
type ScpOpenBallots = StorageValue<ScpOpenBallots, (u32, Roster, Owners)>;
#[frame_support::storage_alias(verbatim)]
type ScpClosedBallots = StorageMap<ScpClosedBallots, Twox64Concat, u32, Owners>;
#[frame_support::storage_alias(verbatim)]
type ScpDelayedEscrow = StorageMap<ScpDelayedEscrow, Twox64Concat, u32, u64>;

pub(in crate::sdk::scp) fn outstanding() -> u128 {
    // At most two older subsidies are in this map at each finalized state.
    ScpDelayedEscrow::iter_values().map(u128::from).sum()
}

pub(super) fn record(h: u32, earning: Roster, current: &Roster, voters: Owners, extra: &Certificate)
    -> Result<BTreeMap<Account, Key>, &'static str>
{
    let mut next = BTreeMap::new();
    if h == TERMINAL + 1 {
        if !extra.is_empty() { return Err("no earlier open vote round"); }
        for key in &current.keys { next.insert(silt_consensus::account_id(key), key.clone()); }
    } else {
        let (slot, prior, initial) = ScpOpenBallots::take().ok_or("missing open vote round")?;
        if slot != h - 1 { return Err("wrong open vote height"); }
        let mut paid: alloc::collections::BTreeSet<_> = initial.into_iter().collect();
        for who in prior.verify_ballots(&System::block_hash(0).0, &System::block_hash(slot-1).0,
                slot, &System::block_hash(slot).0, extra)? {
            if !paid.insert(who) { return Err("vote already recorded"); }
        }
        // Keep participants admitted since the round opened. They had no vote in it.
        let eligible: alloc::collections::BTreeSet<_> = prior.keys.iter()
            .map(|key| silt_consensus::account_id(key)).collect();
        for key in &current.keys {
            let id = silt_consensus::account_id(key);
            if !eligible.contains(&id) { next.insert(id, key.clone()); }
        }
        for key in &prior.keys {
            let id = silt_consensus::account_id(key);
            if paid.contains(&id) { next.insert(id, key.clone()); }
        }
        let owners: Owners = paid.into_iter().collect::<Vec<_>>().try_into().map_err(|_| "vote capacity")?;
        ScpClosedBallots::insert(slot, owners);
    }
    ScpOpenBallots::put((h, earning, voters));
    Ok(next)
}

pub(super) fn settle(height: u32) -> Result<Option<(u32, u64, Owners)>, &'static str> {
    let (previous, amount) = ScpRewardEscrow::take().ok_or("missing previous subsidy")?;
    if previous != height - 1 { return Err("wrong subsidy height"); }
    ScpDelayedEscrow::insert(previous, amount);
    if height <= TERMINAL + 3 { return Ok(None); }
    let vote_height = height - 3;
    let reward = ScpDelayedEscrow::take(vote_height).ok_or("missing delayed subsidy")?;
    let recipients = ScpClosedBallots::take(vote_height).ok_or("missing closed vote round")?;
    Ok(Some((vote_height, reward, recipients)))
}
