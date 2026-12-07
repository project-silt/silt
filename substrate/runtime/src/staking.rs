//! Session elections, custody of exiting stake, and attributable checkpoint votes.
//! The signing key can change independently of the stash that owns the bond.
use crate::{Account, Bonds, Elected, Genesis, NextNonce, Nominees, Runtime};
use alloc::{string::String, vec::Vec};
use codec::{Decode, DecodeWithMemTracking, Encode};
use frame_support::pallet_prelude::*;
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};
use silt_consensus::{
    checkpoint::{self, Committee, Instance},
    verify_action, Proposal, Vote,
};

#[cfg(feature = "instant-exit-v29")]
pub(crate) mod instant;
#[cfg(feature = "staking-payee-wire")]
pub mod payee;

pub const SESSION_LENGTH: u32 = 16;
pub const UNBOND_DELAY: u32 = 32;
pub const EVIDENCE_WINDOW: u32 = 32;
pub const SUSPENDED_SESSIONS: u64 = 4;
pub type Targets = BoundedVec<Account, ConstU32<16>>;
type Result<T> = core::result::Result<T, String>;
type Voters = BoundedVec<(Account, Account), ConstU32<64>>;
type Chunks = BoundedVec<(u32, u64), ConstU32<64>>;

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
pub enum VotePhase {
    Prepare,
    Commit,
}

/// Both votes must authenticate distinct values at this exact canonical
/// parent, height, phase and view, under a key then elected to sign.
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
pub struct Conflict {
    pub height: u32,
    pub view: u64,
    pub phase: VotePhase,
    pub first_value: [u8; 32],
    pub first_vote: Vote,
    pub second_value: [u8; 32],
    pub second_vote: Vote,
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
pub enum StakeCall {
    Retarget {
        targets: Targets,
    },
    UnbondSelf {
        amount: u64,
    },
    UnbondNomination {
        amount: u64,
    },
    Withdraw,
    Rotate {
        key: Account,
        proof: Vote,
    },
    CancelRotation,
    Report {
        evidence: Conflict,
    },
    #[cfg(feature = "key-migration-wire")]
    BondWithSigner {
        amount: u64,
        key: Account,
        proof: Vote,
    },
    #[cfg(feature = "staking-payee-wire")]
    #[codec(index = 8)]
    SetPayee { destination: payee::Destination },
    #[cfg(feature = "staking-payee-wire")]
    #[codec(index = 9)]
    NominateWithPayee { amount: u64, targets: Targets, destination: payee::Destination },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Encode, Decode, Serialize)]
pub struct Session {
    pub first_pos: u32,
    pub installed: u64,
}

#[frame_support::storage_alias(verbatim)]
type Sessions = StorageValue<SiltStake, Session>;
#[frame_support::storage_alias(verbatim)]
type Unlocking = StorageMap<SiltStake, Blake2_128Concat, Account, Chunks, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type UnlockTotal = StorageValue<SiltStake, u64, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type ActiveKeys = StorageMap<SiltStake, Blake2_128Concat, Account, Account>;
#[frame_support::storage_alias(verbatim)]
type QueuedKeys = StorageMap<SiltStake, Blake2_128Concat, Account, Account>;
/// Cross-stash key reservations cover active and queued signers. Implicit
/// (stash == signer) keys are protected by the bond and the current electorate.
#[frame_support::storage_alias(verbatim)]
type Claims = StorageMap<SiltStake, Blake2_128Concat, Account, Account>;
/// At most one record per penalized stash. Terminal is the first successor
/// generation for which the stash may run again. Retaining a fallback does
/// not advance that generation. The height prevents replay of old evidence.
#[frame_support::storage_alias(verbatim)]
type Penalties = StorageMap<SiltStake, Blake2_128Concat, Account, (u64, u32)>;
// A v29 generation can retain one independently funded replacement reserve
// in addition to the three electorates that can enter the evidence window.
#[cfg(feature = "instant-exit-v29")]
type ExpiryLimit = ConstU32<256>;
#[cfg(not(feature = "instant-exit-v29"))]
type ExpiryLimit = ConstU32<192>;
#[frame_support::storage_alias(verbatim)]
type Expirations =
    StorageMap<SiltStake, Twox64Concat, u64, BoundedVec<Account, ExpiryLimit>, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type VotingHistory = StorageMap<SiltStake, Twox64Concat, u32, (u32, [u8; 32], Voters)>;

