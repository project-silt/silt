//! Subnet work authority is distinct from ownership of a participant's alpha.
//! Stable operator IDs keep positions, reward destinations and signed stake
//! transfers unambiguous across work-key rotation and UID reuse.
use super::*;
use sha2::{Digest, Sha384};

#[derive(Clone, Encode, Decode, TypeInfo)]
struct Operator {
    cold: Account,
    active_hot: Option<Account>,
}
#[derive(Clone, Encode, Decode, TypeInfo)]
struct Proposal {
    hot: Account,
    operator: Option<Account>,
    policy_version: u32,
}
#[frame_support::storage_alias]
type Operators =
    StorageDoubleMap<SiltKeys, Blake2_128Concat, AssetId, Blake2_128Concat, Account, Operator>;
// Retain old hotkey aliases for withdrawals; only active_hot authorizes work.
#[frame_support::storage_alias]
type Aliases =
    StorageDoubleMap<SiltKeys, Blake2_128Concat, AssetId, Blake2_128Concat, Account, Account>;
// A work key which has consented to a coldkey cannot sign up for a different
// coldkey on another subnet. Existing single-account registrations stay valid.
#[frame_support::storage_alias]
type Owners = StorageMap<SiltKeys, Blake2_128Concat, Account, Account>;
#[frame_support::storage_alias]
type Proposals =
    StorageDoubleMap<SiltKeys, Blake2_128Concat, AssetId, Blake2_128Concat, Account, Proposal>;

pub fn operator_for(asset: &AssetId, who: &Account) -> Account {
    Aliases::get(asset, who).unwrap_or(*who)
}

#[cfg(feature = "subnet-start-v35")]
pub(super) fn reserve_self_owned(hot: &Account) -> Result<()> {
    if Owners::get(hot).is_some_and(|cold| cold != *hot) {
        return Err("register this work key with its associated coldkey".into());
    }
    Owners::insert(hot, hot);
    Ok(())
}

pub fn signing_operator(asset: &AssetId, who: &Account) -> Result<Account> {
    let id = operator_for(asset, who);
    if Operators::get(asset, id).is_some_and(|o| o.active_hot != Some(*who)) {
        return Err("inactive subnet hotkey".into());
    }
    Ok(id)
}

pub(crate) fn roles(asset: &AssetId, id: &Account) -> (Account, Option<Account>) {
    Operators::get(asset, id).map_or((*id, Some(*id)), |o| (o.cold, o.active_hot))
}

pub(super) fn ensure_cold(asset: &AssetId, id: &Account, cold: &Account) -> Result<()> {
    if Operators::get(asset, id).is_some_and(|o| o.cold == *cold) {
        Ok(())
    } else {
        Err("linked operator coldkey required".into())
    }
}

fn initial_operator(cold: &Account, hot: &Account) -> Account {
    let digest = Sha384::new()
        .chain_update(b"silt-sdk/subnet-operator/v16\0")
        .chain_update((cold, hot).encode())
        .finalize();
    digest[..32].try_into().expect("32 bytes")
}

pub(super) fn prepare(
    asset: &AssetId,
    state: &State,
    cold: &Account,
    hot: &Account,
    operator: Option<&Account>,
) -> Result<()> {
    let net = subnets::get(asset).ok_or("unknown subnet")?;
    let retired = if operator.is_none() {
        Aliases::get(asset, hot).filter(|id| roles(asset, id) == (*cold, None))
    } else { None };
    let operator = operator.or(retired.as_ref());
    if let Some(op) = operator {
        ensure_cold(asset, op, cold)?;
    }
    if cold == hot
        || state.members.iter().flatten().any(|m| m.account == *hot)
        || delegation::validator(asset, hot).is_some()
        || Aliases::get(asset, hot).is_some_and(|op| Some(&op) != operator)
        || Owners::get(hot).is_some_and(|owner| owner != *cold)
    {
        return Err(
            "choose a distinct work key without an existing participant or validator pool".into(),
        );
    }
    Proposals::insert(
        asset,
        cold,
        Proposal {
            hot: *hot,
            operator: operator.copied(),
            policy_version: net.version,
        },
    );
    Ok(())
}

/// Registration creates UID 0 on a fresh network. The coldkey signature
/// assigns its initial hotkey, including a self-operated coldkey/hotkey.
#[cfg(feature = "subnet-start-v35")]
pub(super) fn enroll_owner(asset: &AssetId, s: &mut State, cold: &Account, hot: &Account, height: u32) -> Result<()> {
    if !s.members.is_empty() {
        return Err("initial owner UID requires a new network".into());
    }
    enroll_for_coldkey(asset, s, height, hot, cold)
}

