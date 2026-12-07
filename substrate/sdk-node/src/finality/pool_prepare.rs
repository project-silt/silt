//! Reconstruct an ordinary Prepare from transactions already held in the SDK pool.
use super::*;
use codec::{Compact, Error as CodecError, Input};
use silt_consensus::checkpoint::CompactNewView;
use sp_runtime::OpaqueExtrinsic;

#[derive(Clone, Encode)]
struct References(Vec<H256>);

impl Decode for References {
    fn decode<I: Input>(input: &mut I) -> std::result::Result<Self, CodecError> {
        let count = Compact::<u32>::decode(input)?.0 as usize;
        if count > silt_runtime::MAX_BLOCK_TRANSACTIONS {
            return Err("too many pooled transactions".into());
        }
        (0..count).map(|_| H256::decode(input)).collect::<std::result::Result<_, _>>().map(Self)
    }
}

#[derive(Clone, Encode, Decode)]
pub(super) struct PoolPrepare<P = OpaqueExtrinsic> {
    instance: Instance,
    view: u64,
    value: Proposal,
    proof: CompactNewView,
    leader: Vote,
    header: silt_runtime::Header,
    inherent: P,
    references: References,
}

impl<P> PoolPrepare<P> {
    fn with_payout<T>(self, convert: impl FnOnce(P) -> T) -> PoolPrepare<T> {
        PoolPrepare {
            instance: self.instance, view: self.view, value: self.value, proof: self.proof,
            leader: self.leader, header: self.header, inherent: convert(self.inherent), references: self.references,
        }
    }

    pub(super) fn check_leader(&self, ctx: &Context) -> Result<()> {
        if self.instance != ctx.instance {
            return Err("inactive compact prepare instance".into());
        }
        silt_consensus::checkpoint::check_elected_leader(
            &self.instance, self.view, &self.value, &self.leader, ctx.leader(self.view)?,
        ).map_err(str::to_owned)
    }
}

pub(super) fn sorted_commits(commits: Vec<Vote>) -> BTreeMap<silt_consensus::Account, Vote> {
    commits.into_iter().map(|vote| (silt_consensus::account_id(&vote.public_key), vote)).collect()
}

pub(super) fn certified_payout(parent: H256, certificate: Certificate) -> Option<OpaqueExtrinsic> {
    if certificate.prepared.value.hash != parent.0 { return None; }
    let votes = sorted_commits(certificate.commits).into_values().collect();
    signed_stage_extrinsic(certificate.prepared.view, votes).ok().map(Into::into)
}

fn payout_hash(payout: &OpaqueExtrinsic) -> H256 {
    use sp_runtime::traits::{BlakeTwo256, Hash as _};
    BlakeTwo256::hash_of(payout)
}

pub(super) fn record_payout_hit(height: u64, hit: bool) {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static HITS: AtomicU64 = AtomicU64::new(0);
    static MISSES: AtomicU64 = AtomicU64::new(0);
    (if hit { &HITS } else { &MISSES }).fetch_add(1, Relaxed);
    log::debug!(target: "silt::finality", "Payout reference height={} hit={} hits={} misses={}",
                height, hit, HITS.load(Relaxed), MISSES.load(Relaxed));
}

impl PoolPrepare<H256> {
    pub(super) fn materialize(self, lookup: impl FnOnce(H256) -> Option<OpaqueExtrinsic>) -> Option<PoolPrepare> {
        let payout = lookup(H256(self.instance.anchor))?;
        (payout_hash(&payout) == self.inherent).then(|| self.with_payout(|_| payout))
    }
}

impl PoolPrepare {
    fn from_request(
        request: &Request,
        hash_of: impl Fn(&OpaqueExtrinsic) -> H256,
    ) -> Option<(Self, bool)> {
        let Request::Prepare { instance, view, candidate, proof, leader } = request else { return None };
        // A lock may outlive the pool. Use its retained exact body directly.
        if proof.carries_lock() { return None; }
        let block = driver::decode_wire::<Block>(&candidate.body).ok()?;
        let mut txs = block.extrinsics.into_iter();
        let inherent = txs.next()?;
        if txs.len() > silt_runtime::MAX_BLOCK_TRANSACTIONS {
            return None;
        }
        let tx_saving = txs.as_slice().iter().map(Encode::encoded_size).sum::<usize>() > 32 * txs.len();
        Some((Self {
            instance: instance.clone(), view: *view, value: candidate.value.clone(),
            proof: proof.clone(), leader: leader.clone(), header: block.header, inherent,
            references: References(txs.map(|xt| hash_of(&xt)).collect()),
        }, tx_saving))
    }

