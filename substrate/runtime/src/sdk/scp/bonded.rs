//! Private v43: the parent state determines one equal vote per eligible bonded key.
//! Import and delayed settlement verify the same ML-DSA externalize statements.
use super::*;
use alloc::format;
use sha2::{Digest, Sha256};

type Hash = [u8; 32];
type Key = BoundedVec<u8, ConstU32<1952>>;
type Sig = BoundedVec<u8, ConstU32<3309>>;
type Keys = BoundedVec<Key, ConstU32<128>>;
type Owners = BoundedVec<Account, ConstU32<128>>;
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo)]
pub struct Ballot {
    index: u8,
    counter: u32,
    high: u32,
    signature: Sig,
}
pub type Certificate = BoundedVec<Ballot, ConstU32<128>>;
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo)]
pub struct Batch {
    founding_key: Option<Key>,
    votes: Certificate,
    #[cfg(feature = "private-scp-v44")]
    supplements: Certificate,
    #[cfg(not(feature = "private-scp-v44"))]
    window: BoundedVec<(u8, Sig), ConstU32<128>>,
    checkins: BoundedVec<participation::CommitVote, ConstU32<128>>,
}
impl Batch {
    pub fn work(&self) -> usize {
        self.votes.len() + self.checkins.len() + self.extra_work()
    }
    fn extra_work(&self) -> usize {
        #[cfg(feature = "private-scp-v44")]
        { self.supplements.len() }
        #[cfg(not(feature = "private-scp-v44"))]
        { self.window.len() }
    }
}
pub fn extrinsic(batch: Batch) -> Extrinsic {
    Extrinsic::new_bare(RuntimeCall::SiltTransactions(
        transactions::Call::begin_scp_bonded { batch },
    ))
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo)]
pub struct Roster {
    founder: bool,
    keys: Keys,
}

#[frame_support::storage_alias(verbatim)]
type ScpNextVoters = StorageValue<ScpNextVoters, Roster>;
#[frame_support::storage_alias(verbatim)]
type ScpEarningRoster = StorageValue<ScpEarningRoster, Roster>;
#[cfg(feature="private-scp-v44")]
pub(super) mod cutoff;
#[cfg(feature = "private-scp-v45")]
pub(crate) mod rotation;
#[cfg(not(feature="private-scp-v44"))]
#[frame_support::storage_alias(verbatim)]
type ScpVoteRecipients = StorageValue<ScpVoteRecipients, Owners>;
#[frame_support::storage_alias(verbatim)]
type ScpVoteCredits =
    StorageValue<ScpVoteCredits, (u32, BoundedVec<(Account, u64), ConstU32<128>>)>;
pub fn roster_storage_key() -> [u8; 32] {
    ScpNextVoters::hashed_key()
}

fn hex(bytes: &[u8]) -> String {
    const CHARS: &[u8] = b"0123456789abcdef";
    let mut s = String::with_capacity(2 * bytes.len());
    for &b in bytes {
        s.push(CHARS[usize::from(b >> 4)] as char);
        s.push(CHARS[usize::from(b & 15)] as char)
    }
    s
}

