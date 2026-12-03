//! Single-decision checkpoint ballot for a common, previously elected committee.
//! View zero accepts a local candidate. Subsequent views require a quorum of
//! authenticated promises and preserve the highest prepare certificate they report.
use super::{verify_signature, Account, Hash, Proposal, Vote, MAX_VALIDATORS};
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use codec::{Decode, Encode};
use serde::{Deserialize, Serialize};

const PROMISE: &[u8] = b"silt-checkpoint-v2/promise";
const LEADER: &[u8] = b"silt-checkpoint-v2/leader";
const PREPARE: &[u8] = b"silt-checkpoint-v2/prepare";
const COMMIT: &[u8] = b"silt-checkpoint-v2/commit";
const RATIFY: &[u8] = b"silt-checkpoint-v5/ratify-first-checkpoint";
const WISH: &[u8] = b"silt-checkpoint/view-wish";

/// Disjoint from historical Unix-time-derived views and still exact in JSON clients.
pub const FIRST_LOGICAL_VIEW: u64 = 1 << 40;

#[derive(Clone, Debug, Encode, Decode)]
pub struct Wish {
    pub view: u64,
    pub vote: Vote,
}

/// A wish only synchronizes retry leaders. It is never a prepare, promise or commit.
pub fn check_wish(instance: &Instance, wish: &Wish, committee: &Committee<'_>) -> Checked<Account> {
    if wish.view < FIRST_LOGICAL_VIEW {
        return Err("invalid logical checkpoint view");
    }
    committee.member(verify_signature(
        WISH,
        &(instance, wish.view).encode(),
        &wish.vote,
    )?)
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, Serialize, Deserialize)]
pub struct Instance {
    pub genesis: Hash,
    pub anchor: Hash,
    /// Height of the block being certified, either a sealed mining block or the first PoS child.
    pub height: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, Serialize, Deserialize)]
pub struct Prepared {
    pub view: u64,
    pub value: Proposal,
    pub votes: Vec<Vote>,
}
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, Serialize, Deserialize)]
pub struct Promise {
    pub locked: Option<Prepared>,
    pub vote: Vote,
}
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, Serialize, Deserialize)]
pub struct NewView {
    pub promises: Vec<Promise>,
}

/// Alternate transport representation for a retry whose promises repeatedly
/// cite the same certified view/value. Each signature still covers its original
/// statement and every referenced prepare certificate is independently checked.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct CompactNewView {
    locks: Vec<Prepared>,
    promises: Vec<(Option<u8>, Vote)>,
}

impl CompactNewView {
    /// Meaningful only after required_value authenticated the compact proof.
    pub fn carries_lock(&self) -> bool {
        !self.locks.is_empty()
    }

    pub fn from_promises(new_view: NewView) -> Checked<Self> {
        if new_view.promises.len() > MAX_VALIDATORS {
            return Err("too many checkpoint promises");
        }
        let mut locks: Vec<Prepared> = Vec::new();
        let mut promises = Vec::with_capacity(new_view.promises.len());
        for promise in new_view.promises {
            let index = promise.locked.map(|lock| {
                let pos = locks
                    .iter()
                    .position(|p| p.view == lock.view && p.value == lock.value);
                pos.unwrap_or_else(|| {
                    locks.push(lock);
                    locks.len() - 1
                }) as u8
            });
            promises.push((index, promise.vote));
        }
        Ok(Self { locks, promises })
    }
}

pub enum ViewProof<'a> {
    Legacy(&'a NewView),
    Compact(&'a CompactNewView),
}

impl<'a> From<&'a NewView> for ViewProof<'a> {
    fn from(proof: &'a NewView) -> Self {
        Self::Legacy(proof)
    }
}

impl<'a> From<&'a CompactNewView> for ViewProof<'a> {
    fn from(proof: &'a CompactNewView) -> Self {
        Self::Compact(proof)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, Serialize, Deserialize)]
pub struct Certificate {
    pub prepared: Prepared,
    pub commits: Vec<Vote>,
}

