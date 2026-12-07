//! Network voting for the current checkpoint. The chain state determines
//! both the block being certified and the committee authorized to certify it.
use crate::{
    chain::{Envelope, Result},
    decode, http, lock, Node, Shared,
};
use codec::{Decode, Encode};
use serde_json::{json, Value};
use silt_consensus::{
    checkpoint::{self, Certificate, Committee, Instance, NewView, Prepared, Promise},
    Account, Proposal, Vote,
};
use std::collections::BTreeSet;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod pacemaker;
pub use pacemaker::BallotClock;

const VIEW_SECONDS: u64 = 6;

fn diagnostic_clock_seconds() -> Result<u64> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    #[cfg(feature = "localnet-clock-test")]
    let seconds = seconds
        .checked_add_signed(test_clock_offset()?)
        .ok_or("invalid test clock time")?;
    Ok(seconds)
}

#[cfg(feature = "localnet-clock-test")]
fn test_clock_offset() -> Result<i64> {
    match std::env::var("SILT_LOCALNET_TEST_CLOCK_OFFSET_SECONDS") {
        Ok(value) => value
            .parse()
            .map_err(|_| "invalid localnet test clock offset".into()),
        Err(std::env::VarError::NotPresent) => Ok(0),
        Err(e) => Err(e.to_string()),
    }
}

// A local clock correction never reopens an older round of this ballot.
// Other keys and later checkpoints have independent journals.
fn journal_view(
    chain: &crate::chain::Chain,
    signer: Option<&silt_consensus::Signer>,
    instance: &Instance,
) -> Result<Option<u64>> {
    match signer {
        Some(key) if chain.bootstrap_ballot() => {
            key.bootstrap_promised_view(&chain.votes_dir(), instance)
        }
        Some(key) => key.promised_view(&chain.votes_dir(), instance),
        None => Ok(None),
    }
}

#[derive(Encode, Decode)]
pub enum Request {
    Promise(Instance, u64),
    Prepare {
        instance: Instance,
        view: u64,
        value: Proposal,
        proof: NewView,
        leader: Option<Vote>,
        branch: Vec<Envelope>,
    },
    Commit {
        instance: Instance,
        prepared: Prepared,
        branch: Vec<Envelope>,
    },
    // Appended so legacy requests retain their SCALE discriminants.
    CompactPrepare {
        instance: Instance,
        view: u64,
        value: Proposal,
        proof: checkpoint::CompactNewView,
        leader: Option<Vote>,
        branch: Vec<Envelope>,
    },
    ExchangeWish {
        instance: Instance,
        wish: checkpoint::Wish,
    },
}

impl Request {
    fn fit_transport(self) -> Result<Self> {
        if self.encoded_size() <= http::MAX_BODY {
            return Ok(self);
        }
        if let Self::Prepare {
            instance,
            view,
            value,
            proof,
            leader,
            branch,
        } = self
        {
            let compact = Self::CompactPrepare {
                instance,
                view,
                value,
                proof: checkpoint::CompactNewView::from_promises(proof)?,
                leader,
                branch,
            };
            if compact.encoded_size() <= http::MAX_BODY {
                return Ok(compact);
            }
        }
        Err("checkpoint message exceeds peer transport limit".into())
    }
}

