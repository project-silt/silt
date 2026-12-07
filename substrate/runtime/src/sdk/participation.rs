//! A block commits the votes for its already finalized parent. Votes for this
//! block cannot affect its own state root, and certificates stored separately by
//! two honest nodes can contain different valid subsets.
use super::*;
use silt_consensus::{
    checkpoint::{check_commit_vote, Committee, Instance},
    Proposal,
};

pub const PARENT_COMMITS_INHERENT: [u8; 8] = *b"siltcmit";
/// Same SCALE representation as a checkpoint Vote, with per-vote decoding
/// limits before ML-DSA verification or any allocation proportional to input.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo)]
pub struct CommitVote {
    public_key: BoundedVec<u8, ConstU32<1952>>,
    signature: BoundedVec<u8, ConstU32<3309>>,
}
impl TryFrom<Vote> for CommitVote {
    type Error = &'static str;
    fn try_from(vote: Vote) -> Result<Self, Self::Error> {
        if vote.public_key.len() != 1952 || vote.signature.len() != 3309 {
            return Err("invalid parent commit length");
        }
        Ok(Self {
            public_key: vote
                .public_key
                .try_into()
                .map_err(|_| "invalid public key")?,
            signature: vote.signature.try_into().map_err(|_| "invalid signature")?,
        })
    }
}
impl From<CommitVote> for Vote {
    fn from(vote: CommitVote) -> Self {
        Self {
            public_key: vote.public_key.into_inner(),
            signature: vote.signature.into_inner(),
        }
    }
}
pub type CommitVotes = BoundedVec<CommitVote, ConstU32<64>>;
pub(super) type Signers = BoundedVec<Account, ConstU32<64>>;

#[frame_support::storage_alias(verbatim)]
type SnapshotAnchor = StorageValue<SiltParticipation, [u8; 32]>;
/// Outgoing exposure keyed by the actual signing key, before pending keys/stake
/// take effect. This snapshot is needed at the closing height and its child.
#[frame_support::storage_alias(verbatim)]
type Outgoing = StorageMap<SiltParticipation, Twox64Concat, u32, Exposures>;
#[frame_support::storage_alias(verbatim)]
type OutgoingCount = StorageMap<SiltParticipation, Twox64Concat, u32, u64, ValueQuery>;

#[derive(Decode, Encode)]
struct Paid {
    signers: Signers,
    reward: u64,
    backing: u64,
    cutoff: RoundingCutoff,
}
#[frame_support::storage_alias(verbatim)]
type LastPaid = StorageValue<SiltParticipation, Paid>;

pub(super) fn commit_extrinsic(view: u64, commits: CommitVotes) -> Extrinsic {
    Extrinsic::new_bare(RuntimeCall::SiltTransactions(
        transactions::Call::begin_pos { view, commits },
    ))
}

pub fn signed_stage_extrinsic(view: u64, commits: Vec<Vote>) -> Result<Extrinsic, &'static str> {
    if commits.len() > 64 {
        return Err("too many parent commits");
    }
    let commits = commits
        .into_iter()
        .map(CommitVote::try_from)
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| "too many parent commits")?;
    Ok(commit_extrinsic(view, commits))
}

pub(super) fn remember_snapshot(height: u32, spec: &Genesis) {
    // Some launch profiles place the snapshot outside FRAME's recent block hash
    // retention by the time the terminal PoW checkpoint is paid.
    let snapshot = FirstElection::<Runtime>::get()
        .map(|h| h + (spec.snapshot_height - BootstrapHeight::<Runtime>::get()));
    if height.checked_sub(1) == snapshot && snapshot.is_some() {
        SnapshotAnchor::put(System::parent_hash().0);
    }
}

// The upgrade-height block is still signed under its parent's rules. Store the
// first electorate height under the new policy so a child can verify a reward
// proof signed under older rules, including across a rotation.
#[cfg(feature = "equal-votes-v30")]
#[frame_support::storage_alias(verbatim)]
type EqualVotesFrom = StorageValue<SiltParticipation, u32>;

#[cfg(feature = "equal-votes-v30")]
pub(super) fn supports_equal_votes(spec: &Genesis) -> bool {
    // Every eligible validator's self-bond is allocated entirely to its own seat.
    // Any set meeting the count minimum can therefore also meet the economic floor.
    let guaranteed = u128::from(spec.min_self_bond) * u128::from(spec.min_signers);
    spec.seats < 4 || (spec.min_signers < u32::from(spec.seats)
        && guaranteed >= u128::from(spec.min_signing_stake))
}

#[cfg(feature = "equal-votes-v30")]
pub(super) fn activate_equal_votes(spec: &Genesis, height: u32) {
    if supports_equal_votes(spec) && !EqualVotesFrom::exists() {
        EqualVotesFrom::put(height);
    }
}

#[cfg(feature = "finality-wire")]
pub(super) fn equal_at(height: u32) -> bool {
    #[cfg(feature = "equal-votes-v30")]
    { EqualVotesFrom::get().is_some_and(|first| height >= first) }
    #[cfg(not(feature = "equal-votes-v30"))]
    { let _ = height; false }
}

