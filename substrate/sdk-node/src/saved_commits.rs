//! Bounded storage for exact commit replies this node already generated.
use codec::{Decode, DecodeAll, Encode};
use sc_client_api::AuxStore;
use silt_consensus::{
    checkpoint::{check_commit_vote, Certificate},
    driver::Context,
    Account, Proposal, Vote,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Encode, Decode, PartialEq, Eq)]
pub(super) struct CommitId {
    height: u64,
    hash: [u8; 32],
    view: u64,
}

impl CommitId {
    pub fn new(value: &Proposal, view: u64) -> Self {
        Self {
            height: value.height,
            hash: value.hash,
            view,
        }
    }

    // Only the next block can include this receipt. Keep a bounded history
    // across adjacent heights and retries, without a growing index or GC pass.
    fn slot(&self) -> Vec<u8> {
        (
            b"silt-sdk/own-commit/v1",
            (self.height % 4) as u8,
            (self.view % 4) as u8,
        )
            .encode()
    }

    pub fn save(&self, db: &impl AuxStore, vote: &Vote) -> Result<(), String> {
        let key = self.slot();
        let bytes = (self, vote).encode();
        db.insert_aux(&[(key.as_slice(), bytes.as_slice())], &[])
            .map_err(|e| e.to_string())
    }

    pub fn lookup(&self, db: &impl AuxStore) -> Result<Option<Vote>, String> {
        let Some(bytes) = db.get_aux(&self.slot()).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let (saved, vote) =
            <(Self, Vote)>::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())?;
        Ok((saved == *self).then_some(vote))
    }
}

pub(super) fn include(
    votes: &mut BTreeMap<Account, Vote>,
    ctx: &Context,
    value: &Proposal,
    view: u64,
    vote: &Vote,
) {
    if vote.public_key.len() != 1952 || vote.signature.len() != 3309 {
        return;
    }
    let key = silt_consensus::account_id(&vote.public_key);
    if !votes.contains_key(&key)
        && check_commit_vote(&ctx.instance, view, value, vote, &ctx.committee()).is_ok()
    {
        votes.insert(key, vote.clone());
    }
}

/// Only an authentic commit for this exact historical committee, checkpoint and
/// round can make a validator prefer inclusion of its own vote.
pub(super) fn has_own_commit(
    db: &impl AuxStore,
    ctx: &Context,
    value: &Proposal,
    view: u64,
    own: Account,
) -> bool {
    CommitId::new(value, view)
        .lookup(db)
        .ok()
        .flatten()
        .is_some_and(|v| {
            check_commit_vote(&ctx.instance, view, value, &v, &ctx.committee()) == Ok(own)
        })
}