pub fn status(node: &Node) -> Result<Value> {
    let chain = &node.chain;
    let active_instance = chain.instance().ok();
    let prepared = match (&node.signer, &active_instance) {
        (Some(key), Some(i)) if chain.bootstrap_ballot() => {
            key.bootstrap_prepared_value(&chain.votes_dir(), i)?
        }
        (Some(key), Some(i)) => key.prepared_value(&chain.votes_dir(), i)?,
        _ => None,
    };
    let floor = active_instance
        .as_ref()
        .map(|i| journal_view(chain, node.signer.as_ref(), i))
        .transpose()?
        .flatten();
    let clock = node
        .checkpoint_started
        .as_ref()
        .filter(|c| Some(&c.instance) == active_instance.as_ref());
    let wall = diagnostic_clock_seconds().ok();
    let committed = if chain.pos_active() {
        chain.summary(chain.terminal_height() + 1)?["checkpointView"].clone()
    } else {
        Value::Null
    };
    Ok(json!({"snapshotHeight":chain.snapshot_height(),
        "wallClockSeconds":wall, "clockView":wall.map(|s| s / VIEW_SECONDS + 1), "viewSeconds":VIEW_SECONDS, "journalView":floor, "retryView":clock.map_or(0, |c| c.view),
        "wishedView":clock.and_then(|c| c.own.as_ref().map(|w| w.view)), "retryMode":"signedStakeWishes",
        "snapshotHash":chain.header(chain.snapshot_height()).map(|h|hex::encode(h.hash())),
        "voteHeight":active_instance.as_ref().map(|i|i.height),
        "anchorHash":active_instance.map(|i|hex::encode(i.anchor)), "terminalHeight":chain.terminal_height(),
        "candidate":chain.header(chain.terminal_height()).map(|h|hex::encode(h.hash())),
        "finalized":chain.finalized() > 0, "finalizedHeight":chain.finalized(), "handoffFinalized":chain.pos_active(),
        "prepared":prepared.map(|(view,p)|json!({"view":view,"height":p.height,"hash":hex::encode(p.hash),
            "parent":hex::encode(p.parent),"checkpoint":hex::encode(p.parent),"child":hex::encode(p.hash)})),
        "committedView":committed}))
}

pub fn respond(node: &mut Node, request: &Request) -> Result<Value> {
    let chain = &mut node.chain;
    if chain.observer_only() {
        return Err("an assisted observer cannot sign consensus ballots".into());
    }
    chain.check_signing_floor()?;
    let inst = chain.instance()?;
    let dir = chain.votes_dir();
    let signer = node
        .signer
        .as_ref()
        .ok_or("observer has no checkpoint key")?;
    if u64::from(chain.height()) < inst.height.min(u64::from(chain.terminal_height()))
        || (chain.pos_active() && !chain.transaction_pos())
        || !chain
            .electorate()?
            .members
            .iter()
            .any(|(id, _)| *id == signer.account())
    {
        return Err("checkpoint voting is closed or key is unelected".into());
    }
    let encode = |bytes: Vec<u8>| Ok(json!(hex::encode(bytes)));
    match request {
        Request::ExchangeWish { instance, wish } => {
            if instance != &inst {
                return Err("unknown wish instance".into());
            }
            let floor = journal_view(chain, Some(signer), &inst)?.unwrap_or(0);
            let clock = BallotClock::current(
                &mut node.checkpoint_started,
                &inst,
                floor,
                Some(signer),
                &dir,
            )?;
            let committee = chain.electorate()?;
            clock.receive(wish, &committee)?;
            clock.tick(&dir, signer, &committee)?;
            match &clock.own {
                Some(wish) => encode(wish.encode()),
                None => Ok(Value::Null),
            }
        }
        Request::Promise(i, view) => {
            if &inst != i || *view < checkpoint::FIRST_LOGICAL_VIEW {
                return Err("outside active logical checkpoint retry".into());
            }
            let floor = journal_view(chain, Some(signer), &inst)?.unwrap_or(0);
            let clock = BallotClock::current(
                &mut node.checkpoint_started,
                &inst,
                floor,
                Some(signer),
                &dir,
            )?;
            clock.tick(&dir, signer, &chain.electorate()?)?;
            if *view != clock.view {
                return Err("waiting for stake to enter checkpoint view".into());
            }
            let promise = if chain.bootstrap_ballot() {
                signer.bootstrap_promise(&dir, &inst, *view)?
            } else {
                signer.promise(&dir, &inst, *view)?
            };
            encode(promise.encode())
        }
        Request::Prepare {
            instance,
            view,
            value,
            leader,
            branch,
            ..
        }
        | Request::CompactPrepare {
            instance,
            view,
            value,
            leader,
            branch,
            ..
        } => {
            let proof = match request {
                Request::Prepare { proof, .. } => checkpoint::ViewProof::Legacy(proof),
                Request::CompactPrepare { proof, .. } => checkpoint::ViewProof::Compact(proof),
                _ => unreachable!("matched prepare"),
            };
            if &inst != instance {
                return Err("unknown checkpoint instance".into());
            }
            // A remote coordinator cannot make honest voters sign an unlimited
            // sequence of empty subsidy blocks by bypassing the local timer.
            if chain.transaction_pos() && node.last_block.elapsed() < node.proposal_interval {
                return Err("waiting for the next local PoS proposal interval".into());
            }
            // A signed quorum of promises is self-authenticating even when
            // the receiver has missed wishes. The signer still enforces its
            // durable view floor and every lock in the supplied proof.
            if node
                .checkpoint_started
                .as_ref()
                .is_some_and(|c| c.instance == inst && c.view > *view)
            {
                return Err("checkpoint prepare precedes active logical view".into());
            }
            if *view == 0 {
                if leader.is_some() || !chain.prefers_initial(value, branch)? {
                    return Err("different initial checkpoint choice".into());
                }
            } else {
                checkpoint::check_leader(
                    &inst,
                    *view,
                    value,
                    leader.as_ref().ok_or("missing leader")?,
                    &chain.electorate()?,
                )?;
            }
            chain.check_value(value, branch)?;
            let electorate = chain.electorate()?;
            let vote = if chain.bootstrap_ballot() {
                signer.bootstrap_prepare(&dir, &inst, *view, value, proof, &electorate)?
            } else {
                signer.prepare(&dir, &inst, *view, value, proof, &electorate)?
            };
            // Archive only a choice this signer can actually prepare. The vote
            // stays local until its complete body has reached durable storage.
            chain.remember_branch(&chain.branch_key(value), branch)?;
            encode(vote.encode())
        }
        Request::Commit {
            instance,
            prepared,
            branch,
        } => {
            if &inst != instance {
                return Err("unknown checkpoint instance".into());
            }
            checkpoint::check_prepared(&inst, prepared, &chain.electorate()?)?;
            chain.check_value(&prepared.value, branch)?;
            chain.remember_branch(&chain.branch_key(&prepared.value), branch)?;
            let electorate = chain.electorate()?;
            let commit = if chain.bootstrap_ballot() && chain.config.bootstrap_ratification {
                signer.ratifiable_bootstrap_commit(&dir, &inst, prepared, &electorate)?
            } else if chain.bootstrap_ballot() {
                signer.bootstrap_commit_checkpoint(&dir, &inst, prepared, &electorate)?
            } else {
                signer.commit_checkpoint(&dir, &inst, prepared, &electorate)?
            };
            encode(commit.encode())
        }
    }
}