#[cfg(feature = "equal-votes-v30")]
pub(super) fn parent_equal_votes(height: u32, spec: &Genesis) -> Result<bool, &'static str> {
    let parent = height.checked_sub(1).ok_or("missing parent")?;
    let electorate = match terminal_height(spec) {
        // The snapshot signs the terminal PoW block and the first PoS block.
        Some(end) if parent == end || parent.checked_sub(1) == Some(end) => {
            let offset = FirstElection::<Runtime>::get()
                .and_then(|first| first.checked_sub(BootstrapHeight::<Runtime>::get()))
                .ok_or("missing funded election")?;
            spec.snapshot_height.checked_add(offset).ok_or("snapshot overflow")?
        }
        _ => parent.checked_sub(1).ok_or("missing parent electorate")?,
    };
    Ok(equal_at(electorate))
}

#[cfg(not(feature = "equal-votes-v30"))]
pub(super) fn parent_equal_votes(_: u32, _: &Genesis) -> Result<bool, &'static str> {
    Ok(false)
}

fn current_exposure() -> Exposures {
    Elected::<Runtime>::get()
        .into_iter()
        .map(|(stash, owners)| (staking::signing_key(stash), owners))
        .collect()
}

pub(crate) fn save_outgoing(height: u32) {
    Outgoing::insert(height, current_exposure());
    OutgoingCount::insert(height, transactions::RewardAccounts::<Runtime>::get());
}

pub(super) fn outgoing_count(height: u32) -> u64 {
    OutgoingCount::get(height.saturating_sub(1))
}

fn eligible_exposure(height: u32) -> Exposures {
    // The finalized state at a rotation already contains its successor set.
    // During execution of that same block, current_exposure() is still outgoing.
    Outgoing::get(height)
        .or_else(|| Outgoing::get(height.saturating_sub(1)))
        .unwrap_or_else(current_exposure)
}

fn checkpoint(height: u32, spec: &Genesis) -> Result<(Instance, Proposal), &'static str> {
    let parent_height = height.checked_sub(1).ok_or("missing reward parent")?;
    let previous = parent_height
        .checked_sub(1)
        .ok_or("missing checkpoint parent")?;
    let parent = System::block_hash(previous).0;
    let genesis = System::block_hash(0).0;
    let anchor = if Some(parent_height) == terminal_height(spec) {
        SnapshotAnchor::get().ok_or("missing launch snapshot hash")?
    } else {
        parent
    };
    let instance = Instance {
        genesis,
        anchor,
        height: u64::from(parent_height),
    };
    let value = Proposal {
        genesis,
        parent,
        height: instance.height,
        hash: System::parent_hash().0,
    };
    Ok((instance, value))
}

pub(super) fn verify(
    height: u32,
    view: u64,
    commits: CommitVotes,
    spec: &Genesis,
) -> Result<Signers, &'static str> {
    let (instance, value) = checkpoint(height, spec)?;
    let exposure = eligible_exposure(height);
    if commits.len() < spec.min_signers as usize || commits.len() > exposure.len() {
        return Err("invalid number of parent commits");
    }
    let members: Vec<_> = exposure
        .iter()
        .map(|(&key, owners)| (key, owners.values().sum()))
        .collect();
    let committee = Committee {
        equal_votes: parent_equal_votes(height, spec)?,
        members: &members,
        min_signers: spec.min_signers,
        min_stake: spec.min_signing_stake,
    };
    let mut signed = Signers::default();
    for vote in commits {
        let key = check_commit_vote(&instance, view, &value, &vote.into(), &committee)?;
        if signed.last().is_some_and(|last| *last >= key) {
            return Err("parent commit keys must be unique and sorted");
        }
        signed
            .try_push(key)
            .map_err(|_| "too many parent commit keys")?;
    }
    committee.quorum(&signed)?;
    Ok(signed)
}

pub(super) fn pay(height: u32, reward: u64, signers: Signers) -> Result<(), String> {
    let exposure = eligible_exposure(height);
    // Pay only backing for verified commits, including the signers' nominators.
    let signed_exposure = signers.iter().filter_map(|key| exposure.get(key));
    let (backing, cutoff) = distribute_reward(signed_exposure, reward, height)?;
    LastPaid::put(Paid {
        signers,
        reward,
        backing,
        cutoff,
    });
    // At most one old electorate is retained; fully independent of the length
    // of a session, a fallback, or the history retained by the node.
    if let Some(old) = height.checked_sub(2) {
        Outgoing::remove(old);
        OutgoingCount::remove(old);
    }
    Ok(())
}

pub(super) fn credit(owner: &Account) -> u64 {
    let Some(paid) = LastPaid::get() else {
        return 0;
    };
    let exposure = eligible_exposure(System::block_number());
    let stake: u64 = paid
        .signers
        .iter()
        .filter_map(|key| exposure.get(key)?.get(owner))
        .sum();
    if stake == 0 {
        return 0;
    }
    let numerator = u128::from(stake) * u128::from(paid.reward);
    let quotient = (numerator / u128::from(paid.backing)) as u64;
    let rem = (numerator % u128::from(paid.backing)) as u64;
    let extra = paid
        .cutoff
        .is_some_and(|(last, who)| rem > last || (rem == last && *owner <= who));
    quotient + u64::from(extra)
}
