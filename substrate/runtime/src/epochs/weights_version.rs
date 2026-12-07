//! The minimum scoring software version a subnet accepts from its validators.
use super::*;

#[derive(Clone, Default, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct VersionPolicy {
    pub minimum: u64,
    pub pending: Option<(u64, u32)>, // minimum and the owner's approved subnet rules version
}

#[frame_support::storage_alias]
type WeightsVersions = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, VersionPolicy>;

pub fn get(asset: &AssetId) -> VersionPolicy {
    WeightsVersions::get(asset).unwrap_or_default()
}

pub(crate) fn check(call: &EpochCall) -> Result<()> {
    let version = match call {
        #[cfg(feature = "serving-v36")]
        EpochCall::SetMechanismWeightsFor { version_key, .. }
        | EpochCall::RevealMechanismWeightsFor { version_key, .. } => *version_key,
        EpochCall::MechanismGrade { grade, .. } => match grade.version() {Some(v)=>v,None=>return Ok(())},
        EpochCall::SetWeights { .. } => 0,
        EpochCall::SetWeightsVersioned { version_key, .. }
        | EpochCall::RelayTimedWeights { version_key, .. }
        | EpochCall::SetMechanismWeights { version_key, .. }
        | EpochCall::RevealWeights { version_key, .. } => *version_key,
        _ => return Ok(()),
    };
    if version < get(call.asset()).minimum {
        return Err("weights version is below the subnet minimum".into());
    }
    Ok(())
}

pub(super) fn schedule(
    asset: &AssetId,
    actor: &Account,
    state: &State,
    version: u32,
    minimum: u64,
) -> Result<()> {
    super::authorize_weights_change(asset, actor, state, version)?;
    let mut policy = get(asset);
    if policy.minimum == minimum {
        return Err("weights version minimum is already active".into());
    }
    policy.pending = Some((minimum, version));
    WeightsVersions::insert(asset, policy);
    Ok(())
}

pub(super) fn advance(asset: &AssetId, config: Config) -> Result<()> {
    let Some((minimum, version)) = get(asset).pending else {
        return Ok(());
    };
    subnets::apply_epoch_config(asset, version, config)?;
    if minimum == 0 {
        remove(asset);
    } else {
        WeightsVersions::insert(
            asset,
            VersionPolicy {
                minimum,
                pending: None,
            },
        );
    }
    Ok(())
}

pub(super) fn remove(asset: &AssetId) {
    WeightsVersions::remove(asset);
}
