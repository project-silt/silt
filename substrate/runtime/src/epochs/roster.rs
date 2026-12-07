//! Optional full-roster replacement. UID retirement removes work authority;
//! token balances, staking positions and historical earnings belong to accounts.
use super::*;

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Replacement {
    pub immunity_blocks: u32,
    pub owner_protected: u16,
    /// None honours the entire newcomer grace period. Some selects Subtensor's fallback.
    pub min_nonimmune: Option<u16>,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Policy {
    pub capacity: Option<u16>,
    pub replacement: Option<Replacement>,
}

#[frame_support::storage_alias]
type RosterPolicies = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, Policy, ValueQuery>;

pub fn get(asset: &AssetId) -> Policy {
    RosterPolicies::get(asset)
}

pub(super) fn deactivate(asset: &AssetId) {
    RosterPolicies::remove(asset);
}

fn mechanism_limit(asset: &AssetId, state: &State) -> u16 {
    let active = super::mechanisms::roster_limit(asset, state.config.mode);
    state.pending.as_ref().map_or(active, |p| {
        active.min(super::mechanisms::roster_limit(asset, p.config.mode))
    })
}

pub fn limit(asset: &AssetId, state: &State) -> u16 {
    let maximum = mechanism_limit(asset, state);
    get(asset).capacity.unwrap_or(maximum).min(maximum)
}

pub(super) fn configure(
    asset: &AssetId,
    state: &State,
    actor: &Account,
    version: u32,
    policy: Policy,
) -> Result<()> {
    authorize_weights_change(asset, actor, state, version)?;
    if get(asset) == policy {
        return Err("roster policy already active".into());
    }
    let maximum = mechanism_limit(asset, state);
    let limit = policy.capacity.unwrap_or(maximum);
    if limit == 0
        || limit > maximum
        || state
            .members
            .iter()
            .skip(limit as usize)
            .any(Option::is_some)
    {
        return Err("roster capacity must fit its mechanism and every occupied UID".into());
    }
    if policy
        .replacement
        .is_some_and(|p| p.owner_protected > limit || p.min_nonimmune.is_some_and(|n| n >= limit))
    {
        return Err("protected UID counts must fit the roster".into());
    }
    subnets::apply_epoch_config(asset, version, state.config)?;
    if policy == Policy::default() {
        deactivate(asset);
    } else {
        RosterPolicies::insert(asset, policy);
    }
    Ok(())
}

fn protected_owner_uids(
    asset: &AssetId,
    s: &State,
    owner: &Account,
    limit: u16,
) -> alloc::collections::BTreeSet<usize> {
    if limit == 0 {
        return Default::default();
    }
    // The designated owner UID has priority, then its oldest linked work keys.
    let designated = super::designated_operator(asset, owner);
    let mut keys = Vec::new();
    for (uid, member) in s.members.iter().enumerate() {
        let Some(m) = member else { continue };
        if Some(m.account) == designated || m.account == *owner || hotkeys::roles(asset, &m.account).0 == *owner {
            keys.push((Some(m.account) != designated, m.registered, uid));
        }
    }
    keys.sort_unstable();
    keys.into_iter()
        .take(usize::from(limit))
        .map(|(_, _, uid)| uid)
        .collect()
}

fn candidate(
    asset: &AssetId,
    s: &State,
    owner: &Account,
    height: u32,
    gated_only: bool,
) -> Result<usize> {
    let rule = get(asset).replacement.ok_or("epoch roster is full")?;
    let owners = protected_owner_uids(asset, s, owner, rule.owner_protected);
    let scores = discovery::LastMetrics::get(asset);
    let mut mature = None;
    let mut immune = None;
    let mut mature_count = 0;
    for (uid, slot) in s.members.iter().enumerate() {
        let Some(member) = slot else { continue };
        if owners.contains(&uid) {
            continue;
        }
        if gated_only
            && !hotkeys::roles(asset, &member.account)
                .1
                .is_some_and(|k| subnets::admitted(asset, &k))
        {
            continue;
        }
        // Previous occupants' metrics remain part of the historical receipt only.
        let emission = s
            .last
            .as_ref()
            .filter(|r| member.registered < r.through)
            .and_then(|_| scores.as_ref()?.get(uid))
            .map_or(0, |m| m.emission);
        let key = (emission, member.registered, uid);
        let best = if height.saturating_sub(member.registered) < rule.immunity_blocks {
            &mut immune
        } else {
            mature_count += 1;
            &mut mature
        };
        if best.is_none_or(|old| key < old) {
            *best = Some(key);
        }
    }
    let pick = match rule.min_nonimmune {
        Some(floor) if mature_count <= floor => immune,
        _ => mature,
    };
    pick.map(|(_, _, uid)| uid)
        .ok_or_else(|| "no replaceable UID under the subnet immunity policy".into())
}

pub(super) fn insert(
    asset: &AssetId,
    s: &mut State,
    owner: &Account,
    member: Member,
) -> Result<()> {
    let maximum = usize::from(limit(asset, s));
    if s.members.len() < maximum || s.members.iter().take(maximum).any(Option::is_none) {
        return s.add_member_below(member, maximum);
    }
    let uid = candidate(asset, s, owner, member.registered, false)?;
    retire(asset, s, uid, true)?;
    s.add_member_below(member, maximum)
}

/// Used inside the registration storage transaction before validating and charging
/// a full fee/PoW gate. If the entrant fails, both the gate and UID are restored.
pub(crate) fn make_gate_room(asset: &AssetId, height: u32, owner: &Account) -> Result<()> {
    ensure_current(asset, height)?;
    let mut s = state(asset).ok_or("epoch not active")?;
    let uid = candidate(asset, &s, owner, height, true)?;
    retire(asset, &mut s, uid, true)?;
    save(asset, &s);
    Ok(())
}

pub(super) fn retire(asset: &AssetId, s: &mut State, uid: usize, evicted: bool) -> Result<()> {
    let departing = s.members[uid]
        .take()
        .ok_or("participant no longer enrolled")?
        .account;
    if evicted {
        if let Some(key) = hotkeys::roles(asset, &departing).1 {
            subnets::release_epoch_gate(asset, &key)?;
        }
    }
    hotkeys::detach(asset, &departing);
    #[cfg(feature = "serving-v36")]
    super::weight_delegates::forget(asset, &departing);
    commit_reveal::forget(asset, &departing);
    super::grade_policy::forget_submissions(asset, &departing);
    discovery::remove(asset, &departing);
    super::mechanisms::forget_uid(asset, uid as u16);
    super::children::forget(asset, &departing);
    while s.members.len() > usize::from(MAX_YUMA_UIDS) && matches!(s.members.last(), Some(None)) {
        s.members.pop();
    }
    BurnColumns::mutate_extant(asset, |history| {
        if let Some(bond) = history.bonds.get_mut(uid) {
            *bond = 0;
        }
    });
    if let Some(consensus) = s.consensus.get_mut(uid) {
        *consensus = 0;
    }
    for member in s.members.iter_mut().flatten() {
        member
            .weights
            .retain(|(target, _)| usize::from(*target) != uid);
        if let Some(bond) = member.bonds.get_mut(uid) {
            *bond = 0;
        }
    }
    Ok(())
}