impl Roster {
    fn names(&self) -> Vec<String> {
        self.keys
            .iter()
            .map(|k| {
                if self.founder {
                    "founder".into()
                } else {
                    hex(&silt_consensus::account_id(k))
                }
            })
            .collect()
    }
    fn threshold(&self) -> usize {
        2 * self.keys.len() / 3 + 1
    }
    fn hash_into(&self, mut hash: Sha256, names: &[String]) -> Hash {
        hash.update((self.threshold() as u16).to_be_bytes());
        hash.update((self.keys.len() as u16).to_be_bytes());
        for (name, key) in names.iter().zip(&self.keys) {
            hash.update((name.len() as u16).to_be_bytes());
            hash.update(name.as_bytes());
            hash.update(key);
        }
        hash.finalize().into()
    }
    pub fn verify(
        &self,
        genesis: &Hash,
        parent: &Hash,
        height: u32,
        value: &Hash,
        cert: &Certificate,
    ) -> Result<Owners, &'static str> {
        if self.keys.is_empty() || cert.len() < self.threshold() {
            return Err("insufficient final votes");
        }
        self.verify_ballots(genesis, parent, height, value, cert)
    }

    fn verify_ballots(&self, genesis: &Hash, parent: &Hash, height: u32, value: &Hash, cert: &Certificate) -> Result<Owners, &'static str> {
        let names = self.names();
        let session = hex(&self.hash_into(
            Sha256::new()
                .chain_update(b"silt-scp/private-handoff/v1\0")
                .chain_update(genesis)
                .chain_update(parent),
            &names,
        ));
        let value = hex(value);
        let mut owners = Owners::default();
        let mut previous = None;
        for ballot in cert {
            let i = usize::from(ballot.index);
            if i >= names.len()
                || previous.is_some_and(|old| old >= i)
                || ballot.counter == 0
                || ballot.high < ballot.counter
                || ballot.high > i32::MAX as u32
            {
                return Err("invalid final ballot");
            }
            previous = Some(i);
            let members = names
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, name)| format!(r#"{{"node_id":"{name}"}}"#))
                .collect::<Vec<_>>()
                .join(",");
            let name = &names[i];
            let t = self.threshold() - 1;
            let n = ballot.counter;
            let hn = ballot.high;
            let wire = format!(
                r#"{{"network":"silt-scp-private-handoff-v1","session":"{session}","slot":{height},"sender":"{name}","quorum":{{"threshold":{t},"members":[{members}]}},"phase":"externalize","topic":{{"C":{{"N":{n},"X":"{value}"}},"HN":{hn}}}}}"#
            );
            let who = silt_consensus::verify_scp_externalize(
                wire.as_bytes(),
                &Vote {
                    public_key: self.keys[i].to_vec(),
                    signature: ballot.signature.to_vec(),
                },
            )?;
            owners.try_push(who).map_err(|_| "too many voters")?;
        }
        Ok(owners)
    }
}

fn roster_owner(key: &Key) -> Account {
    let id = silt_consensus::account_id(key);
    #[cfg(feature = "private-scp-v45")]
    let id = rotation::owner(&id);
    id
}

