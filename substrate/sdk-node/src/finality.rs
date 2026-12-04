//! The SDK request/response protocol carries ballots, retained proposals and
//! completed proofs. Peer identity never supplies voting weight.
use crate::{
    consensus::{Ballot, ImportVerifier, ENGINE},
    journal_retention::Retention,
    mining,
    retained::Retained,
    saved_commits::{self, CommitId},
    service::{Client, Pool},
    Block,
};
use codec::{Decode, DecodeAll, Encode};
use futures::{channel::oneshot, stream::FuturesUnordered, StreamExt};
use sc_client_api::{AuxStore, BlockBackend};
use sc_consensus::import_queue::ImportQueueService;
use sc_network::{
    request_responses::{IncomingRequest, OutgoingResponse},
    service::traits::NetworkService,
    IfDisconnected, Litep2pNetworkBackend, NetworkBackend, NetworkSyncForkRequest, PeerId,
    ProtocolName,
};
use sc_network_sync::SyncingService;
use silt_consensus::{
    checkpoint::{Certificate, Wish},
    driver::{self, Candidate, Context, PeerRound, Replica, Reply, Request, MAX_WIRE_BYTES},
    Proposal, Signer, Vote,
};
use silt_runtime::sdk::{signed_stage_extrinsic, stage_extrinsic, Extrinsic, Stage};
use sp_api::{Core, ProvideRuntimeApi};
use sp_blockchain::HeaderBackend;
use sp_core::H256;
use silt_runtime::sdk::slots;
use sp_runtime::{generic::{Digest, DigestItem}, traits::Header as _, Justifications};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};
type Result<T> = std::result::Result<T, String>;
type NetworkReply = std::result::Result<(Vec<u8>, ProtocolName), sc_network::RequestFailure>;

// start_request queues the packet immediately. The channel carries only the
// eventual answer. The Litep2p backend sends a queued request even if the
// caller subsequently drops its answer receiver.
fn queue_packets<P>(
    peers: impl Iterator<Item = P>,
    packet: Vec<u8>,
    mut send: impl FnMut(P, Vec<u8>, oneshot::Sender<NetworkReply>),
) -> Result<Vec<oneshot::Receiver<NetworkReply>>> {
    if packet.len() > MAX_WIRE_BYTES {
        return Err("overlarge checkpoint packet".into());
    }
    Ok(peers.map(|peer| {
        let (tx, rx) = oneshot::channel();
        send(peer, packet.clone(), tx);
        rx
    }).collect())
}

#[derive(Encode, Decode, PartialEq, Eq)]
struct JournalWitness {
    instance: silt_consensus::checkpoint::Instance,
    digest: [u8; 32],
}

impl JournalWitness {
    // The old executable requires exact v1 bytes. Mark the updated DB so it
    // cannot resume signing after finalized journal files have been compacted.
    fn stored(value: Option<&Self>) -> Vec<u8> {
        (b"SCJ2", value).encode()
    }

    fn read(bytes: &[u8]) -> Result<Option<Self>> {
        if let Ok(legacy) = Self::decode_all(&mut &bytes[..]) {
            return Ok(Some(legacy));
        }
        let (tag, value) = <([u8; 4], Option<Self>)>::decode_all(&mut &bytes[..])
            .map_err(|_| "invalid validator signing witness")?;
        if &tag != b"SCJ2" {
            return Err("unknown validator signing witness".into());
        }
        Ok(value)
    }
    fn verify(&self, finalized: u32, replica: &Replica) -> Result<()> {
        if self.instance.height > u64::from(finalized)
            && replica.journal_digest(&self.instance)? != self.digest
        {
            return Err("signer's unresolved checkpoint journal differs from its database witness; restore the pair or rotate the key".into());
        }
        Ok(())
    }
}

#[derive(Clone, Encode, Decode)]
enum Message {
    Ballot(Request),
    Recover(Proposal),
    Proof(u32),
    Publish(Candidate, Certificate),
    SavedCommit(CommitId),
}
#[derive(Encode, Decode)]
enum Response {
    Ballot(Reply),
    Body(Candidate),
    Proof(Candidate, Certificate),
    Received,
    SavedCommit(Option<Vote>),
}

pub(crate) fn protocol(
    net: &mut sc_network::config::FullNetworkConfiguration<Block, H256, Litep2pNetworkBackend>,
    genesis: H256,
) -> (ProtocolName, async_channel::Receiver<IncomingRequest>) {
    let name: ProtocolName = format!("/{genesis:x}/silt/checkpoint/1").into();
    let (tx, rx) = async_channel::bounded(32);
    net.add_request_response_protocol(
        <Litep2pNetworkBackend as NetworkBackend<Block, H256>>::request_response_config(
            name.clone(),
            vec![],
            MAX_WIRE_BYTES as u64,
            MAX_WIRE_BYTES as u64,
            Duration::from_secs(3),
            Some(tx),
        ),
    );
    (name, rx)
}

struct Voter {
    signing: Mutex<(Replica, Retention)>,
    leader: Signer,
    // Each signer observes its own three-second interval before authorizing the next staking height.
    cadence: Mutex<Option<(u64, Instant)>>,
}

impl Voter {
    fn witness_key(&self) -> Vec<u8> {
        (b"silt-sdk/active-journal/v1", self.leader.account()).encode()
    }

    fn witness_matches(
        &self,
        client: &Client,
        replica: &Replica,
    ) -> Result<Option<JournalWitness>> {
        let Some(bytes) = client
            .get_aux(&self.witness_key())
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let saved = JournalWitness::read(&bytes)?;
        if let Some(w) = &saved {
            w.verify(client.info().finalized_number, replica)?;
        }
        Ok(saved)
    }

