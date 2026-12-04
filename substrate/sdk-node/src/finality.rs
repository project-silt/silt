//! The SDK request/response protocol carries ballots, retained proposals and
//! completed proofs. Peer identity never supplies voting weight.
mod observer_commit;
mod pool_prepare;
use observer_commit::{CommitPublication, ObserverCommit, ProofQuery};
pub(crate) mod recovery_trace;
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
use sc_transaction_pool_api::InPoolTransaction;
use pool_prepare::PoolPrepare;
use silt_consensus::{
    checkpoint::{Certificate, Instance, Prepared, Wish},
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
fn queue_packets<P: Copy>(
    peers: impl Iterator<Item = P>,
    packet: Vec<u8>,
    mut send: impl FnMut(P, Vec<u8>, oneshot::Sender<NetworkReply>),
) -> Result<Vec<(P, oneshot::Receiver<NetworkReply>)>> {
    if packet.len() > MAX_WIRE_BYTES {
        return Err("overlarge checkpoint packet".into());
    }
    Ok(peers.map(|peer| {
        let (tx, rx) = oneshot::channel();
        send(peer, packet.clone(), tx);
        (peer, rx)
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
    CommitStored(Instance, Prepared),
    #[codec(index = 6)]
    PublishStored(Certificate),
    #[codec(index = 7)]
    PoolPrepare(PoolPrepare),
    #[codec(index = 8)]
    PayoutPrepare(PoolPrepare<H256>),
    #[codec(index = 9)]
    PublishFromCommit(CommitPublication),
    #[codec(index = 10)]
    ProofForCommit(ProofQuery),
}
#[derive(Encode, Decode)]
enum Response {
    Ballot(Reply),
    Body(Candidate),
    Proof(Candidate, Certificate),
    Received,
    SavedCommit(Option<Vote>),
    NeedBody,
    // An unsigned capability describes this connection only; it supplies no vote.
    #[codec(index = 6)]
    Observer,
    #[codec(index = 7)]
    ProofFromCommit(CommitPublication),
}

pub(crate) fn protocol(
    net: &mut sc_network::config::FullNetworkConfiguration<Block, H256, Litep2pNetworkBackend>,
    genesis: H256,
) -> (ProtocolName, ProtocolName, async_channel::Receiver<IncomingRequest>) {
    let name: ProtocolName = format!("/{genesis:x}/silt/checkpoint/1").into();
    let compact = compact_protocol_name(&name);
    let (tx, rx) = async_channel::bounded(32);
    let cached_commit = observer_protocol_name(&name);
    let observer_proof = observer_proof_protocol_name(&name);
    for protocol in [&name, &compact, &cached_commit, &observer_proof] {
        net.add_request_response_protocol(
            <Litep2pNetworkBackend as NetworkBackend<Block, H256>>::request_response_config(
                protocol.clone(), vec![], MAX_WIRE_BYTES as u64, MAX_WIRE_BYTES as u64,
                Duration::from_secs(3), Some(tx.clone()),
            ),
        );
    }
    (name, compact, rx)
}

struct Voter {
    signing: Mutex<(Replica, Retention)>,
    leader: Signer,
    // Each signer observes its own three-second interval before authorizing the next staking height.
    cadence: Mutex<Option<(u64, Instant)>>,
    wish_relays: Mutex<BTreeMap<PeerId, WishDelivery>>,
    wish_reply_worker: Arc<tokio::sync::Semaphore>,
}

const PENDING_WISH_RELAY_INTERVAL: Duration = Duration::from_secs(1);
const ENTERED_WISH_RELAY_INTERVAL: Duration = Duration::from_secs(2);

struct WishDelivery {
    sent: Instant,
    pending: bool,
}

fn reserve_wish<P: Copy + Ord>(
    deliveries: &mut BTreeMap<P, WishDelivery>, peer: P, now: Instant, interval: Duration,
) -> bool {
    if deliveries.get(&peer).is_some_and(|last| last.pending || now.duration_since(last.sent) < interval) {
        return false;
    }
    deliveries.insert(peer, WishDelivery { sent: now, pending: true });
    true
}

// A burst of replies may arrive together. Wait for the single signing worker
// asynchronously before allocating a blocking thread for journal and crypto work.
async fn run_wish_callback(
    worker: Arc<tokio::sync::Semaphore>,
    work: impl FnOnce(Duration, Duration) -> Result<()> + Send + 'static,
) -> Result<()> {
    let queued = Instant::now();
    let permit = worker.acquire_owned().await.map_err(|e| e.to_string())?;
    let acquired = Instant::now();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work(acquired.duration_since(queued), acquired.elapsed())
    }).await.map_err(|e| e.to_string())?
}

fn newer_wish_reply(bytes: &[u8], entered: u64) -> Option<Wish> {
    // A single ML-DSA-65 wish occupies less than 5,400 bytes. Other responses
    // have no part in view synchronization.
    if bytes.len() > 5400 { return None; }
    match driver::decode_wire::<Response>(bytes).ok()? {
        Response::Ballot(Reply::Wish(Some(wish))) if wish.view > entered => Some(wish),
        _ => None,
    }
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
            wish_relays: Mutex::new(BTreeMap::new()),
            wish_reply_worker: Arc::new(tokio::sync::Semaphore::new(1)),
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
    fn wish_callbacks_wait_off_executor_and_release_capacity_on_error() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        runtime.block_on(async {
            let worker = Arc::new(tokio::sync::Semaphore::new(1));
            let reactor = std::thread::current().id();
            let (started, ready) = oneshot::channel();
            let (release, held) = std::sync::mpsc::channel();
            let first = tokio::spawn(run_wish_callback(worker.clone(), move |_, _| {
                assert_ne!(std::thread::current().id(), reactor);
                started.send(()).unwrap();
                held.recv_timeout(Duration::from_secs(5)).unwrap();
                Err("rejected callback".into())
            }));
            tokio::time::timeout(Duration::from_secs(2), ready).await.unwrap().unwrap();
            assert_eq!(worker.available_permits(), 0);
            let second = run_wish_callback(worker.clone(), |_, _| Ok(()));
            futures::pin_mut!(second);
            assert!(futures::poll!(&mut second).is_pending());
            release.send(()).unwrap();
            assert_eq!(first.await.unwrap(), Err("rejected callback".into()));
            assert_eq!(second.await, Ok(()));
            assert_eq!(worker.available_permits(), 1);
        });
    }

    #[test]
    fn pending_wish_sends_are_bounded_per_peer_even_across_retries() {
        let mut peers = BTreeMap::new();
        let now = Instant::now();
        let pending = PENDING_WISH_RELAY_INTERVAL;
        let entered = ENTERED_WISH_RELAY_INTERVAL;
        assert!(reserve_wish(&mut peers, 1, now, pending));
        assert!(reserve_wish(&mut peers, 2, now, pending));
        assert!(!reserve_wish(&mut peers, 1, now + entered, pending));
        peers.get_mut(&2).unwrap().pending = false;
        assert!(!reserve_wish(&mut peers, 2, now + pending / 2, pending));
        assert!(reserve_wish(&mut peers, 2, now + pending, pending));
        peers.get_mut(&2).unwrap().pending = false;
        assert!(!reserve_wish(&mut peers, 2, now + pending * 2, entered));
        assert!(reserve_wish(&mut peers, 2, now + pending + entered, entered));
    }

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
    fn delayed_wish_replies_advance_only_the_exact_authenticated_instance() {
        use silt_consensus::checkpoint::FIRST_LOGICAL_VIEW;
        let dirs = [(); 4].map(|_| tempfile::tempdir().unwrap());
        let keys = [1, 2, 3, 4].map(|seed| Signer::from_seed(&[seed; 32]));
        let ctx = Context {
            instance: Instance { genesis: [1; 32], anchor: [2; 32], height: 42 },
            members: keys.iter().map(|key| (key.account(), 1)).collect(),
            equal_votes: true, min_signers: 3, min_stake: 3,
        };
        let mut replica = Replica::new(Signer::from_seed(&[1; 32]), dirs[0].path().into()).unwrap();
        let mut entered = 0;
        for target in [FIRST_LOGICAL_VIEW, FIRST_LOGICAL_VIEW + 1] {
            let mut offer = |instance: &Instance, index: usize| {
                let wish = keys[index].checkpoint_wish(dirs[index].path(), instance, target).unwrap();
                let bytes = Response::Ballot(Reply::Wish(Some(wish))).encode();
                let reply = newer_wish_reply(&bytes, entered).unwrap();
                replica.respond(&ctx, &Request::Wish(ctx.instance.clone(), reply), |_, _| unreachable!())
            };
            let other = Instance { height: 43, ..ctx.instance.clone() };
            assert!(offer(&other, 2).is_err());
            assert!(offer(&ctx.instance, 1).is_ok());
            assert!(offer(&ctx.instance, 1).is_ok());
            drop(offer);
            assert_eq!(replica.tick(&ctx).unwrap().0, entered);
            let wish = keys[2].checkpoint_wish(dirs[2].path(), &ctx.instance, target).unwrap();
            let bytes = Response::Ballot(Reply::Wish(Some(wish))).encode();
            let reply = newer_wish_reply(&bytes, entered).unwrap();
            replica.respond(&ctx, &Request::Wish(ctx.instance.clone(), reply), |_, _| unreachable!()).unwrap();
            entered = replica.tick(&ctx).unwrap().0;
            assert_eq!(entered, target);
            assert!(newer_wish_reply(&bytes, entered).is_none());
        }
        assert!(newer_wish_reply(&Response::Received.encode(), entered).is_none());
        assert!(newer_wish_reply(&vec![0; 5401], entered).is_none());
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
    compact_protocol: ProtocolName,
    imports: Mutex<Box<dyn ImportQueueService<Block>>>,
    voter: Option<Voter>,
    retained: Retained<Client>,
    observer_commit: Mutex<ObserverCommit>,
    observer_protocol: ProtocolName,
    observer_proof_protocol: ProtocolName,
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
        let mut votes = pool_prepare::sorted_commits(cert.commits);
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
                    let gather = self.responses(Message::SavedCommit(id), None, None, |r| {
                        if let Some((_, Response::SavedCommit(Some(vote)))) = r {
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

    fn certified_payout(&self, parent: H256) -> Option<sp_runtime::OpaqueExtrinsic> {
        pool_prepare::certified_payout(parent, self.parent_certificate(parent).ok()??)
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

    async fn candidate(&self, b: &Ballot, slot_floor: Option<u64>, retry_view: Option<u64>) -> Result<Candidate> {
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
                    let slot = if retry_view.is_some() {
                        // Retain this view's promises if their last reply just
                        // missed the authoring window. The voter checks its view
                        // and the receiver's actual arrival slot during Prepare.
                        tokio::time::timeout(Duration::from_millis(slots::SLOT_MS), async {
                            loop {
                                let now = crate::consensus::now_millis()?;
                                slots::check_child(floor, slots::slot_at(now))?;
                                if let Ok(slot) = slots::author_slot(floor, now) {
                                    break Ok::<_, String>(slot);
                                }
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                        }).await.map_err(|_| "timed out waiting for the next authoring window")??
                    } else {
                        slots::author_slot(floor, crate::consensus::now_millis()?)?
                    };
                    let digest = Digest { logs: vec![DigestItem::PreRuntime(slots::ENGINE, slot.encode())] };
                    // Leave time for peer delivery and signatures. A transaction already
                    // executing can finish after this soft authoring limit.
                    (digest, Some(Instant::now() + Duration::from_millis(250)))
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
                retry_view.map(mining::retry_tx_budget),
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

    fn accept(&self, candidate: Candidate, cert: Certificate, peer: PeerId, path: &str) -> Result<()> {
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
        if self.voter.is_none() {
            recovery_trace::delivery("observer_verified", path, u64::from(h), hash, &peer, proof.len());
        }
        let justifications = Justifications::from((ENGINE, proof));
        let mut imports = self.imports.lock().map_err(|e| e.to_string())?;
        let known = client.header(hash).map_err(|e| e.to_string())?.is_some();
        if self.voter.is_none() {
            recovery_trace::delivery("observer_import_requested", if known { "justification" } else { "block" },
                                     u64::from(h), hash, &peer, 0);
        }
        if known {
            imports.import_justifications(peer, hash, h, justifications);
        } else {
            imports.import_blocks(
                sp_consensus::BlockOrigin::ConsensusBroadcast,
                vec![mining::incoming(block, Some(justifications))],
            );
        }
        Ok(())
    }

    fn prepare_from_pool(&self, short: PoolPrepare, peer: PeerId) -> Result<Response> {
        let request = short.restore(
            |hash| self.pool.ready_transaction(hash).map(|entry| entry.data().clone()),
            |xt| self.pool.hash_of(xt),
        )?;
        let Some(request) = request else { return Ok(Response::NeedBody) };
        // Verify the reconstructed block, both roots, reward signatures and
        // arrival slot through the same journaled ballot path as a full Prepare.
        self.handle(Message::Ballot(request), peer)
    }

    fn cache_observer_commit(&self, instance: Instance, prepared: Prepared, candidate: Candidate, peer: &PeerId) -> Result<Response> {
        let ballot = self.current()?;
        if ballot.mined || ballot.instance != instance || candidate.value.parent != instance.anchor
            || candidate.value.genesis != instance.genesis || candidate.value.height != instance.height
            || self.verifier.slot_floor(H256(instance.anchor))?.is_none()
        {
            return Ok(Response::Received);
        }
        let hash = H256(candidate.value.hash);
        let bytes = candidate.body.len();
        let stored = self.observer_commit.lock().map_err(|e| e.to_string())?.remember(candidate, prepared, |body, proof| {
            silt_consensus::checkpoint::check_prepared(&instance, proof, &context(&ballot).committee())
                .map_err(str::to_owned)?;
            let version = self.verifier.client.runtime_api().version(H256(instance.anchor))
                .map_err(|e| e.to_string())?;
            observer_commit::check_body(body, version.extrinsics_root_state_version())
        })?;
        if stored {
            recovery_trace::delivery("observer_cached", "commit", instance.height, hash, peer, bytes);
        }
        // A body held by a nonvoter contributes no signature to any quorum.
        Ok(Response::Observer)
    }

    fn handle(&self, message: Message, peer: PeerId) -> Result<Response> {
        match message {
            Message::Ballot(Request::Commit { instance, prepared, candidate }) if self.voter.is_none() => {
                self.cache_observer_commit(instance, prepared, candidate, &peer)
            }
            Message::Ballot(_) if self.voter.is_none() => Ok(Response::Observer),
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
                let reply = reply?;
                recovery_trace::accepted(&r, &peer);
                Ok(Response::Ballot(reply))
            }
            Message::PoolPrepare(short) => {
                if self.voter.is_none() { return Ok(Response::Observer); }
                short.check_leader(&context(&self.current()?))?;
                self.prepare_from_pool(short, peer)
            }
            Message::PayoutPrepare(short) => {
                if self.voter.is_none() { return Ok(Response::Observer); }
                let ctx = context(&self.current()?);
                short.check_leader(&ctx)?;
                let restored = short.materialize(|parent| self.certified_payout(parent));
                pool_prepare::record_payout_hit(ctx.instance.height, restored.is_some());
                let Some(short) = restored else { return Ok(Response::NeedBody) };
                self.prepare_from_pool(short, peer)
            }
            Message::CommitStored(instance, prepared) => {
                if self.voter.is_none() {
                    return Ok(Response::Received);
                }
                let stored = self.retained.load(&prepared.value)?;
                let Some(request) = restore_commit(instance, prepared, stored) else {
                    return Ok(Response::NeedBody);
                };
                // Run exactly the ordinary Commit: validates the certificate, executes
                // the stored block, checks its slot/parent and persists a signed vote.
                self.handle(Message::Ballot(request), peer)
            }
            Message::SavedCommit(id) => {
                Ok(Response::SavedCommit(id.lookup(&*self.verifier.client)?))
            }
            Message::Recover(value) => Ok(Response::Body(self.recover(&value)?)),
            Message::PublishStored(cert) => {
                let value = &cert.prepared.value;
                let Some(body) = self.retained.load(value)? else {
                    return Ok(Response::NeedBody);
                };
                let candidate = Candidate { value: value.clone(), body };
                self.accept(candidate, cert, peer, "stored")?;
                Ok(Response::Received)
            }
            Message::PublishFromCommit(short) => {
                let restored = self.observer_commit.lock().map_err(|e| e.to_string())?.restore(short);
                let Some((candidate, cert)) = restored else { return Ok(Response::NeedBody) };
                // A cache hit just reconstructs wire bytes. All commit signatures, the
                // finalized ancestry, and the full block import are checked as usual.
                self.accept(candidate, cert, peer, "cached_commit")?;
                Ok(Response::Received)
            }
            Message::Publish(c, cert) => {
                self.accept(c, cert, peer, "full")?;
                Ok(Response::Received)
            }
            Message::Proof(h) => self.proof(h, None),
            Message::ProofForCommit(query) => {
                let h = u32::try_from(query.instance.height).map_err(|e| e.to_string())?;
                self.proof(h, Some(&query))
            }
        }
    }

    fn proof(&self, h: u32, query: Option<&ProofQuery>) -> Result<Response> {
        let client = &self.verifier.client;
        let tip = client.info().finalized_number;
        if h > tip {
            return if query.is_some() { Ok(Response::Received) } else { Err("checkpoint pending".into()) };
        }
        let hash = client.hash(h).map_err(|e| e.to_string())?.ok_or("missing header")?;
        let justifications = client.justifications(hash).map_err(|e| e.to_string())?
            .ok_or("no proof at this height")?;
        let cert = Certificate::decode_all(&mut &justifications.get(ENGINE).ok_or("missing Silt proof")?[..])
            .map_err(|e| e.to_string())?;
        if let Some(short) = query.and_then(|q| q.reply(tip, hash, &cert)) {
            return Ok(Response::ProofFromCommit(short));
        }
        Ok(Response::Proof(candidate_for(client, load(client, hash)?), cert))
    }

    async fn pull_tip_from(&self, peer: PeerId, h: u32, query: &ProofQuery, snapshot: &ObserverCommit) -> bool {
        let full = Message::Proof(h).encode();
        // A cold/mismatched cache gets one self-contained retry from this same peer.
        for compact in [true, false] {
            let (protocol, packet, fallback) = if compact {
                (self.observer_proof_protocol.clone(), Message::ProofForCommit(query.clone()).encode(),
                 Some((full.clone(), self.protocol.clone())))
            } else {
                (self.protocol.clone(), full.clone(), None)
            };
            let packet_len = packet.len();
            let start = recovery_trace::pull_start();
            let answer = self.network.request(peer, protocol, packet, fallback, IfDisconnected::ImmediateError).await;
            let Ok((bytes, negotiated)) = answer else { return false };
            let short_protocol = negotiated == self.observer_proof_protocol;
            let request_path = if short_protocol { "cached_pull" } else { "pull" };
            let record = |path: &str, value: &Proposal| {
                let hash = H256(value.hash);
                recovery_trace::pull_returned(start, request_path, value.height, hash, &peer,
                                              if short_protocol { packet_len } else { full.len() });
                recovery_trace::pull_packet(start, path, value.height, hash, &peer, bytes.len());
            };
            let (candidate, cert, path) = match driver::decode_wire::<Response>(&bytes) {
                Ok(Response::Proof(c, cert)) => {
                    record("pull", &c.value);
                    (c, cert, "pull")
                }
                Ok(Response::ProofFromCommit(short)) if short_protocol => {
                    record("cached_pull", &short.value);
                    if !query.matches_instance(&short.value) { continue; }
                    // Commit may arrive after the request was sent. A held snapshot
                    // also survives replacement by a newer view while awaiting the proof.
                    let restored = if snapshot.contains(&short) {
                        snapshot.restore(short)
                    } else {
                        self.observer_commit.lock().ok().and_then(|cache| cache.restore(short))
                    };
                    let Some((c, cert)) = restored else { continue };
                    (c, cert, "cached_pull")
                }
                Ok(Response::Received) => return false,
                _ if short_protocol => continue,
                _ => return false,
            };
            if query.matches_instance(&candidate.value) && candidate.value == cert.prepared.value {
                recovery_trace::delivery("observer_pull_handled", path, candidate.value.height,
                                         H256(candidate.value.hash), &peer, 0);
                if self.accept(candidate, cert, peer, path).is_ok() { return true; }
            }
            if path == "pull" { return false; }
        }
        false
    }

    async fn pull_observer_tip(&self, instance: &Instance, h: u32) -> Result<()> {
        let snapshot = self.observer_commit.lock().map_err(|e| e.to_string())?.for_instance(instance);
        let query = ProofQuery::new(instance.clone(), &snapshot);
        let peers = self.sync.peers_info().await.map_err(|e| e.to_string())?;
        let mut pending = FuturesUnordered::new();
        for (peer, _) in peers {
            pending.push(self.pull_tip_from(peer, h, &query, &snapshot));
        }
        while let Some(accepted) = pending.next().await {
            if accepted { break; }
        }
        Ok(())
    }

    async fn responses(
        &self,
        message: Message,
        compact_message: Option<Message>,
        compact_recipients: Option<&BTreeSet<PeerId>>,
        mut progress: impl FnMut(Option<(PeerId, &Response)>) -> Replies + Send,
    ) -> Result<Vec<(PeerId, Response)>> {
        let compact = compact_message.map(|m| (self.compact_protocol.clone(), m.encode()));
        let bytes = message.encode();
        let receipt_request = matches!(message, Message::SavedCommit(_));
        let proof_request = self.voter.is_none() && matches!(message, Message::Proof(_));
        if bytes.len() > MAX_WIRE_BYTES {
            return Err("overlarge checkpoint packet".into());
        }
        let peers = self.sync.peers_info().await.map_err(|e| e.to_string())?;
        let mut requests = FuturesUnordered::new();
        let limit = if receipt_request { 64 } else { usize::MAX };
        for (peer, _) in peers.into_iter().take(limit) {
            let packet = bytes.clone();
            let compact = compact.as_ref()
                .filter(|_| compact_recipients.is_none_or(|recipients| recipients.contains(&peer)))
                .cloned();
            requests.push(async move {
                let full = |packet| self.network.request(
                    peer, self.protocol.clone(), packet, None, IfDisconnected::ImmediateError,
                );
                let pull_start = proof_request.then(recovery_trace::pull_start).flatten();
                let packet_len = packet.len();
                let answer = match compact {
                    None => full(packet).await.ok()?,
                    Some((protocol, short)) => {
                        // The SDK negotiates with this individual peer. On an old node the
                        // fallback is the original message on the original protocol.
                        let result = self.network.request(
                            peer, protocol.clone(), short,
                            Some((packet.clone(), self.protocol.clone())), IfDisconnected::ImmediateError,
                        ).await.ok()?;
                        if needs_full_body(&result, &protocol) {
                            full(packet).await.ok()?
                        } else {
                            result
                        }
                    }
                };
                // Only one ML-DSA-65 key/signature and its SCALE framing fit
                // in a receipt response. Avoid decoding large unrelated proofs.
                if receipt_request && answer.0.len() > 5400 {
                    return None;
                }
                let decoded = driver::decode_wire::<Response>(&answer.0).ok()?;
                if self.voter.is_none() {
                    if let Response::Proof(c, _) = &decoded {
                        recovery_trace::pull_returned(pull_start, "pull", c.value.height, H256(c.value.hash), &peer, packet_len);
                        recovery_trace::pull_packet(pull_start, "pull", c.value.height, H256(c.value.hash), &peer, answer.0.len());
                    }
                }
                Some((peer, decoded))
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
                state = progress(Some((r.0, &r.1)));
                replies.push(r);
            }
        }
        Ok(replies)
    }

    async fn broadcast(&self, message: Message) -> Result<Vec<(PeerId, Response)>> {
        self.responses(message, None, None, |_| Replies::Waiting).await
    }

    async fn dispatch_publication(&self, c: Candidate, cert: Certificate, hints: &BTreeMap<PeerId, Proposal>, observers: &BTreeSet<PeerId>) -> Result<usize> {
        let value = c.value.clone();
        let compact = Message::PublishStored(cert.clone()).encode();
        let from_commit = Message::PublishFromCommit(CommitPublication::from_certificate(&cert)).encode();
        let packet = Arc::new(Message::Publish(c, cert).encode());
        if packet.len() > MAX_WIRE_BYTES {
            return Err("overlarge checkpoint packet".into());
        }
        let publish = self.compact_protocol.clone();
        let peers = self.sync.peers_info().await.map_err(|e| e.to_string())?;
        let count = peers.len();
        let mut pending = FuturesUnordered::new();
        for (peer, _) in peers {
            let (tx, rx) = oneshot::channel();
            let (protocol, short, path) = match publication_path(hints.get(&peer), &value, observers.contains(&peer)) {
                PublicationPath::Stored => (&publish, &compact, "stored"),
                PublicationPath::Observer => (&self.observer_protocol, &from_commit, "cached_commit"),
                PublicationPath::Full => {
                    recovery_trace::delivery("publication_sent", "full", value.height, H256(value.hash), &peer, packet.len());
                    self.network.start_request(peer, self.protocol.clone(), packet.as_ref().clone(),
                                               None, tx, IfDisconnected::ImmediateError);
                    continue;
                }
            };
            recovery_trace::delivery("publication_sent", path, value.height,
                                     H256(value.hash), &peer, short.len());
            self.network.start_request(
                peer, protocol.clone(), short.clone(), Some((packet.as_ref().clone(), self.protocol.clone())),
                tx, IfDisconnected::ImmediateError,
            );
            let protocol = protocol.clone();
            pending.push(async move { (peer, protocol, rx.await) });
        }
        // First flight was enqueued for every peer. Observe cache misses off the
        // proposing path, so the next height never waits for publication replies.
        let network = self.network.clone();
        let legacy = self.protocol.clone();
        tokio::spawn(async move {
            while let Some((peer, protocol, reply)) = pending.next().await {
                let resend = match reply {
                    Ok(Ok(answer)) => needs_full_body(&answer, &protocol),
                    // A timeout, stream reset or lost cache-miss reply can
                    // obscure whether the first flight arrived. Retry once
                    // using a self-contained, idempotent publication.
                    _ => true,
                };
                if resend {
                    let (tx, _rx) = oneshot::channel();
                    recovery_trace::delivery("publication_sent", "full_fallback", value.height,
                                             H256(value.hash), &peer, packet.len());
                    network.start_request(peer, legacy.clone(), packet.as_ref().clone(), None,
                                          tx, IfDisconnected::ImmediateError);
                }
            }
        });
        Ok(count)
    }

    async fn relay_retry_wish(self: &Arc<Self>, voter: &Voter, ctx: &Context, entered: u64, wish: Wish) -> Result<u64> {
        let interval = if entered < wish.view { PENDING_WISH_RELAY_INTERVAL } else { ENTERED_WISH_RELAY_INTERVAL };
        let connected: BTreeSet<_> = self.sync.peers_info().await.map_err(|e| e.to_string())?
            .into_iter().map(|(peer, _)| peer).collect();
        let packet = Message::Ballot(Request::Wish(ctx.instance.clone(), wish)).encode();
        let pending = {
            let mut deliveries = voter.wish_relays.lock().map_err(|e| e.to_string())?;
            // Disconnected requests still hold their one flight until the SDK
            // reports completion; this also covers a reconnect during delivery.
            deliveries.retain(|peer, send| send.pending || connected.contains(peer));
            let now = Instant::now();
            let due = connected.into_iter().filter(|peer| reserve_wish(&mut deliveries, *peer, now, interval));
            queue_packets(due, packet, |peer, bytes, tx| {
                self.network.start_request(peer, self.protocol.clone(), bytes, None, tx,
                                           IfDisconnected::ImmediateError)
            })?
        };
        for (peer, receive) in pending {
            let host = self.clone();
            let worker = voter.wish_reply_worker.clone();
            let instance = ctx.instance.clone();
            tokio::spawn(async move {
                if let Ok(Ok((bytes, _))) = receive.await {
                    if let Some(wish) = newer_wish_reply(&bytes, entered) {
                        // Process the same request as the inbound handler. It
                        // derives the current electorate and authenticates the
                        // original instance, view and signer before tallying.
                        let h = host.clone();
                        let result = run_wish_callback(worker, move |permit_wait, spawn_wait| {
                            // Finality can pass this height while the reply is queued.
                            if u64::from(h.verifier.client.info().finalized_number) >= instance.height {
                                return Ok(());
                            }
                            let height = instance.height;
                            let view = wish.view;
                            let start = Instant::now();
                            let result = h.ballot_reply(&Request::Wish(instance, wish)).map(|_| ());
                            if result.is_ok() {
                                log::debug!(target: "silt::recovery",
                                    "event=wish_reply_accepted height={} view={} phase=wish peer={} unix_us={}",
                                    height, view, peer, SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)
                                        .unwrap_or_default().as_micros());
                            }
                            log::debug!(target: "silt::recovery",
                                "event=wish_callback height={} view={} permit_wait_us={} spawn_wait_us={} processing_us={} accepted={} unix_us={}",
                                height, view, permit_wait.as_micros(), spawn_wait.as_micros(),
                                start.elapsed().as_micros(), result.is_ok(), SystemTime::now()
                                    .duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_micros());
                            result
                        }).await;
                        if let Err(error) = result {
                            log::debug!(target: "silt::finality", "Deferred retry reply: {error}");
                        }
                    }
                }
                if let Some(voter) = &host.voter {
                    if let Ok(mut deliveries) = voter.wish_relays.lock() {
                        if let Some(send) = deliveries.get_mut(&peer) {
                            send.pending = false;
                        }
                    }
                }
            });
        }
        if u64::from(self.verifier.client.info().finalized_number) >= ctx.instance.height {
            return Err("checkpoint already finalized".into());
        }
        voter.guarded(&self.verifier.client, ctx, |r| r.retry_view(ctx, None))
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

// Only a verified ballot for this proposal hints that this peer retained its bytes.
// The peer identifier decides how to deliver the block. It contributes no votes.
fn observe_reply<P: Ord>(
    hints: &mut BTreeMap<P, Proposal>, peer: P, ctx: &Context, request: &Request, reply: &Reply,
) -> Option<[u8; 32]> {
    let signer = verified_member(ctx, request, reply)?;
    match request {
        Request::Prepare { candidate, .. } => { hints.insert(peer, candidate.value.clone()); }
        Request::Commit { prepared, .. } => { hints.insert(peer, prepared.value.clone()); }
        _ => {}
    }
    Some(signer)
}

fn peers_holding<P: Copy + Ord>(hints: &BTreeMap<P, Proposal>, value: &Proposal) -> BTreeSet<P> {
    hints.iter().filter_map(|(peer, proposal)| (proposal == value).then_some(*peer)).collect()
}

#[derive(Debug, PartialEq)]
enum PublicationPath { Stored, Observer, Full }

fn publication_path(hint: Option<&Proposal>, value: &Proposal, observer: bool) -> PublicationPath {
    if hint == Some(value) { PublicationPath::Stored }
    else if observer { PublicationPath::Observer }
    else { PublicationPath::Full }
}

#[cfg(test)]
#[test]
fn observer_hints_only_route_the_reporting_peer_and_never_replace_a_vote() {
    let value = Proposal { genesis: [1; 32], parent: [2; 32], height: 47, hash: [3; 32] };
    let other = Proposal { hash: [4; 32], ..value.clone() };
    assert_eq!(publication_path(None, &value, false), PublicationPath::Full);
    assert_eq!(publication_path(Some(&other), &value, false), PublicationPath::Full);
    assert_eq!(publication_path(None, &value, true), PublicationPath::Observer);
    assert_eq!(publication_path(Some(&value), &value, true), PublicationPath::Stored);
    assert_ne!(Response::Observer.encode(), Response::Received.encode());
    assert_ne!(Response::Observer.encode(), Response::NeedBody.encode());
}

// A legacy peer negotiates the original self-contained Publish when it lacks
// this version. Never send a newly indexed message on its old protocol.
fn observer_protocol_name(legacy: &ProtocolName) -> ProtocolName {
    format!("{legacy}/observer-commit/1").into()
}

fn observer_proof_protocol_name(legacy: &ProtocolName) -> ProtocolName {
    format!("{legacy}/observer-proof/1").into()
}

fn compact_protocol_name(legacy: &ProtocolName) -> ProtocolName {
    format!("{legacy}/compact/1").into()
}

fn needs_full_body(answer: &(Vec<u8>, ProtocolName), compact_protocol: &ProtocolName) -> bool {
    &answer.1 == compact_protocol && answer.0 == Response::NeedBody.encode()
}

fn restore_commit(instance: Instance, prepared: Prepared, stored: Option<Vec<u8>>) -> Option<Request> {
    let candidate = Candidate { value: prepared.value.clone(), body: stored? };
    Some(Request::Commit { instance, candidate, prepared })
}

#[cfg(test)]
#[test]
fn publication_hints_require_an_exact_authenticated_prepare_or_commit() {
    use silt_consensus::checkpoint::{CompactNewView, NewView};
    let dir = tempfile::tempdir().unwrap();
    let key = Signer::from_seed(&[5; 32]);
    let instance = Instance { genesis: [1; 32], anchor: [2; 32], height: 48 };
    let ctx = Context {
        equal_votes: true, min_signers: 1, min_stake: 1,
        members: vec![(key.account(), 1)], instance: instance.clone(),
    };
    let value = Proposal { genesis: instance.genesis, parent: instance.anchor, height: 48, hash: [3; 32] };
    let promise = key.promise(dir.path(), &instance, 0).unwrap();
    let mut hints = BTreeMap::new();
    assert!(observe_reply(&mut hints, 1, &ctx, &Request::Promise(instance.clone(), 0), &Reply::Promise(promise.clone())).is_some());
    assert!(hints.is_empty());
    let proof = CompactNewView::from_promises(NewView { promises: vec![promise] }).unwrap();
    let vote = key.prepare(dir.path(), &instance, 0, &value, &proof, &ctx.committee()).unwrap();
    let candidate = Candidate { value: value.clone(), body: vec![1] };
    let prepare = Request::Prepare {
        instance: instance.clone(), view: 0, candidate: candidate.clone(),
        proof, leader: key.endorse_view(&instance, 0, &value),
    };
    let prepared = Prepared { view: 0, value: value.clone(), votes: vec![vote.clone()] };
    let commit = key.commit_checkpoint(dir.path(), &instance, &prepared, &ctx.committee()).unwrap();
    let request = Request::Commit { instance, candidate, prepared };
    assert!(observe_reply(&mut hints, 2, &ctx, &prepare, &Reply::Vote(commit.clone())).is_none());
    assert!(observe_reply(&mut hints, 3, &ctx, &prepare, &Reply::Vote(vote)).is_some());
    assert!(observe_reply(&mut hints, 4, &ctx, &request, &Reply::Vote(commit)).is_some());
    assert_eq!(hints, BTreeMap::from([(3, value.clone()), (4, value.clone())]));
    assert_ne!(hints.get(&3), Some(&Proposal { hash: [9;32], ..value }));
}

#[cfg(test)]
#[test]
fn compact_commit_targets_only_peers_that_confirmed_this_exact_proposal() {
    let value = Proposal { genesis: [1; 32], parent: [2; 32], height: 48, hash: [3; 32] };
    let other = Proposal { hash: [4; 32], ..value.clone() };
    let hints = BTreeMap::from([(1, value.clone()), (2, other), (3, value.clone())]);
    let eligible = peers_holding(&hints, &value);
    assert_eq!(eligible, BTreeSet::from([1, 3]));
    assert!(!eligible.contains(&4), "a signer missing Prepare must receive a full Commit immediately");
    assert!(peers_holding(&hints, &Proposal { parent: [7; 32], ..value }).is_empty());
}

#[cfg(test)]
#[test]
fn compact_publication_preserves_the_certificate_and_negotiates_separately() {
    let value = Proposal { genesis: [1;32], parent: [2;32], height: 48, hash: [3;32] };
    let prepared = Prepared { view: 7, value: value.clone(), votes: vec![] };
    let cert = Certificate { prepared, commits: vec![] };
    let candidate = Candidate { value, body: vec![4; 1000] };
    let full = Message::Publish(candidate.clone(), cert.clone()).encode();
    let compact = Message::PublishStored(cert.clone()).encode();
    assert_eq!(full[0], 3);
    assert_eq!(compact[0], 6);
    assert!(compact.len() < full.len());
    let Message::PublishStored(recovered) = driver::decode_wire::<Message>(&compact).unwrap() else { panic!() };
    assert_eq!(Message::Publish(candidate, recovered).encode(), full);
    let old: ProtocolName = "/genesis/silt/checkpoint/1".into();
    let publish = compact_protocol_name(&old);
    assert_ne!(publish, old);
    assert!(needs_full_body(&(Response::NeedBody.encode(), publish.clone()), &publish));
}

#[cfg(test)]
#[test]
fn compact_commit_restores_exact_request_or_asks_for_its_body() {
    let instance = Instance { genesis: [1; 32], anchor: [2; 32], height: 48 };
    let value = Proposal { genesis: instance.genesis, parent: instance.anchor, height: instance.height, hash: [3; 32] };
    let prepared = Prepared { view: 1 << 40, value: value.clone(), votes: vec![] };
    let body = vec![17; 1000];
    let full = Message::Ballot(Request::Commit { instance: instance.clone(),
        candidate: Candidate { value, body: body.clone() }, prepared: prepared.clone() }).encode();
    let compact = Message::CommitStored(instance.clone(), prepared.clone()).encode();
    assert!(compact.len() < full.len());
    assert_eq!(full[0], 0, "legacy ballot discriminant changed");
    assert!(restore_commit(instance.clone(), prepared.clone(), None).is_none());
    let Message::CommitStored(i, p) = driver::decode_wire::<Message>(&compact).unwrap() else { panic!() };
    let rebuilt = restore_commit(i, p, Some(body)).unwrap();
    assert_eq!(Message::Ballot(rebuilt).encode(), full);
    let old: ProtocolName = "/legacy".into();
    let new: ProtocolName = "/compact".into();
    assert!(needs_full_body(&(Response::NeedBody.encode(), new.clone()), &new));
    assert!(!needs_full_body(&(Response::NeedBody.encode(), old), &new));
    assert!(!needs_full_body(&(Response::Received.encode(), new.clone()), &new));
    let mut malformed = Response::NeedBody.encode();
    malformed.push(0);
    assert!(!needs_full_body(&(malformed, new.clone()), &new));
}

struct Round<'a> {
    host: &'a Host,
    compact_ballots: bool,
    body_hints: BTreeMap<PeerId, Proposal>,
    observers: BTreeSet<PeerId>,
}
impl PeerRound for Round<'_> {
    async fn exchange(&mut self, r: Request) -> Result<Vec<Reply>> {
        let exchange_started = recovery_trace::start(&r);
        let own = self.host.ballot_reply(&r).ok();
        let ctx = context(&self.host.current()?);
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
            && self.host.signed_payouts(self.host.verifier.client.info().finalized_hash)?;
        if seen.len() == ctx.members.len() || (!collect_commits && quorum(&seen)) {
            recovery_trace::exchange("quorum", &r, exchange_started, seen.len());
            return Ok(own.into_iter().collect());
        }
        // One absent or slow peer must not consume the entire coordinator view
        // after a distinct, authenticated quorum has already responded.
        let short = match (&r, self.compact_ballots) {
            (Request::Prepare { .. }, true) =>
                PoolPrepare::packet(&r, |xt| self.host.pool.hash_of(xt), |parent| self.host.certified_payout(parent)),
            (Request::Commit { instance, prepared, .. }, true) =>
                Some(Message::CommitStored(instance.clone(), prepared.clone())),
            _ => None,
        };
        // A peer that has not acknowledged this Prepare needs the full Commit
        // on the first flight. Quorum may end collection before it can ask again.
        let recipients = match &short {
            Some(Message::CommitStored(_, prepared)) => Some(peers_holding(&self.body_hints, &prepared.value)),
            _ => None,
        };
        let mut reported_quorum = false;
        let all = self.host
            .responses(Message::Ballot(r.clone()), short, recipients.as_ref(), |reply| {
                if let Some((peer, Response::Ballot(reply))) = reply {
                    if let Some(account) = observe_reply(&mut self.body_hints, peer, &ctx, &r, reply) {
                        seen.insert(account);
                    }
                } else if let Some((peer, Response::Observer)) = reply {
                    self.observers.insert(peer);
                }
                let progress = if seen.len() == ctx.members.len() || (!collect_commits && quorum(&seen)) {
                    Replies::Complete
                } else if quorum(&seen) {
                    Replies::Quorum
                } else {
                    Replies::Waiting
                };
                if !reported_quorum && !matches!(progress, Replies::Waiting) {
                    recovery_trace::exchange("quorum", &r, exchange_started, seen.len());
                    reported_quorum = true;
                }
                progress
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
        if let Ok(c) = self.host.recover(p) {
            return Ok(c);
        }
        for (_, r) in self.host.broadcast(Message::Recover(p.clone())).await? {
            if let Response::Body(c) = r {
                if c.value == *p
                    && self.host.verifier
                        .validate_candidate(&c, &self.host.current()?, false)
                        .is_ok()
                {
                    return Ok(c);
                }
            }
        }
        Err("prepared block unavailable".into())
    }
}

async fn step(host: &Arc<Host>) -> Result<()> {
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
            view = host.relay_retry_wish(v, &ctx, view, wish).await?;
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
    recovery_trace::active_view(&ctx.instance, view);
    if ctx.leader(view)? == v.leader.account() {
        let start = Instant::now();
        let mut round = Round { host, compact_ballots: slot_floor.is_some(), body_hints: BTreeMap::new(), observers: BTreeSet::new() };
        let (cert, c) = if round.compact_ballots && view != 0 {
            let fresh = async {
                let promises_ms = start.elapsed().as_millis();
                let c = host.candidate(&b, slot_floor, Some(view)).await?;
                log::debug!(target: "silt::finality",
                            "Fresh retry height={} view={} promises_ms={} build_and_window_ms={} block_bytes={}",
                            ctx.instance.height, view, promises_ms, start.elapsed().as_millis() - promises_ms, c.body.len());
                Ok(c)
            };
            driver::certify_fresh(&ctx, view, &v.leader, fresh, &mut round).await?
        } else {
            let proposal = host.candidate(&b, slot_floor, None).await?;
            driver::certify(&ctx, view, &v.leader, proposal, &mut round).await?
        };
        host.accept(c.clone(), cert.clone(), host.network.local_peer_id(), "local")?;
        recovery_trace::certified(ctx.instance.height, view, c.value.hash, start);
        if slot_floor.is_some() {
            // This certificate has already passed both voting phases and the
            // import verifier. The very next height may select this same
            // proposer. Receivers can also request a missed proof on catch-up.
            let peers = host.dispatch_publication(c, cert, &round.body_hints, &round.observers).await?;
            log::debug!(target: "silt::finality", "Queued certified height={} view={} peers={} elapsed_ms={}",
                        ctx.instance.height, view, peers, start.elapsed().as_millis());
        } else {
            host.broadcast(Message::Publish(c, cert)).await?;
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
    pub compact_protocol: ProtocolName,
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
    if voter.is_some() {
        log::debug!(target: "silt::recovery", "event=wish_reply_trace_ready unix_us={}",
            SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_micros());
    }
    let retained = Retained::new(p.verifier.client.clone());
    let host = Arc::new(Host {
        retained,
        observer_commit: Mutex::new(ObserverCommit::default()),
        observer_protocol: observer_protocol_name(&p.protocol),
        observer_proof_protocol: observer_proof_protocol_name(&p.protocol),
        verifier: p.verifier,
        pool: p.pool,
        network: p.network,
        sync: p.sync,
        max_blocks_per_request: p.max_blocks_per_request,
        protocol: p.protocol,
        compact_protocol: p.compact_protocol,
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
                if inbound.voter.is_none() && log::log_enabled!(target: "silt::recovery", log::Level::Debug) {
                    let published = match &message {
                        Ok(Message::Publish(_, cert)) => Some(("full", &cert.prepared.value)),
                        Ok(Message::PublishStored(cert)) => Some(("stored", &cert.prepared.value)),
                        Ok(Message::PublishFromCommit(short)) => Some(("cached_commit", &short.value)),
                        _ => None,
                    };
                    if let Some((path, value)) = published {
                        recovery_trace::delivery("observer_packet", path, value.height, H256(value.hash), &req.peer, req.payload.len());
                    }
                }
                #[cfg(feature = "localnet-delayed-commit")]
                let delayed = match &message {
                    Ok(Message::Ballot(Request::Commit { prepared, .. }) | Message::CommitStored(_, prepared)) => {
                        let height = prepared.value.height;
                        std::fs::read_to_string("/silt/delay-commit-heights").ok()
                            .filter(|file| file.lines().any(|row| row.trim().parse::<u64>() == Ok(height)))
                            .map(|_| height)
                    }
                    _ => None,
                };
                let result = message.and_then(|m| inbound.handle(m, req.peer));
                #[cfg(feature = "localnet-delayed-commit")]
                let delayed = delayed.filter(|_| matches!(&result, Ok(Response::Ballot(Reply::Vote(_)))));
                let result = result.map(|r| r.encode())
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
                if let Some(h) = delayed {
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
                        if observer.voter.is_none() && !b.mined &&
                            observer.verifier.slot_floor(H256(b.instance.anchor)).ok().flatten().is_some()
                        {
                            let _ = observer.pull_observer_tip(&b.instance, h).await;
                        } else if let Ok(replies) = observer.broadcast(Message::Proof(h)).await {
                            for (peer, reply) in replies {
                                if let Response::Proof(c, cert) = reply {
                                    if observer.voter.is_none() {
                                        recovery_trace::delivery("observer_pull_handled", "pull", c.value.height, H256(c.value.hash), &peer, 0);
                                    }
                                    if observer.accept(c, cert, peer, "pull").is_ok() {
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
