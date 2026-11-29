use super::{Action, Chain, Ext, OverlayedChanges, Result, State, VERSION};
use serde_json::{json, Value};

struct ElectionReadiness {
    validators: usize,
    backing: u64,
    required: u64,
    funded: bool,
}

impl Chain {
    fn election_heights(&self) -> impl Iterator<Item = u32> {
        [
            self.config
                .bootstrap_height
                .saturating_add(self.election_delay()),
            self.snapshot_height(),
        ]
        .into_iter()
        .filter(|height| *height > 0)
    }

    fn election_readiness(&self, validators: usize, backing: u64) -> ElectionReadiness {
        // Total native issuance is capped below 2^55 grains.
        let required = self.config.min_signing_stake.max(2 * backing / 3 + 1);
        ElectionReadiness {
            validators,
            backing,
            required,
            funded: validators >= self.config.min_signers as usize && backing >= required,
        }
    }

    fn frozen_election(&self, height: u32) -> Option<ElectionReadiness> {
        if let Ok(state) = self.state(height) {
            let members = &state.ledger.committee;
            return Some(self.election_readiness(
                members.len(),
                members.iter().map(|(_, weight)| weight).sum(),
            ));
        }
        let summary = self.summary(height).ok()?;
        let members = summary["committee"].as_array()?;
        Some(
            self.election_readiness(
                members.len(),
                members
                    .iter()
                    .map(|row| row["stake"].as_u64())
                    .sum::<Option<u64>>()?,
            ),
        )
    }

    fn projection(&self, next_height: u32) -> Result<Value> {
        let tip = self.states.last().expect("genesis");
        // Keep RPC polling from rerunning Phragmén on an unchanged tip.
        let (validators, backing) = tip
            .projected_election
            .get_or_init(|| {
                let mut overlay = OverlayedChanges::default();
                let mut ext = Ext::new(&mut overlay, &tip.trie, None, VERSION);
                sp_externalities::set_and_run_with_externalities(
                    &mut ext,
                    silt_runtime::projected_election,
                )
            })
            .clone()?;
        let e = self.election_readiness(validators, backing);
        Ok(json!({
            "asOfHeight":self.height(), "forElectionAt":next_height,
            "validators":e.validators, "backingGrains":e.backing,
            "requiredSigningGrains":e.required, "fullElectorateCanReachQuorum":e.funded,
        }))
    }

    fn underfunded_snapshot(&self) -> Option<u32> {
        self.election_heights()
            .find(|h| self.frozen_election(*h).is_some_and(|e| !e.funded))
    }

    // Local submission policy only. Historical incoming blocks and saved
    // journals still execute with the consensus rules of their own genesis.
    pub(super) fn check_local_staking(&self, action: &Action) -> Result<()> {
        if self.config.economy
            || (!self.config.bootstrap_ratification && !self.config.anchored_launch)
            || matches!(action, Action::Transfer { .. })
        {
            return Ok(());
        }
        if let Some(height) = self.underfunded_snapshot() {
            return Err(format!(
                "election at block {height} has insufficient elected stake or signers; later deposits cannot repair this branch"
            ));
        }
        if self.height() >= self.snapshot_height() {
            return Err(
                "local staking is closed after the final election in this fixed session".into(),
            );
        }
        Ok(())
    }

    // Only local authoring calls this. The candidate already includes all
    // pending transactions, coinbase maturities and the actual SDK election.
    pub(super) fn check_mining_election(&self, candidate: &State) -> Result<()> {
        // Under v6 a missed minimum height is an ordinary funding block.
        if self.config.anchored_launch {
            return Ok(());
        }
        let height = candidate.ledger.height;
        if !self.election_heights().any(|election| election == height) {
            return Ok(());
        }
        let members = &candidate.ledger.committee;
        let e = self.election_readiness(
            members.len(),
            members.iter().map(|(_, weight)| weight).sum(),
        );
        if e.funded {
            Ok(())
        } else {
            Err(format!(
                "waiting to mine election at block {height}: candidate has {} signers and {} grains; requires at least {} signers and {} grains",
                e.validators, e.backing, self.config.min_signers, e.required
            ))
        }
    }

    pub fn status_with_readiness(&self, guard_elections: bool) -> Result<Value> {
        let mut status = self.summary(self.height())?;
        let elections: Vec<_> = self
            .election_heights()
            .map(|height| {
                let election = self.frozen_election(height);
                json!({
                    "height":height,
                    "electedValidators":election.as_ref().map(|e| e.validators),
                    "electedBackingGrains":election.as_ref().map(|e| e.backing),
                    "requiredSigningGrains":election.as_ref().map(|e| e.required),
                    "fullElectorateCanReachQuorum":election.as_ref().map(|e| e.funded),
                })
            })
            .collect();
        let blocked = self.underfunded_snapshot();
        let next = self.election_heights().find(|h| *h > self.height());
        let projection = match (blocked, next) {
            (None, Some(h)) => self.projection(h)?,
            _ => Value::Null,
        };
        let state = if self.pos_active() {
            "handoffFinalized"
        } else if blocked.is_some() {
            "underfundedFrozenElection"
        } else if self.config.anchored_launch && self.first_election_height().is_none() {
            "waitingForFundedElection"
        } else if self.height() < self.snapshot_height() {
            "electionsOpen"
        } else {
            "awaitingHandoffCertificate"
        };
        status["handoffReadiness"] = json!({
            "state":state,
            "localMiningGuardEnabled":guard_elections,
            "finalizedHeight":self.finalized(),
            "nextCheckpointHeight":(!self.pos_active()).then(|| self.next_slot().height),
            "blockedOnThisBranchAt":blocked,
            "minimumSigners":self.config.min_signers,
            "minimumSigningGrains":self.config.min_signing_stake,
            "elections":elections,
            "ifElectedNow":projection,
            "validatorReachability":"unknown"
        });
        Ok(status)
    }
}
