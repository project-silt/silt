//! A nonvoting peer already receives the exact proposed block and Prepare quorum
//! in Commit. Keep one verified copy until the subsequent finality announcement.
use super::{Candidate, Certificate, Prepared, Proposal, Result, Vote, MAX_WIRE_BYTES};
use codec::{Decode, Encode};
use sp_core::H256;
use sp_runtime::traits::{BlakeTwo256, Hash as _};

#[derive(Clone, Encode, Decode)]
pub(super) struct CommitPublication {
    pub(super) value: Proposal,
    prepared_hash: H256,
    commits: Vec<Vote>,
}

impl CommitPublication {
    pub(super) fn from_certificate(cert: &Certificate) -> Self {
        Self {
            value: cert.prepared.value.clone(),
            prepared_hash: BlakeTwo256::hash_of(&cert.prepared),
            commits: cert.commits.clone(),
        }
    }
}

#[derive(Default)]
pub(super) struct ObserverCommit(Option<(Candidate, Prepared, H256)>);

impl ObserverCommit {
    pub(super) fn remember(
        &mut self,
        candidate: Candidate,
        prepared: Prepared,
        validate: impl FnOnce(&Candidate, &Prepared) -> Result<()>,
    ) -> Result<bool> {
        if candidate.value != prepared.value
            || candidate.encoded_size().saturating_add(prepared.encoded_size()) > MAX_WIRE_BYTES
        {
            return Err("inconsistent or oversized observer Commit".into());
        }
        if let Some((_, previous, _)) = &self.0 {
            // A duplicate packet or alternative ordering of the same quorum
            // cannot evict an already verified entry. A later retry can.
            if (prepared.value.height, prepared.view) <= (previous.value.height, previous.view) {
                return Ok(false);
            }
        }
        validate(&candidate, &prepared)?;
        let hash = BlakeTwo256::hash_of(&prepared);
        self.0 = Some((candidate, prepared, hash));
        Ok(true)
    }

    pub(super) fn restore(&self, short: CommitPublication) -> Option<(Candidate, Certificate)> {
        let (candidate, prepared, hash) = self.0.as_ref()?;
        if candidate.value != short.value || *hash != short.prepared_hash {
            return None;
        }
        Some((candidate.clone(), Certificate { prepared: prepared.clone(), commits: short.commits }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use silt_consensus::checkpoint::{check_commit, check_prepared, Committee, Instance, NewView};
    use silt_consensus::{checkpoint::CompactNewView, Signer};

    #[test]
    fn publication_round_trip_preserves_every_signed_byte_and_checks_final_quorum() {
        let keys = [1, 2, 3, 4].map(|n| Signer::from_seed(&[n; 32]));
        let dirs = [(); 4].map(|_| tempfile::tempdir().unwrap());
        let members = keys.each_ref().map(|k| (k.account(), 1));
        let committee = Committee { equal_votes: true, members: &members, min_signers: 3, min_stake: 3 };
        let value = Proposal { genesis: [1; 32], parent: [2; 32], height: 47, hash: [3; 32] };
        let instance = Instance { genesis: value.genesis, anchor: value.parent, height: value.height };
        let candidate = Candidate { value: value.clone(), body: vec![4; 58_418] };
        let view = CompactNewView::from_promises(NewView { promises: vec![] }).unwrap();
        let prepared = Prepared { view: 0, value, votes: (0..3).map(|i| {
            keys[i].prepare(dirs[i].path(), &instance, 0, &candidate.value, &view, &committee).unwrap()
        }).collect() };
        let commits = (0..4).map(|i| {
            keys[i].commit_checkpoint(dirs[i].path(), &instance, &prepared, &committee).unwrap()
        }).collect();
        let cert = Certificate { prepared, commits };
        let short = CommitPublication::from_certificate(&cert);
        let mut cache = ObserverCommit::default();
        assert!(cache.restore(short.clone()).is_none());
        assert!(cache.remember(candidate.clone(), cert.prepared.clone(), |_, prep| {
            check_prepared(&instance, prep, &committee).map_err(str::to_owned)
        }).unwrap());
        assert!(!cache.remember(candidate.clone(), cert.prepared.clone(), |_, _| panic!("duplicate")).unwrap());
        let (body, restored) = cache.restore(short.clone()).unwrap();
        assert_eq!(body.encode(), candidate.encode());
        assert_eq!(restored.encode(), cert.encode());
        check_commit(&instance, &restored, &committee).unwrap();
        assert!(short.encoded_size() + 72_000 < candidate.encoded_size() + cert.encoded_size());
        let mut reordered = cert.clone();
        reordered.prepared.votes.reverse();
        assert!(cache.restore(CommitPublication::from_certificate(&reordered)).is_none());
        let mut wrong_block = short.clone();
        wrong_block.value.hash = [9; 32];
        assert!(cache.restore(wrong_block).is_none());
        let mut missing = short;
        missing.commits.truncate(2);
        let (_, incomplete) = cache.restore(missing).unwrap();
        assert!(check_commit(&instance, &incomplete, &committee).is_err());
    }

    #[test]
    fn rejected_replacement_keeps_verified_body_and_memory_is_bounded() {
        let value = Proposal { genesis: [1; 32], parent: [2; 32], height: 47, hash: [3; 32] };
        let body = Candidate { value: value.clone(), body: vec![5; 16] };
        let prepared = Prepared { view: 0, value, votes: vec![] };
        let cert = Certificate { prepared: prepared.clone(), commits: vec![] };
        let short = CommitPublication::from_certificate(&cert);
        let mut cache = ObserverCommit::default();
        assert!(cache.remember(body.clone(), prepared.clone(), |_, _| Ok(())).unwrap());
        let mut next = prepared.clone();
        next.view += 1;
        assert!(cache.remember(body.clone(), next.clone(), |_, _| Err("invalid proof".into())).is_err());
        let huge = Candidate { body: vec![0; MAX_WIRE_BYTES], ..body.clone() };
        assert!(cache.remember(huge, next.clone(), |_, _| panic!("too large")).is_err());
        assert!(cache.restore(short.clone()).is_some());
        assert!(cache.remember(body, next, |_, _| Ok(())).unwrap());
        assert!(cache.restore(short).is_none());
    }
}
