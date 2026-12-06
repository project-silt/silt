//! Independent grade and bond histories over one UID roster and one issuance budget.
use super::*;

pub(super) const MAX_MECHANISMS: u32 = 8;
pub type Shares = BoundedVec<u16, ConstU32<MAX_MECHANISMS>>;
#[derive(Default, Debug, Clone, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Policy {
    pub split: Shares,
    pub pending: Option<(Shares, u32)>,
}
#[frame_support::storage_alias]
type Mechanisms = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, Policy>;
#[derive(Default, Debug, Clone, Encode, Decode, TypeInfo)]
struct Row {
    updated: u32,
    weights: Weights,
    bonds: Roster<u16>,
}
#[derive(Default, Clone, Encode, Decode, TypeInfo)]
struct History {
    rows: Roster<Option<Row>>,
    consensus: Roster<u16>,
    burn: Option<BurnColumn>,
}
#[frame_support::storage_alias]
type Histories = StorageDoubleMap<SiltEpochs, Blake2_128Concat, AssetId, Twox64Concat, u8, History>;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Terms {
    pub through: u32,
    pub miner_budget: u64,
    pub dividend_budget: u64,
    pub burned: u64,
    pub metrics: Roster<discovery::Metrics>,
    pub scores: Roster<(u64, u64)>,
    pub payouts: Roster<(Account, u64, u64)>,
}
#[frame_support::storage_alias]
pub(super) type LastTerms =
    StorageDoubleMap<SiltEpochs, Blake2_128Concat, AssetId, Twox64Concat, u8, Terms>;
pub fn terms(asset: &AssetId, mechanism: u8) -> Option<Terms> {
    LastTerms::get(asset, mechanism)
}

pub fn get(asset: &AssetId) -> Policy {
    Mechanisms::get(asset).unwrap_or_else(|| Policy {
        split: vec![u16::MAX].try_into().expect("one mechanism fits"),
        pending: None,
    })
}
pub(crate) fn count(asset: &AssetId) -> u8 {
    get(asset).split.len() as u8
}
pub(crate) fn roster_limit(asset: &AssetId, mode: Mode) -> u16 {
    let p = get(asset);
    let count = p
        .split
        .len()
        .max(p.pending.as_ref().map_or(0, |(v, _)| v.len()));
    mode.uid_limits().roster / count as u16
}
pub(super) fn fits(asset: &AssetId, state: &State, config: &Config) -> Result<()> {
    if !state.fits_uid_limit(roster_limit(asset, config.mode)) {
        return Err("registered UIDs exceed the mechanism roster limit".into());
    }
    Ok(())
}
pub(super) fn schedule(
    asset: &AssetId,
    state: &State,
    actor: &Account,
    version: u32,
    split: &Shares,
) -> Result<()> {
    authorize_weights_change(asset, actor, state, version)?;
    if split.is_empty() || split.iter().map(|v| u32::from(*v)).sum::<u32>() != u32::from(u16::MAX) {
        return Err("mechanism split must sum to 65535".into());
    }
    if !state.fits_uid_limit(state.config.mode.uid_limits().roster / split.len() as u16) {
        return Err("reduce the occupied UID span before adding mechanisms".into());
    }
    let mut p = get(asset);
    if p.split == *split {
        return Err("mechanism split is already active".into());
    }
    p.pending = Some((split.clone(), version));
    Mechanisms::insert(asset, p);
    Ok(())
}
pub(super) fn pending(asset: &AssetId) -> bool {
    Mechanisms::get(asset).is_some_and(|p| p.pending.is_some())
}

/// The former epoch pays using its original shape. Only after the boundary do
/// unreachable vacant UIDs and their grade columns leave active storage.
fn trim(asset: &AssetId, state: &mut State, count: usize) {
    let limit = usize::from(state.config.mode.uid_limits().roster) / count;
    if state.members.len() <= limit {
        return;
    }
    debug_assert!(state.fits_uid_limit(limit as u16));
    state.members.truncate(limit);
    state.consensus.truncate(limit);
    for m in state.members.iter_mut().flatten() {
        m.bonds.truncate(limit);
    }
    BurnColumns::mutate_extant(asset, |column| column.bonds.truncate(limit));
    for id in 1..count {
        Histories::mutate_exists(asset, id as u8, |entry| {
            let Some(h) = entry else { return };
            h.rows.truncate(limit);
            h.consensus.truncate(limit);
            for row in h.rows.iter_mut().flatten() {
                row.bonds.truncate(limit);
            }
            if let Some(burn) = &mut h.burn {
                burn.bonds.truncate(limit);
            }
        });
    }
}

pub(super) fn trim_for_mode(asset: &AssetId, state: &mut State) {
    trim(asset, state, usize::from(count(asset)));
}