pub(crate) fn begin(batch: Batch) -> Result<(), &'static str> {
    super::begin(Default::default())?;
    let h = System::block_number() - 1;
    let genesis = System::block_hash(0).0;
    let parent = System::parent_hash().0;
    let first = h == TERMINAL;
    let current = if first {
        let has_extra = batch.extra_work() != 0;
        let k = batch.founding_key.ok_or("missing bootstrap key")?;
        if k.len() != 1952 || !ScpBondedAt::contains_key(silt_consensus::account_id(&k)) {
            return Err("founder must bond before cutoff");
        }
        let r = Roster {
            founder: true,
            keys: vec![k].try_into().map_err(|_| "missing founder")?,
        };
        let commitment = r.hash_into(
            Sha256::new().chain_update(b"silt-scp/roster/v1\0"),
            &r.names(),
        );
        if ScpRosterCommitment::get() != Some(commitment)
            || !batch.votes.is_empty()
            || has_extra
        {
            return Err("wrong founding charter");
        }
        r
    } else {
        if batch.founding_key.is_some() {
            return Err("unexpected founder");
        }
        ScpNextVoters::get().ok_or("missing current roster")?
    };
    let mut next = BTreeMap::new();
    if !first {
        let earning = ScpEarningRoster::get().ok_or("missing earning roster")?;
        let voters = earning.verify(
            &genesis,
            &System::block_hash(h - 1).0,
            h,
            &parent,
            &batch.votes,
        )?;
        #[cfg(feature = "private-scp-v44")]
        { next = cutoff::record(h, earning, &current, voters, &batch.supplements)?; }
        #[cfg(not(feature = "private-scp-v44"))]
        {
        // Signers close the intake window over the complete ordered set of timely
        // final voters. A proposer may import a minimum certificate immediately,
        // but cannot select a smaller payout set from a sealed cohort.
        let root: Hash = Sha256::digest(voters.encode()).into();
        let message = (genesis, h, parent, root).encode();
        if batch.window.len() < earning.threshold() {
            return Err("unsealed vote window");
        }
        let mut last = None;
        for (index, sig) in &batch.window {
            let i = usize::from(*index);
            if last.is_some_and(|p| p >= i) || i >= earning.keys.len() {
                return Err("duplicate or unknown window signer");
            }
            silt_consensus::verify_scp_vote_window(
                &message,
                &Vote {
                    public_key: earning.keys[i].to_vec(),
                    signature: sig.to_vec(),
                },
            )?;
            last = Some(i);
        }
        for (v, who) in batch.votes.iter().zip(&voters) {
            next.insert(*who, earning.keys[usize::from(v.index)].clone());
        }
        // A new member cannot have voted in the previous roster. Give it its
        // first eligible slot before inactivity can remove it.
        let old = earning
            .keys
            .iter()
            .map(|k| silt_consensus::account_id(k))
            .collect::<alloc::collections::BTreeSet<_>>();
        for key in &current.keys {
            let who = silt_consensus::account_id(key);
            if !old.contains(&who) {
                next.insert(who, key.clone());
            }
        }
        ScpVoteRecipients::put(voters);
        }
    }
    for receipt in batch.checkins {
        let v: Vote = receipt.into();
        let who = silt_consensus::verify_scp_attendance(&genesis, h, &parent, &v)?;
        #[cfg(feature = "private-scp-v45")]
        let bonded = rotation::checkin_owner(&who, h + 2)?;
        #[cfg(not(feature = "private-scp-v45"))]
        let bonded = who;
        // While joining is closed only accounts already on the roster may check in
        // (e.g. to rejoin after going offline or with a rotated key).
        if !super::admission_open() && !current.keys.iter().any(|k| roster_owner(k) == bonded) {
            return Err("joining is closed: check-in from an account outside the roster");
        }
        if !ScpBondedAt::get(bonded).is_some_and(|at| at <= h)
            || next
                .insert(who, v.public_key.try_into().map_err(|_| "bad key")?)
                .is_some()
        {
            return Err("duplicate or unbonded check-in");
        }
    }
    if next.is_empty() {
        return Err("missing next roster");
    }
    #[cfg(feature = "private-scp-v45")]
    let next = rotation::for_height(next, h + 2)?;
    let keys = next
        .into_values()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "private voting capacity exceeded")?;
    ScpEarningRoster::put(current);
    ScpNextVoters::put(Roster {
        founder: false,
        keys,
    });
    Ok(())
}

pub(super) fn pay(height: u32) -> Result<(), String> {
    #[cfg(feature = "private-scp-v44")]
    let (h, amount, voters) = match cutoff::settle(height)? {
        Some(payment) => payment,
        None => return Ok(()),
    };
    #[cfg(not(feature = "private-scp-v44"))]
    let (h, amount, voters) = {
    let voters = ScpVoteRecipients::take().ok_or("missing payees")?;
    let (h, amount) = ScpRewardEscrow::take().ok_or("missing parent subsidy")?;
    if h != height - 1 { return Err("wrong parent reward".into()); }
    (h, amount, voters)
    };
    #[cfg(feature = "private-scp-v45")]
    let voters = rotation::reward_owners(voters)?;
    let n = voters.len() as u64;
    if n == 0 {
        return Err("wrong parent reward".into());
    }
    let mut credits = BoundedVec::<(Account, u64), ConstU32<128>>::default();
    for (i, who) in voters.iter().enumerate() {
        let gross = amount / n + u64::from((i as u64 + n - u64::from(h - 1) % n) % n < amount % n);
        let liquid = if reward_buy::uses_attendance(who) {
            reward_buy::reserve_purchase(who, gross, height)?
        } else {
            gross
        };
        add_balance(who, liquid)?;
        credits
            .try_push((*who, gross))
            .map_err(|_| "too many credits")?;
    }
    ScpVoteCredits::put((height, credits));
    Ok(())
}
pub(super) fn credit(owner: &Account) -> u64 {
    ScpVoteCredits::get()
        .filter(|(h, _)| *h == System::block_number())
        .and_then(|(_, v)| v.iter().find(|(who, _)| who == owner).map(|(_, n)| *n))
        .unwrap_or(0)
}
