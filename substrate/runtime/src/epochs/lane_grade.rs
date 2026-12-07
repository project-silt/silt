//! The same commitment and permission checks apply in every scoring mechanism.
use super::*;

#[derive(
    Clone,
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
pub struct Preimage {
    pub hotkey: Account,
    pub uids: WeightRow<u16>,
    pub values: WeightRow<u16>,
    pub salt: commit_reveal::Salt,
    pub version_key: u64,
}
#[derive(
    Clone,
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
pub enum Grade {
    Commit {
        commit_hash: [u8; 32],
    },
    Timed {
        commit_hash: [u8; 32],
        round: u64,
        ciphertext: timed_grades::Ciphertext,
    },
    Reveal(Preimage),
    Relay {
        operator: Account,
        data: Preimage,
    },
}

impl Grade {
    pub(crate) fn version(&self) -> Option<u64> {
        match self {
            Self::Reveal(p) | Self::Relay { data: p, .. } => Some(p.version_key),
            _ => None,
        }
    }
    pub(super) fn expand(&self, asset: &AssetId) -> EpochCall {
        let asset = asset.clone();
        match self {
            Self::Commit { commit_hash } => EpochCall::CommitWeights {
                asset,
                commit_hash: *commit_hash,
            },
            Self::Timed {
                commit_hash,
                round,
                ciphertext,
            } => EpochCall::CommitTimedWeights {
                asset,
                commit_hash: *commit_hash,
                round: *round,
                ciphertext: ciphertext.clone(),
            },
            Self::Reveal(p) => EpochCall::RevealWeights {
                asset,
                hotkey: p.hotkey,
                uids: p.uids.clone(),
                values: p.values.clone(),
                salt: p.salt.clone(),
                version_key: p.version_key,
            },
            Self::Relay { operator, data: p } => EpochCall::RelayTimedWeights {
                asset,
                operator: *operator,
                hotkey: p.hotkey,
                uids: p.uids.clone(),
                values: p.values.clone(),
                salt: p.salt.clone(),
                version_key: p.version_key,
            },
        }
    }
}
// The main queue keeps its original storage encoding through the v17 upgrade.
// Operators never sign for these domain-separated internal storage keys.
pub(crate) fn queue_id(operator: &Account, mechanism: u8) -> Account {
    if mechanism == 0 {
        return *operator;
    }
    use sha2::{Digest, Sha384};
    Sha384::new()
        .chain_update(b"silt/epoch-queue/v18")
        .chain_update(operator)
        .chain_update([mechanism])
        .finalize()[..32]
        .try_into()
        .expect("32 bytes")
}

pub(super) fn hash(
    hot: &Account,
    netuid: u64,
    mech: u8,
    uids: &[u16],
    values: &[u16],
    salt: &[u16],
    ver: u64,
) -> [u8; 32] {
    if mech == 0 || netuid < 4096 {
        return commit_reveal::commitment(
            hot,
            netuid + u64::from(mech) * 4096,
            uids,
            values,
            salt,
            ver,
        );
    }
    sp_io::hashing::blake2_256(
        &(
            b"silt/weight-commit/mechanism/v18".as_slice(),
            netuid,
            mech,
            hot,
            uids,
            values,
            salt,
            ver,
        )
            .encode(),
    )
}

pub(super) fn apply_secondary(
    asset: &AssetId,
    s: &State,
    actor: &Account,
    height: u32,
    mechanism: u8,
    grade: &Grade,
) -> Result<()> {
    if mechanism == 0 || mechanism >= mechanisms::count(asset) {
        return Err("inactive secondary mechanism".into());
    }
    let (mut track, burn) = mechanisms::open(asset, mechanism, s);
    apply(
        asset,
        &mut track,
        actor,
        height,
        mechanism,
        &grade.expand(asset),
    )?;
    mechanisms::save_history(asset, mechanism, track, burn);
    Ok(())
}

