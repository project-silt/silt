//! Certified attendance belongs to its original PoW/SCP history. A quorum commits
//! the entire ordered cohort before the runtime checks and pays pages of at most 64 receipts.
use super::*;
use sha2::{Digest, Sha256};

type Hash = [u8; 32];
type Names = BoundedVec<(BoundedVec<u8, ConstU32<64>>, BoundedVec<u8, ConstU32<1952>>), ConstU32<64>>;
type Credits = BoundedVec<(Account, u64), ConstU32<64>>;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo)]
pub struct Opening {
    pub threshold: u16,
    pub members: Names,
    /// Preceding roster digest and the activation height of its successor, oldest first.
    pub before: BoundedVec<(Hash, u32), ConstU32<16>>,
    pub after: Option<(u32, Hash)>,
}

fn link(old: Hash, start: u32, next: Hash) -> Hash {
    Sha256::new().chain_update(b"silt-scp/schedule/v1\0").chain_update(old)
        .chain_update(start.to_be_bytes()).chain_update(next).finalize().into()
}

impl Opening {
    fn keys(&self, height: u32) -> Result<alloc::collections::BTreeSet<Account>, &'static str> {
        let n = self.members.len();
        if self.threshold as usize <= n / 2 || self.threshold as usize > n { return Err("invalid witness threshold"); }
        let mut hash = Sha256::new().chain_update(b"silt-scp/roster/v1\0")
            .chain_update(self.threshold.to_be_bytes()).chain_update((n as u16).to_be_bytes());
        let mut keys = alloc::collections::BTreeSet::new();
        let mut name: &[u8] = &[];
        for (label, pk) in self.members.iter() {
            if label.as_slice() <= name || !label.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
                || pk.len() != 1952 || !keys.insert(silt_consensus::account_id(pk)) { return Err("invalid roster member"); }
            name = label;
            hash.update((label.len() as u16).to_be_bytes());
            hash.update(label);
            hash.update(pk);
        }
        let mut commitment = hash.finalize().into();
        let mut start = TERMINAL + 1;
        for (_, next) in self.before.iter() {
            if *next <= start || *next > height { return Err("wrong attendance roster height"); }
            start = *next;
        }
        if let Some((next, root)) = self.after {
            if next <= height || self.before.len() >= 16 { return Err("expired attendance roster"); }
            commitment = link(commitment, next, root);
        }
        for (old, next) in self.before.iter().rev() { commitment = link(*old, *next, commitment); }
        let trusted = ScpRosterCommitment::get().or_else(|| {
            let bytes = sp_io::storage::get(super::super::pow_bridge::MIGRATION)?;
            super::super::pow_bridge::Transition::decode_all(&mut &bytes[..]).ok().map(|p| p.roster)
        });
        if Some(commitment) != trusted { return Err("wrong attendance roster commitment"); }
        Ok(keys)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo)]
pub struct Seal { pub count: u32, pub root: Hash, pub roster: Opening, pub approvals: CommitVotes }

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo)]
pub struct Page { pub height: u32, pub receipts: CommitVotes, pub tail: Hash }

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Default)]
pub struct Batch { pub seal: Option<Seal>, pub page: Option<Page> }

impl Batch {
    pub fn work(&self) -> usize {
        self.seal.as_ref().map_or(0, |s| s.approvals.len() + s.roster.members.len())
            + self.page.as_ref().map_or(0, |p| p.receipts.len())
    }
}

pub fn extrinsic(batch: Batch) -> Extrinsic {
    Extrinsic::new_bare(RuntimeCall::SiltTransactions(transactions::Call::begin_scp_pages { batch }))
}

fn empty() -> Hash { Sha256::digest(b"silt-scp/attendance-end/v1").into() }
fn entry(owner: Account, tail: Hash) -> Hash {
    Sha256::new().chain_update(b"silt-scp/attendance-entry/v1\0").chain_update(owner).chain_update(tail).finalize().into()
}

#[derive(Clone, Encode, Decode)]
struct Round { parent: Hash, total: u64, count: u32, offset: u32, root: Hash, last: Option<Account> }
#[frame_support::storage_alias(verbatim)]
type ScpRound = StorageMap<ScpRound, Twox64Concat, u32, Round>;
#[frame_support::storage_alias(verbatim)]
type ScpNext = StorageMap<ScpNext, Twox64Concat, u32, u32>;
#[frame_support::storage_alias(verbatim)]
type ScpQueue = StorageValue<ScpQueue, (u32, u32)>;
#[frame_support::storage_alias(verbatim)]
type ScpOutstanding = StorageValue<ScpOutstanding, u128, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type ScpPageCredits = StorageValue<ScpPageCredits, Credits>;

pub(super) fn outstanding() -> u128 { ScpOutstanding::get() }

fn enqueue(height: u32, parent: Hash, seal: Seal) -> Result<(), &'static str> {
    let genesis = System::block_hash(0).0;
    let keys = seal.roster.keys(height)?;
    let required = usize::max(seal.roster.threshold.into(), 2 * keys.len() / 3 + 1);
    if seal.approvals.len() < required || (seal.count == 0) != (seal.root == empty()) {
        return Err("incomplete attendance seal");
    }
    let mut used = alloc::collections::BTreeSet::new();
    for vote in seal.approvals {
        let who = silt_consensus::verify_scp_manifest(&genesis, height, &parent, seal.count, &seal.root, &vote.into())?;
        if !keys.contains(&who) || !used.insert(who) { return Err("invalid or repeated witness"); }
    }
    let (h, amount) = ScpRewardEscrow::take().ok_or("missing escrow")?;
    if h != height { return Err("wrong escrow"); }
    if seal.count == 0 {
        return ScpUnassigned::try_mutate(|total| {
            *total = total.checked_add(amount).ok_or("unassigned overflow")?;
            Ok(())
        });
    }
    let first = match ScpQueue::get() {
        Some((first, last)) => { ScpNext::insert(last, height); first }
        None => height,
    };
    ScpQueue::put((first, height));
    ScpRound::insert(height, Round { parent, total: amount, count: seal.count, offset: 0, root: seal.root, last: None });
    ScpOutstanding::try_mutate(|n| { *n = n.checked_add(amount.into()).ok_or("outstanding overflow")?; Ok(()) })
}