    fn guarded<T>(
        &self,
        client: &Client,
        ctx: &Context,
        f: impl FnOnce(&mut Replica) -> Result<T>,
    ) -> Result<T> {
        let mut signing = self.signing.lock().map_err(|e| e.to_string())?;
        let (replica, retention) = &mut *signing;
        let previous = self.witness_matches(client, replica)?;
        let finalized = client.info().finalized_number;
        if previous
            .as_ref()
            .is_some_and(|s| s.instance.height > u64::from(finalized) && s.instance != ctx.instance)
        {
            return Err("previous signing slot has not been finalized".into());
        }
        retention.before_vote(
            ctx.instance.height,
            finalized,
            |h| Self::canonical(client, h),
            |bytes| {
                client
                    .insert_aux(
                        &[(Retention::db_key(self.leader.account()).as_slice(), bytes)],
                        &[],
                    )
                    .map_err(|e| e.to_string())
            },
        )?;
        let outcome = f(replica);
        // Advance the database witness before returning a vote or wish. An
        // interruption between journal and DB writes intentionally stops signing.
        let next = JournalWitness {
            instance: ctx.instance.clone(),
            digest: replica.journal_digest(&ctx.instance)?,
        };
        if previous.as_ref() != Some(&next) {
            let key = self.witness_key();
            let bytes = JournalWitness::stored(Some(&next));
            client
                .insert_aux(&[(key.as_slice(), bytes.as_slice())], &[])
                .map_err(|e| e.to_string())?;
        }
        outcome
    }

