//! A nonvoting peer already receives the exact proposed block and Prepare quorum
//! in Commit. Keep one verified copy until the subsequent finality announcement.
use super::{Candidate, Certificate, Prepared, Proposal, Result, Vote, MAX_WIRE_BYTES};
use crate::Block;
use codec::{Compact, Decode, Encode, Error as CodecError, Input};
use silt_consensus::{checkpoint::Instance, MAX_VALIDATORS};
use sp_core::H256;
use sp_runtime::traits::{BlakeTwo256, Hash as _};
use sp_runtime::{
    traits::{Block as BlockT, Header as _},
    OpaqueExtrinsic, StateVersion,
};
use std::sync::Arc;

#[derive(Clone, Encode)]
pub(super) struct CommitPublication {
    pub(super) value: Proposal,
    prepared_hash: H256,
    commits: Vec<Vote>,
}

impl Decode for CommitPublication {
    fn decode<I: Input>(input: &mut I) -> std::result::Result<Self, CodecError> {
        let value = Proposal::decode(input)?;
        let prepared_hash = H256::decode(input)?;
        let count = Compact::<u32>::decode(input)?.0 as usize;
        if count > MAX_VALIDATORS {
            return Err("observer publication exceeds the validator limit".into());
        }
        let commits = (0..count)
            .map(|_| Vote::decode(input))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Self {
            value,
            prepared_hash,
            commits,
        })
    }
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

#[derive(Clone, Encode, Decode)]
pub(super) struct ProofQuery {
    pub(super) instance: Instance,
    hint: Option<(Proposal, H256)>,
}

impl ProofQuery {
    pub(super) fn new(instance: Instance, held: &ObserverCommit) -> Self {
        let hint = held
            .0
            .as_deref()
            .map(|(c, _, hash)| (c.value.clone(), *hash));
        Self { instance, hint }
    }

    pub(super) fn matches_instance(&self, value: &Proposal) -> bool {
        value.height == self.instance.height
            && value.genesis == self.instance.genesis
            && value.parent == self.instance.anchor
    }

    // A cold observer may receive Commit while this request is in flight. For an
    // older height, or a known mismatch, send a self-contained proof immediately.
    pub(super) fn reply(
        &self,
        tip: u32,
        hash: H256,
        cert: &Certificate,
    ) -> Option<CommitPublication> {
        let value = &cert.prepared.value;
        if u64::from(tip) != self.instance.height
            || value.hash != hash.0
            || !self.matches_instance(value)
        {
            return None;
        }
        let short = CommitPublication::from_certificate(cert);
        self.hint
            .as_ref()
            .is_none_or(|(v, digest)| v == value && *digest == short.prepared_hash)
            .then_some(short)
    }
}