pub fn session() -> Option<Session> {
    Sessions::get()
}
pub fn unbonding_total() -> u64 {
    UnlockTotal::get()
}
pub fn signing_key(stash: Account) -> Account {
    ActiveKeys::get(stash).unwrap_or(stash)
}
pub fn eligible(stash: &Account) -> bool {
    Penalties::get(stash)
        .is_none_or(|(until, _)| Sessions::get().unwrap_or_default().installed >= until)
}
pub fn can_bond(stash: &Account) -> bool {
    eligible(stash) && Claims::get(stash).is_none_or(|owner| owner == *stash)
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Position {
    pub bonded: u64,
    pub nomination: Option<(u64, Vec<Account>)>,
    pub unlocking: Vec<(u32, u64)>,
    pub signing_key: Account,
    pub next_key: Option<Account>,
    pub active_exposure: u64,
    pub suspended_until_generation: Option<u64>,
}
pub fn position(stash: &Account) -> Position {
    Position {
        bonded: Bonds::<Runtime>::get(stash),
        nomination: Nominees::<Runtime>::get(stash),
        unlocking: Unlocking::get(stash).into_inner(),
        signing_key: signing_key(*stash),
        next_key: QueuedKeys::get(stash),
        active_exposure: active_exposure(stash),
        suspended_until_generation: Penalties::get(stash).map(|p| p.0),
    }
}
fn active_exposure(stash: &Account) -> u64 {
    Elected::<Runtime>::get()
        .values()
        .filter_map(|backing| backing.get(stash))
        .sum()
}
fn valid_targets(targets: &Targets) -> Result<Vec<Account>> {
    let mut next = targets.clone().into_inner();
    next.sort_unstable();
    if next.is_empty()
        || next.windows(2).any(|x| x[0] == x[1])
        || next
            .iter()
            .any(|v| !Bonds::<Runtime>::contains_key(v) || !eligible(v))
    {
        return Err("invalid, duplicate, or unavailable nomination target".into());
    }
    Ok(next)
}

fn queue(stash: &Account, height: u32, grains: u64) -> Result<()> {
    let unlock = height
        .checked_add(UNBOND_DELAY)
        .ok_or("unbonding height exceeds chain lifetime")?;
    Unlocking::try_mutate(stash, |items| {
        if let Some((date, amount)) = items.last_mut() {
            if *date == unlock {
                *amount = amount.checked_add(grains).ok_or("unlock chunk overflow")?;
                return Ok::<_, String>(());
            }
        }
        items
            .try_push((unlock, grains))
            .map_err(|_| "too many pending withdrawal heights".into())
    })?;
    UnlockTotal::try_mutate(|n| {
        *n = n
            .checked_add(grains)
            .ok_or("aggregate unlocking overflow")?;
        Ok(())
    })
}
fn unbond(
    stash: &Account,
    spec: &Genesis,
    height: u32,
    amount: u64,
    self_bond: bool,
) -> Result<()> {
    if amount == 0 {
        return Err("zero unbond".into());
    }
    if self_bond {
        let old = Bonds::<Runtime>::get(stash);
        let remaining = old
            .checked_sub(amount)
            .ok_or("insufficient validator bond")?;
        if remaining == 0 {
            Bonds::<Runtime>::remove(stash);
            #[cfg(feature = "staking-payee-v34")]
            payee::refresh(stash);
            #[cfg(feature = "instant-exit-v29")]
            let signing = if instant::active() {
                instant::currently_signs(stash)
            } else {
                Elected::<Runtime>::get().contains_key(stash)
            };
            #[cfg(not(feature = "instant-exit-v29"))]
            let signing = Elected::<Runtime>::get().contains_key(stash);
            if !signing {
                release_retired_keys(stash);
            }
        } else if remaining < spec.min_self_bond {
            return Err("remaining validator bond below minimum".into());
        } else {
            Bonds::<Runtime>::insert(stash, remaining);
        }
        crate::accounting::replace(crate::accounting::Bucket::Bonds, old, remaining)?;
    } else {
        let (old, targets) = Nominees::<Runtime>::get(stash).ok_or("no nomination")?;
        let remaining = old.checked_sub(amount).ok_or("insufficient nomination")?;
        if remaining == 0 {
            Nominees::<Runtime>::remove(stash);
            #[cfg(feature = "staking-payee-v34")]
            payee::refresh(stash);
        } else {
            Nominees::<Runtime>::insert(stash, (remaining, targets));
        }
        crate::accounting::replace(crate::accounting::Bucket::Nominations, old, remaining)?;
    }
    #[cfg(feature = "instant-exit-v29")]
    if instant::active() {
        #[cfg(feature = "private-scp-v40")]
        let protect = self_bond && !crate::sdk::scp::migrated();
        #[cfg(not(feature = "private-scp-v40"))]
        let protect = self_bond;
        if protect {
            instant::protect_exit(spec, height, stash)?;
        }
        return crate::add_balance(stash, amount);
    }
    queue(stash, height, amount)
}
fn withdraw(stash: &Account, height: u32) -> Result<()> {
    let mut queue = Unlocking::get(stash);
    let total: u64 = queue.iter().map(|v| v.1).sum();
    #[cfg(feature = "instant-exit-v29")]
    if instant::active() {
        if total == 0 {
            return Err("no queued SILT to claim".into());
        }
        Unlocking::remove(stash);
        UnlockTotal::try_mutate(|n| {
            *n = n.checked_sub(total).ok_or("unlock custody mismatch")?;
            Ok::<_, String>(())
        })?;
        return crate::add_balance(stash, total);
    }
    let bonded = Bonds::<Runtime>::get(stash)
        .checked_add(Nominees::<Runtime>::get(stash).map_or(0, |v| v.0))
        .ok_or("bond overflow")?;
    // Even a long fallback must retain the entire old electorate's allocated
    // principal. A stash can still take mature grains in excess of that lock.
    let protected = active_exposure(stash).saturating_sub(bonded);
    let mut available = total
        .checked_sub(protected)
        .ok_or("unbacked active election")?;
    let mut payout = 0;
    for (until, n) in queue.iter_mut() {
        if *until > height || available == 0 {
            break;
        }
        let released = (*n).min(available);
        payout += released;
        available -= released;
        *n -= released;
    }
    if payout == 0 {
        return Err("no mature stake free of active backing".into());
    }
    queue.retain(|v| v.1 != 0);
    if queue.is_empty() {
        Unlocking::remove(stash);
    } else {
        Unlocking::insert(stash, queue);
    }
    UnlockTotal::try_mutate(|n| {
        *n = n.checked_sub(payout).ok_or("unlock custody mismatch")?;
        Ok::<_, String>(())
    })?;
    crate::add_balance(stash, payout)
}

pub fn rotation_payload(stash: &Account, key: &Account, nonce: u64) -> Vec<u8> {
    (b"silt-session-key-pop-v1", stash, key, nonce).encode()
}
fn release_key(stash: &Account, key: Account) {
    if key != *stash {
        Claims::remove(key);
    }
}

fn release_retired_keys(stash: &Account) {
    if let Some(key) = ActiveKeys::take(stash) {
        release_key(stash, key);
    }
    if let Some(key) = QueuedKeys::take(stash) {
        release_key(stash, key);
    }
}
fn cancel_rotation(stash: &Account) -> Result<()> {
    let pending = QueuedKeys::take(stash).ok_or("no pending key rotation")?;
    release_key(stash, pending);
    Ok(())
}
fn rotate(genesis: &[u8; 32], stash: &Account, key: &Account, proof: &Vote) -> Result<()> {
    if Bonds::<Runtime>::get(stash) == 0 {
        return Err("rotation requires a funded validator bond".into());
    }
    if signing_key(*stash) == *key {
        return Err("signing key is already active".into());
    }
    if (*key != *stash
        && (Bonds::<Runtime>::contains_key(key) || Elected::<Runtime>::get().contains_key(key)))
        || Claims::get(key).is_some_and(|owner| owner != *stash)
    {
        return Err("signing key reserved by another validator".into());
    }
    let payload = rotation_payload(stash, key, NextNonce::<Runtime>::get(stash));
    if verify_action(genesis, &payload, proof)? != *key {
        return Err("new key did not authorize rotation".into());
    }
    if QueuedKeys::contains_key(stash) {
        cancel_rotation(stash)?;
    }
    QueuedKeys::insert(stash, key);
    if key != stash {
        Claims::insert(key, stash);
    }
    Ok(())
}
/// Install a separate signing key before this stash can enter its first election.
#[cfg(feature = "key-migration-v31")]
fn bond_with_signer(
    genesis: &[u8; 32],
    spec: &Genesis,
    stash: &Account,
    amount: u64,
    key: &Account,
    proof: &Vote,
) -> Result<()> {
    let elected = Elected::<Runtime>::get();
    if stash == key
        || Bonds::<Runtime>::contains_key(stash)
        || ActiveKeys::contains_key(stash)
        || QueuedKeys::contains_key(stash)
        || elected.contains_key(stash)
        || Bonds::<Runtime>::contains_key(key)
        || Claims::contains_key(key)
        || elected.contains_key(key)
    {
        return Err(
            "first bond needs an unused, separate validator signing key and a new stash position"
                .into(),
        );
    }
    if verify_action(
        genesis,
        &rotation_payload(stash, key, NextNonce::<Runtime>::get(stash)),
        proof,
    )? != *key
    {
        return Err("validator signing key did not authorize this bond".into());
    }
    crate::basic_action(spec, stash, &crate::Action::Bond { amount })?;
    ActiveKeys::insert(stash, key);
    Claims::insert(key, stash);
    Ok(())
}

fn install_key(stash: &Account) {
    if let Some(key) = QueuedKeys::take(stash) {
        release_key(stash, signing_key(*stash));
        if key == *stash {
            ActiveKeys::remove(stash);
        } else {
            ActiveKeys::insert(stash, key);
        }
    }
}

fn report(genesis: &[u8; 32], height: u32, p: &Conflict) -> Result<()> {
    if p.first_value == p.second_value || p.height >= height || height - p.height > EVIDENCE_WINDOW
    {
        return Err("expected two conflicting values within evidence window".into());
    }
    let (recorded, anchor, voters) =
        VotingHistory::get(p.height % EVIDENCE_WINDOW).ok_or("unknown checkpoint electorate")?;
    if recorded != p.height {
        return Err("checkpoint history expired".into());
    }
    let members: Vec<_> = voters.iter().map(|(_, key)| (*key, 1)).collect();
    let committee = Committee {
        equal_votes: false,
        members: &members,
        min_signers: 1,
        min_stake: 1,
    };
    let instance = Instance {
        genesis: *genesis,
        anchor,
        height: p.height.into(),
    };
    let verify = |hash, vote: &Vote| {
        let value = Proposal {
            genesis: *genesis,
            parent: anchor,
            height: p.height.into(),
            hash,
        };
        match p.phase {
            VotePhase::Prepare => {
                checkpoint::check_prepare_vote(&instance, p.view, &value, vote, &committee)
            }
            VotePhase::Commit => {
                checkpoint::check_commit_vote(&instance, p.view, &value, vote, &committee)
            }
        }
    };
    let key = verify(p.first_value, &p.first_vote)?;
    if key != verify(p.second_value, &p.second_vote)? {
        return Err("checkpoint votes have different signers".into());
    }
    let (stash, _) = voters
        .iter()
        .find(|(_, v)| *v == key)
        .ok_or("checkpoint signing key is unknown")?;
    if Penalties::get(stash).is_some_and(|(_, last)| p.height <= last) {
        return Err("evidence superseded or already applied".into());
    }
    let generation = Sessions::get()
        .ok_or("staking session unavailable")?
        .installed;
    let until = generation
        .checked_add(SUSPENDED_SESSIONS)
        .ok_or("session overflow")?;
    // Per installed generation only the current electorate plus two previous
    // sixteen-block electorates can fall inside the 32-block evidence window.
    // A fallback extends a generation with the same keys.
    Expirations::try_mutate(until, |stashes| {
        if !stashes.contains(stash) {
            stashes
                .try_push(*stash)
                .map_err(|_| "suspension expiry bound exceeded")?;
        }
        Ok::<_, String>(())
    })?;
    Penalties::insert(stash, (until, p.height));
    Ok(())
}

pub fn dispatch(
    genesis: &[u8; 32],
    spec: &Genesis,
    height: u32,
    actor: &Account,
    call: &StakeCall,
) -> Result<()> {
    // Nested transaction keeps funding and the pending queue atomic for direct
    // runtime callers as well as the signed economic envelope.
    frame_support::storage::transactional::with_transaction_opaque_err(|| {
        let result = match call {
            StakeCall::Retarget { targets } => Nominees::<Runtime>::try_mutate(actor, |row| {
                let (_, old) = row.as_mut().ok_or("no nomination")?;
                *old = valid_targets(targets)?;
                Ok(())
            }),
            StakeCall::UnbondSelf { amount } => unbond(actor, spec, height, *amount, true),
            StakeCall::UnbondNomination { amount } => unbond(actor, spec, height, *amount, false),
            StakeCall::Withdraw => withdraw(actor, height),
            StakeCall::Rotate { key, proof } => rotate(genesis, actor, key, proof),
            StakeCall::CancelRotation => cancel_rotation(actor),
            #[cfg(feature = "key-migration-v31")]
            StakeCall::BondWithSigner { amount, key, proof } => {
                bond_with_signer(genesis, spec, actor, *amount, key, proof)
            }
            #[cfg(all(feature = "key-migration-wire", not(feature = "key-migration-v31")))]
            StakeCall::BondWithSigner { .. } => {
                Err("bond with a separate signer requires v31".into())
            }
            #[cfg(feature = "staking-payee-v34")]
            StakeCall::SetPayee { destination } => payee::set(actor, *destination),
            #[cfg(feature = "staking-payee-v34")]
            StakeCall::NominateWithPayee { amount, targets, destination } => {
                crate::basic_action(spec, actor, &crate::Action::Nominate {
                    amount: *amount, targets: targets.to_vec()
                }).and_then(|()| payee::set(actor, *destination))
            }
            #[cfg(all(feature = "staking-payee-wire", not(feature = "staking-payee-v34")))]
            StakeCall::SetPayee { .. } | StakeCall::NominateWithPayee { .. } =>
                Err("staking reward destinations are unavailable on this runtime".into()),
            StakeCall::Report { evidence } => report(genesis, height, evidence),
        };
        if result.is_ok() {
            sp_runtime::TransactionOutcome::Commit(result)
        } else {
            sp_runtime::TransactionOutcome::Rollback(result)
        }
    })
    .map_err(|_| "unable to open staking transaction")?
}

/// Called after the outgoing set's payout on every PoS height. Record the
/// exact authorized keys before any change, in a fixed-height evidence ring.
pub fn turnover(spec: &Genesis, height: u32) -> Result<()> {
    let mut session = Sessions::get().unwrap_or(Session {
        first_pos: height,
        installed: 0,
    });
    let voters: Voters = Elected::<Runtime>::get()
        .keys()
        .map(|v| (*v, signing_key(*v)))
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "too many elected keys")?;
    let parent: [u8; 32] = crate::System::parent_hash().into();
    VotingHistory::insert(height % EVIDENCE_WINDOW, (height, parent, &voters));
    #[cfg(feature = "instant-exit-v29")]
    if crate::sdk_economy() && session.first_pos == height {
        instant::activate_founders(spec, voters.iter().map(|(stash, _)| *stash))?;
    }
    let offset = height
        .checked_sub(session.first_pos)
        .ok_or("session height precedes first PoS block")?;
    if offset % SESSION_LENGTH == SESSION_LENGTH - 1 {
        let next = crate::elect_funded_stake(spec.seats)?;
        #[cfg(feature = "instant-exit-v29")]
        let next = if crate::sdk_economy() {
            instant::successor(spec, next)?
        } else {
            next
        };
        if crate::funded(&next, spec.min_signers, spec.min_signing_stake) {
            #[cfg(feature = "sdk")]
            if crate::sdk_economy() {
                crate::sdk::participation::save_outgoing(height);
            }
            for (outgoing, _) in &voters {
                if !next.contains_key(outgoing) && !Bonds::<Runtime>::contains_key(outgoing) {
                    release_retired_keys(outgoing);
                }
            }
            #[cfg(feature = "instant-exit-v29")]
            let retaining = instant::retaining_committee();
            #[cfg(not(feature = "instant-exit-v29"))]
            let retaining = false;
            if !retaining {
                for stash in next.keys() {
                    install_key(stash);
                }
            }
            crate::install_election(next);
            if !retaining {
                session.installed = session
                    .installed
                    .checked_add(1)
                    .ok_or("session counter overflow")?;
                for stash in Expirations::take(session.installed) {
                    if Penalties::get(stash).is_some_and(|(until, _)| until == session.installed) {
                        Penalties::remove(stash);
                    }
                }
            }
        }
    }
    Sessions::put(session);
    Ok(())
}

#[cfg(test)]
mod tests;