    pub(super) fn packet(
        request: &Request,
        hash_of: impl Fn(&OpaqueExtrinsic) -> H256,
        lookup: impl FnOnce(H256) -> Option<OpaqueExtrinsic>,
    ) -> Option<Message> {
        let (short, tx_saving) = Self::from_request(request, hash_of)?;
        // A recovered extra signer is part of the block. A different local
        // justification must never cause the author to substitute its payout.
        if short.inherent.encoded_size() > 32
            && lookup(H256(short.instance.anchor)).is_some_and(|xt| xt.inner() == short.inherent.inner()) {
            return Some(Message::PayoutPrepare(short.with_payout(|xt| payout_hash(&xt))));
        }
        tx_saving.then_some(Message::PoolPrepare(short))
    }

    pub(super) fn restore(
        self,
        mut lookup: impl FnMut(&H256) -> Option<Arc<OpaqueExtrinsic>>,
        hash_of: impl Fn(&OpaqueExtrinsic) -> H256,
    ) -> Result<Option<Request>> {
        if self.header.hash().0 != self.value.hash || self.header.parent_hash().0 != self.value.parent
            || u64::from(*self.header.number()) != self.value.height || self.instance.height != self.value.height
            || self.instance.genesis != self.value.genesis || self.instance.anchor != self.value.parent
        {
            return Err("compact prepare header differs from endorsed proposal".into());
        }
        let count = self.references.0.len();
        let mut bytes = self.header.encoded_size() + self.inherent.encoded_size()
            + Compact((count + 1) as u32).encoded_size();
        let mut extrinsics = Vec::with_capacity(count + 1);
        extrinsics.push(self.inherent);
        for hash in self.references.0 {
            let Some(xt) = lookup(&hash) else { return Ok(None) };
            // Bound the reconstructed wire body before cloning any pool bytes,
            // including when the same large transaction is referenced repeatedly.
            bytes = bytes.saturating_add(xt.encoded_size());
            if bytes > MAX_WIRE_BYTES { return Err("reconstructed prepare exceeds byte limit".into()); }
            if hash_of(&xt) != hash { return Err("pooled transaction hash mismatch".into()); }
            extrinsics.push(xt.as_ref().clone());
        }
        let block = Block { header: self.header, extrinsics };
        Ok(Some(Request::Prepare {
            instance: self.instance, view: self.view, proof: self.proof, leader: self.leader,
            candidate: Candidate { value: self.value, body: block.encode() },
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use silt_consensus::checkpoint::NewView;
    use sp_runtime::traits::{BlakeTwo256, Hash as _};

    fn extrinsic(byte: u8, count: usize) -> OpaqueExtrinsic {
        OpaqueExtrinsic::decode_all(&mut &vec![byte; count].encode()[..]).unwrap()
    }

    #[test]
    fn payout_reference_preserves_exact_certified_signers_and_recovered_fourth() {
        use silt_consensus::checkpoint::{check_commit, Committee};
        let keys = [1,2,3,4].map(|seed| Signer::from_seed(&[seed;32]));
        let members = keys.each_ref().map(|key| (key.account(), 1));
        let committee = Committee { equal_votes: true, members: &members, min_signers: 3, min_stake: 3 };
        let dirs = [();4].map(|_| tempfile::tempdir().unwrap());
        let parent = H256::repeat_byte(2);
        let previous = Instance { height: 46, genesis: [3;32], anchor: [1;32] };
        let value = Proposal { height: 46, genesis: previous.genesis, parent: previous.anchor, hash: parent.0 };
        let proof = CompactNewView::from_promises(NewView { promises: vec![] }).unwrap();
        let prepared = Prepared {
            view: 0, value: value.clone(), votes: (0..3).map(|i| {
                keys[i].prepare(dirs[i].path(), &previous, 0, &value, &proof, &committee).unwrap()
            }).collect(),
        };
        let commits = (0..4).map(|i| keys[i].commit_checkpoint(dirs[i].path(), &previous, &prepared, &committee).unwrap()).collect();
        let four = Certificate { prepared, commits };
        let mut three = four.clone();
        three.commits.pop();
        check_commit(&previous, &four, &committee).unwrap();
        check_commit(&previous, &three, &committee).unwrap();
        let actual = certified_payout(parent, four.clone()).unwrap();
        let header = silt_runtime::Header::new(47, H256::default(), H256::default(), parent, Digest::default());
        let instance = Instance { height: 47, genesis: previous.genesis, anchor: parent.0 };
        let value = Proposal { height: 47, genesis: instance.genesis, parent: parent.0, hash: header.hash().0 };
        let make = |xt: Option<OpaqueExtrinsic>| {
            let block = Block { header: header.clone(), extrinsics: std::iter::once(actual.clone()).chain(xt).collect() };
            Request::Prepare { instance: instance.clone(), view: 0, proof: proof.clone(),
                leader: keys[0].endorse_view(&instance, 0, &value), candidate: Candidate { value: value.clone(), body: block.encode() } }
        };
        let empty = make(None);
        let packet = |request: &Request, cert: &Certificate| PoolPrepare::packet(request, BlakeTwo256::hash_of, |p| certified_payout(p, cert.clone()));
        let Message::PayoutPrepare(short) = packet(&empty, &four).unwrap() else { panic!("reference expected") };
        assert!(short.encoded_size() + 20_000 < empty.encoded_size());
        let mut reordered = four.clone();
        reordered.commits.reverse();
        let full = short.clone().materialize(|p| certified_payout(p, reordered)).unwrap()
            .restore(|_| panic!("no user transactions"), BlakeTwo256::hash_of).unwrap().unwrap();
        assert_eq!(full.encode(), empty.encode());
        assert!(short.clone().materialize(|p| certified_payout(p, three.clone())).is_none());
        let mut other_three = four.clone();
        other_three.commits.remove(0);
        check_commit(&previous, &other_three, &committee).unwrap();
        assert_ne!(payout_hash(&certified_payout(parent, three.clone()).unwrap()),
                   payout_hash(&certified_payout(parent, other_three).unwrap()));
        assert!(short.materialize(|_| certified_payout(H256::repeat_byte(5), four.clone())).is_none());
        // The recovered fourth is in the authored block but absent from this
        // sender's stored parent certificate. Use full or inline, respectively.
        assert!(packet(&empty, &three).is_none());
        let tx = extrinsic(8, 5100);
        let with_tx = make(Some(tx.clone()));
        let Message::PoolPrepare(inline) = packet(&with_tx, &three).unwrap() else { panic!("inline payout expected") };
        let full = inline.restore(|_| Some(Arc::new(tx.clone())), BlakeTwo256::hash_of).unwrap().unwrap();
        assert_eq!(with_tx.encode(), full.encode());
    }

    #[test]
    fn reconstructs_exact_ordered_ballot_or_requests_full_body() {
        let parent = H256::repeat_byte(2);
        let header = silt_runtime::Header::new(47, H256::default(), H256::default(), parent, Digest::default());
        let instance = Instance { height: 47, genesis: [3;32], anchor: parent.0 };
        let value = Proposal { height: 47, genesis: instance.genesis, parent: parent.0, hash: header.hash().0 };
        let txs = [extrinsic(2, 5200), extrinsic(3, 5200)];
        let block = Block { header, extrinsics: vec![extrinsic(1, 64), txs[0].clone(), txs[1].clone()] };
        let request = Request::Prepare {
            view: 0, proof: CompactNewView::from_promises(NewView { promises: vec![] }).unwrap(),
            leader: Signer::from_seed(&[4;32]).endorse_view(&instance, 0, &value),
            instance, candidate: Candidate { value, body: block.encode() },
        };
        let make = || PoolPrepare::from_request(&request, BlakeTwo256::hash_of).unwrap().0;
        let mut ctx = Context {
            instance: make().instance, equal_votes: true, min_stake: 1, min_signers: 1,
            members: vec![(Signer::from_seed(&[4;32]).account(), 1)],
        };
        assert!(make().check_leader(&ctx).is_ok());
        ctx.members[0].0 = [9; 32];
        assert!(make().check_leader(&ctx).is_err());
        let short = make().encode();
        assert!(short.len() + 10_000 < request.encoded_size());
        let restored = PoolPrepare::decode_all(&mut &short[..]).unwrap().restore(
            |id| txs.iter().rev().find(|xt| BlakeTwo256::hash_of(*xt) == *id).cloned().map(Arc::new),
            BlakeTwo256::hash_of).unwrap().unwrap();
        assert_eq!(restored.encode(), request.encode());
        assert!(make().restore(|_| None, BlakeTwo256::hash_of).unwrap().is_none());
        assert!(make().restore(|_| Some(Arc::new(txs[1].clone())), BlakeTwo256::hash_of).is_err());
        let mut wrong_header = make();
        wrong_header.value.hash[0] ^= 1;
        assert!(wrong_header.restore(|_| panic!("header must bind before pool lookup"), BlakeTwo256::hash_of).is_err());
        let big = Arc::new(extrinsic(8, MAX_WIRE_BYTES / 2));
        let hash = BlakeTwo256::hash_of(big.as_ref());
        let mut oversized = make();
        oversized.references = References(vec![hash; 2]);
        assert!(oversized.restore(|_| Some(big.clone()), BlakeTwo256::hash_of).is_err());
        let excessive_count = Compact(silt_runtime::MAX_BLOCK_TRANSACTIONS as u32 + 1).encode();
        assert!(References::decode_all(&mut &excessive_count[..]).is_err());
    }
}
