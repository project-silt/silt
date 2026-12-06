//! A registered hotkey may authorize one account to grade on each active mechanism.
use super::*;

type Grants = [Option<(u32, Account)>; mechanisms::MAX_MECHANISMS as usize];
#[frame_support::storage_alias]
type WeightDelegates =
    StorageDoubleMap<SiltEpochs, Blake2_128Concat, AssetId, Blake2_128Concat, Account, Grants>;
#[frame_support::storage_alias]
type LaneRetirements = StorageMap<
    SiltEpochs,
    Blake2_128Concat,
    AssetId,
    [u32; mechanisms::MAX_MECHANISMS as usize],
    ValueQuery,
>;

pub(crate) fn get(asset: &AssetId, mechanism: u8, hotkey: &Account) -> Option<Account> {
    if mechanism >= mechanisms::count(asset) {
        return None;
    }
    let operator = signing_operator(asset, hotkey).ok()?;
    let lane = usize::from(mechanism);
    let (generation, delegate) = WeightDelegates::get(asset, operator)?[lane]?;
    (generation == LaneRetirements::get(asset)[lane]).then_some(delegate)
}

pub(super) fn set(
    asset: &AssetId,
    mechanism: u8,
    operator: &Account,
    delegate: Option<Account>,
) -> Result<()> {
    if mechanism >= mechanisms::count(asset) {
        return Err("weight delegate requires an active mechanism".into());
    }
    let lane = usize::from(mechanism);
    let grant = delegate.map(|account| (LaneRetirements::get(asset)[lane], account));
    WeightDelegates::mutate_exists(asset, operator, |row| {
        let grants = row.get_or_insert([None; mechanisms::MAX_MECHANISMS as usize]);
        grants[lane] = grant;
        if grants.iter().all(Option::is_none) {
            *row = None;
        }
    });
    Ok(())
}

// A retired lane can be reused. Mark its old grants inert without scanning the
// roster. Per-operator storage is bounded by the maximum active mechanism count
// and is removed when that UID retires. Policy versions increase monotonically.
pub(super) fn retire_lanes(asset: &AssetId, lanes: core::ops::Range<usize>, version: u32) {
    if !lanes.is_empty() {
        LaneRetirements::mutate(asset, |generations| generations[lanes].fill(version));
    }
}

pub(super) fn forget(asset: &AssetId, operator: &Account) {
    WeightDelegates::remove(asset, operator);
}

pub(super) fn deactivate(asset: &AssetId) {
    LaneRetirements::remove(asset);
}

/// Only these four grading operations may acquire the registered validator's authority.
/// Fee charging and signature checks have already identified the outer caller.
pub(crate) fn direct(call: &EpochCall) -> Option<(u8, &Account, EpochCall)> {
    use lane_grade::{Grade, Preimage};
    use EpochCall::*;
    let asset = call.asset();
    let grade_call = |mechanism: u8, grade: Grade| {
        if mechanism == 0 {
            grade.expand(asset)
        } else {
            MechanismGrade {
                asset: asset.clone(),
                mechanism,
                grade,
            }
        }
    };
    Some(match call {
        SetMechanismWeightsFor {
            mechanism,
            hotkey,
            weights,
            version_key,
            ..
        } => {
            let inner = if *mechanism == 0 {
                SetWeightsVersioned {
                    asset: asset.clone(),
                    weights: weights.clone(),
                    version_key: *version_key,
                }
            } else {
                SetMechanismWeights {
                    asset: asset.clone(),
                    mechanism: *mechanism,
                    weights: weights.clone(),
                    version_key: *version_key,
                }
            };
            (*mechanism, hotkey, inner)
        }
        CommitMechanismWeightsFor {
            mechanism,
            hotkey,
            commit_hash,
            ..
        } => (
            *mechanism,
            hotkey,
            grade_call(
                *mechanism,
                Grade::Commit {
                    commit_hash: *commit_hash,
                },
            ),
        ),
        RevealMechanismWeightsFor {
            mechanism,
            hotkey,
            uids,
            values,
            salt,
            version_key,
            ..
        } => (
            *mechanism,
            hotkey,
            grade_call(
                *mechanism,
                Grade::Reveal(Preimage {
                    hotkey: *hotkey,
                    uids: uids.clone(),
                    values: values.clone(),
                    salt: salt.clone(),
                    version_key: *version_key,
                }),
            ),
        ),
        CommitTimedMechanismWeightsFor {
            mechanism,
            hotkey,
            commit_hash,
            round,
            ciphertext,
            ..
        } => (
            *mechanism,
            hotkey,
            grade_call(
                *mechanism,
                Grade::Timed {
                    commit_hash: *commit_hash,
                    round: *round,
                    ciphertext: ciphertext.clone(),
                },
            ),
        ),
        _ => return None,
    })
}