pub(super) fn apply(
    asset: &AssetId,
    s: &mut State,
    actor: &Account,
    height: u32,
    mechanism: u8,
    call: &EpochCall,
) -> Result<()> {
    let signer = signing_operator(asset, actor).ok();
    let uid = s
        .members
        .iter()
        .position(|m| m.as_ref().is_some_and(|m| Some(m.account) == signer));
    match call {
        EpochCall::CommitWeights { commit_hash, .. }
        | EpochCall::CommitTimedWeights { commit_hash, .. } => {
            let member = s.members[uid.ok_or("commit hotkey not enrolled")?]
                .as_mut()
                .ok_or("missing member")?;
            if s.config.mode == Mode::Null && !member.permitted {
                return Err("validator has no Null weight permit".into());
            }
            if (cfg!(feature = "serving-v36") || matches!(call, EpochCall::CommitTimedWeights { .. }))
                && !may_grade(asset, s.config.mode, member) {
                return Err("validator has no epoch permit".into());
            }
            grade_policy::note_submission(asset, &member.account, mechanism, height)?;
            let queue = queue_id(&member.account, mechanism);
            if let EpochCall::CommitTimedWeights {
                round, ciphertext, ..
            } = call
            {
                timed_grades::store(asset, &queue, actor, *commit_hash, *round, ciphertext)?;
            }
            commit_reveal::commit(asset, &queue, *commit_hash, height)?;
            member.updated = height;
        }
        EpochCall::RevealWeights {
            hotkey,
            uids,
            values,
            salt,
            version_key,
            ..
        }
        | EpochCall::RelayTimedWeights {
            hotkey,
            uids,
            values,
            salt,
            version_key,
            ..
        } => {
            let netuid = subnets::Netuids::get(asset).ok_or("subnet ID not assigned yet")?;
            let hash = hash(hotkey, netuid, mechanism, uids, values, salt, *version_key);
            let (uid, signer) = if let EpochCall::RelayTimedWeights { operator, .. } = call {
                let envelope = timed_grades::current(asset, &queue_id(operator, mechanism))
                    .ok_or("no pending timed grade")?;
                if envelope.commit_hash != hash
                    || signing_operator(asset, &envelope.signer)? != *operator
                {
                    return Err(
                        "relayed weights differ from the registered signer's commitment".into(),
                    );
                }
                let index = s
                    .members
                    .iter()
                    .position(|m| m.as_ref().is_some_and(|m| m.account == *operator))
                    .ok_or("timed grade operator is no longer enrolled")?;
                (index, envelope.signer)
            } else {
                (uid.ok_or("reveal hotkey not enrolled")?, *actor)
            };
            if !crate::account_auth::matches_weight_hotkey(hotkey, &signer)
                || uids.len() != values.len()
            {
                return Err("weight reveal signer or vector length mismatch".into());
            }
            let member = s.members[uid].as_ref().ok_or("missing member")?;
            let activity = member.updated;
            let committed =
                commit_reveal::reveal(asset, &queue_id(&member.account, mechanism), hash)?;
            // The commitment carries UIDs only. A height does not order a UID
            // replacement and a commitment included in the same block.
            if uids
                .iter()
                .filter(|target| **target != BURN_UID)
                .any(|&target| {
                    s.members
                        .get(usize::from(target))
                        .and_then(Option::as_ref)
                        .is_none_or(|m| m.registered >= committed)
                })
            {
                return Err("weight target must be registered before the commitment block".into());
            }
            let weights: Weights = uids
                .iter()
                .copied()
                .zip(values.iter().copied())
                .collect::<Vec<_>>()
                .try_into()
                .map_err(|_| "too many weights")?;
            // Under commit/reveal the last commitment is the activity signal,
            // including when a later commitment precedes this reveal.
            write_weights(asset, s, uid, activity, &weights)?;
        }
        _ => return Err("unsupported committed grade".into()),
    }
    Ok(())
}