// Peers include other candidates, observers and sleeping nodes. Only distinct
// authenticated members of the frozen electorate can enter any quorum.
fn collect<T: codec::DecodeAll>(
    shared: &Shared,
    peers: &[http::Peer],
    request: &Request,
    committee: &Committee<'_>,
    verify: impl Fn(&T) -> std::result::Result<Account, &'static str>,
) -> Vec<T> {
    let own_reply = respond(&mut lock(shared), request);
    let bytes = request.encode();
    collect_replies(
        shared,
        peers,
        committee,
        own_reply,
        move |port| http::post(port, "/checkpoint/ballot", &bytes),
        verify,
    )
}

pub(super) fn collect_replies<T: codec::DecodeAll>(
    shared: &Shared,
    peers: &[http::Peer],
    committee: &Committee<'_>,
    own_reply: Result<Value>,
    fetch: impl Fn(http::Peer) -> Result<Value> + Send + Sync + 'static,
    verify: impl Fn(&T) -> std::result::Result<Account, &'static str>,
) -> Vec<T> {
    let peer_replies = std::iter::once_with(|| request_peers(shared, peers, fetch)).flatten();
    authenticated_quorum(
        committee,
        std::iter::once(own_reply).chain(peer_replies),
        verify,
    )
}

fn authenticated_quorum<T: codec::DecodeAll>(
    committee: &Committee<'_>,
    responses: impl IntoIterator<Item = Result<Value>>,
    verify: impl Fn(&T) -> std::result::Result<Account, &'static str>,
) -> Vec<T> {
    let mut replies = Vec::new();
    let mut seen = BTreeSet::new();
    for response in responses {
        if let Ok(item) = response.and_then(|v| decode::<T>(&v)) {
            if let Ok(who) = verify(&item) {
                if committee
                    .members
                    .iter()
                    .any(|(member, weight)| *member == who && *weight > 0)
                    && seen.insert(who)
                {
                    replies.push(item)
                }
            }
        }
        if committee
            .quorum(&seen.iter().copied().collect::<Vec<_>>())
            .is_ok()
        {
            break;
        }
    }
    replies
}