/// Authorization by the source electorate to adopt this already-certified
/// first checkpoint on another election history. The host resolves and
/// replays both election states before using their committees.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, Serialize, Deserialize)]
pub struct Ratification {
    pub source: Instance,
    pub target_anchor: Hash,
    pub target: Proposal,
}

impl Ratification {
    fn validate(&self) -> Checked<()> {
        check_value(&self.source, &self.target)?;
        if self.source.anchor == self.target_anchor {
            return Err("ratification requires different source and target elections");
        }
        Ok(())
    }

    pub fn target_instance(&self) -> Instance {
        Instance {
            anchor: self.target_anchor,
            ..self.source.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, Serialize, Deserialize)]
pub struct RatificationCertificate {
    pub statement: Ratification,
    pub votes: Vec<Vote>,
}

#[derive(Clone, Copy)]
pub struct Committee<'a> {
    /// True when each elected signing key has one vote. Members retain their raw backing.
    pub equal_votes: bool,
    pub members: &'a [(Account, u64)],
    pub min_signers: u32,
    pub min_stake: u64,
}

type Checked<T> = Result<T, &'static str>;

impl Committee<'_> {
    pub(crate) fn voting_power(&self, backing: u64) -> u128 {
        if self.equal_votes {
            u128::from(backing > 0)
        } else {
            u128::from(backing)
        }
    }
    fn member(&self, a: Account) -> Checked<Account> {
        if self
            .members
            .iter()
            .any(|(id, weight)| *id == a && *weight > 0)
        {
            Ok(a)
        } else {
            Err("checkpoint signer is not elected")
        }
    }

    fn check_size(&self, n: usize) -> Checked<()> {
        if self.members.is_empty()
            || self.members.len() > MAX_VALIDATORS
            || self.min_signers == 0
            || n < self.min_signers as usize
            || n > self.members.len()
        {
            return Err("invalid checkpoint quorum size");
        }
        Ok(())
    }

    /// Count already authenticated, distinct members for this checkpoint statement.
    pub fn quorum(&self, voters: &[Account]) -> Checked<()> {
        self.check_size(voters.len())?;
        let mut weights = BTreeMap::new();
        let mut total = 0u128;
        for &(id, weight) in self.members {
            if weight == 0 || weights.insert(id, weight).is_some() {
                return Err("invalid checkpoint electorate");
            }
            total += u128::from(weight);
        }
        let mut signed = 0u128;
        for id in voters {
            signed += u128::from(
                weights
                    .remove(id)
                    .ok_or("duplicate or unelected checkpoint voter")?,
            );
        }
        let (signed_power, total_power) = if self.equal_votes {
            (voters.len() as u128, self.members.len() as u128)
        } else {
            (signed, total)
        };
        if signed < u128::from(self.min_stake) || signed_power * 3 <= total_power * 2 {
            return Err("insufficient checkpoint voting stake");
        }
        Ok(())
    }
}

fn check_value(instance: &Instance, value: &Proposal) -> Checked<()> {
    if instance.height < 2 || instance.genesis != value.genesis || instance.height != value.height {
        return Err("checkpoint value belongs to another chain or height");
    }
    Ok(())
}

fn vote_bytes(instance: &Instance, view: u64, value: &Proposal) -> Vec<u8> {
    (instance, view, value).encode()
}

fn promise_bytes(instance: &Instance, view: u64, locked: Option<&Prepared>) -> Vec<u8> {
    // A promise authenticates the certified view and value. Any valid signer
    // subset for the same prepare statement is interchangeable evidence.
    (instance, view, locked.map(|p| (p.view, &p.value))).encode()
}

pub fn retry_leader(view: u64, committee: &Committee<'_>) -> Checked<Account> {
    let keys = committee
        .members
        .iter()
        .map(|(a, _)| *a)
        .collect::<BTreeSet<_>>();
    if keys.is_empty() || keys.len() > MAX_VALIDATORS || keys.len() != committee.members.len() {
        return Err("invalid checkpoint electorate");
    }
    Ok(*keys
        .iter()
        .nth((view % keys.len() as u64) as usize)
        .expect("bounded leader index"))
}

