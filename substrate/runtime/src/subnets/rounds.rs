//! Parallel assignments share the subnet's ordinary block allowance. Review votes
//! name the exact artifacts in roster order, and every positive row has equal voice.
use super::*;

type Roster<T> = BoundedVec<T, ConstU32<32>>;
pub type Jobs = Roster<(Account, Assignment)>;
pub type Scores = Roster<(Option<Digest48>, u16)>;
const ROW_UNITS: u64 = 1 << 32;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Round {
    pub id: u64,
    pub version: u32,
    pub terms: Digest48,
    pub submit_until: u32,
    pub review_until: u32,
    pub jobs: Jobs,
    pub outputs: Roster<Option<Output>>,
    pub weights: Roster<u64>,
    pub ballots: BoundedVec<(Account, bool), ConstU32<31>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct RoundSettlement {
    pub id: u64,
    pub version: u32,
    pub terms: Digest48,
    pub height: u32,
    pub verdict: Verdict,
    pub miners: Roster<(Account, u64)>,
    pub reviewers: BoundedVec<(Account, u64), ConstU32<31>>,
    pub owner_reward: u64,
    pub minted: u64,
}

#[frame_support::storage_alias]
type ParallelEnabled = StorageValue<SiltSubnets, bool, ValueQuery>;
#[frame_support::storage_alias]
type Rounds = StorageMap<SiltSubnets, Blake2_128Concat, AssetId, Round>;
#[frame_support::storage_alias]
type LastRound = StorageMap<SiltSubnets, Blake2_128Concat, AssetId, RoundSettlement>;

/// Genesis switch for chains using this version of the economic calls.
pub fn enable_parallel_work() {
    ParallelEnabled::put(true);
}
pub fn parallel_work_enabled() -> bool {
    ParallelEnabled::get()
}
pub fn round(id: &AssetId) -> Option<Round> {
    Rounds::get(id)
}
pub fn last_round(id: &AssetId) -> Option<RoundSettlement> {
    LastRound::get(id)
}
pub(super) fn is_open(id: &AssetId) -> bool {
    Rounds::contains_key(id)
}
pub(super) fn assigned(id: &AssetId, worker: &Account) -> bool {
    round(id).is_some_and(|r| r.jobs.binary_search_by_key(worker, |j| j.0).is_ok())
}
pub(super) fn paid_at(id: &AssetId, height: u32) -> bool {
    last_round(id).is_some_and(|r| r.verdict == Verdict::Accepted && r.height == height)
}

impl Round {
    fn bind(&self, version: u32, number: u64, terms: &Digest48) -> Result<(), String> {
        if self.id != number || self.version != version || &self.terms != terms {
            return Err("stale round number, terms or policy version".into());
        }
        Ok(())
    }
    fn submissions_frozen(&self, height: u32) -> bool {
        height > self.submit_until || self.outputs.iter().all(Option::is_some)
    }
}

/// Largest remainder. Equal residuals use canonical account order rotated by
/// previous issuance so a repeated one-grain tie alternates between workers.
fn distribute(pot: u64, weights: &[u64], cursor: u64) -> Vec<u64> {
    let total: u128 = weights.iter().copied().map(u128::from).sum();
    if total == 0 {
        return alloc::vec![0; weights.len()];
    }
    let mut out = Vec::with_capacity(weights.len());
    let mut ranked = Vec::with_capacity(weights.len());
    for (i, &weight) in weights.iter().enumerate() {
        let amount = u128::from(pot) * u128::from(weight);
        out.push((amount / total) as u64);
        let start = (cursor % weights.len() as u64) as usize;
        ranked.push((
            core::cmp::Reverse(amount % total),
            (i + weights.len() - start) % weights.len(),
            i,
        ));
    }
    ranked.sort_unstable();
    let remaining = pot - out.iter().sum::<u64>();
    for (_, _, i) in ranked.into_iter().take(remaining as usize) {
        out[i] += 1;
    }
    out
}

pub(super) fn apply(ctx: &WorkContext<'_>, call: &SubnetCall) -> Result<(), String> {
    if !parallel_work_enabled() {
        return Err("parallel work is unavailable on this chain".into());
    }
    match call {
        SubnetCall::OpenRound {
            id,
            version,
            submit_until,
            review_until,
            jobs,
        } => {
            let mut net = get(id).ok_or("unknown subnet")?;
            if matches!(net.rules.policy, Policy::Epoch { .. })
                || net.owner != *ctx.actor
                || net.version != *version
                || net.active.is_some()
                || is_open(id)
                || net
                    .last
                    .as_ref()
                    .is_some_and(|s| s.height == ctx.height && s.verdict == Verdict::Accepted)
                || paid_at(id, ctx.height)
            {
                return Err("unavailable round, owner or policy version".into());
            }
            let reviewed = matches!(net.rules.policy, Policy::Review { .. });
            if *submit_until <= ctx.height
                || review_until < submit_until
                || (review_until > submit_until) != reviewed
                || *review_until - ctx.height > 4096
            {
                return Err("invalid submission or review deadline".into());
            }
            if jobs.is_empty() || jobs.windows(2).any(|row| row[0].0 >= row[1].0) {
                return Err("round workers must be distinct and ordered by account".into());
            }
            for (worker, assignment) in jobs {
                if net.rules.policy.voters().contains(worker)
                    || (!matches!(net.rules.admission, Admission::Open) && !admitted(id, worker))
                {
                    return Err("ineligible round worker".into());
                }
                net.rules.policy.expected(assignment)?;
            }
            net.sequence = net
                .sequence
                .checked_add(1)
                .ok_or("task sequence exhausted")?;
            let terms = Sha384::new()
                .chain_update(b"silt-native/work-round/v1\0")
                .chain_update(
                    (
                        ctx.genesis,
                        id,
                        net.owner,
                        net.sequence,
                        net.version,
                        &net.rules,
                        submit_until,
                        review_until,
                        jobs,
                    )
                        .encode(),
                )
                .finalize();
            let work = Round {
                id: net.sequence,
                version: *version,
                terms: Digest48::truncate_from(terms.to_vec()),
                submit_until: *submit_until,
                review_until: *review_until,
                outputs: Roster::truncate_from(alloc::vec![None; jobs.len()]),
                weights: Roster::truncate_from(alloc::vec![0; jobs.len()]),
                jobs: jobs.clone(),
                ballots: Default::default(),
            };
            Rounds::insert(id, work);
            Networks::insert(id, net);
            Ok(())
        }
        SubnetCall::SubmitRound {
            id,
            version,
            round: number,
            terms,
            output,
        } => {
            let net = get(id).ok_or("unknown subnet")?;
            let mut work = round(id).ok_or("no active round")?;
            work.bind(*version, *number, terms)?;
            let i = work
                .jobs
                .binary_search_by_key(ctx.actor, |j| j.0)
                .map_err(|_| "worker not assigned")?;
            if ctx.height > work.submit_until || work.outputs[i].is_some() {
                return Err("submission closed or already recorded".into());
            }
            match (net.rules.policy.expected(&work.jobs[i].1)?, output) {
                (Some(expected), Output::Integer(got)) if expected == *got => work.weights[i] = 1,
                (None, Output::Artifact(digest)) if digest.len() == 48 => (),
                _ => return Err("incorrect round result".into()),
            }
            work.outputs[i] = Some(output.clone());
            Rounds::insert(id, work);
            Ok(())
        }
        SubnetCall::VoteRound {
            id,
            version,
            round: number,
            terms,
            scores,
        } => {
            let net = get(id).ok_or("unknown subnet")?;
            let mut work = round(id).ok_or("no active round")?;
            work.bind(*version, *number, terms)?;
            let reviewers = net.rules.policy.voters();
            if !reviewers.contains(ctx.actor)
                || work.ballots.iter().any(|row| row.0 == *ctx.actor)
                || !work.submissions_frozen(ctx.height)
                || ctx.height > work.review_until
            {
                return Err("ineligible, late, early or duplicate round ballot".into());
            }
            if scores.len() != work.jobs.len() {
                return Err("ballot does not cover the frozen roster".into());
            }
            let mut weights = Vec::with_capacity(scores.len());
            for ((digest, weight), output) in scores.iter().zip(work.outputs.iter()) {
                match (digest, output) {
                    (None, None) if *weight == 0 => (),
                    (Some(d), Some(Output::Artifact(actual))) if d == actual => (),
                    _ => return Err("ballot does not match submitted artifacts".into()),
                }
                weights.push(u64::from(*weight));
            }
            let supports = weights.iter().any(|w| *w != 0);
            if supports {
                for (sum, add) in work
                    .weights
                    .iter_mut()
                    .zip(distribute(ROW_UNITS, &weights, 0))
                {
                    *sum = sum.checked_add(add).ok_or("score overflow")?;
                }
            }
            work.ballots
                .try_push((*ctx.actor, supports))
                .map_err(|_| "too many ballots")?;
            if work.ballots.len() == reviewers.len() {
                settle_round(id, ctx.height, net, work)
            } else {
                Rounds::insert(id, work);
                Ok(())
            }
        }
        SubnetCall::CloseRound {
            id,
            version,
            round: number,
            terms,
        } => {
            let net = get(id).ok_or("unknown subnet")?;
            let work = round(id).ok_or("no active round")?;
            work.bind(*version, *number, terms)?;
            if !work.submissions_frozen(ctx.height)
                || (!net.rules.policy.voters().is_empty() && ctx.height <= work.review_until)
            {
                return Err("round is still accepting submissions or ballots".into());
            }
            settle_round(id, ctx.height, net, work)
        }
        _ => unreachable!("only round calls are dispatched here"),
    }
}

fn settle_round(id: &AssetId, height: u32, mut net: Subnet, mut work: Round) -> Result<(), String> {
    let verdict = match &net.rules.policy {
        Policy::Review {
            threshold,
            reviewers,
            ..
        } => {
            let approvals = work.ballots.iter().filter(|row| row.1).count();
            let required = usize::from(*threshold);
            if approvals >= required {
                Verdict::Accepted
            } else if work.ballots.len() - approvals > reviewers.len() - required {
                Verdict::Rejected
            } else {
                Verdict::Expired
            }
        }
        _ if work.weights.iter().any(|w| *w != 0) => Verdict::Accepted,
        _ => Verdict::Expired,
    };
    let [past_miner, _, past_reviewers] = policy::entitlements(net.rules.split, net.issued);
    let [miner, owner, reviewers] = if verdict == Verdict::Accepted {
        claim_budget(id, &mut net, height)?
    } else {
        [0; 3]
    };
    let mut receipt = RoundSettlement {
        id: work.id,
        version: work.version,
        terms: work.terms,
        height,
        verdict,
        miners: Default::default(),
        reviewers: Default::default(),
        owner_reward: owner,
        minted: miner + owner + reviewers,
    };
    for ((worker, _), grains) in work
        .jobs
        .iter()
        .zip(distribute(miner, &work.weights, past_miner))
    {
        credit(id, worker, grains)?;
        receipt
            .miners
            .try_push((*worker, grains))
            .map_err(|_| "too many workers")?;
    }
    work.ballots.as_mut().sort_unstable_by_key(|row| row.0);
    let shares = distribute(
        reviewers,
        &alloc::vec![1; work.ballots.len()],
        past_reviewers,
    );
    for ((reviewer, _), grains) in work.ballots.iter().zip(shares) {
        credit(id, reviewer, grains)?;
        receipt
            .reviewers
            .try_push((*reviewer, grains))
            .map_err(|_| "too many reviewers")?;
    }
    credit(id, &net.owner, owner)?;
    Networks::insert(id, net);
    LastRound::insert(id, receipt);
    Rounds::remove(id);
    Ok(())
}