// Limit outstanding asynchronous checkpoint reads to one per configured peer,
// even when an earlier quorum returned while a slow peer was still answering.
fn request_peers(
    shared: &Shared,
    peers: &[http::Peer],
    fetch: impl Fn(http::Peer) -> Result<Value> + Send + Sync + 'static,
) -> mpsc::Receiver<Result<Value>> {
    let fetch = Arc::new(fetch);
    let (send, receive) = mpsc::channel();
    for &port in peers {
        if !lock(shared).pending_checkpoint_reads.insert(port) {
            continue;
        }
        let node = Arc::clone(shared);
        let fetch = Arc::clone(&fetch);
        let send = send.clone();
        thread::spawn(move || {
            let answer = fetch(port);
            lock(&node).pending_checkpoint_reads.remove(&port);
            let _ = send.send(answer);
        });
    }
    receive
}

fn obtain_branch(shared: &Shared, peers: &[http::Peer], value: &Proposal) -> Result<Vec<Envelope>> {
    let key = lock(shared).chain.branch_key(value);
    if let Ok(b) = lock(shared).chain.branch(&key) {
        return Ok(b);
    }
    let path = format!("/checkpoint/branch/{}", hex::encode(key));
    for reply in request_peers(shared, peers, move |peer| http::get(peer, &path)) {
        if let Ok(b) = reply.and_then(|v| decode::<Vec<Envelope>>(&v)) {
            if lock(shared).chain.check_value(value, &b).is_ok() {
                return Ok(b);
            }
        }
    }
    Err("required prepared block data unavailable".into())
}

