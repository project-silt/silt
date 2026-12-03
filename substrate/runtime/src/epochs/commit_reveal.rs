//! Manual, validator-revealed weight commitments (Subtensor CR v2).
use super::*;

pub type Salt = BoundedVec<u16, ConstU32<256>>;
pub type Commits = BoundedVec<Commit, ConstU32<10>>;
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Commit {
    pub hash: [u8; 32],
    pub epoch: u32,
    pub height: u32,
}
#[derive(Clone, Default, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct PolicyState {
    pub period: u16,
    pub epoch: u32,
    pub pending: Option<(u16, u32)>, // next period, expected subnet rules version
}
#[frame_support::storage_alias]
type Policies = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, PolicyState>;
#[frame_support::storage_alias]
type Queues =
    StorageDoubleMap<SiltEpochs, Blake2_128Concat, AssetId, Blake2_128Concat, Account, Commits>;

pub fn policy(asset: &AssetId) -> PolicyState {
    Policies::get(asset).unwrap_or_default()
}
pub fn commits(asset: &AssetId, operator: &Account) -> Commits {
    Queues::get(asset, operator).unwrap_or_default()
}
pub(super) fn forget(asset: &AssetId, operator: &Account) {
    for mechanism in 0..mechanisms::count(asset) {
        forget_queue(asset,&lane_grade::queue_id(operator,mechanism));
    }
}
pub(super) fn forget_queue(asset: &AssetId, operator:&Account) {
    Queues::remove(asset, operator);
    timed_grades::forget(asset, operator);
}
pub(super) fn deactivate(asset: &AssetId) {
    Policies::remove(asset);
}
pub(crate) fn pending(asset: &AssetId) -> bool {
    policy(asset).pending.is_some()
}

pub(super) fn schedule(
    asset: &AssetId,
    actor: &Account,
    state: &State,
    version: u32,
    period: u16,
) -> Result<()> {
    super::authorize_weights_change(asset, actor, state, version)?;
    let mut p = policy(asset);
    if period > 100 || p.period == period {
        return Err("invalid or pending commit/reveal change".into());
    }
    p.pending = Some((period, version));
    Policies::insert(asset, p);
    Ok(())
}

pub(super) fn advance(asset: &AssetId, state: &State) -> Result<()> {
    let Some(mut p) = Policies::get(asset) else {
        return Ok(());
    };
    p.epoch = p.epoch.checked_add(1).ok_or("subnet epoch overflow")?;
    if let Some((period, version)) = p.pending.take() {
        // A changed reveal period never reinterprets commitments under the old settings.
        if p.period != 0 {
            for member in state.members.iter().flatten() {
                forget(asset, &member.account);
            }
        }
        subnets::apply_epoch_config(asset, version, state.config)?;
        p.period = period;
    }
    if p.period == 0 {
        Policies::remove(asset);
    } else {
        Policies::insert(asset, p);
    }
    Ok(())
}

pub(super) fn commit(
    asset: &AssetId,
    operator: &Account,
    hash: [u8; 32],
    height: u32,
) -> Result<()> {
    let p = policy(asset);
    if p.period == 0 {
        return Err("manual commit/reveal is disabled".into());
    }
    let mut q = commits(asset, operator);
    q.retain(|c| c.epoch.saturating_add(u32::from(p.period)) >= p.epoch);
    q.try_push(Commit {
        hash,
        height,
        epoch: p.epoch,
    })
    .map_err(|_| "ten unrevealed weight commitments already exist")?;
    Queues::insert(asset, operator, q);
    Ok(())
}

pub fn commitment(
    hotkey: &Account,
    netuid: u64,
    uids: &[u16],
    values: &[u16],
    salt: &[u16],
    version_key: u64,
) -> [u8; 32] {
    let data = if let Ok(netuid) = u16::try_from(netuid) {
        (hotkey, netuid, uids, values, salt, version_key).encode()
    } else {
        (
            b"silt/weight-commit/u64/v1".as_slice(),
            hotkey,
            netuid,
            uids,
            values,
            salt,
            version_key,
        )
            .encode()
    };
    sp_io::hashing::blake2_256(&data)
}
pub(super) fn reveal(asset: &AssetId, operator: &Account, hash: [u8; 32]) -> Result<u32> {
    let p = policy(asset);
    if p.period == 0 {
        return Err("manual commit/reveal is disabled".into());
    }
    let mut q = commits(asset, operator);
    q.retain(|c| c.epoch.saturating_add(u32::from(p.period)) >= p.epoch);
    let i = q
        .iter()
        .position(|c| c.hash == hash)
        .ok_or("no unexpired matching weight commitment")?;
    if p.epoch != q[i].epoch.saturating_add(u32::from(p.period)) {
        return Err("outside the weight reveal epoch".into());
    }
    let height = q[i].height;
    let remaining: Commits = q
        .into_inner()
        .into_iter()
        .skip(i + 1)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "invalid queue length")?;
    if remaining.is_empty() {
        forget_queue(asset, operator);
    } else {
        timed_grades::retain_queued(asset, operator, &remaining);
        Queues::insert(asset, operator, remaining);
    }
    Ok(height)
}
/// Earliest unexpired commitment masks weight columns registered after that block.
pub(super) fn earliest(asset: &AssetId, operator: &Account, policy: &PolicyState) -> Option<u32> {
    if policy.period == 0 {
        return None;
    }
    commits(asset, operator)
        .iter()
        .filter(|c| c.epoch.saturating_add(u32::from(policy.period)) >= policy.epoch)
        .map(|c| c.height)
        .min()
}