    fn canonical(client: &Client, height: u32) -> Result<H256> {
        client
            .hash(height)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "missing finalized journal checkpoint header".into())
    }

    fn open(key: &Path, journal: &Path, client: &Client) -> Result<Self> {
        let metadata = key.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.len() != 32 || metadata.permissions().mode() & 0o077 != 0
        {
            return Err("validator key must be a private, owner-only 32-byte seed file".into());
        }
        let seed: [u8; 32] = fs::read(key)
            .map_err(|e| e.to_string())?
            .try_into()
            .map_err(|_| "expected a 32-byte seed")?;
        let leader = Signer::from_seed(&seed);
        let dir = journal.join(format!("{:x}", H256(leader.account())));
        let marker = (b"silt-sdk/signing-journal/v1", leader.account()).encode();
        if client
            .get_aux(&marker)
            .map_err(|e| e.to_string())?
            .is_some()
            && !dir.is_dir()
        {
            return Err(
                "previously active signing journal is missing; restore it or rotate the key".into(),
            );
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|e| e.to_string())?;
        client
            .insert_aux(&[(marker.as_slice(), &[1u8][..])], &[])
            .map_err(|e| e.to_string())?;
        let db_floor = client
            .get_aux(&Retention::db_key(leader.account()))
            .map_err(|e| e.to_string())?;
        let info = client.info();
        let retention = Retention::open(
            &dir,
            info.genesis_hash,
            leader.account(),
            db_floor.as_deref(),
            info.finalized_number,
            |h| Self::canonical(client, h),
        )?;
        let replica = Replica::new(Signer::from_seed(&seed), dir)?;
        let voter = Self {
            signing: Mutex::new((replica, retention)),
            leader,
            cadence: Mutex::new(None),
        };
        {
            let guard = voter.signing.lock().map_err(|e| e.to_string())?;
            let old = voter.witness_matches(client, &guard.0)?;
            let key = voter.witness_key();
            let bytes = JournalWitness::stored(old.as_ref());
            client
                .insert_aux(&[(key.as_slice(), bytes.as_slice())], &[])
                .map_err(|e| e.to_string())?;
        }
        Ok(voter)
    }

    fn due(&self, ballot: &Ballot) -> Result<()> {
        if ballot.mined {
            return Ok(());
        }
        let mut current = self.cadence.lock().map_err(|e| e.to_string())?;
        if current
            .as_ref()
            .is_none_or(|(height, _)| *height != ballot.instance.height)
        {
            *current = Some((ballot.instance.height, Instant::now()));
        }
        if current.as_ref().unwrap().1.elapsed() < Duration::from_secs(3) {
            return Err("waiting for the next staking slot".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn certified_proposer_can_take_its_next_turn_while_receipts_are_held() {
        use silt_consensus::checkpoint::{Instance, FIRST_LOGICAL_VIEW};
        let mut ctx = Context {
            equal_votes: true, min_stake: 3, min_signers: 3,
            members: [1, 2, 3, 4].map(|i| ([i; 32], 1)).into(),
            instance: Instance { genesis: [1; 32], anchor: [2; 32], height: 42 },
        };
        let replacement = ctx.leader(FIRST_LOGICAL_VIEW).unwrap();
        let mut delivered = Vec::new();
        let mut held = Vec::new();
        let bytes = b"already verified certificate at height 42".to_vec();
        let receipts = queue_packets(0..5, bytes.clone(), |peer, body, tx| {
            delivered.push((peer, body));
            held.push(tx);
        }).unwrap();
        drop(receipts);
        ctx.instance.height += 1;
        assert_eq!(ctx.leader(0).unwrap(), replacement);
        assert_eq!(delivered, (0..5).map(|peer| (peer, bytes.clone())).collect::<Vec<_>>());
        assert_eq!(held.len(), 5);
    }

    #[test]
    fn retry_uses_authenticated_quorum_without_waiting_for_a_slow_observer() {
        use futures::channel::mpsc;
        use silt_consensus::checkpoint::{Instance, FIRST_LOGICAL_VIEW};
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        rt.block_on(async {
            let dirs = [(); 4].map(|_| tempfile::tempdir().unwrap());
            let keys = [1, 2, 3, 4].map(|seed| Signer::from_seed(&[seed; 32]));
            let ctx = Context {
                instance: Instance { genesis: [1; 32], anchor: [2; 32], height: 42 },
                members: keys.iter().map(|key| (key.account(), 1)).collect(),
                equal_votes: true,
                min_signers: 3,
                min_stake: 3,
            };
            let target = FIRST_LOGICAL_VIEW;
            let wishes: [Wish; 4] = std::array::from_fn(|i| {
                keys[i].checkpoint_wish(dirs[i].path(), &ctx.instance, target).unwrap()
            });
            let voter = || Replica::new(Signer::from_seed(&[1; 32]), dirs[0].path().into()).unwrap();
            let mut replica = voter();
            let (tx, replies) = mpsc::unbounded();
            // The source stays connected until after the decision. Duplicated
            // replies from one voter and an empty observer reply cannot rotate.
            tx.unbounded_send(None).unwrap();
            let other_height = Instance { height: 43, ..ctx.instance.clone() };
            let irrelevant = keys[2].checkpoint_wish(dirs[2].path(), &other_height, target).unwrap();
            tx.unbounded_send(Some(irrelevant)).unwrap();
            tx.unbounded_send(Some(wishes[1].clone())).unwrap();
            tx.unbounded_send(Some(wishes[1].clone())).unwrap();
            let mut decide = Box::pin(wait_for_retry_view(replies, target, |reply|
                replica.retry_view(&ctx, reply)));
            assert!(tokio::time::timeout(Duration::from_millis(50), &mut decide).await.is_err());
            tx.unbounded_send(Some(wishes[2].clone())).unwrap();
            let view = tokio::time::timeout(Duration::from_secs(1), decide).await.unwrap().unwrap();
            assert_eq!(view, target);
            assert_ne!(ctx.leader(view).unwrap(), ctx.leader(0).unwrap());

            // A separate receiver might never return any wishes at all. The
            // same wait also notices a quorum learned on the inbound path.
            let new_replica = Mutex::new(voter());
            let mut inbound = Box::pin(wait_for_retry_view(futures::stream::pending(), target, |reply|
                new_replica.lock().unwrap().retry_view(&ctx, reply)));
            assert!(tokio::time::timeout(Duration::from_millis(50), &mut inbound).await.is_err());
            for w in &wishes[1..3] {
                new_replica.lock().unwrap().receive_wish(&ctx, w).unwrap();
            }
            assert_eq!(tokio::time::timeout(Duration::from_secs(1), inbound).await.unwrap().unwrap(), target);
        });
    }

    #[test]
    fn rewound_checkpoint_requests_the_missing_forward_fork() {
        // The first head was 32 on a losing fork. Finalizing its competitor at
        // 24 leaves an eight-block hole, with just one peer at winning tip 32.
        assert!(fork_download_needed(24, 24, 32, 64));
        assert!(fork_download_needed(29, 24, 32, 64));
        assert!(fork_download_needed(32, 24, 32, 64));
        assert!(fork_download_needed(32, 24, 31, 64));
        assert!(!fork_download_needed(24, 24, 24, 64));
        assert!(!fork_download_needed(24, 24, 22, 64));
        assert!(!fork_download_needed(24, 24, 88, 64));
        assert!(fork_download_needed(u32::MAX - 1, 24, u32::MAX, 64));
    }

    #[test]
    fn database_witness_fences_a_restored_signer_with_an_empty_unresolved_journal() {
        let journal = tempfile::tempdir().unwrap();
        let empty = tempfile::tempdir().unwrap();
        let seed = [3; 32];
        let instance = silt_consensus::checkpoint::Instance {
            genesis: [6; 32],
            anchor: [8; 32],
            height: 32,
        };
        let signer = Signer::from_seed(&seed);
        signer.promise(journal.path(), &instance, 1).unwrap();
        let live = Replica::new(signer, journal.path().to_owned()).unwrap();
        let witness = JournalWitness {
            instance: instance.clone(),
            digest: live.journal_digest(&instance).unwrap(),
        };
        // The new executable reads existing witnesses. An old executable cannot
        // silently sign from a compacted journal, even if the DB had no votes yet.
        assert!(JournalWitness::read(&witness.encode()).unwrap().as_ref() == Some(&witness));
        let versioned = JournalWitness::stored(Some(&witness));
        assert!(JournalWitness::read(&versioned).unwrap().as_ref() == Some(&witness));
        assert!(JournalWitness::decode_all(&mut &versioned[..]).is_err());
        let empty_marker = JournalWitness::stored(None);
        assert!(JournalWitness::read(&empty_marker).unwrap().is_none());
        assert!(JournalWitness::decode_all(&mut &empty_marker[..]).is_err());
        witness.verify(31, &live).unwrap();
        let restored = Replica::new(Signer::from_seed(&seed), empty.path().to_owned()).unwrap();
        assert!(witness.verify(31, &restored).is_err());
        witness.verify(32, &restored).unwrap();
    }
}

fn context(ballot: &Ballot) -> Context {
    Context {
        equal_votes: ballot.equal_votes,
        instance: ballot.instance.clone(),
        members: ballot.members.clone(),
        min_signers: ballot.min_signers,
        min_stake: ballot.min_stake,
    }
}

fn candidate_for(client: &Client, block: Block) -> Candidate {
    Candidate {
        value: Proposal {
            genesis: client.info().genesis_hash.0,
            parent: block.header.parent_hash().0,
            height: u64::from(*block.header.number()),
            hash: block.header.hash().0,
        },
        body: block.encode(),
    }
}

fn load(client: &Client, hash: H256) -> Result<Block> {
    Ok(Block {
        header: client
            .header(hash)
            .map_err(|e| e.to_string())?
            .ok_or("missing block header")?,
        extrinsics: client
            .block_body(hash)
            .map_err(|e| e.to_string())?
            .ok_or("missing block body")?,
    })
}

struct Host {
    verifier: ImportVerifier,
    pool: Arc<Pool>,
    network: Arc<dyn NetworkService>,
    sync: Arc<SyncingService<Block>>,
    max_blocks_per_request: u32,
    protocol: ProtocolName,
    imports: Mutex<Box<dyn ImportQueueService<Block>>>,
    voter: Option<Voter>,
    retained: Retained<Client>,
}

enum Replies {
    Waiting,
    Quorum,
    Complete,
}

// A responsive fourth signer can earn alongside a three-person quorum. Bound
// the wait after quorum so a missing peer cannot hold up finality.
const COMMIT_GRACE: Duration = Duration::from_millis(350);

impl Host {
    fn signed_payouts(&self, parent: H256) -> Result<bool> {
        Ok(self
            .verifier
            .client
            .runtime_api()
            .version(parent)
            .map_err(|e| e.to_string())?
            .spec_version
            >= 12)
    }

    async fn staking_inherent(&self, parent: H256) -> Result<Extrinsic> {
        let version = self
            .verifier
            .client
            .runtime_api()
            .version(parent)
            .map_err(|e| e.to_string())?
            .spec_version;
        if version < 12 {
            return Ok(stage_extrinsic(Stage::Pos));
        }
        let cert = self
            .parent_certificate(parent)?
            .ok_or("missing finalized parent justification")?;
        let view = cert.prepared.view;
        let value = &cert.prepared.value;
        // Import already authenticated the stored certificate. Optional recovery
        // supplements it and cannot hold up a valid quorum if discovery fails.
        let mut votes: BTreeMap<_, _> = cert
            .commits
            .into_iter()
            .map(|vote| (silt_consensus::account_id(&vote.public_key), vote))
            .collect();
        let original = votes.len();
        if version >= 13 {
            if let Ok(ballot) = self.verifier.reward_parent_ballot(value) {
                let ctx = context(&ballot);
                let id = CommitId::new(value, view);
                if votes.len() < ctx.members.len() {
                    if let Ok(Some(vote)) = id.lookup(&*self.verifier.client) {
                        saved_commits::include(&mut votes, &ctx, value, view, &vote);
                    }
                }
                if votes.len() < ctx.members.len() {
                    let gather = self.responses(Message::SavedCommit(id), |r| {
                        if let Some(Response::SavedCommit(Some(vote))) = r {
                            saved_commits::include(&mut votes, &ctx, value, view, vote);
                        }
                        if votes.len() == ctx.members.len() {
                            Replies::Complete
                        } else {
                            Replies::Quorum
                        }
                    });
                    let _ = tokio::time::timeout(COMMIT_GRACE, gather).await;
                }
                if original < votes.len() {
                    log::info!(target: "silt::finality", "Recovered parent commits height={} hash={:#x} view={} original={} merged={}", value.height, parent, view, original, votes.len());
                }
            }
        }
        signed_stage_extrinsic(view, votes.into_values().collect()).map_err(str::to_owned)
    }

    fn parent_certificate(&self, parent: H256) -> Result<Option<Certificate>> {
        let justifications = self
            .verifier
            .client
            .justifications(parent)
            .map_err(|e| e.to_string())?;
        let Some(proof) = justifications.as_ref().and_then(|j| j.get(ENGINE)) else {
            return Ok(None);
        };
        // SDK justification import authenticated these bytes for this block.
        let cert = Certificate::decode_all(&mut &proof[..]).map_err(|e| e.to_string())?;
        if cert.prepared.value.hash != parent.0 {
            return Err("reward certificate belongs to a different parent".into());
        }
        Ok(Some(cert))
    }

    fn current(&self) -> Result<Ballot> {
        self.verifier
            .ballot_context(self.verifier.client.info().best_hash)
    }

    async fn candidate(&self, b: &Ballot, slot_floor: Option<u64>) -> Result<Candidate> {
        let client = &self.verifier.client;
        let h = u32::try_from(b.instance.height).map_err(|e| e.to_string())?;
        let block = if b.mined {
            load(
                client,
                client
                    .hash(h)
                    .map_err(|e| e.to_string())?
                    .ok_or("waiting for mined checkpoint")?,
            )?
        } else {
            let parent = H256(b.instance.anchor);
            let inherent = self.staking_inherent(parent).await?;
            let (digest, transaction_deadline) = match slot_floor {
                Some(floor) => {
                    let started = Instant::now();
                    let slot = slots::author_slot(floor, crate::consensus::now_millis()?)?;
                    let digest = Digest { logs: vec![DigestItem::PreRuntime(slots::ENGINE, slot.encode())] };
                    // Leave time for peer delivery and signatures. A transaction already
                    // executing can finish after this soft authoring limit.
                    (digest, Some(started + Duration::from_millis(250)))
                }
                None => (Digest::default(), None),
            };
            mining::candidate(
                client,
                &*self.pool,
                parent,
                inherent,
                digest,
                transaction_deadline,
            )?
        };
        Ok(candidate_for(client, block))
    }

    fn recover(&self, value: &Proposal) -> Result<Candidate> {
        let client = &self.verifier.client;
        let candidate = match self.retained.load(value)? {
            Some(body) => Candidate {
                value: value.clone(),
                body,
            },
            None => candidate_for(client, load(client, H256(value.hash))?),
        };
        if &candidate.value != value {
            return Err("retained proposal identity mismatch".into());
        }
        Ok(candidate)
    }

    fn ballot_reply(&self, request: &Request) -> Result<Reply> {
        // Capture the wall clock before membership, proof or Wasm execution.
        // A slow local validation must not change when the prepare was received.
        let received_at = SystemTime::now();
        let voter = self.voter.as_ref().ok_or("observer")?;
        let ballot = self.current()?;
        let shared = !ballot.mined && self.verifier.slot_floor(H256(ballot.instance.anchor))?.is_some();
        if !shared {
            voter.due(&ballot)?;
        }
        let ctx = context(&ballot);
        let reply = voter.guarded(&self.verifier.client, &ctx, |replica| {
            replica.respond(&ctx, request, |candidate, prefer| {
                let block = self
                    .verifier
                    .validate_candidate(candidate, &ballot, prefer)?;
                if shared {
                    if let Request::Prepare { proof, .. } = request {
                        let slot = crate::consensus::staking_slot(&block.header.digest().logs)
                            .ok_or("missing staking slot")?;
                        check_received_prepare(slot, received_at, proof.carries_lock())?;
                    }
                }
                // Only the first prepare uses local preferences. Imports, commits
                // and every lock-carrying retry still apply identical validity rules.
                if prefer && !ballot.mined {
                    let parent = *block.header.parent_hash();
                    let version = self
                        .verifier
                        .client
                        .runtime_api()
                        .version(parent)
                        .map_err(|e| e.to_string())?;
                    if version.spec_version >= 13 {
                        if let Some(cert) = self.parent_certificate(parent)? {
                            let xt = block.extrinsics.first().ok_or("missing staking inherent")?;
                            let own = voter.leader.account();
                            saved_commits::check_preference(&cert, xt, own, || {
                                let value = &cert.prepared.value;
                                version.spec_version >= 14
                                    && self.verifier.reward_parent_ballot(value).is_ok_and(
                                        |ballot| {
                                            saved_commits::has_own_commit(
                                                &*self.verifier.client,
                                                &context(&ballot),
                                                value,
                                                cert.prepared.view,
                                                own,
                                            )
                                        },
                                    )
                            })?;
                        }
                    }
                }
                // The SDK database stores the executed, exact bytes before the signing
                // journal can emit a vote. A retried coordinator can fetch these bytes.
                let finalized = shared.then(|| self.verifier.client.info().finalized_number);
                self.retained.remember(candidate, finalized)
            })
        })?;
        if let (Request::Commit { prepared, .. }, Reply::Vote(vote)) = (request, &reply) {
            let version = self
                .verifier
                .client
                .runtime_api()
                .version(H256(prepared.value.parent))
                .map_err(|e| e.to_string())?;
            if version.spec_version >= 13 {
                CommitId::new(&prepared.value, prepared.view).save(&*self.verifier.client, vote)?;
            }
        }
        Ok(reply)
    }

    fn accept(&self, candidate: Candidate, cert: Certificate, peer: PeerId) -> Result<()> {
        let client = &self.verifier.client;
        let block: Block = driver::decode_wire(&candidate.body)?;
        let hash = block.header.hash();
        let h = *block.header.number();
        if h <= client.info().finalized_number {
            return if client.hash(h).map_err(|e| e.to_string())? == Some(hash) {
                Ok(())
            } else {
                Err("conflicts with finalized history".into())
            };
        }
        if candidate.value != candidate_for(client, block.clone()).value
            || cert.prepared.value != candidate.value
        {
            return Err("certificate and candidate disagree".into());
        }
        let mined = !crate::consensus::staking_digest(&block.header.digest().logs);
        let proof = cert.encode();
        self.verifier
            .verify_certificate(&block.header, &proof, mined)?;
        let justifications = Justifications::from((ENGINE, proof));
        let mut imports = self.imports.lock().map_err(|e| e.to_string())?;
        if client.header(hash).map_err(|e| e.to_string())?.is_some() {
            imports.import_justifications(peer, hash, h, justifications);
        } else {
            imports.import_blocks(
                sp_consensus::BlockOrigin::ConsensusBroadcast,
                vec![mining::incoming(block, Some(justifications))],
            );
        }
        Ok(())
    }

    fn handle(&self, message: Message, peer: PeerId) -> Result<Response> {
        match message {
            Message::Ballot(r) => {
                let reply = self.ballot_reply(&r);
                if let (Some(_), Err(error)) = (&self.voter, &reply) {
                    match &r {
                        Request::Prepare { instance, view, .. } =>
                            log::debug!(target: "silt::finality", "Prepare deferred height={} view={} reason={error}", instance.height, view),
                        Request::Commit { instance, prepared, .. } =>
                            log::debug!(target: "silt::finality", "Commit deferred height={} view={} reason={error}", instance.height, prepared.view),
                        _ => {}
                    }
                }
                Ok(Response::Ballot(reply?))
            }
            Message::SavedCommit(id) => {
                Ok(Response::SavedCommit(id.lookup(&*self.verifier.client)?))
            }
            Message::Recover(value) => Ok(Response::Body(self.recover(&value)?)),
            Message::Publish(c, cert) => {
                self.accept(c, cert, peer)?;
                Ok(Response::Received)
            }
            Message::Proof(h) => {
                let client = &self.verifier.client;
                if h > client.info().finalized_number {
                    return Err("checkpoint pending".into());
                }
                let hash = client
                    .hash(h)
                    .map_err(|e| e.to_string())?
                    .ok_or("missing header")?;
                let j = client
                    .justifications(hash)
                    .map_err(|e| e.to_string())?
                    .ok_or("no proof at this height")?;
                let cert =
                    Certificate::decode_all(&mut &j.get(ENGINE).ok_or("missing Silt proof")?[..])
                        .map_err(|e| e.to_string())?;
                Ok(Response::Proof(
                    candidate_for(client, load(client, hash)?),
                    cert,
                ))
            }
        }
    }

    async fn responses(
        &self,
        message: Message,
        mut progress: impl FnMut(Option<&Response>) -> Replies + Send,
    ) -> Result<Vec<(PeerId, Response)>> {
        let bytes = message.encode();
        let receipt_request = matches!(message, Message::SavedCommit(_));
        if bytes.len() > MAX_WIRE_BYTES {
            return Err("overlarge checkpoint packet".into());
        }
        let peers = self.sync.peers_info().await.map_err(|e| e.to_string())?;
        let mut requests = FuturesUnordered::new();
        let limit = if receipt_request { 64 } else { usize::MAX };
        for (peer, _) in peers.into_iter().take(limit) {
            let packet = bytes.clone();
            requests.push(async move {
                let answer = self
                    .network
                    .request(
                        peer,
                        self.protocol.clone(),
                        packet,
                        None,
                        IfDisconnected::ImmediateError,
                    )
                    .await
                    .ok()?;
                // Only one ML-DSA-65 key/signature and its SCALE framing fit
                // in a receipt response. Avoid decoding large unrelated proofs.
                if receipt_request && answer.0.len() > 5400 {
                    return None;
                }
                Some((peer, driver::decode_wire::<Response>(&answer.0).ok()?))
            });
        }
        let mut replies = vec![];
        let mut state = progress(None);
        let mut grace_deadline = None;
        loop {
            match state {
                Replies::Complete => break,
                Replies::Quorum => {
                    grace_deadline
                        .get_or_insert_with(|| tokio::time::Instant::now() + COMMIT_GRACE);
                }
                Replies::Waiting => {}
            }
            let next = match grace_deadline {
                Some(deadline) => tokio::time::timeout_at(deadline, requests.next())
                    .await
                    .ok()
                    .flatten(),
                None => requests.next().await,
            };
            let Some(reply) = next else { break };
            if let Some(r) = reply {
                state = progress(Some(&r.1));
                replies.push(r);
            }
        }
        Ok(replies)
    }

    async fn broadcast(&self, message: Message) -> Result<Vec<(PeerId, Response)>> {
        self.responses(message, |_| Replies::Waiting).await
    }

    async fn dispatch(&self, message: Message) -> Result<Vec<oneshot::Receiver<NetworkReply>>> {
        let peers = self.sync.peers_info().await.map_err(|e| e.to_string())?;
        queue_packets(peers.into_iter().map(|(peer, _)| peer), message.encode(), |peer, bytes, tx| {
            self.network.start_request(peer, self.protocol.clone(), bytes, None, tx,
                                       IfDisconnected::ImmediateError)
        })
    }

    async fn relay_retry_wish(&self, voter: &Voter, ctx: &Context, wish: Wish) -> Result<u64> {
        let target = wish.view;
        // Enqueue delivery to everyone before reading the first answer. Peers
        // still catching up receive our wish even if we already entered its view.
        let pending = self.dispatch(Message::Ballot(Request::Wish(ctx.instance.clone(), wish))).await?;
        let replies: FuturesUnordered<_> = pending.into_iter().map(|receive| async move {
                let (bytes, _) = receive.await.ok()?.ok()?;
                match driver::decode_wire(&bytes).ok()? {
                    Response::Ballot(Reply::Wish(wish)) => wish,
                    _ => None,
                }
        }).collect();
        wait_for_retry_view(replies, target, |reply| {
            if u64::from(self.verifier.client.info().finalized_number) >= ctx.instance.height {
                return Err("checkpoint already finalized".into());
            }
            voter.guarded(&self.verifier.client, ctx, |r| r.retry_view(ctx, reply))
        }).await
    }

    async fn request_competing_tips(&self) {
        let info = self.verifier.client.info();
        if let Ok(peers) = self.sync.peers_info().await {
            for (peer, tip) in peers {
                if !fork_download_needed(
                    info.best_number,
                    info.finalized_number,
                    tip.best_number,
                    self.max_blocks_per_request,
                ) {
                    continue;
                }
                match self.verifier.client.header(tip.best_hash) {
                    Ok(None) => {
                        self.sync
                            .set_sync_fork_request(vec![peer], tip.best_hash, tip.best_number)
                    }
                    Ok(Some(h)) if *h.number() == tip.best_number => {
                        if let Err(error) = self.verifier.reconsider_mined_tip(tip.best_hash) {
                            log::debug!(target: "silt::finality", "Known mining fork unavailable: {error}");
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

// The inbound request handler can advance the same replica independently.
// Look again even if a connected observer is still holding its reply.
async fn wait_for_retry_view(
    mut replies: impl futures::Stream<Item = Option<Wish>> + Unpin,
    target: u64,
    mut update: impl FnMut(Option<&Wish>) -> Result<u64>,
) -> Result<u64> {
    let mut view = update(None)?;
    while view < target {
        let reply = match tokio::time::timeout(Duration::from_millis(250), replies.next()).await {
            Ok(Some(reply)) => reply,
            Ok(None) => break,
            Err(_) => None,
        };
        view = update(reply.as_ref())?;
    }
    Ok(view)
}

fn fork_download_needed(best: u32, finalized: u32, peer: u32, max_blocks: u32) -> bool {
    // When an elected checkpoint replaces a mining fork, our canonical best
    // can rewind below the SDK downloader's old queued height. Request the
    // advertised hash directly so the SDK can fetch its missing ancestry,
    // even if the peer is now a few heights ahead. Match the SDK's near-fork
    // window. Long forward ranges remain with its ordinary bulk synchronizer.
    peer > finalized && (peer <= best || peer.saturating_sub(best) < max_blocks)
}

fn verified_member(ctx: &Context, request: &Request, reply: &Reply) -> Option<[u8; 32]> {
    let committee = ctx.committee();
    match (request, reply) {
        (Request::Promise(i, view), Reply::Promise(p)) => {
            silt_consensus::checkpoint::check_promise(i, *view, p, &committee).ok()
        }
        (
            Request::Prepare {
                instance,
                view,
                candidate,
                ..
            },
            Reply::Vote(v),
        ) => silt_consensus::checkpoint::check_prepare_vote(
            instance,
            *view,
            &candidate.value,
            v,
            &committee,
        )
        .ok(),
        (
            Request::Commit {
                instance, prepared, ..
            },
            Reply::Vote(v),
        ) => silt_consensus::checkpoint::check_commit_vote(
            instance,
            prepared.view,
            &prepared.value,
            v,
            &committee,
        )
        .ok(),
        _ => None,
    }
}

fn check_received_prepare(slot: u64, received_at: SystemTime, locked: bool) -> Result<()> {
    let arrival = crate::consensus::unix_millis(received_at)?;
    Ok(slots::check_prepare(slot, arrival, locked)?)
}

#[cfg(test)]
#[test]
fn prepare_can_finish_validation_across_a_slot_boundary() {
    use std::time::UNIX_EPOCH;
    let received = UNIX_EPOCH + Duration::from_millis(32_990);
    let finished = received + Duration::from_millis(500);
    assert_eq!(slots::slot_at(crate::consensus::unix_millis(finished).unwrap()), 11);
    assert!(check_received_prepare(10, received, false).is_ok());
    assert!(check_received_prepare(11, received, false).is_err());
    assert!(check_received_prepare(10, finished, false).is_err());
    assert!(check_received_prepare(10, finished, true).is_ok());
}

struct Round<'a>(&'a Host);
impl PeerRound for Round<'_> {
    async fn exchange(&mut self, r: Request) -> Result<Vec<Reply>> {
        let own = self.0.ballot_reply(&r).ok();
        let ctx = context(&self.0.current()?);
        let mut seen: BTreeSet<_> = own
            .as_ref()
            .and_then(|reply| verified_member(&ctx, &r, reply))
            .into_iter()
            .collect();
        let quorum = |seen: &BTreeSet<_>| {
            ctx.committee()
                .quorum(&seen.iter().copied().collect::<Vec<_>>())
                .is_ok()
        };
        let collect_commits = matches!(&r, Request::Commit { .. })
            && self
                .0
                .signed_payouts(self.0.verifier.client.info().finalized_hash)?;
        if seen.len() == ctx.members.len() || (!collect_commits && quorum(&seen)) {
            return Ok(own.into_iter().collect());
        }
        // One absent or slow peer must not consume the entire coordinator view
        // after a distinct, authenticated quorum has already responded.
        let all = self
            .0
            .responses(Message::Ballot(r.clone()), |reply| {
                if let Some(Response::Ballot(reply)) = reply {
                    if let Some(account) = verified_member(&ctx, &r, reply) {
                        seen.insert(account);
                    }
                }
                if seen.len() == ctx.members.len() || (!collect_commits && quorum(&seen)) {
                    Replies::Complete
                } else if quorum(&seen) {
                    Replies::Quorum
                } else {
                    Replies::Waiting
                }
            })
            .await?;
        Ok(own
            .into_iter()
            .chain(all.into_iter().filter_map(|(_, r)| match r {
                Response::Ballot(r) => Some(r),
                _ => None,
            }))
            .collect())
    }
    async fn recover(&mut self, p: &Proposal) -> Result<Candidate> {
        if let Ok(c) = self.0.recover(p) {
            return Ok(c);
        }
        for (_, r) in self.0.broadcast(Message::Recover(p.clone())).await? {
            if let Response::Body(c) = r {
                if c.value == *p
                    && self
                        .0
                        .verifier
                        .validate_candidate(&c, &self.0.current()?, false)
                        .is_ok()
                {
                    return Ok(c);
                }
            }
        }
        Err("prepared block unavailable".into())
    }
}

async fn step(host: &Host) -> Result<()> {
    let b = host.current()?;
    let ctx = context(&b);
    let v = host.voter.as_ref().ok_or("observer")?;
    let slot_floor = if b.mined { None } else { host.verifier.slot_floor(H256(b.instance.anchor))? };
    if let Some(floor) = slot_floor {
        slots::check_child(floor, slots::slot_at(crate::consensus::now_millis()?))?;
    } else {
        v.due(&b)?;
    }
    let (mut view, wish) = v.guarded(&host.verifier.client, &ctx, |r| r.tick(&ctx))?;
    if let Some(wish) = wish {
        if slot_floor.is_some() {
            view = host.relay_retry_wish(v, &ctx, wish).await?;
        } else {
            for (_, reply) in host
                .broadcast(Message::Ballot(Request::Wish(ctx.instance.clone(), wish)))
                .await?
            {
                if let Response::Ballot(Reply::Wish(Some(w))) = reply {
                    let _ = v.guarded(&host.verifier.client, &ctx, |r| r.receive_wish(&ctx, &w));
                }
            }
        }
    }
    if ctx.leader(view)? == v.leader.account() {
        let proposal = host.candidate(&b, slot_floor).await?;
        let start = Instant::now();
        let (cert, c) = driver::certify(&ctx, view, &v.leader, proposal, &mut Round(host)).await?;
        host.accept(c.clone(), cert.clone(), host.network.local_peer_id())?;
        let publication = Message::Publish(c, cert);
        if slot_floor.is_some() {
            // This certificate has already passed both voting phases and the
            // import verifier. The very next height may select this same
            // proposer. Receivers can also request a missed proof on catch-up.
            let receipts = host.dispatch(publication).await?;
            log::debug!(target: "silt::finality", "Queued certified height={} view={} peers={} elapsed_ms={}",
                        ctx.instance.height, view, receipts.len(), start.elapsed().as_millis());
        } else {
            host.broadcast(publication).await?;
        }
    }
    Ok(())
}

pub(crate) struct Tasks {
    pub verifier: ImportVerifier,
    pub pool: Arc<Pool>,
    pub network: Arc<dyn NetworkService>,
    pub sync: Arc<SyncingService<Block>>,
    pub max_blocks_per_request: u32,
    pub protocol: ProtocolName,
    pub receiver: async_channel::Receiver<IncomingRequest>,
    pub imports: Box<dyn ImportQueueService<Block>>,
}

pub(crate) fn start(
    tasks: &sc_service::TaskManager,
    p: Tasks,
    voter_key: Option<&Path>,
    journal: &Path,
) -> Result<()> {
    let voter = voter_key
        .map(|key| Voter::open(key, journal, &p.verifier.client))
        .transpose()?;
    let retained = Retained::new(p.verifier.client.clone());
    let host = Arc::new(Host {
        retained,
        verifier: p.verifier,
        pool: p.pool,
        network: p.network,
        sync: p.sync,
        max_blocks_per_request: p.max_blocks_per_request,
        protocol: p.protocol,
        imports: Mutex::new(p.imports),
        voter,
    });
    let inbound = host.clone();
    tasks.spawn_essential_handle().spawn_blocking(
        "silt-checkpoint-peers",
        Some("finality"),
        async move {
            while let Ok(req) = p.receiver.recv().await {
                let message = driver::decode_wire::<Message>(&req.payload);
                #[cfg(feature = "localnet-delayed-commit")]
                let delayed = match &message {
                    Ok(Message::Ballot(Request::Commit { prepared, .. })) => {
                        let height = prepared.value.height;
                        std::fs::read_to_string("/silt/delay-commit-heights").ok()
                            .filter(|file| file.lines().any(|row| row.trim().parse::<u64>() == Ok(height)))
                            .map(|_| height)
                    }
                    _ => None,
                };
                let result = message
                    .and_then(|m| inbound.handle(m, req.peer))
                    .map(|r| r.encode())
                    .and_then(|r| {
                        (r.len() <= MAX_WIRE_BYTES)
                            .then_some(r)
                            .ok_or("response exceeds byte limit".into())
                    });
                let response = OutgoingResponse {
                    result: result.map_err(|_| ()),
                    reputation_changes: vec![],
                    sent_feedback: None,
                };
                // Only the explicit localnet fixture delays the original reply.
                // The real vote has already been recorded; serve reads concurrently.
                #[cfg(feature = "localnet-delayed-commit")]
                if let Some(h) = delayed.filter(|_| response.result.is_ok()) {
                    log::info!(target: "silt::finality", "Delayed original commit reply height={h}");
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(1200)).await;
                        let _ = req.pending_response.send(response);
                    });
                    continue;
                }
                let _ = req.pending_response.send(response);
            }
        },
    );
    // Catch up detached mining certificates even when the SDK already has
    // the corresponding block body. This runs independently of live voting.
    let observer = host.clone();
    tasks
        .spawn_essential_handle()
        .spawn("silt-checkpoint-catchup", Some("finality"), async move {
            let mut last_fork_check = None;
            loop {
                if let Err(e) = observer
                    .retained
                    .prune(observer.verifier.client.info().finalized_number)
                {
                    log::warn!(target:"silt::finality","Retained candidate cleanup: {e}");
                }
                if last_fork_check.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(3)) {
                    observer.request_competing_tips().await;
                    last_fork_check = Some(Instant::now());
                }
                if let Ok(b) = observer.current() {
                    if let Ok(h) = u32::try_from(b.instance.height) {
                        if let Ok(replies) = observer.broadcast(Message::Proof(h)).await {
                            for (peer, reply) in replies {
                                if let Response::Proof(c, cert) = reply {
                                    if observer.accept(c, cert, peer).is_ok() {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        });
    tasks.spawn_essential_handle().spawn_blocking(
        "silt-checkpoint-rounds",
        Some("finality"),
        async move {
            loop {
                if let Err(e) = step(&host).await {
                    log::debug!(target:"silt::finality", "Checkpoint pending: {e}");
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        },
    );
    Ok(())
}
