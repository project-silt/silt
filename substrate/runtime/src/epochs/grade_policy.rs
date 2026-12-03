//! Optional admission checks for a validator's grading row.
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
pub struct Limits {
    pub min_allowed_weights: u16,
    pub max_weights_limit: u16,
    pub weights_rate_limit: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            min_allowed_weights: 0,
            max_weights_limit: u16::MAX,
            weights_rate_limit: 0,
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct GradePolicy {
    pub active: Limits,
    pub pending: Option<(Limits, u32)>,
}

#[frame_support::storage_alias]
type GradePolicies = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, GradePolicy>;
type LastByMechanism = BoundedVec<(u8, u32), ConstU32<256>>;
#[frame_support::storage_alias]
type GradeUpdates = StorageDoubleMap<
    SiltEpochs,
    Blake2_128Concat,
    AssetId,
    Blake2_128Concat,
    Account,
    LastByMechanism,
    ValueQuery,
>;

pub fn get(asset: &AssetId) -> GradePolicy {
    GradePolicies::get(asset).unwrap_or_default()
}

pub fn active_subnet(asset: &AssetId) -> Option<GradePolicy> {
    Epochs::contains_key(asset).then(|| get(asset))
}

pub(super) fn schedule(
    asset: &AssetId,
    actor: &Account,
    state: &State,
    version: u32,
    limits: Limits,
) -> Result<()> {
    super::authorize_weights_change(asset, actor, state, version)?;
    let mut policy = get(asset);
    if policy.active == limits {
        return Err("grading limits are already active".into());
    }
    if limits.min_allowed_weights > state.config.mode.uid_limits().roster {
        return Err("minimum grading coverage exceeds subnet capacity".into());
    }
    policy.pending = Some((limits, version));
    GradePolicies::insert(asset, policy);
    Ok(())
}

pub(super) fn advance(asset: &AssetId, config: Config) -> Result<()> {
    if let Some((active, version)) = get(asset).pending {
        subnets::apply_epoch_config(asset, version, config)?;
        if active == Limits::default() {
            GradePolicies::remove(asset);
        } else {
            GradePolicies::insert(
                asset,
                GradePolicy {
                    active,
                    pending: None,
                },
            );
        }
    }
    Ok(())
}

/// Call after Yuma max-upscaling and duplicate/registration validation.
pub(super) fn validate(
    asset: &AssetId,
    state: &State,
    uid: usize,
    row: &[(u16, u16)],
) -> Result<()> {
    if row.len() == 1 && usize::from(row[0].0) == uid {
        return Ok(()); // Subtensor's single-self exception.
    }
    let limits = get(asset).active;
    if limits.min_allowed_weights > 0 {
        let occupied = state.members.iter().flatten().count();
        let count = row.iter().filter(|(target, _)| *target != BURN_UID).count();
        if count < occupied.min(usize::from(limits.min_allowed_weights)) {
            return Err("grade covers fewer registered UIDs than the subnet minimum".into());
        }
    }
    if limits.max_weights_limit < u16::MAX {
        let total: u64 = row.iter().map(|&(_, value)| u64::from(value)).sum();
        let largest = row
            .iter()
            .map(|&(_, value)| u64::from(value))
            .max()
            .unwrap_or(0);
        let within = if state.config.mode == Mode::Null {
            largest * u64::from(u16::MAX) <= total * u64::from(limits.max_weights_limit)
        } else {
            // Match Subtensor's two truncated I32F32 ratios, including a zero row.
            (largest << 32).checked_div(total).unwrap_or(0)
                <= (u64::from(limits.max_weights_limit) << 32) / u64::from(u16::MAX)
        };
        if !within {
            return Err("grade exceeds the subnet maximum per-UID share".into());
        }
    }
    Ok(())
}

/// Record only successful public submissions and commits. The epoch dispatch is transactional.
pub(super) fn note_submission(
    asset: &AssetId,
    operator: &Account,
    mechanism: u8,
    height: u32,
) -> Result<()> {
    let delay = get(asset).active.weights_rate_limit;
    GradeUpdates::try_mutate(asset, operator, |last| -> Result<()> {
        if let Some((_, previous)) = last.iter_mut().find(|(id, _)| *id == mechanism) {
            if height.saturating_sub(*previous) < delay {
                return Err("weights submitted before the subnet cooldown elapsed".into());
            }
            *previous = height;
        } else {
            last.try_push((mechanism, height))
                .map_err(|_| "too many recorded mechanisms")?;
        }
        Ok(())
    })
}

pub(super) fn forget_submissions(asset: &AssetId, operator: &Account) {
    GradeUpdates::remove(asset, operator);
}

pub(super) fn forget_mechanism(asset: &AssetId, operator: &Account, mechanism: u8) {
    GradeUpdates::mutate_exists(asset, operator, |entry| {
        if let Some(updates) = entry.as_mut() {
            updates.retain(|(id, _)| *id != mechanism);
            if updates.is_empty() {
                *entry = None;
            }
        }
    });
}

pub(super) fn deactivate(asset: &AssetId) {
    GradePolicies::remove(asset);
}
