use super::*;
use std::cmp::Reverse;

// Difficulty is fixed by genesis. Each verified PoW seal contributes identical
// work. An equal-work tie selects the lower hash of the last *mined* block.
type Rank = (u32, Reverse<H256>);

#[derive(Clone, Encode, Decode)]
pub struct BootstrapWork {
    genesis: [u8; 32],
    election: H256,
    election_height: u32,
    pub(super) blocks: Vec<Envelope>,
}

impl BootstrapWork {
    pub fn from_blocks(
        genesis: [u8; 32],
        election_height: u32,
        election: H256,
        blocks: Vec<Envelope>,
    ) -> Self {
        Self {
            genesis,
            election,
            election_height,
            blocks,
        }
    }
    fn rank(&self) -> Rank {
        self.blocks
            .last()
            .map_or((self.election_height, Reverse(self.election)), |b| {
                (*b.header.number(), Reverse(b.header.hash()))
            })
    }
}

impl Chain {
    fn canonical_work_tip(&self) -> Option<(u32, H256)> {
        let boot = self.config.bootstrap_height;
        if !self.config.pow_bootstrap_recovery || self.height() < boot {
            return None;
        }
        let height = if self.pos_active() {
            self.config.pow_blocks
        } else {
            self.height()
        };
        Some((height, self.states[height as usize].header.hash()))
    }

    fn canonical_work(&self) -> Option<BootstrapWork> {
        let (height, _) = self.canonical_work_tip()?;
        let boot = self.config.bootstrap_height as usize;
        let blocks = self.blocks[boot..height as usize]
            .iter()
            .map(|b| Envelope {
                header: b.header.clone(),
                body: b.body.clone(),
                justification: vec![],
                checkpoint: None,
            })
            .collect();
        Some(BootstrapWork {
            genesis: self.genesis,
            election: self.states[boot].header.hash(),
            election_height: self.config.bootstrap_height,
            blocks,
        })
    }

    pub(super) fn strongest_work(&self) -> Option<BootstrapWork> {
        let (height, tip) = self.canonical_work_tip()?;
        if let Some(proof) = &self.retained_work {
            if proof.rank() > (height, Reverse(tip)) {
                return Some(proof.clone());
            }
        }
        self.canonical_work()
    }

    pub fn retained_work_hint(&self) -> Option<(u32, String)> {
        self.retained_work.as_ref().map(|proof| {
            let (height, Reverse(tip)) = proof.rank();
            (height, hex::encode(tip))
        })
    }

    pub fn retained_work_wire(&self) -> Result<String> {
        self.retained_work
            .as_ref()
            .map(|p| hex::encode(p.encode()))
            .ok_or("no detached bootstrap work".into())
    }
    pub fn work_after(&self, tip: H256, height: u32, parent: H256) -> Result<&[Envelope]> {
        let proof = self
            .retained_work
            .as_ref()
            .ok_or("no detached bootstrap work")?;
        if proof.rank().1 .0 != tip {
            return Err("detached mining tip changed".into());
        }
        let index = height
            .checked_sub(proof.election_height)
            .ok_or("height before election")? as usize;
        let hash = match index.checked_sub(1) {
            Some(i) => proof
                .blocks
                .get(i)
                .ok_or("unknown work height")?
                .header
                .hash(),
            None => proof.election,
        };
        if hash != parent {
            return Err("detached mining parent changed".into());
        }
        Ok(&proof.blocks[index..])
    }

    pub fn needs_bootstrap_work(&self, height: u32, tip: H256) -> bool {
        self.config.pow_bootstrap_recovery
            && self.canonical_work_tip().is_none_or(|(h, t)| {
                let best = self
                    .retained_work
                    .as_ref()
                    .map(BootstrapWork::rank)
                    .unwrap_or((h, Reverse(t)))
                    .max((h, Reverse(t)));
                (height, Reverse(tip)) > best
            })
    }

    // Execute against the exact election state, restoring canonical state on
    // every exit. Detached work never earns a balance or participates in votes.
    pub(super) fn verify_bootstrap_work(&mut self, proof: &BootstrapWork) -> Result<()> {
        let boot = self.config.bootstrap_height;
        if !self.config.pow_bootstrap_recovery
            || proof.genesis != self.genesis
            || proof.election_height != boot
            || self.state(boot)?.header.hash() != proof.election
        {
            return Err("work proof belongs to another bootstrap election".into());
        }
        let tail = self.blocks.split_off(boot as usize);
        let states = self.states.split_off(boot as usize + 1);
        let result = (|| {
            for block in &proof.blocks {
                if *block.header.number() != self.height() + 1
                    || block.checkpoint.is_some()
                    || !matches!(block.body, Payload::Pow { .. })
                {
                    return Err("work proof must contain consecutive mining blocks".into());
                }
                let state = self.verify(block)?;
                self.blocks.push(block.clone());
                self.states.push(state);
            }
            Ok(())
        })();
        self.blocks.truncate(boot as usize);
        self.states.truncate(boot as usize + 1);
        self.blocks.extend(tail);
        self.states.extend(states);
        result
    }

