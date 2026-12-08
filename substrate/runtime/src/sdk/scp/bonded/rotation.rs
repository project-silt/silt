//! Private v45. Each immutable key binding names one bonded account. The parent
//! roster continues to authenticate historical votes after a later replacement.
use super::*;

#[frame_support::storage_alias(verbatim)]
type ScpVotingOwner = StorageMap<ScpVotingOwner, Blake2_128Concat, Account, Account>;
#[frame_support::storage_alias(verbatim)]
type ScpVotingChange = StorageMap<ScpVotingChange, Blake2_128Concat, Account, (u32, Key)>;

pub(crate) fn owner(key_id: &Account) -> Account {
    ScpVotingOwner::get(key_id).unwrap_or(*key_id)
}

pub(crate) fn schedule(actor: &Account, height: u32, at: u32, proof: &Vote) -> Result<(), String> {
    if !active() || height <= TERMINAL || !ScpBondedAt::contains_key(actor) {
        return Err("voting key replacement requires an active bonded account after handoff".into());
    }
    if at < height.checked_add(2).ok_or("height overflow")? {
        return Err("replacement must allow the finalized parent to select its voting key".into());
    }
    if ScpVotingChange::get(actor).is_some_and(|(start, _)| start > height) {
        return Err("a voting key change is already scheduled".into());
    }
    let id = silt_consensus::verify_scp_voting_key(&System::block_hash(0).0, actor, at, proof)?;
    if id == *actor || ScpBondedAt::contains_key(id) || ScpVotingOwner::contains_key(id) {
        return Err("replacement must be a fresh voting key".into());
    }
    let key: Key = proof.public_key.clone().try_into().map_err(|_| "invalid voting key")?;
    ScpVotingOwner::insert(id, *actor);
    // Keep the currently effective key while another rotation is pending. An
    // inactive owner may rejoin using either side of the scheduled boundary.
    if let Some((_, previous)) = ScpVotingChange::get(actor) {
        ScpCurrentVotingKey::insert(actor, previous);
    }
    ScpVotingChange::insert(actor, (at, key));
    Ok(())
}

#[frame_support::storage_alias(verbatim)]
type ScpCurrentVotingKey = StorageMap<ScpCurrentVotingKey, Blake2_128Concat, Account, Key>;

fn authorized(owner: &Account, slot: u32) -> Option<Key> {
    ScpVotingChange::get(owner)
        .filter(|(at, _)| *at <= slot)
        .map(|(_, key)| key)
        .or_else(|| ScpCurrentVotingKey::get(owner))
}

pub(super) fn checkin_owner(id: &Account, slot: u32) -> Result<Account, &'static str> {
    let account = owner(id);
    let expected = authorized(&account, slot).map_or(account, |key| silt_consensus::account_id(&key));
    if expected != *id {
        return Err("attendance key is not authorized at the next voting height");
    }
    Ok(account)
}

pub(super) fn for_height(next: BTreeMap<Account, Key>, slot: u32) -> Result<BTreeMap<Account, Key>, &'static str> {
    let mut roster = BTreeMap::new();
    for (id, key) in next {
        let account = owner(&id);
        let selected = authorized(&account, slot).unwrap_or(key);
        // The attendance window can contain both an old vote and a later
        // check-in for the same owner. Keep exactly one authorized voting seat.
        roster.insert(silt_consensus::account_id(&selected), selected);
    }
    Ok(roster)
}

pub(super) fn reward_owners(voters: Owners) -> Result<Owners, &'static str> {
    let mut accounts: Vec<Account> = voters.iter().map(owner).collect();
    accounts.sort_unstable();
    if accounts.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("duplicate bonded reward recipient");
    }
    accounts.try_into().map_err(|_| "too many reward recipients")
}