fn stage_page(page: Page) -> Result<(), &'static str> {
    let (height, last) = ScpQueue::get().ok_or("unexpected attendance page")?;
    if page.height != height { return Err("wrong attendance round"); }
    let mut round = ScpRound::get(height).ok_or("missing attendance round")?;
    let needed = (round.count - round.offset).min(64) as usize;
    if page.receipts.len() != needed { return Err("incomplete attendance page"); }
    let mut credits = Credits::default();
    let genesis = System::block_hash(0).0;
    let count = u64::from(round.count);
    let rotation = u64::from(height - 1) % count;
    for receipt in page.receipts {
        let owner = silt_consensus::verify_scp_attendance(&genesis, height, &round.parent, &receipt.into())?;
        if round.last.is_some_and(|prev| prev >= owner) || !ScpBondedAt::get(owner).is_some_and(|h| h <= height) {
            return Err("unordered or ineligible attendance receipt");
        }
        let distance = (u64::from(round.offset) + count - rotation) % count;
        let gross = round.total / count + u64::from(distance < round.total % count);
        credits.try_push((owner, gross)).map_err(|_| "page too large")?;
        round.last = Some(owner);
        round.offset += 1;
    }
    let root = credits.iter().rev().fold(page.tail, |tail, (owner, _)| entry(*owner, tail));
    if root != round.root || (round.offset == round.count) != (page.tail == empty()) {
        return Err("attendance page differs from quorum commitment");
    }
    if round.offset == round.count {
        ScpRound::remove(height);
        if height == last { ScpQueue::kill(); }
        else { ScpQueue::put((ScpNext::take(height).ok_or("broken attendance queue")?, last)); }
    } else {
        round.root = page.tail;
        ScpRound::insert(height, round);
    }
    ScpPageCredits::put(credits);
    Ok(())
}

pub(crate) fn begin(batch: Batch) -> Result<(), &'static str> {
    super::begin(Default::default())?;
    let height = System::block_number() - 1;
    match (height, batch.seal) {
        (TERMINAL, None) => (),
        (h, Some(seal)) if h > TERMINAL => enqueue(h, System::parent_hash().0, seal)?,
        _ => return Err("expected one quorum seal for each SCP parent"),
    }
    match (ScpQueue::exists(), batch.page) {
        (false, None) => Ok(()),
        (true, Some(page)) => stage_page(page),
        _ => Err("expected oldest outstanding attendance page"),
    }
}

pub(super) fn pay(height: u32) -> Result<(), String> {
    let credits = ScpPageCredits::take().unwrap_or_default();
    for (owner, gross) in credits.iter() {
        let liquid = if reward_buy::uses_attendance(owner) { reward_buy::reserve_purchase(owner, *gross, height)? } else { *gross };
        add_balance(owner, liquid)?;
        ScpOutstanding::try_mutate(|n| -> Result<(), String> {
            *n = n.checked_sub((*gross).into()).ok_or("attendance custody underflow")?; Ok(())
        })?;
    }
    ScpPaid::put((height, credits));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use silt_consensus::Signer;
    use sp_core::H256;

    #[test]
    fn rotated_roster_and_manifest_are_bound_to_the_original_parent() {
        let h = TERMINAL + 8;
        let key = Signer::from_seed(&[93; 32]);
        let genesis = [18; 32];
        let parent = [52; 32];
        let proof = key.sign_scp_manifest(&genesis, h, &parent, 0, &empty());
        let pk = proof.public_key.clone();
        let roster_hash: Hash = Sha256::new().chain_update(b"silt-scp/roster/v1\0")
            .chain_update([0, 1, 0, 1, 0, 2]).chain_update(b"v1").chain_update(&pk).finalize().into();
        let old = [71; 32];
        let future = [82; 32];
        let opening = Opening {
            threshold: 1,
            members: vec![(b"v1".to_vec().try_into().unwrap(), pk.try_into().unwrap())].try_into().unwrap(),
            before: vec![(old, h)].try_into().unwrap(),
            after: Some((h+3, future)),
        };
        let commitment = link(old, h, link(roster_hash, h+3, future));
        let seal = Seal { count: 0, root: empty(), roster: opening.clone(),
                          approvals: vec![proof.try_into().unwrap()].try_into().unwrap() };
        sp_io::TestExternalities::default().execute_with(|| {
            ScpRosterCommitment::put(commitment);
            frame_system::BlockHash::<Runtime>::insert(0, H256(genesis));
            ScpRewardEscrow::put((h, 100u64));
            assert!(opening.keys(h-1).is_err());
            assert!(opening.keys(h+3).is_err());
            assert!(enqueue(h,[0;32],seal.clone()).is_err());
            frame_system::BlockHash::<Runtime>::insert(0,H256([12;32]));
            assert!(enqueue(h,parent,seal.clone()).is_err());
            frame_system::BlockHash::<Runtime>::insert(0,H256(genesis));
            enqueue(h,parent,seal).unwrap();
            assert_eq!(ScpUnassigned::get(),100);
            assert!(!ScpQueue::exists());
        });
    }
}