pub fn check_leader(
    instance: &Instance,
    view: u64,
    value: &Proposal,
    vote: &Vote,
    committee: &Committee<'_>,
) -> Checked<()> {
    check_elected_leader(instance, view, value, vote, retry_leader(view, committee)?)
}

pub(crate) fn check_elected_leader(
    instance: &Instance,
    view: u64,
    value: &Proposal,
    vote: &Vote,
    expected: Account,
) -> Checked<()> {
    check_value(instance, value)?;
    if verify_signature(LEADER, &vote_bytes(instance, view, value), vote)? != expected {
        return Err("wrong checkpoint view leader");
    }
    Ok(())
}

fn phase_vote(
    domain: &[u8],
    instance: &Instance,
    view: u64,
    value: &Proposal,
    vote: &Vote,
    committee: &Committee<'_>,
) -> Checked<Account> {
    check_value(instance, value)?;
    committee.member(verify_signature(
        domain,
        &vote_bytes(instance, view, value),
        vote,
    )?)
}

pub fn check_prepare_vote(
    instance: &Instance,
    view: u64,
    value: &Proposal,
    vote: &Vote,
    committee: &Committee<'_>,
) -> Checked<Account> {
    phase_vote(PREPARE, instance, view, value, vote, committee)
}
pub fn check_commit_vote(
    instance: &Instance,
    view: u64,
    value: &Proposal,
    vote: &Vote,
    committee: &Committee<'_>,
) -> Checked<Account> {
    phase_vote(COMMIT, instance, view, value, vote, committee)
}

fn certificate_voters(
    domain: &[u8],
    instance: &Instance,
    view: u64,
    value: &Proposal,
    votes: &[Vote],
    committee: &Committee<'_>,
) -> Checked<Vec<Account>> {
    check_value(instance, value)?;
    committee.check_size(votes.len())?;
    let bytes = vote_bytes(instance, view, value);
    let voters = votes
        .iter()
        .map(|v| verify_signature(domain, &bytes, v))
        .collect::<Result<Vec<_>, _>>()?;
    committee.quorum(&voters)?;
    Ok(voters)
}

pub fn check_prepared(
    instance: &Instance,
    prepared: &Prepared,
    committee: &Committee<'_>,
) -> Checked<()> {
    certificate_voters(
        PREPARE,
        instance,
        prepared.view,
        &prepared.value,
        &prepared.votes,
        committee,
    )
    .map(|_| ())
}

pub fn check_commit(
    instance: &Instance,
    cert: &Certificate,
    committee: &Committee<'_>,
) -> Checked<Vec<Account>> {
    check_prepared(instance, &cert.prepared, committee)?;
    certificate_voters(
        COMMIT,
        instance,
        cert.prepared.view,
        &cert.prepared.value,
        &cert.commits,
        committee,
    )
}

pub fn check_ratification_vote(
    statement: &Ratification,
    vote: &Vote,
    source: &Committee<'_>,
) -> Checked<Account> {
    statement.validate()?;
    source.member(verify_signature(RATIFY, &statement.encode(), vote)?)
}

/// The caller obtains identities from a verified target commit certificate.
/// Measure the overlapping signers using only the *source* voting weights.
pub fn check_ratification_overlap(
    target_committers: &[Account],
    source: &Committee<'_>,
) -> Checked<()> {
    source.check_size(source.members.len())?;
    if target_committers.len() > MAX_VALIDATORS {
        return Err("too many target committers");
    }
    let committers: BTreeSet<_> = target_committers.iter().copied().collect();
    if committers.len() != target_committers.len() {
        return Err("duplicate target committer");
    }
    let mut seen = BTreeSet::new();
    let mut total = 0u128;
    let mut overlap = 0u128;
    for &(account, weight) in source.members {
        if weight == 0 || !seen.insert(account) {
            return Err("invalid source electorate");
        }
        let power = source.voting_power(weight);
        total += power;
        if committers.contains(&account) {
            overlap += power;
        }
    }
    if 3 * overlap <= total {
        return Err("target committers do not cover over one third of source backing");
    }
    Ok(())
}