/// The certificate and stage were authenticated by import and Wasm execution.
/// Optional evidence from the local voter matters only to its initial prepare.
pub(super) fn check_preference(
    cert: &Certificate,
    stage: &sp_runtime::OpaqueExtrinsic,
    own: Account,
    verified_own_commit: impl FnOnce() -> bool,
) -> Result<(), String> {
    let xt = silt_runtime::sdk::Extrinsic::decode_all(&mut &stage.encode()[..])
        .map_err(|e| e.to_string())?;
    let silt_runtime::RuntimeCall::SiltTransactions(
        silt_runtime::sdk::transactions::Call::begin_pos { view, commits },
    ) = xt.function
    else {
        return Err("missing signed staking inherent".into());
    };
    if view == cert.prepared.view {
        let included: BTreeSet<_> = commits
            .into_iter()
            .map(|v| silt_consensus::account_id(&Vote::from(v).public_key))
            .collect();
        if !cert
            .commits
            .iter()
            .all(|v| included.contains(&silt_consensus::account_id(&v.public_key)))
        {
            return Err("initial prepare omits a signer of the known parent certificate".into());
        }
        if !included.contains(&own) && verified_own_commit() {
            return Err("initial prepare omits my saved parent commit".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use silt_consensus::{
        checkpoint::{check_commit, Certificate, Instance, NewView, Prepared},
        Signer,
    };

    #[test]
    fn restart_recovers_the_fourth_issued_commit_for_a_three_signature_parent() {
        let journal = tempfile::tempdir().unwrap();
        let database = tempfile::tempdir().unwrap();
        let open = || {
            sc_service::new_db_backend::<crate::Block>(sc_client_db::DatabaseSettings {
                trie_cache_maximum_size: None,
                state_pruning: None,
                source: sc_service::DatabaseSource::ParityDb {
                    path: database.path().to_owned(),
                },
                blocks_pruning: sc_service::BlocksPruning::KeepAll,
                pruning_filters: vec![],
                metrics_registry: None,
            })
            .unwrap()
        };
        let keys: Vec<_> = (1..=4).map(|n| Signer::from_seed(&[n; 32])).collect();
        let ctx = Context {
            equal_votes: false,
            instance: Instance {
                genesis: [1; 32],
                anchor: [2; 32],
                height: 64,
            },
            members: keys.iter().map(|s| (s.account(), 100)).collect(),
            min_signers: 3,
            min_stake: 300,
        };
        let value = Proposal {
            genesis: ctx.instance.genesis,
            parent: ctx.instance.anchor,
            height: 64,
            hash: [3; 32],
        };
        let first = NewView { promises: vec![] };
        let prepared = Prepared {
            view: 0,
            value: value.clone(),
            votes: keys
                .iter()
                .take(3)
                .map(|s| {
                    s.prepare(
                        journal.path(),
                        &ctx.instance,
                        0,
                        &value,
                        &first,
                        &ctx.committee(),
                    )
                    .unwrap()
                })
                .collect(),
        };
        let mut issued: Vec<_> = keys
            .iter()
            .map(|s| {
                s.commit_checkpoint(journal.path(), &ctx.instance, &prepared, &ctx.committee())
                    .unwrap()
            })
            .collect();
        let fourth = issued.pop().unwrap();
        let certified = Certificate {
            prepared,
            commits: issued,
        };
        check_commit(&ctx.instance, &certified, &ctx.committee()).unwrap();
        let id = CommitId::new(&value, 0);
        {
            let db = open();
            assert!(id.lookup(&*db).unwrap().is_none());
            id.save(&*db, &fourth).unwrap();
        }
        let db = open();
        let recovered = id.lookup(&*db).unwrap().unwrap();
        assert_eq!(fourth, recovered);
        for other in [
            CommitId {
                height: id.height + 4,
                ..id
            },
            CommitId {
                view: id.view + 4,
                ..id
            },
            CommitId {
                hash: [9; 32],
                ..id
            },
        ] {
            assert!(other.lookup(&*db).unwrap().is_none());
        }
        let original = certified.clone();
        let mut votes = certified
            .commits
            .into_iter()
            .map(|v| (silt_consensus::account_id(&v.public_key), v))
            .collect::<BTreeMap<_, _>>();
        include(&mut votes, &ctx, &value, 1, &recovered);
        include(
            &mut votes,
            &ctx,
            &Proposal {
                hash: [9; 32],
                ..value.clone()
            },
            0,
            &recovered,
        );
        let mut rotated = ctx.clone();
        rotated.members.pop();
        include(&mut votes, &rotated, &value, 0, &recovered);
        assert_eq!(votes.len(), 3);
        include(&mut votes, &ctx, &value, 0, &recovered);
        include(&mut votes, &ctx, &value, 0, &recovered);
        assert_eq!(votes.len(), 4);
        let expanded = Certificate {
            commits: votes.into_values().collect(),
            ..certified
        };
        let stage = |view, votes| {
            let xt = silt_runtime::sdk::signed_stage_extrinsic(view, votes).unwrap();
            sp_runtime::OpaqueExtrinsic::decode_all(&mut &xt.encode()[..]).unwrap()
        };
        let subset = expanded.commits[..3].to_vec();
        let own = keys[3].account();
        let saved = || has_own_commit(&*db, &ctx, &value, 0, own);
        let original_stage = stage(0, original.commits.clone());
        assert!(check_preference(&expanded, &stage(0, subset.clone()), own, saved).is_err());
        assert!(check_preference(
            &expanded,
            &stage(0, expanded.commits.clone()),
            own,
            || unreachable!()
        )
        .is_ok());
        assert!(check_preference(&original, &original_stage, own, saved).is_err());
        assert!(check_preference(&original, &original_stage, own, || false).is_ok());
        assert!(!has_own_commit(&*db, &rotated, &value, 0, own));
        assert!(!has_own_commit(&*db, &ctx, &value, 0, keys[0].account()));
        assert!(!has_own_commit(&*db, &ctx, &value, 1, own));
        assert!(!has_own_commit(
            &*db,
            &ctx,
            &Proposal {
                hash: [9; 32],
                ..value.clone()
            },
            0,
            own
        ));
        let mut corrupt = recovered.clone();
        corrupt.signature[0] ^= 1;
        id.save(&*db, &corrupt).unwrap();
        assert!(check_preference(&original, &original_stage, own, saved).is_ok());
        // Independently certified views need not have identical signers.
        assert!(check_preference(&expanded, &stage(1, subset), own, || unreachable!()).is_ok());
        assert_eq!(
            check_commit(&ctx.instance, &expanded, &ctx.committee())
                .unwrap()
                .len(),
            4
        );
    }
}