#[cfg(feature = "subnet-start-v35")]
pub(super) fn enroll_for_coldkey(asset: &AssetId, s: &mut State, height: u32, hot: &Account, cold: &Account) -> Result<()> {
    let retired = Aliases::get(asset, hot).filter(|id| roles(asset, id) == (*cold, None));
    // A coldkey-only registration cannot rotate another UID or consume a pending rotation proposal.
    if Proposals::get(asset, cold).is_some_and(|p| p.hot == *hot) {
        return Err("complete or cancel the pending association for this hotkey".into());
    }
    associate(asset, s, height, hot, cold, retired)
}

pub(super) fn cancel(asset: &AssetId, cold: &Account) -> Result<()> {
    Proposals::take(asset, cold)
        .map(|_| ())
        .ok_or_else(|| "no pending hotkey proposal".into())
}

/// Find the previous signing key only for a genuine pre-authorized rotation.
pub(crate) fn rotating_from(asset: &AssetId, cold: &Account, new: &Account) -> Option<Account> {
    let p = Proposals::get(asset, cold)?;
    if p.hot != *new { return None; }
    let id = p.operator?;
    let o = Operators::get(asset, id)?;
    (o.cold == *cold).then_some(o.active_hot).flatten().filter(|k| k != new)
}

pub(super) fn accept(
    asset: &AssetId,
    s: &mut State,
    height: u32,
    hot: &Account,
    cold: &Account,
) -> Result<()> {
    let proposal = Proposals::get(asset, cold).ok_or("coldkey has not proposed an association")?;
    let net = subnets::get(asset).ok_or("unknown subnet")?;
    if proposal.hot != *hot || proposal.policy_version != net.version {
        return Err("hotkey or policy differs from the coldkey's proposal".into());
    }
    associate(asset, s, height, hot, cold, proposal.operator)?;
    Proposals::remove(asset, cold);
    Ok(())
}

fn associate(
    asset: &AssetId, s: &mut State, height: u32, hot: &Account, cold: &Account, operator: Option<Account>,
) -> Result<()> {
    let net = subnets::get(asset).ok_or("unknown subnet")?;
    if !matches!(net.rules.admission, subnets::Admission::Open) && !subnets::admitted(asset, hot) {
        return Err("hotkey requires subnet admission".into());
    }
    let id = operator.unwrap_or_else(|| initial_operator(cold, hot));
    if let Some(op) = operator {
        ensure_cold(asset, &op, cold)?;
    } else if Operators::contains_key(asset, id) {
        return Err("use the existing operator ID to restore this UID".into());
    }
    if s.members.iter().flatten().any(|m| m.account == *hot)
        || delegation::validator(asset, hot).is_some()
        || Aliases::get(asset, hot).is_some_and(|other| other != id)
        || Owners::get(hot).is_some_and(|owner| owner != *cold)
    {
        return Err("hotkey is already assigned".into());
    }
    if s.members.iter().flatten().any(|m| m.account == id) {
        if roles(asset, &id).1 == Some(*hot) {
            return Err("hotkey is already active".into());
        }
        discovery::remove(asset, &id);
        super::commit_reveal::forget(asset, &id);
    } else {
        roster::insert(asset, s, &net.owner, Member {
            account: id,
            registered: height,
            updated: height,
            permitted: false,
            weights: Default::default(),
            bonds: Default::default(),
        })?;
    }
    #[cfg(feature = "serving-v36")]
    if let Some(previous) = Operators::get(asset, id).and_then(|op| op.active_hot) {
        super::owner_hotkey::on_rotation(asset, &previous, hot);
    }
    Aliases::insert(asset, hot, id);
    Owners::insert(hot, cold);
    Operators::insert(
        asset,
        id,
        Operator {
            cold: *cold,
            active_hot: Some(*hot),
        },
    );
    Ok(())
}

#[cfg(feature = "key-migration-wire")]
pub(crate) fn linked_cold(asset: &AssetId, id: &Account) -> Option<Account> {
    Operators::get(asset, id).map(|operator| operator.cold)
}

#[cfg(feature = "key-migration-wire")]
pub(crate) fn change_linked_cold(asset: &AssetId, id: &Account, previous: &Account, successor: &Account) -> Result<()> {
    let operator = Operators::get(asset, id).ok_or("unknown linked operator")?;
    if operator.cold != *previous {
        return Err("current operator coldkey required".into());
    }
    #[cfg(feature = "subnet-start-v35")]
    super::detach_designated_operator(asset, id)?;
    if let Some(hot) = operator.active_hot {
        subnets::release_epoch_gate(asset, &hot)?;
    }
    detach(asset, id);
    discovery::remove(asset, id);
    Operators::insert(asset, id, Operator { cold: *successor, active_hot: None });
    Ok(())
}

pub(super) fn detach(asset: &AssetId, id: &Account) {
    Operators::mutate_exists(asset, id, |o| {
        let Some(o) = o else { return };
        super::commit_reveal::forget(asset, id);
        o.active_hot = None;
        if Proposals::get(asset, o.cold).is_some_and(|p| p.operator == Some(*id)) {
            Proposals::remove(asset, o.cold);
        }
    });
}
