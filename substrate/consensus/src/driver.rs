//! Coordinator and durable voter for the SDK host's elected checkpoints.
//! A node obtains Context from executed chain state. Candidate bodies are opaque
//! to the ballot protocol; the host validates them against that state before voting.
mod clock;
use crate::{
    checkpoint::{
        self, Certificate, Committee, CompactNewView, Instance, NewView, Prepared, Promise, Wish,
    },
    Account, Proposal, Signer, Vote,
};
pub use clock::ViewClock;
use codec::{Decode, DecodeAll, Encode};
use std::{collections::BTreeSet, future::Future, path::PathBuf};

pub type Result<T> = std::result::Result<T, String>;
pub const MAX_WIRE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub equal_votes: bool,
    pub instance: Instance,
    pub members: Vec<(Account, u64)>,
    pub min_signers: u32,
    pub min_stake: u64,
}

impl Context {
    fn checked_wish(&self, wish: &Wish) -> Result<(Account, u64)> {
        let signer = checkpoint::check_wish(&self.instance, wish, &self.committee())?;
        Ok((signer, wish.view))
    }

    /// Rotate the coordinator by height and on a quorum-authorized retry. The
    /// proposer has no authority to finalize independently of the elected voters.
    pub fn leader(&self, view: u64) -> Result<Account> {
        let seats = self.members.len() as u64;
        if seats == 0 {
            return Err("empty elected committee".into());
        }
        let round = if view == 0 {
            0
        } else {
            view.checked_sub(checkpoint::FIRST_LOGICAL_VIEW)
                .ok_or("invalid logical view")?
                + 1
        };
        Ok(checkpoint::retry_leader(
            self.instance.height % seats + round % seats,
            &self.committee(),
        )?)
    }

    pub fn committee(&self) -> Committee<'_> {
        Committee {
            equal_votes: self.equal_votes,
            members: &self.members,
            min_signers: self.min_signers,
            min_stake: self.min_stake,
        }
    }
}

#[derive(Clone, Debug, Encode, Decode)]
pub struct Candidate {
    pub value: Proposal,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, Encode, Decode)]
pub enum Request {
    Wish(Instance, Wish),
    Promise(Instance, u64),
    Prepare {
        instance: Instance,
        view: u64,
        candidate: Candidate,
        proof: CompactNewView,
        leader: Vote,
    },
    Commit {
        instance: Instance,
        candidate: Candidate,
        prepared: Prepared,
    },
}

#[derive(Clone, Debug, Encode, Decode)]
pub enum Reply {
    Wish(Option<Wish>),
    Promise(Promise),
    Vote(Vote),
}

pub fn decode_wire<T: DecodeAll>(bytes: &[u8]) -> Result<T> {
    if bytes.len() > MAX_WIRE_BYTES {
        return Err("ballot exceeds transport limit".into());
    }
    T::decode_all(&mut &bytes[..]).map_err(|_| "invalid SCALE ballot".into())
}

pub struct Replica {
    signer: Signer,
    dir: PathBuf,
    clock: Option<ViewClock>,
}

impl Replica {
    pub fn new(signer: Signer, directory: PathBuf) -> Result<Self> {
        if !directory.is_dir() {
            return Err("voting journal directory is unavailable".into());
        }
        Ok(Self {
            signer,
            dir: directory,
            clock: None,
        })
    }

    pub fn account(&self) -> Account {
        self.signer.account()
    }

    pub fn journal_digest(&self, instance: &Instance) -> Result<[u8; 32]> {
        self.signer.checkpoint_journal_digest(&self.dir, instance)
    }

    fn advance(&mut self, ctx: &Context, verified_wish: Option<(Account, u64)>) -> Result<&ViewClock> {
        if !ctx
            .members
            .iter()
            .any(|&(id, weight)| id == self.account() && weight > 0)
        {
            return Err("key is outside the elected committee".into());
        }
        let inst = &ctx.instance;
        let floor = self.signer.promised_view(&self.dir, inst)?.unwrap_or(0);
        let clock =
            ViewClock::current(&mut self.clock, inst, floor, Some(&self.signer), &self.dir)?;
        if let Some((who, view)) = verified_wish {
            clock.record(who, view);
        }
        clock.tick(&self.dir, &self.signer, &ctx.committee())?;
        Ok(clock)
    }