    // Called with a fully replayed candidate installed temporarily. Its PoS
    // height and certificates cannot add work to a competing election.
    pub(super) fn compare_election_work(
        &mut self,
        old: Option<BootstrapWork>,
        evidence: Option<BootstrapWork>,
        ratified: bool,
    ) -> Result<()> {
        if let Some(proof) = &evidence {
            if self.finalized() == 0 {
                return Err("detached work requires a certified bootstrap".into());
            }
            self.verify_bootstrap_work(proof)?;
        }
        let Some(canonical) = self.canonical_work() else {
            return if old.is_none() {
                Ok(())
            } else {
                Err("missing competing bootstrap election".into())
            };
        };
        let election = canonical.election;
        let canonical_rank = canonical.rank();
        let mut best = evidence.filter(|p| p.rank() > canonical_rank);
        let rank = best.as_ref().map_or(canonical_rank, BootstrapWork::rank);
        if let Some(prior) = old {
            if prior.election != election && prior.rank() >= rank && !ratified {
                return Err(NEEDS_RATIFICATION.into());
            }
            if prior.election == election && prior.rank() > rank {
                best = Some(prior);
            }
        }
        self.retained_work = best;
        Ok(())
    }

    pub fn learn_bootstrap_work(&mut self, proof: BootstrapWork) -> Result<()> {
        if self.finalized() == 0 {
            return Err("detached work requires a certified bootstrap".into());
        }
        let (height, Reverse(hash)) = proof.rank();
        if !self.needs_bootstrap_work(height, hash) {
            return Ok(());
        }
        self.verify_bootstrap_work(&proof)?;
        let prior = self.retained_work.replace(proof);
        if let Err(e) = self
            .store
            .save(self, self.blocks.len(), &[], &self.pending, true)
        {
            self.retained_work = prior;
            return Err(e);
        }
        Ok(())
    }
}

pub const NEEDS_RATIFICATION: &str = "competing election lacks superior verified mining work";

/// Both branches start immediately after the same hashed block. No balances
/// or rosters received from the peer enter the decision.
#[derive(Clone, Encode, Decode)]
pub struct RatificationRequest {
    pub statement: Ratification,
    common: u32,
    parent: H256,
    source_branch: Vec<Envelope>,
    target_branch: Vec<Envelope>,
}