pub fn drive(shared: &Shared, peers: &[http::Peer]) -> Result<()> {
    let (inst, members, min_signers, min_stake, view, mut value, proposed, me, wish, send_to, wait) = {
        let mut n = lock(shared);
        if n.paused {
            return Ok(());
        }
        n.chain.check_signing_floor()?;
        let (candidate, proposed) = n.chain.ballot_proposal()?;
        let inst = n.chain.instance()?;
        let n = &mut *n;
        let floor = journal_view(&n.chain, n.signer.as_ref(), &inst)?.unwrap_or(0);
        let c = n.chain.electorate()?;
        let signer = n
            .signer
            .as_ref()
            .filter(|s| c.members.iter().any(|m| m.0 == s.account()));
        let dir = n.chain.votes_dir();
        let clock = BallotClock::current(&mut n.checkpoint_started, &inst, floor, signer, &dir)?;
        if let Some(signer) = signer {
            clock.tick(&dir, signer, &c)?;
        }
        let wait = clock.view == 0 && (clock.own.is_some() || floor > 0);
        (
            inst,
            c.members.to_vec(),
            c.min_signers,
            c.min_stake,
            clock.view,
            candidate,
            proposed,
            signer.map(|s| s.account()),
            clock.own.clone(),
            clock.send_to(peers),
            wait,
        )
    };
    pacemaker::exchange(shared, &inst, wish, send_to);
    if wait {
        return Err("awaiting checkpoint view wishes".into());
    }
    let committee = Committee {
        equal_votes: false,
        members: &members,
        min_signers,
        min_stake,
    };
    let (proof, leader) = if view == 0 {
        (NewView { promises: vec![] }, None)
    } else {
        if Some(checkpoint::retry_leader(view, &committee)?) != me {
            return Err("awaiting scheduled checkpoint leader".into());
        }
        let promises: Vec<Promise> = collect(
            shared,
            peers,
            &Request::Promise(inst.clone(), view),
            &committee,
            |promise| checkpoint::check_promise(&inst, view, promise, &committee),
        );
        let nv = NewView { promises };
        if let Some(required) = checkpoint::required_value(&inst, view, &nv, &committee)? {
            value = required
        }
        let node = lock(shared);
        if node.paused
            || (node.chain.pos_active() && !node.chain.transaction_pos())
            || node.chain.instance()? != inst
        {
            return Err("checkpoint election changed while collecting promises".into());
        }
        let leader = node
            .signer
            .as_ref()
            .ok_or("missing leader key")?
            .endorse_view(&inst, view, &value);
        (nv, Some(leader))
    };
    let branch = match proposed {
        Some(candidate) if candidate.header.hash().0 == value.hash => vec![candidate],
        _ => obtain_branch(shared, peers, &value)?,
    };
    let req = Request::Prepare {
        instance: inst.clone(),
        view,
        value: value.clone(),
        proof,
        leader,
        branch: branch.clone(),
    }
    .fit_transport()?;
    let votes = collect(shared, peers, &req, &committee, |vote| {
        checkpoint::check_prepare_vote(&inst, view, &value, vote, &committee)
    });
    let prepared = Prepared {
        view,
        value: value.clone(),
        votes,
    };
    checkpoint::check_prepared(&inst, &prepared, &committee)?;
    let msg = Request::Commit {
        instance: inst.clone(),
        prepared: prepared.clone(),
        branch: branch.clone(),
    };
    let commits = collect(shared, peers, &msg, &committee, |vote| {
        checkpoint::check_commit_vote(&inst, view, &value, vote, &committee)
    });
    let cert = Certificate { prepared, commits };
    checkpoint::check_commit(&inst, &cert, &committee)?;
    let mut n = lock(shared);
    if n.paused {
        return Ok(());
    }
    n.chain.finish_checkpoint(cert, branch)?;
    if n.chain.pos_active() {
        n.last_block = Instant::now();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_collection_discards_unusable_replies_and_stops_at_the_quorum() {
        let members = [([1; 32], 1), ([2; 32], 1), ([3; 32], 1), ([4; 32], 1)];
        let committee = Committee {
            equal_votes: false,
            members: &members,
            min_signers: 1,
            min_stake: 0,
        };
        let response = |id: u8| Ok(json!(hex::encode(id.encode())));
        let answers = [
            Err("offline".into()),
            response(0),
            response(9),
            response(1),
            response(1),
            response(2),
            response(3),
        ]
        .into_iter()
        .chain(std::iter::once_with(|| {
            panic!("queried a straggler after quorum")
        }));
        let votes = authenticated_quorum(&committee, answers, |id: &u8| {
            if *id == 0 {
                Err("invalid signature")
            } else {
                Ok([*id; 32])
            }
        });
        assert_eq!(votes, [1, 2, 3]);
    }

    #[test]
    fn oversized_prepare_roundtrips_with_compact_wire_and_leaves_small_requests_compatible() {
        let inst = Instance {
            genesis: [1; 32],
            anchor: [2; 32],
            height: 22,
        };
        let p = Proposal {
            genesis: inst.genesis,
            parent: [3; 32],
            height: 22,
            hash: [4; 32],
        };
        let vote = Vote {
            public_key: vec![0; 1952],
            signature: vec![0; 3309],
        };
        let lock = Prepared {
            view: 1,
            value: p.clone(),
            votes: vec![vote.clone(); 43],
        };
        let req = |promises| Request::Prepare {
            instance: inst.clone(),
            view: 2,
            value: p.clone(),
            proof: NewView { promises },
            leader: Some(vote.clone()),
            branch: vec![],
        };
        let legacy = req(vec![]);
        let original = legacy.encode();
        assert_eq!(legacy.fit_transport().unwrap().encode(), original);
        let large = req(vec![
            Promise {
                locked: Some(lock),
                vote: vote.clone()
            };
            43
        ]);
        assert!(large.encoded_size() > http::MAX_BODY);
        let bytes = large.fit_transport().unwrap().encode();
        assert!(bytes.len() < http::MAX_BODY);
        assert!(matches!(
            Request::decode(&mut &bytes[..]).unwrap(),
            Request::CompactPrepare { .. }
        ));
    }
}