    /// Call at each scheduler tick and rebroadcast the local wish even after restart.
    pub fn tick(&mut self, ctx: &Context) -> Result<(u64, Option<Wish>)> {
        let clock = self.advance(ctx, None)?;
        Ok((clock.view, clock.own.clone()))
    }

    /// Process a verified peer's returned wish even when it arrives between scheduler ticks.
    pub fn receive_wish(&mut self, ctx: &Context, wish: &Wish) -> Result<()> {
        self.advance(ctx, Some(ctx.checked_wish(wish)?))?;
        Ok(())
    }

    /// Only authenticated external replies enter the tally. Errors advancing
    /// the local signing journal still propagate to the caller.
    pub fn retry_view(&mut self, ctx: &Context, reply: Option<&Wish>) -> Result<u64> {
        let verified = reply.and_then(|wish| ctx.checked_wish(wish).ok());
        Ok(self.advance(ctx, verified)?.view)
    }

    /// The callback checks the entire block and its parent, local slot/clock,
    /// authenticated launch anchor and availability. It persists the exact candidate
    /// body before the replica can release a signature. Its boolean selects first-view
    /// preference on a prepare; a certified lock can require a different valid branch.
    pub fn respond(
        &mut self,
        ctx: &Context,
        request: &Request,
        mut validate_and_store: impl FnMut(&Candidate, bool) -> Result<()>,
    ) -> Result<Reply> {
        let instance = match request {
            Request::Wish(i, _) | Request::Promise(i, _) => i,
            Request::Prepare { instance, .. } | Request::Commit { instance, .. } => instance,
        };
        if instance != &ctx.instance {
            return Err("inactive checkpoint instance".into());
        }
        let c = ctx.committee();
        match request {
            Request::Wish(_, wish) => {
                let verified = ctx.checked_wish(wish)?;
                Ok(Reply::Wish(self.advance(ctx, Some(verified))?.own.clone()))
            }
            Request::Promise(_, view) => {
                if *view < checkpoint::FIRST_LOGICAL_VIEW || self.advance(ctx, None)?.view != *view
                {
                    return Err("quorum has not entered the requested view".into());
                }
                Ok(Reply::Promise(
                    self.signer.promise(&self.dir, instance, *view)?,
                ))
            }
            Request::Prepare {
                view,
                candidate,
                proof,
                leader,
                ..
            } => {
                if self.advance(ctx, None)?.view > *view
                    || (*view > 0 && *view < checkpoint::FIRST_LOGICAL_VIEW)
                {
                    return Err("ineligible prepare view".into());
                }
                checkpoint::check_elected_leader(
                    instance,
                    *view,
                    &candidate.value,
                    leader,
                    ctx.leader(*view)?,
                )?;
                if checkpoint::required_value(instance, *view, proof, &c)?
                    .is_some_and(|p| p != candidate.value)
                {
                    return Err("prepare differs from highest certified lock".into());
                }
                if self
                    .signer
                    .prepared_value(&self.dir, instance)?
                    .is_some_and(|(v, p)| v == *view && p != candidate.value)
                {
                    return Err("already prepared a different candidate in this view".into());
                }
                validate_and_store(candidate, *view == 0)?;
                Ok(Reply::Vote(self.signer.prepare(
                    &self.dir,
                    instance,
                    *view,
                    &candidate.value,
                    proof,
                    &c,
                )?))
            }
            Request::Commit {
                candidate,
                prepared,
                ..
            } => {
                let current = self.advance(ctx, None)?.view;
                if prepared.value != candidate.value
                    || prepared.view < current
                    || (prepared.view > 0 && prepared.view < checkpoint::FIRST_LOGICAL_VIEW)
                {
                    return Err("ineligible prepare certificate or candidate".into());
                }
                checkpoint::check_prepared(instance, prepared, &c)?;
                validate_and_store(candidate, false)?;
                Ok(Reply::Vote(
                    self.signer
                        .commit_checkpoint(&self.dir, instance, prepared, &c)?,
                ))
            }
        }
    }
}

/// Dispatch a request concurrently to the local replica and connected peers.
/// Network implementations bound outstanding calls and use request deadlines.
pub trait PeerRound {
    fn exchange(&mut self, request: Request) -> impl Future<Output = Result<Vec<Reply>>> + Send;
    /// Recheck recovered block bytes against the proposal before returning them.
    fn recover(&mut self, value: &Proposal) -> impl Future<Output = Result<Candidate>> + Send;
}