pub(super) fn advance(asset: &AssetId, state: &mut State) -> Result<()> {
    let Some(mut p) = Mechanisms::get(asset) else {
        return Ok(());
    };
    if let Some((split, v)) = p.pending.take() {
        subnets::apply_epoch_config(asset, v, state.config)?;
        #[cfg(feature = "serving-v36")]
        super::weight_delegates::retire_lanes(asset, split.len()..p.split.len(), v);
        for id in split.len()..p.split.len() {
            Histories::remove(asset, id as u8);
            LastTerms::remove(asset, id as u8);
            for member in state.members.iter().flatten() {
                grade_policy::forget_mechanism(asset, &member.account, id as u8);
                commit_reveal::forget_queue(
                    asset,
                    &lane_grade::queue_id(&member.account, id as u8),
                );
            }
        }
        trim(asset, state, split.len());
        p.split = split;
        if p.split.len() == 1 {
            LastTerms::remove(asset, 0);
            Mechanisms::remove(asset);
        } else {
            Mechanisms::insert(asset, p);
        }
    }
    Ok(())
}
pub(super) fn remove(asset: &AssetId) {
    for id in 0..count(asset) {
        Histories::remove(asset, id);
        LastTerms::remove(asset, id);
    }
    Mechanisms::remove(asset);
}
fn project(base: &State, history: &History) -> State {
    let mut state = base.clone();
    state.consensus = history.consensus.clone();
    for (i, slot) in state.members.iter_mut().enumerate() {
        let Some(member) = slot else { continue };
        let row = history.rows.get(i).and_then(Option::as_ref);
        member.updated = row.map_or(member.registered, |r| r.updated);
        member.weights = row.map_or_else(Weights::default, |r| r.weights.clone());
        member.bonds = row.map_or_else(Roster::default, |r| r.bonds.clone());
    }
    state
}
pub fn view(asset: &AssetId, id: u8) -> Option<State> {
    if id >= count(asset) {
        return None;
    }
    let base = super::state(asset)?;
    Some(if id == 0 {
        base
    } else {
        project(&base, &Histories::get(asset, id).unwrap_or_default())
    })
}
pub(super) fn open(asset: &AssetId, id: u8, base: &State) -> (State, Option<BurnColumn>) {
    let h = Histories::get(asset, id).unwrap_or_default();
    (project(base, &h), h.burn)
}
pub(super) fn save_history(asset: &AssetId, id: u8, state: State, burn: Option<BurnColumn>) {
    let rows = state
        .members
        .into_iter()
        .map(|m| {
            m.map(|m| Row {
                updated: m.updated,
                weights: m.weights,
                bonds: m.bonds,
            })
        })
        .collect::<Vec<_>>()
        .try_into()
        .expect("same bounded UID roster");
    Histories::insert(
        asset,
        id,
        History {
            rows,
            consensus: state.consensus,
            burn,
        },
    );
}
pub(super) fn forget_uid(asset: &AssetId, uid: u16) {
    let i = usize::from(uid);
    for id in 1..count(asset) {
        Histories::mutate_exists(asset, id, |entry| {
            let Some(h) = entry else { return };
            if let Some(slot) = h.rows.get_mut(i) {
                *slot = None;
            }
            if let Some(c) = h.consensus.get_mut(i) {
                *c = 0;
            }
            if let Some(b) = h.burn.as_mut().and_then(|b| b.bonds.get_mut(i)) {
                *b = 0;
            }
            for row in h.rows.iter_mut().flatten() {
                row.weights.retain(|(u, _)| *u != uid);
                if let Some(b) = row.bonds.get_mut(i) {
                    *b = 0;
                }
            }
        });
    }
}
pub(super) fn write(
    asset: &AssetId,
    base: &State,
    uid: usize,
    height: u32,
    id: u8,
    weights: &Weights,
) -> Result<()> {
    if id == 0 || id >= count(asset) {
        return Err("secondary scoring mechanism not active".into());
    }
    if commit_reveal::policy(asset).period != 0 {
        return Err("submit committed weights through reveal".into());
    }
    let (mut s, burn) = open(asset, id, base);
    let op = s.members[uid]
        .as_ref()
        .ok_or("account not enrolled")?
        .account;
    grade_policy::note_submission(asset, &op, id, height)?;
    super::write_weights(asset, &mut s, uid, height, weights)?;
    save_history(asset, id, s, burn);
    Ok(())
}
/// Subtensor's split_emissions sends each independently rounded remainder to mechanism zero.
pub(super) fn budgets(split: &Shares, amount: u64) -> Vec<u64> {
    let mut result: Vec<_> = split
        .iter()
        .map(|p| (u128::from(amount) * u128::from(*p) / u128::from(u16::MAX)) as u64)
        .collect();
    let remainder = amount - result.iter().sum::<u64>();
    result[0] += remainder;
    result
}

/// Match Subtensor's U64F64 ratio truncated before multiplying the display term.
pub(super) fn weighted(value: u64, part: u64, total: u64, first: bool) -> u64 {
    if total == 0 {
        return if first { value } else { 0 };
    }
    let weight = (u128::from(part) << 64) / u128::from(total);
    ((u128::from(value) * weight) >> 64) as u64
}