pub fn check_ratification(
    expected: &Ratification,
    cert: &RatificationCertificate,
    source: &Committee<'_>,
) -> Checked<Vec<Account>> {
    expected.validate()?;
    if expected != &cert.statement {
        return Err("ratification does not match the locally verified elections and checkpoint");
    }
    source.check_size(cert.votes.len())?;
    let bytes = expected.encode();
    let voters = cert
        .votes
        .iter()
        .map(|vote| verify_signature(RATIFY, &bytes, vote))
        .collect::<Result<Vec<_>, _>>()?;
    source.quorum(&voters)?;
    Ok(voters)
}

pub fn check_promise(
    instance: &Instance,
    view: u64,
    promise: &Promise,
    committee: &Committee<'_>,
) -> Checked<Account> {
    let voter = promise_signer(
        instance,
        view,
        promise.locked.as_ref(),
        &promise.vote,
        committee,
    )?;
    if let Some(lock) = &promise.locked {
        check_prepared(instance, lock, committee)?;
    }
    Ok(voter)
}

fn promise_signer(
    instance: &Instance,
    view: u64,
    locked: Option<&Prepared>,
    vote: &Vote,
    committee: &Committee<'_>,
) -> Checked<Account> {
    if locked.is_some_and(|lock| lock.view >= view) {
        return Err("checkpoint lock must precede new view");
    }
    committee.member(verify_signature(
        PROMISE,
        &promise_bytes(instance, view, locked),
        vote,
    )?)
}

pub fn required_value<'a>(
    instance: &Instance,
    view: u64,
    new_view: impl Into<ViewProof<'a>>,
    committee: &Committee<'_>,
) -> Checked<Option<Proposal>> {
    let mut statements = Vec::new();
    match new_view.into() {
        ViewProof::Legacy(proof) => {
            if proof.promises.len() > MAX_VALIDATORS {
                return Err("too many checkpoint promises");
            }
            for p in &proof.promises {
                statements.push((&p.vote, p.locked.as_ref()));
            }
        }
        ViewProof::Compact(proof) => {
            if proof.promises.len() > MAX_VALIDATORS || proof.locks.len() > proof.promises.len() {
                return Err("oversized checkpoint proof dictionary");
            }
            let mut used = BTreeSet::new();
            for (index, vote) in &proof.promises {
                let lock = match index {
                    Some(i) => {
                        used.insert(*i);
                        Some(
                            proof
                                .locks
                                .get(*i as usize)
                                .ok_or("unknown checkpoint lock index")?,
                        )
                    }
                    None => None,
                };
                statements.push((vote, lock));
            }
            if used.len() != proof.locks.len() {
                return Err("unused checkpoint lock");
            }
        }
    }
    if view == 0 && statements.is_empty() {
        return Ok(None);
    }
    committee.check_size(statements.len())?;
    let mut voters = Vec::new();
    let mut verified_locks = Vec::<&Prepared>::new();
    let mut highest: Option<&Prepared> = None;
    for (vote, locked) in statements {
        voters.push(promise_signer(instance, view, locked, vote, committee)?);
        if let Some(lock) = locked {
            if !verified_locks
                .iter()
                .any(|p| core::ptr::eq(*p, lock) || *p == lock)
            {
                check_prepared(instance, lock, committee)?;
                verified_locks.push(lock);
            }
            match highest {
                Some(p) if p.view == lock.view && p.value != lock.value => {
                    return Err("conflicting prepare certificates in one view")
                }
                Some(p) if p.view >= lock.view => (),
                _ => highest = Some(lock),
            }
        }
    }
    committee.quorum(&voters)?;
    Ok(highest.map(|p| p.value.clone()))
}

#[cfg(feature = "std")]
mod journal;

#[cfg(all(test, feature = "std"))]
mod tests;