async fn quorum<T>(
    net: &mut impl PeerRound,
    req: Request,
    committee: &Committee<'_>,
    check: impl Fn(Reply) -> Option<(Account, T)>,
) -> Result<Vec<T>> {
    if req.encoded_size() > MAX_WIRE_BYTES {
        return Err("ballot exceeds transport limit".into());
    }
    // Commits also prove participation for the child's staking payout. Preserve
    // every verified, distinct response the transport collected for this round.
    let all_commits = matches!(&req, Request::Commit { .. });
    let mut seen = BTreeSet::new();
    let mut accepted = Vec::new();
    for (voter, item) in net.exchange(req).await?.into_iter().filter_map(check) {
        if seen.insert(voter) {
            accepted.push(item);
            if !all_commits
                && committee
                    .quorum(&seen.iter().copied().collect::<Vec<_>>())
                    .is_ok()
            {
                return Ok(accepted);
            }
        }
    }
    committee
        .quorum(&seen.into_iter().collect::<Vec<_>>())
        .map_err(|_| "elected quorum currently unavailable".to_owned())?;
    Ok(accepted)
}

/// Collect one prepare and one commit quorum. The caller installs the returned
/// certificate through the SDK's independent import/justification verifier.
pub async fn certify(
    ctx: &Context,
    view: u64,
    leader: &Signer,
    candidate: Candidate,
    network: &mut impl PeerRound,
) -> Result<(Certificate, Candidate)> {
    certify_with(ctx, view, leader, Some(candidate.value.clone()),
                 std::future::ready(Ok(candidate)), network).await
}

/// In a timed retry the next block's slot is chosen after the authenticated
/// promises arrive. A required lock bypasses fresh authoring entirely.
pub async fn certify_fresh(
    ctx: &Context,
    view: u64,
    leader: &Signer,
    build: impl Future<Output = Result<Candidate>>,
    network: &mut impl PeerRound,
) -> Result<(Certificate, Candidate)> {
    certify_with(ctx, view, leader, None, build, network).await
}

async fn certify_with(
    ctx: &Context,
    view: u64,
    leader: &Signer,
    available: Option<Proposal>,
    build: impl Future<Output = Result<Candidate>>,
    network: &mut impl PeerRound,
) -> Result<(Certificate, Candidate)> {
    let inst = &ctx.instance;
    let c = ctx.committee();
    if ctx.leader(view)? != leader.account() || (view != 0 && view < checkpoint::FIRST_LOGICAL_VIEW)
    {
        return Err("waiting for the elected view leader".into());
    }
    let promises = if view == 0 {
        vec![]
    } else {
        quorum(network, Request::Promise(inst.clone(), view), &c, |reply| {
            if let Reply::Promise(p) = reply {
                Some((checkpoint::check_promise(inst, view, &p, &c).ok()?, p))
            } else {
                None
            }
        })
        .await?
    };
    let proof = CompactNewView::from_promises(NewView { promises })?;
    let candidate = match checkpoint::required_value(inst, view, &proof, &c)? {
        Some(required) if available.as_ref() != Some(&required) => {
            let recovered = network.recover(&required).await?;
            if recovered.value != required {
                return Err("recovered the wrong prepared block".into());
            }
            recovered
        }
        _ => build.await?,
    };
    let value = &candidate.value;
    let prepare = Request::Prepare {
        instance: inst.clone(),
        view,
        candidate: candidate.clone(),
        proof,
        leader: leader.endorse_view(inst, view, value),
    };
    let votes = quorum(network, prepare, &c, |reply| {
        if let Reply::Vote(v) = reply {
            Some((
                checkpoint::check_prepare_vote(inst, view, value, &v, &c).ok()?,
                v,
            ))
        } else {
            None
        }
    })
    .await?;
    let prepared = Prepared {
        view,
        value: value.clone(),
        votes,
    };
    checkpoint::check_prepared(inst, &prepared, &c)?;
    let commit = Request::Commit {
        instance: inst.clone(),
        candidate: candidate.clone(),
        prepared: prepared.clone(),
    };
    let commits = quorum(network, commit, &c, |reply| {
        if let Reply::Vote(v) = reply {
            Some((
                checkpoint::check_commit_vote(inst, view, value, &v, &c).ok()?,
                v,
            ))
        } else {
            None
        }
    })
    .await?;
    let cert = Certificate { prepared, commits };
    checkpoint::check_commit(inst, &cert, &c)?;
    Ok((cert, candidate))
}

#[cfg(test)]
mod tests;