impl Chain {
    pub fn ratification_committee(&self, statement: &Ratification) -> Result<Committee<'_>> {
        let boot = self.config.bootstrap_height;
        if !self.config.bootstrap_ratification
            || self.finalized() != 0
            || statement.source.genesis != self.genesis
            || statement.source.height != u64::from(boot + 2)
            || self.state(boot)?.header.hash().0 != statement.source.anchor
        {
            return Err("ratification does not apply to local provisional election".into());
        }
        Ok(self.committee_with(&self.state(boot)?.ledger.committee))
    }

    fn committee_with<'a>(&self, members: &'a [(Account, u64)]) -> Committee<'a> {
        Committee {
            equal_votes: false,
            members,
            min_signers: self.config.min_signers,
            min_stake: self.config.min_signing_stake,
        }
    }

    pub(super) fn ratification_statement(
        &self,
        common: u32,
        suffix: &[Envelope],
    ) -> Result<Ratification> {
        let boot = self.config.bootstrap_height;
        if !self.config.bootstrap_ratification || self.finalized() != 0 || common >= boot {
            return Err("ratification requires two distinct provisional election histories".into());
        }
        let election_idx = (boot - common - 1) as usize;
        let election = suffix
            .get(election_idx)
            .ok_or("missing candidate election")?;
        let first = suffix
            .get(election_idx + 2)
            .ok_or("missing first certified block")?;
        let target = self.proposal(&first.header);
        let source = self.state(boot)?.header.hash();
        if *election.header.number() != boot
            || first.checkpoint.as_ref().map(|c| &c.prepared.value) != Some(&target)
            || *first.header.number() != boot + 2
            || election.header.hash() == source
        {
            return Err("candidate does not identify a distinct certified first election".into());
        }
        Ok(Ratification {
            source: Instance {
                genesis: self.genesis,
                anchor: source.0,
                height: u64::from(boot + 2),
            },
            target_anchor: election.header.hash().0,
            target,
        })
    }

    pub fn ratification_request(
        &self,
        common: u32,
        suffix: &[Envelope],
    ) -> Result<RatificationRequest> {
        let statement = self.ratification_statement(common, suffix)?;
        let boot = self.config.bootstrap_height as usize;
        let parent = self.state(common)?.header.hash();
        Ok(RatificationRequest {
            statement,
            parent,
            common,
            source_branch: self.blocks[common as usize..boot].to_vec(),
            target_branch: suffix[..boot + 2 - common as usize].to_vec(),
        })
    }

    // Replay signed transactions, seals, headers and any attached certificates.
    // This is a read-only operation even for an invalid branch and never invokes save.
    fn inspect_ratification_branch<T>(
        &mut self,
        common: u32,
        branch: &[Envelope],
        inspect: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<T> {
        let blocks = self.blocks.split_off(common as usize);
        let states = self.states.split_off(common as usize + 1);
        let result = (|| {
            for block in branch {
                if *block.header.number() != self.height() + 1
                    || !matches!(block.body, Payload::Pow { .. })
                {
                    return Err("nonconsecutive or nonmining bootstrap evidence".into());
                }
                let state = self.verify(block)?;
                self.blocks.push(block.clone());
                self.states.push(state);
            }
            inspect(self)
        })();
        self.blocks.truncate(common as usize);
        self.states.truncate(common as usize + 1);
        self.blocks.extend(blocks);
        self.states.extend(states);
        result
    }

    pub fn ratification_vote(
        &mut self,
        req: &RatificationRequest,
        signer: &Signer,
    ) -> Result<Vote> {
        let boot = self.config.bootstrap_height;
        let statement = &req.statement;
        if !self.config.bootstrap_ratification
            || req.common >= boot
            || statement.source.genesis != self.genesis
            || statement.target.genesis != self.genesis
            || statement.source.anchor == statement.target_anchor
            || statement.source.height != u64::from(boot + 2)
            || statement.target.height != statement.source.height
            || req.source_branch.len() != (boot - req.common) as usize
            || req.target_branch.len() != (boot + 2 - req.common) as usize
            || self.state(req.common)?.header.hash() != req.parent
        {
            return Err("invalid bootstrap ratification branches or domain".into());
        }
        let local_election = self.state(boot)?.header.hash().0;
        let already_final_target = self.finalized() >= boot + 2
            && local_election == statement.target_anchor
            && self.state(boot + 2)?.header.hash().0 == statement.target.hash;
        if !already_final_target
            && (self.finalized() != 0 || local_election != statement.source.anchor)
        {
            return Err(
                "validator follows neither the provisional source nor the finalized target".into(),
            );
        }
        let source_members =
            self.inspect_ratification_branch(req.common, &req.source_branch, |c| {
                if c.state(boot)?.header.hash().0 != statement.source.anchor {
                    return Err("wrong source election in ratification evidence".into());
                }
                Ok(c.state(boot)?.ledger.committee.clone())
            })?;
        let source = self.committee_with(&source_members);
        if !source
            .members
            .iter()
            .any(|(id, stake)| *id == signer.account() && *stake > 0)
        {
            return Err("key not elected on ratification source".into());
        }
        let target_cert = req
            .target_branch
            .last()
            .and_then(|b| b.checkpoint.as_ref())
            .ok_or("missing target commit certificate")?;
        let (target_members, committers) =
            self.inspect_ratification_branch(req.common, &req.target_branch, |c| {
                if c.state(boot)?.header.hash().0 != statement.target_anchor
                    || c.finalized() != boot + 2
                    || c.proposal(&c.state(boot + 2)?.header) != statement.target
                {
                    return Err("wrong finalized target in ratification evidence".into());
                }
                let members = c.state(boot)?.ledger.committee.clone();
                let inst = Instance {
                    genesis: c.genesis,
                    anchor: statement.target_anchor,
                    height: statement.source.height,
                };
                let voters =
                    checkpoint::check_commit(&inst, target_cert, &c.committee_with(&members))?;
                Ok((members, voters))
            })?;
        if !already_final_target {
            checkpoint::check_ratification_overlap(&committers, &source)?;
        }
        signer.ratify_bootstrap(
            &self.votes_dir(),
            statement,
            &source,
            target_cert,
            &self.committee_with(&target_members),
        )
    }
}