// Staging checks that the exact ordered body is committed by the certified header.
// The regular block importer executes it once after the final certificate arrives.
pub(super) fn check_body(candidate: &Candidate, version: StateVersion) -> Result<()> {
    let mut bytes = &candidate.body[..];
    let header = <Block as BlockT>::Header::decode(&mut bytes).map_err(|e| e.to_string())?;
    if header.hash().0 != candidate.value.hash
        || header.parent_hash().0 != candidate.value.parent
        || u64::from(*header.number()) != candidate.value.height
    {
        return Err("observer body header differs from the prepared proposal".into());
    }
    let Compact(count) = Compact::<u32>::decode(&mut bytes).map_err(|e| e.to_string())?;
    if count as usize > silt_runtime::MAX_BLOCK_TRANSACTIONS + 1 {
        return Err("observer body exceeds the block transaction limit".into());
    }
    let encoded = (0..count)
        .map(|_| {
            OpaqueExtrinsic::decode(&mut bytes)
                .map(|xt| xt.encode())
                .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>>>()?;
    if !bytes.is_empty()
        || BlakeTwo256::ordered_trie_root(encoded, version) != *header.extrinsics_root()
    {
        return Err("observer body differs from the header's ordered extrinsics root".into());
    }
    Ok(())
}

#[derive(Clone, Default)]
pub(super) struct ObserverCommit(Option<Arc<(Candidate, Prepared, H256)>>);

impl ObserverCommit {
    pub(super) fn for_instance(&self, instance: &Instance) -> Self {
        let matching = self.0.as_deref().is_some_and(|(c, _, _)| {
            c.value.height == instance.height
                && c.value.parent == instance.anchor
                && c.value.genesis == instance.genesis
        });
        if matching {
            self.clone()
        } else {
            Self::default()
        }
    }

    pub(super) fn contains(&self, short: &CommitPublication) -> bool {
        self.0
            .as_deref()
            .is_some_and(|(c, _, digest)| c.value == short.value && *digest == short.prepared_hash)
    }

    pub(super) fn remember(
        &mut self,
        candidate: Candidate,
        prepared: Prepared,
        validate: impl FnOnce(&Candidate, &Prepared) -> Result<()>,
    ) -> Result<bool> {
        if candidate.value != prepared.value
            || candidate
                .encoded_size()
                .saturating_add(prepared.encoded_size())
                > MAX_WIRE_BYTES
        {
            return Err("inconsistent or oversized observer Commit".into());
        }
        if let Some((_, previous, _)) = self.0.as_deref() {
            // A duplicate packet or alternative ordering of the same quorum
            // cannot evict an already verified entry. A later retry can.
            if (prepared.value.height, prepared.view) <= (previous.value.height, previous.view) {
                return Ok(false);
            }
        }
        validate(&candidate, &prepared)?;
        let hash = BlakeTwo256::hash_of(&prepared);
        self.0 = Some(Arc::new((candidate, prepared, hash)));
        Ok(true)
    }

    pub(super) fn restore(&self, short: CommitPublication) -> Option<(Candidate, Certificate)> {
        let (candidate, prepared, hash) = self.0.as_deref()?;
        if candidate.value != short.value || *hash != short.prepared_hash {
            return None;
        }
        Some((
            candidate.clone(),
            Certificate {
                prepared: prepared.clone(),
                commits: short.commits,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use silt_consensus::checkpoint::{check_commit, check_prepared, Committee, Instance, NewView};
    use silt_consensus::{checkpoint::CompactNewView, Signer};

    #[test]
    fn publication_decoder_bounds_the_vote_count_before_reading_votes() {
        let value = Proposal {
            genesis: [1; 32],
            parent: [2; 32],
            height: 47,
            hash: [3; 32],
        };
        let prefix = (value.clone(), H256::repeat_byte(4)).encode();
        let mut bytes = prefix.clone();
        bytes.extend(Compact(MAX_VALIDATORS as u32 + 1).encode());
        bytes.extend([0x99; 7]);
        let mut input = bytes.as_slice();
        assert!(CommitPublication::decode(&mut input).is_err());
        assert_eq!(input, &[0x99; 7]);
        let boundary = CommitPublication {
            value,
            prepared_hash: H256::repeat_byte(4),
            commits: vec![
                Vote {
                    public_key: vec![],
                    signature: vec![]
                };
                MAX_VALIDATORS
            ],
        };
        let decoded =
            silt_consensus::driver::decode_wire::<CommitPublication>(&boundary.encode()).unwrap();
        assert_eq!(decoded.encode(), boundary.encode());
    }

    #[test]
    fn cache_preflight_checks_parent_runtime_root_version_order_and_every_byte() {
        use sp_runtime::{generic::Digest, traits::Header};
        let transactions = vec![
            OpaqueExtrinsic::from_blob(vec![1; 65]),
            OpaqueExtrinsic::from_blob(vec![2; 90]),
        ];
        let encoded: Vec<_> = transactions.iter().map(Encode::encode).collect();
        let v0 = BlakeTwo256::ordered_trie_root(encoded.clone(), StateVersion::V0);
        let v1 = BlakeTwo256::ordered_trie_root(encoded, StateVersion::V1);
        assert_ne!(v0, v1);
        let parent = H256::repeat_byte(2);
        for (root, right, wrong) in [
            (v0, StateVersion::V0, StateVersion::V1),
            (v1, StateVersion::V1, StateVersion::V0),
        ] {
            let header = <Block as BlockT>::Header::new(
                47,
                root,
                H256::repeat_byte(8),
                parent,
                Digest::default(),
            );
            let value = Proposal {
                genesis: [1; 32],
                parent: parent.0,
                height: 47,
                hash: header.hash().0,
            };
            let mut block = Block {
                header,
                extrinsics: transactions.clone(),
            };
            let mut candidate = Candidate {
                value,
                body: block.encode(),
            };
            assert!(check_body(&candidate, right).is_ok());
            assert!(check_body(&candidate, wrong).is_err());
            candidate.body.push(0);
            assert!(check_body(&candidate, right).is_err());
            block.extrinsics.reverse();
            candidate.body = block.encode();
            assert!(check_body(&candidate, right).is_err());
            candidate.body = block.header.encode();
            candidate.body.extend(Compact(u32::MAX).encode());
            assert!(check_body(&candidate, right).is_err());
        }
    }

    #[test]
    fn publication_round_trip_preserves_every_signed_byte_and_checks_final_quorum() {
        let keys = [1, 2, 3, 4].map(|n| Signer::from_seed(&[n; 32]));
        let dirs = [(); 4].map(|_| tempfile::tempdir().unwrap());
        let members = keys.each_ref().map(|k| (k.account(), 1));
        let committee = Committee {
            equal_votes: true,
            members: &members,
            min_signers: 3,
            min_stake: 3,
        };
        let value = Proposal {
            genesis: [1; 32],
            parent: [2; 32],
            height: 47,
            hash: [3; 32],
        };
        let instance = Instance {
            genesis: value.genesis,
            anchor: value.parent,
            height: value.height,
        };
        let candidate = Candidate {
            value: value.clone(),
            body: vec![4; 58_418],
        };
        let view = CompactNewView::from_promises(NewView { promises: vec![] }).unwrap();
        let prepared = Prepared {
            view: 0,
            value,
            votes: (0..3)
                .map(|i| {
                    keys[i]
                        .prepare(
                            dirs[i].path(),
                            &instance,
                            0,
                            &candidate.value,
                            &view,
                            &committee,
                        )
                        .unwrap()
                })
                .collect(),
        };
        let commits = (0..4)
            .map(|i| {
                keys[i]
                    .commit_checkpoint(dirs[i].path(), &instance, &prepared, &committee)
                    .unwrap()
            })
            .collect();
        let cert = Certificate { prepared, commits };
        let short = CommitPublication::from_certificate(&cert);
        let mut cache = ObserverCommit::default();
        assert!(cache.restore(short.clone()).is_none());
        assert!(cache
            .remember(candidate.clone(), cert.prepared.clone(), |_, prep| {
                check_prepared(&instance, prep, &committee).map_err(str::to_owned)
            })
            .unwrap());
        assert!(!cache
            .remember(candidate.clone(), cert.prepared.clone(), |_, _| panic!(
                "duplicate"
            ))
            .unwrap());
        let (body, restored) = cache.restore(short.clone()).unwrap();
        assert_eq!(body.encode(), candidate.encode());
        assert_eq!(restored.encode(), cert.encode());
        check_commit(&instance, &restored, &committee).unwrap();
        assert!(short.encoded_size() + 72_000 < candidate.encoded_size() + cert.encoded_size());
        let mut reordered = cert.clone();
        reordered.prepared.votes.reverse();
        assert!(cache
            .restore(CommitPublication::from_certificate(&reordered))
            .is_none());
        let mut wrong_block = short.clone();
        wrong_block.value.hash = [9; 32];
        assert!(cache.restore(wrong_block).is_none());
        let mut missing = short;
        missing.commits.truncate(2);
        let (_, incomplete) = cache.restore(missing).unwrap();
        assert!(check_commit(&instance, &incomplete, &committee).is_err());
    }

    #[test]
    fn live_proof_query_handles_inflight_cache_replacement_and_historical_fallback() {
        let value = Proposal {
            genesis: [1; 32],
            parent: [2; 32],
            height: 47,
            hash: [3; 32],
        };
        let instance = Instance {
            genesis: value.genesis,
            anchor: value.parent,
            height: value.height,
        };
        let candidate = Candidate {
            value: value.clone(),
            body: vec![1; 32],
        };
        let cert = Certificate {
            prepared: Prepared {
                value: value.clone(),
                view: 0,
                votes: vec![],
            },
            commits: vec![],
        };
        let mut cache = ObserverCommit::default();
        let blind = ProofQuery::new(instance.clone(), &cache.for_instance(&instance));
        let in_flight = blind.reply(47, H256(value.hash), &cert).unwrap();
        assert!(cache.restore(in_flight.clone()).is_none());
        assert!(cache
            .remember(candidate.clone(), cert.prepared.clone(), |_, _| Ok(()))
            .unwrap());
        assert!(cache.restore(in_flight.clone()).is_some());
        let held = cache.for_instance(&instance);
        let exact = ProofQuery::new(instance.clone(), &held);
        assert!(exact.reply(47, H256(value.hash), &cert).is_some());
        assert!(exact.reply(48, H256(value.hash), &cert).is_none());
        assert!(blind.reply(48, H256(value.hash), &cert).is_none());
        assert!(blind.reply(47, H256::repeat_byte(9), &cert).is_none());
        let mut changed = cert.clone();
        changed.prepared.view += 1;
        assert!(exact.reply(47, H256(value.hash), &changed).is_none());
        for other in [
            Instance {
                anchor: [8; 32],
                ..instance.clone()
            },
            Instance {
                genesis: [9; 32],
                ..instance.clone()
            },
            Instance {
                height: 48,
                ..instance.clone()
            },
        ] {
            let different = cache.for_instance(&other);
            assert!(!different.contains(&in_flight));
            let query = ProofQuery::new(other, &different);
            assert!(query.reply(47, H256(value.hash), &cert).is_none());
        }
        assert!(cache
            .remember(candidate.clone(), changed.prepared, |_, _| Ok(()))
            .unwrap());
        assert!(!cache.contains(&in_flight));
        assert!(held.contains(&in_flight));
        let (restored_body, restored_cert) = held.restore(in_flight).unwrap();
        assert_eq!(candidate.encode(), restored_body.encode());
        assert_eq!(cert.encode(), restored_cert.encode());
    }

    #[test]
    fn rejected_replacement_keeps_verified_body_and_memory_is_bounded() {
        let value = Proposal {
            genesis: [1; 32],
            parent: [2; 32],
            height: 47,
            hash: [3; 32],
        };
        let body = Candidate {
            value: value.clone(),
            body: vec![5; 16],
        };
        let prepared = Prepared {
            view: 0,
            value,
            votes: vec![],
        };
        let cert = Certificate {
            prepared: prepared.clone(),
            commits: vec![],
        };
        let short = CommitPublication::from_certificate(&cert);
        let mut cache = ObserverCommit::default();
        assert!(cache
            .remember(body.clone(), prepared.clone(), |_, _| Ok(()))
            .unwrap());
        let mut next = prepared.clone();
        next.view += 1;
        assert!(cache
            .remember(body.clone(), next.clone(), |_, _| Err(
                "invalid proof".into()
            ))
            .is_err());
        let huge = Candidate {
            body: vec![0; MAX_WIRE_BYTES],
            ..body.clone()
        };
        assert!(cache
            .remember(huge, next.clone(), |_, _| panic!("too large"))
            .is_err());
        assert!(cache.restore(short.clone()).is_some());
        assert!(cache.remember(body, next, |_, _| Ok(())).unwrap());
        assert!(cache.restore(short).is_none());
    }
}
