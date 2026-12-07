//! Encrypted reveal files. A validator authorizes a salted grade hash; any fee-paying
//! account can deliver its matching preimage during the normal reveal epoch.
use super::*;

pub type Ciphertext = BoundedVec<u8, ConstU32<4096>>;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Envelope {
    pub signer: Account,
    pub commit_hash: [u8; 32],
    pub round: u64,
    pub ciphertext: Ciphertext,
    pub reveal_epoch: u32,
}

#[frame_support::storage_alias]
type TimedEnvelopes =
    StorageDoubleMap<SiltEpochs, Blake2_128Concat, AssetId, Blake2_128Concat, Account, Envelope>;

pub fn current(asset: &AssetId, operator: &Account) -> Option<Envelope> {
    let envelope = TimedEnvelopes::get(asset, operator)?;
    let policy = commit_reveal::policy(asset);
    (policy.period != 0
        && envelope.reveal_epoch >= policy.epoch
        && commit_reveal::commits(asset, operator)
            .iter()
            .any(|c| c.hash == envelope.commit_hash))
    .then_some(envelope)
}

/// The original call discriminants stay decodable for historical blocks and
/// pending reveals. All entry points for creating another drand envelope close together.
#[cfg(feature = "pq-grades-v37")]
pub(crate) fn allow_submission(call: &EpochCall) -> Result<()> {
    match call {
        EpochCall::CommitTimedWeights { .. }
        | EpochCall::MechanismGrade { grade: lane_grade::Grade::Timed { .. }, .. }
        | EpochCall::CommitTimedMechanismWeightsFor { .. } => {
            Err("new drand timed grades are disabled; use salted commit/reveal".into())
        }
        _ => Ok(()),
    }
}

/// A competing relay or an expired window cannot consume the relayer's fee.
pub(crate) fn check_open(call: &EpochCall) -> Result<()> {
    #[cfg(feature = "pq-grades-v37")]
    allow_submission(call)?;
    if matches!(call,EpochCall::RelayTimedWeights{..} | EpochCall::MechanismGrade{grade:lane_grade::Grade::Relay{..},..}) {
        let asset=call.asset();
        let envelope = matching(call).ok_or("no matching pending timed grade")?;
        if envelope.reveal_epoch != commit_reveal::policy(asset).epoch {
            return Err("timed grade hash or reveal epoch mismatch".into());
        }
    }
    Ok(())
}

pub(crate) fn matching(call: &EpochCall) -> Option<Envelope> {
    if let EpochCall::MechanismGrade{asset,mechanism,grade:lane_grade::Grade::Relay{operator,data}}=call {
        if *mechanism==0 || *mechanism>=mechanisms::count(asset) {return None;}
        let envelope=current(asset,&lane_grade::queue_id(operator,*mechanism))?;
        let netuid=subnets::Netuids::get(asset)?;
        return (envelope.commit_hash==lane_grade::hash(&data.hotkey,netuid,*mechanism,&data.uids,&data.values,&data.salt,data.version_key)).then_some(envelope);
    }
    let EpochCall::RelayTimedWeights {
        asset,
        operator,
        hotkey,
        uids,
        values,
        salt,
        version_key,
    } = call
    else {
        return None;
    };
    let envelope = current(asset, operator)?;
    let netuid = subnets::Netuids::get(asset)?;
    (envelope.commit_hash
        == commit_reveal::commitment(hotkey, netuid, uids, values, salt, *version_key))
    .then_some(envelope)
}

pub(super) fn store(
    asset: &AssetId,
    operator: &Account,
    signer: &Account,
    hash: [u8; 32],
    round: u64,
    ciphertext: &Ciphertext,
) -> Result<()> {
    if current(asset, operator).is_some() {
        return Err("a timed grade is already pending".into());
    }
    let footer = [b"AES_GCM_".as_slice(), &round.to_le_bytes()].concat();
    if round == 0 || ciphertext.len() <= footer.len() || !ciphertext.ends_with(&footer) {
        return Err("invalid drand ciphertext envelope or round".into());
    }
    let p = commit_reveal::policy(asset);
    let reveal_epoch = p
        .epoch
        .checked_add(u32::from(p.period))
        .ok_or("reveal epoch overflow")?;
    TimedEnvelopes::insert(
        asset,
        operator,
        Envelope {
            signer: *signer,
            commit_hash: hash,
            round,
            ciphertext: ciphertext.clone(),
            reveal_epoch,
        },
    );
    Ok(())
}

pub(super) fn forget(asset: &AssetId, operator: &Account) {
    TimedEnvelopes::remove(asset, operator);
}

pub(super) fn retain_queued(
    asset: &AssetId,
    operator: &Account,
    remaining: &commit_reveal::Commits,
) {
    if TimedEnvelopes::get(asset, operator)
        .is_some_and(|e| !remaining.iter().any(|c| c.hash == e.commit_hash))
    {
        forget(asset, operator);
    }
}
