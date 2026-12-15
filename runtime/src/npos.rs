//! Silt v2 consensus: Polkadot's NPoS wired to the phase-3 engine (silt/NPOS.md).
//!
//! - `pallet-session` rotates sessions with the seats epoch; `pallet-silt-seats` is the
//!   session handler (ML-DSA-65 keys, Silt slots and Silt finality).
//! - `pallet-staking` (vendored, silt/NPOS.md 2A.5) elects validators with on-chain
//!   sequential Phragmén, pays rewards out of the seats reward pot and slashes validators.
//! - `pallet-offences` receives equivocation reports from seats.

use super::*;
use frame_election_provider_support::{
    BoundedSupportsOf, ElectionDataProvider, ElectionProvider, InstantElectionProvider,
    PageIndex, SequentialPhragmen,
    bounds::{ElectionBounds, ElectionBoundsBuilder},
    onchain,
};
use frame_support::traits::{
    Imbalance, OnUnbalanced, RewardsReporter,
    fungible::Balanced,
    tokens::{Fortitude, Precision, Preservation},
};
use pallet_session::historical::IdentificationTuple;
use sp_staking::{
    EraIndex, SessionIndex,
    offence::{Kind, Offence, ReportOffence},
};

/// Slots per session: 4 hours of 3 s slots. A staking era is 6 sessions (24 h).
pub const SESSION_SLOTS: u64 = 4_800;

parameter_types! {
    pub const SessionsPerEra: SessionIndex = 6;
    /// Validators' unbonding delay (nominators unbond instantly), silt/NPOS.md 2A.2.
    pub const BondingDuration: EraIndex = prod_or_fast!(28, 3);
    /// Slashes wait this long so the stewards can cancel a wrong one.
    pub const SlashDeferDuration: EraIndex = prod_or_fast!(27, 2);
    pub const StakingHistoryDepth: u32 = 84;
    pub const MaxExposurePageSize: u32 = 512;
    /// Most validators the election may choose (silt/NPOS.md 3.2). rc14 (Lee, Dec 15): 50.
    pub const MaxValidatorSet: u32 = 50;
    /// The on-chain election runs in one block. rc14 (G2.1, Lee Dec 15): 2,000 voters and
    /// 200 targets, sized from W26's x86 benchmarks ([`election_weight`]): the voter snapshot
    /// is at most about 0.75 s, the solver about 0.35 s at 20 winners and 0.8 s at 50.
    /// Staking refuses the whole election when there are more validators than this target
    /// bound, so genesis sets `MaxValidatorsCount` to [`MaxElectableTargets`] (silt/NPOS.md 4,
    /// deviation 27).
    pub const MaxElectingVoters: u32 = 2_000;
    pub const MaxElectableTargets: u32 = 200;
    pub ElectionBoundsOnChain: ElectionBounds = ElectionBoundsBuilder::default()
        .voters_count(MaxElectingVoters::get().into())
        .targets_count(MaxElectableTargets::get().into())
        .build();
}

pub struct OnChainSeqPhragmen;
impl onchain::Config for OnChainSeqPhragmen {
    type Sort = ConstBool<true>;
    type System = Runtime;
    type Solver = SequentialPhragmen<AccountId, Perbill>;
    type DataProvider = Staking;
    // rc14 (G2.3): the solver's weight is declared by [`SiltElection`] (winners x votes), so
    // the onchain helper declares none of its own.
    type WeightInfo = election_weight::DeclaredBySiltElection;
    type Bounds = ElectionBoundsOnChain;
    type MaxBackersPerWinner = MaxElectingVoters;
    type MaxWinnersPerPage = MaxValidatorSet;
}

impl pallet_session::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type ValidatorId = AccountId;
    type ValidatorIdOf = sp_runtime::traits::ConvertInto;
    type ShouldEndSession = Seats;
    type NextSessionRotation = Seats;
    type SessionManager = ValidatorCountFormula;
    type SessionHandler = Seats;
    type Keys = pallet_silt_seats::SiltSessionKeys;
    type DisablingStrategy = pallet_session::disabling::UpToLimitWithReEnablingDisablingStrategy;
    type WeightInfo = pallet_session::weights::SubstrateWeight<Runtime>;
}

impl pallet_session::historical::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type FullIdentification = ();
    type FullIdentificationOf = pallet_staking::UnitIdentificationOf<Self>;
}

impl pallet_offences::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type IdentificationTuple = IdentificationTuple<Self>;
    type OnOffenceHandler = Staking;
}

impl pallet_staking::Config for Runtime {
    type OldCurrency = Balances;
    type Currency = Balances;
    type CurrencyBalance = Balance;
    type UnixTime = Timestamp;
    type CurrencyToVote = sp_staking::currency_to_vote::SaturatingCurrencyToVote;
    type RewardRemainder = ();
    type RuntimeEvent = RuntimeEvent;
    type RuntimeHoldReason = RuntimeHoldReason;
    type Slash = BurnSlashed;
    type Reward = PayFromRewardPot;
    type SessionsPerEra = SessionsPerEra;
    type BondingDuration = BondingDuration;
    type SlashDeferDuration = SlashDeferDuration;
    // Root is sudo, the stewards' 2-of-3 multisig; only until day 90.
    type AdminOrigin = RootUntilDay90;
    type SessionInterface = Self;
    type EraPayout = SiltEraPayout;
    type NextNewSession = Session;
    type MaxExposurePageSize = MaxExposurePageSize;
    type ElectionProvider = SiltElection;
    type GenesisElectionProvider = SiltElection;
    // rc12: voters sorted by stake (bags-list), so above the 10,000-voter snapshot the
    // largest are kept (silt/NPOS.md deviation 24).
    type VoterList = crate::VoterList;
    type TargetList = pallet_staking::UseValidatorsMap<Self>;
    type NominationsQuota = pallet_staking::FixedNominationsQuota<16>;
    type MaxUnlockingChunks = ConstU32<32>;
    type MaxControllersInDeprecationBatch = ConstU32<100>;
    type HistoryDepth = StakingHistoryDepth;
    type EventListeners = ();
    type WeightInfo = pallet_staking::weights::SubstrateWeight<Runtime>;
    type BenchmarkingConfig = StakingBenchmarkingConfig;
    type Filter = frame_support::traits::Nothing;
    type MaxValidatorSet = MaxValidatorSet;
}

// ---------------------------------------------------------------- validator count (rc12, 2A.4)

/// The last era the validator-count formula was applied for (rc12). Read before each election
/// so that one era grows the count once, however many sessions its election takes.
#[frame_support::storage_alias]
pub type LastFormulaEra = StorageValue<SiltNpos, EraIndex, frame_support::storage::types::OptionQuery>;

/// Eligible candidates for the formula: validators (not chilled) with an active self-bond of
/// at least `MinValidatorBond` (1,000 SILT) and a registered session key.
pub fn formula_candidates() -> u32 {
    let min = pallet_staking::MinValidatorBond::<Runtime>::get();
    pallet_staking::Validators::<Runtime>::iter_keys()
        .filter(|v| {
            has_session_keys(v)
                && Staking::ledger(sp_staking::StakingAccount::Stash(v.clone())).is_ok_and(|l| l.active >= min)
        })
        .count() as u32
}

/// silt/NPOS.md 3.2: 1 below 4 candidates, else `min(c, 100, max(4, prev + ceil(prev / 6)))`.
pub fn validator_count_target(c: u32, prev: u32) -> u32 {
    if c < 4 {
        return 1;
    }
    c.min(MaxValidatorSet::get()).min(4u32.max(prev.saturating_add(prev.div_ceil(6))))
}

/// From block [`STEWARD_UNTIL`] (when sudo is gone), sets `ValidatorCount` by the formula
/// (silt/NPOS.md 2A.4, 3.2) just before each era's election, then hands the session to staking
/// (through `NoteHistoricalRoot`, as before).
///
/// W7 VC-1: staking's `new_session` runs every session, and after an empty or failed election
/// it retries at the next session. Growth is tied to the era being planned (`CurrentEra + 1`),
/// recorded in [`LastFormulaEra`] before the election, so a retry never grows the count again.
/// VC-2: below 4 candidates the count drops straight to 1.
pub struct ValidatorCountFormula;
type HistoricalSessions = pallet_session::historical::NoteHistoricalRoot<Runtime, Staking>;

impl ValidatorCountFormula {
    /// Will staking's `new_session` try to elect a new era now? (Its own rule.)
    fn election_due(session: SessionIndex) -> bool {
        let Some(era) = pallet_staking::CurrentEra::<Runtime>::get() else { return false };
        let start = pallet_staking::ErasStartSessionIndex::<Runtime>::get(era).unwrap_or(0);
        match pallet_staking::ForceEra::<Runtime>::get() {
            pallet_staking::Forcing::ForceNew | pallet_staking::Forcing::ForceAlways => true,
            pallet_staking::Forcing::NotForcing => {
                session.saturating_sub(start) >= <Runtime as pallet_staking::Config>::SessionsPerEra::get()
            }
            pallet_staking::Forcing::ForceNone => false,
        }
    }

    pub fn apply(session: SessionIndex) {
        if System::block_number() < STEWARD_UNTIL {
            return;
        }
        // W7 VC-3: the session-change block pays for what this reads and writes. The election
        // check reads CurrentEra, ErasStartSessionIndex, ForceEra.
        let db = <Runtime as frame_system::Config>::DbWeight::get();
        let charge = |w: Weight| {
            System::register_extra_weight_unchecked(w, frame_support::dispatch::DispatchClass::Mandatory)
        };
        if !Self::election_due(session) {
            charge(db.reads(3));
            return;
        }
        let planned = pallet_staking::CurrentEra::<Runtime>::get().unwrap_or(0).saturating_add(1);
        if LastFormulaEra::get().is_some_and(|e| e >= planned) {
            charge(db.reads(4));
            return;
        }
        let prev = pallet_staking::ValidatorCount::<Runtime>::get();
        let c = formula_candidates();
        // formula_candidates: MinValidatorBond, then per validator its Validators entry,
        // NextKeys, Bonded and Ledger (at most 4 reads each).
        let n = pallet_staking::Validators::<Runtime>::count() as u64;
        charge(db.reads_writes(6 + 1 + 4 * n, 2));
        let target = validator_count_target(c, prev);
        pallet_staking::ValidatorCount::<Runtime>::put(target);
        LastFormulaEra::put(planned);
        log::info!(target: "runtime::npos", "era {planned}: validator count {prev} -> {target} ({c} candidates)");
    }
}

impl pallet_session::SessionManager<AccountId> for ValidatorCountFormula {
    fn new_session(new_index: SessionIndex) -> Option<alloc::vec::Vec<AccountId>> {
        Self::apply(new_index);
        <HistoricalSessions as pallet_session::SessionManager<AccountId>>::new_session(new_index)
    }
    fn new_session_genesis(new_index: SessionIndex) -> Option<alloc::vec::Vec<AccountId>> {
        <HistoricalSessions as pallet_session::SessionManager<AccountId>>::new_session_genesis(new_index)
    }
    fn start_session(start_index: SessionIndex) {
        <HistoricalSessions as pallet_session::SessionManager<AccountId>>::start_session(start_index)
    }
    fn end_session(end_index: SessionIndex) {
        <HistoricalSessions as pallet_session::SessionManager<AccountId>>::end_session(end_index)
    }
}

// ---------------------------------------------------------------- the voter list (rc12)

parameter_types! {
    /// 200 bags, geometric from 1 SILT to 110,000 SILT (`voter_bags`).
    pub const BagThresholds: &'static [u64] = &crate::voter_bags::THRESHOLDS;
}

/// Staking's voters (validators and nominators), sorted by active stake into bags, so the
/// election snapshot takes the largest first (silt/NPOS.md deviation 24). Within one bag the
/// order is insertion order: past 10,000 voters the cut is exact to within one bag (about 6%
/// of stake).
pub type VoterBagsListInstance = pallet_bags_list::Instance1;
impl pallet_bags_list::Config<VoterBagsListInstance> for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type ScoreProvider = Staking;
    type WeightInfo = pallet_bags_list::weights::SubstrateWeight<Runtime>;
    type BagThresholds = BagThresholds;
    type Score = sp_npos_elections::VoteWeight;
}

// ---------------------------------------------------------------- election weight (rc14, G2.3)

/// rc14 (G2.3, review): what the election really costs, declared as mandatory weight in the
/// block that runs it. Reference machine: DigitalOcean x86, 1.5 CPU (W26, Dec 15), reads and
/// writes at the runtime's `RocksDbWeight`.
pub mod election_weight {
    use super::*;
    use pallet_staking::WeightInfo as _;

    /// Sequential Phragmén: time grows with winners x votes (one pass over every vote for
    /// each winner). Measured (W26, x86, wasmtime, 10,000 voters x 16 votes): 1.26, 3.91,
    /// 10.6, 23.0 and 43.7 us a vote at 1, 7, 20, 50 and 100 winners (the slowest of each
    /// min-of-3 range). Declared as 1.3 us + 0.53 us x winners a vote, 10-45% above every
    /// measured point (4,000 x 16 votes and 50 winners: 1.78 s declared, 1.47 s measured).
    pub const SOLVER_PS_PER_VOTE: u64 = 1_300_000;
    pub const SOLVER_PS_PER_WINNER_VOTE: u64 = 530_000;
    /// Staking's voter snapshot: the slowest measured point, 525 ms for 1,000 validators and
    /// 1,000 nominators, so 262.5 us a voter; reads 202 + 5 a validator + 4 a nominator.
    pub const SNAPSHOT_PS_PER_VOTER: u64 = 262_500_000;
    /// Staking's target snapshot: the slowest measured point, 75.5 ms for 1,000 targets.
    pub const TARGETS_PS_PER_TARGET: u64 = 75_500_000;

    fn db() -> frame_support::weights::RuntimeDbWeight {
        <Runtime as frame_system::Config>::DbWeight::get()
    }

    /// The solver: `winners` rounds over `votes` votes.
    pub fn solver(winners: u32, votes: u32) -> Weight {
        let per_vote = SOLVER_PS_PER_WINNER_VOTE
            .saturating_mul(<u64 as From<u32>>::from(winners))
            .saturating_add(SOLVER_PS_PER_VOTE);
        Weight::from_parts(per_vote.saturating_mul(<u64 as From<u32>>::from(votes)), 0)
    }

    /// The voter snapshot as measured.
    pub fn voter_snapshot(validators: u32, nominators: u32) -> Weight {
        let (v, n) = (<u64 as From<u32>>::from(validators), <u64 as From<u32>>::from(nominators));
        Weight::from_parts(SNAPSHOT_PS_PER_VOTER.saturating_mul(v.saturating_add(n)), 0)
            .saturating_add(db().reads(202u64.saturating_add(5u64.saturating_mul(v)).saturating_add(4u64.saturating_mul(n))))
    }

    /// The target snapshot as measured, plus one session-key read per target (G2.2).
    pub fn target_snapshot(targets: u32) -> Weight {
        let t = <u64 as From<u32>>::from(targets);
        Weight::from_parts(TARGETS_PS_PER_TARGET.saturating_mul(t), 0)
            .saturating_add(db().reads(2u64.saturating_add(t)))
            .saturating_add(db().reads(t))
    }

    /// What [`SiltElection`] adds to what staking already declared for its two snapshots
    /// (staking keeps its upstream weights, which are lower than measured here).
    pub fn snapshots_beyond_staking(targets: u32, validators: u32, nominators: u32) -> Weight {
        type Staking = <Runtime as pallet_staking::Config>::WeightInfo;
        let measured = voter_snapshot(validators, nominators).saturating_add(target_snapshot(targets));
        let declared = Staking::get_npos_voters(validators, nominators).saturating_add(Staking::get_npos_targets(targets));
        Weight::from_parts(measured.ref_time().saturating_sub(declared.ref_time()), 0)
    }

    /// The guaranteed seat's readiness check: GuaranteedValidator, Validators, NextKeys,
    /// Bonded and Ledger.
    pub fn guarantee_check() -> Weight {
        db().reads(5)
    }

    /// For the onchain helper: it declares nothing; [`SiltElection`] declares the solver.
    pub struct DeclaredBySiltElection;
    impl frame_election_provider_support::WeightInfo for DeclaredBySiltElection {
        fn phragmen(_v: u32, _t: u32, _d: u32) -> Weight {
            Weight::zero()
        }
        fn phragmms(_v: u32, _t: u32, _d: u32) -> Weight {
            Weight::zero()
        }
    }
}

// ---------------------------------------------------------------- the election (review P-1)

/// A voter that exists only inside [`SiltElection`]. No key can sign for this account: it
/// is a fixed byte string, not a public key or a hash output.
pub const GUARANTEE_VOTER: [u8; 32] = *b"silt/guaranteed-seat/voter/v1\0\0\0";

/// May `who` be elected? Only with session keys: a keyless winner is dropped by
/// `pallet-session` and could leave the engine with nobody (review P-1, option c).
pub fn has_session_keys(who: &AccountId) -> bool {
    pallet_session::NextKeys::<Runtime>::contains_key(who)
}

/// Can the guaranteed validator take its seat? It must be a validator (not chilled), have
/// session keys, and have at least the minimum bond actively staked (silt/NPOS.md, P-1).
pub fn guaranteed_seat_ready(stash: &AccountId) -> bool {
    pallet_staking::Validators::<Runtime>::contains_key(stash)
        && has_session_keys(stash)
        && Staking::ledger(sp_staking::StakingAccount::Stash(stash.clone()))
            .is_ok_and(|l| l.active >= pallet_staking::MinValidatorBond::<Runtime>::get())
}

/// Staking's on-chain sequential Phragmén, with two Silt rules (Lee, Dec 10; review P-1):
/// - Candidates without session keys are not electable, and votes for them are dropped.
/// - While `Seats::GuaranteedValidator` is set, that stash always wins one seat: a voter that
///   exists only here backs it with more weight than all real voters together, so Phragmén
///   elects it first and fills the other `ValidatorCount - 1` seats normally. The voter is
///   removed from the result, so the seat's exposure is its real backing only (one seat, one
///   vote, normal rewards and slashing). If the guaranteed validator is not ready
///   ([`guaranteed_seat_ready`]) the election fails and staking keeps the previous set.
/// An empty result also fails (staking's `MinimumValidatorCount.max(1)`), so the engine is
/// never handed an empty set. `pallet-staking` itself is unchanged.
pub struct SiltElection;
type PlainElection = onchain::OnChainExecution<OnChainSeqPhragmen>;
impl ElectionProvider for SiltElection {
    type AccountId = AccountId;
    type BlockNumber = BlockNumber;
    type Error = onchain::Error;
    type MaxWinnersPerPage = MaxValidatorSet;
    type MaxBackersPerWinner = MaxElectingVoters;
    type Pages = ConstU32<1>;
    type DataProvider = Staking;

    fn elect(page: PageIndex) -> Result<BoundedSupportsOf<Self>, Self::Error> {
        let bounds = ElectionBoundsOnChain::get();
        let err = onchain::Error::DataProvider;
        let mut targets = Staking::electable_targets(bounds.targets, page).map_err(err)?;
        let snapshot_targets = targets.len() as u32;
        // G2.2: one session-key read per candidate (declared in `target_snapshot`).
        targets.retain(has_session_keys);
        // Keep only votes for the targets: one session-key read per candidate, none per vote.
        // The result is unchanged, since Phragmén ignores votes outside the targets anyway.
        let electable: alloc::collections::BTreeSet<&AccountId> = targets.iter().collect();
        let mut voters = Staking::electing_voters(bounds.voters, page).map_err(err)?;
        // Staking counts a validator's own vote as a validator voter, the rest as nominators.
        let validators = voters.iter().filter(|(who, _, votes)| votes.len() == 1 && votes[0] == *who).count() as u32;
        let nominators = (voters.len() as u32).saturating_sub(validators);
        let mandatory = |w: Weight| {
            System::register_extra_weight_unchecked(w, frame_support::dispatch::DispatchClass::Mandatory)
        };
        mandatory(election_weight::snapshots_beyond_staking(snapshot_targets, validators, nominators));
        for (_, _, votes) in voters.iter_mut() {
            votes.retain(|t| electable.contains(t));
        }
        voters.retain(|(_, _, votes)| !votes.is_empty());
        let desired = Staking::desired_targets().map_err(err)?;
        let guarantee = pallet_silt_seats::GuaranteedValidator::<Runtime>::get();
        let phantom = AccountId::new(GUARANTEE_VOTER);
        mandatory(election_weight::guarantee_check());
        if let Some(stash) = &guarantee {
            if !guaranteed_seat_ready(stash) {
                log::warn!(target: "runtime::npos", "guaranteed validator not ready: keeping the previous set");
                return Err(err("guaranteed validator is not ready"));
            }
            let all = voters.iter().fold(1u64, |sum, (_, w, _)| sum.saturating_add(*w));
            let vote = sp_runtime::BoundedVec::truncate_from(alloc::vec![stash.clone()]);
            voters.push((phantom.clone(), all, vote));
        }
        // G2.3: winners x votes. Phragmén runs one round per winner, at most one per target.
        let votes = voters.iter().map(|(_, _, v)| v.len() as u32).fold(0u32, u32::saturating_add);
        mandatory(election_weight::solver(desired.min(targets.len() as u32), votes));
        let mut supports = PlainElection::instant_elect(voters, targets, desired)?;
        for (_, support) in supports.0.iter_mut() {
            if let Some(i) = support.voters.iter().position(|(v, _)| *v == phantom) {
                let (_, weight) = support.voters.remove(i);
                support.total = support.total.saturating_sub(weight);
            }
        }
        if let Some(stash) = &guarantee {
            if !supports.0.iter().any(|(v, _)| v == stash) {
                return Err(err("guaranteed validator not elected"));
            }
        }
        Ok(supports)
    }

    fn start() -> Result<(), Self::Error> {
        Ok(())
    }

    fn duration() -> Self::BlockNumber {
        0
    }

    fn status() -> Result<bool, ()> {
        Ok(true)
    }
}

/// Sizes for staking's benchmarks (Polkadot uses the same bounds as its election).
pub struct StakingBenchmarkingConfig;
impl pallet_staking::BenchmarkingConfig for StakingBenchmarkingConfig {
    type MaxValidators = ConstU32<1_000>;
    type MaxNominators = ConstU32<1_000>;
}

/// The era reward: everything in the seats reward pot (each block's 0.25 SILT subsidy plus
/// all fees, silt/NPOS.md 5.4) that is not already owed to earlier eras. The remainder is 0:
/// nothing is minted here and nothing goes to a treasury.
///
/// An earlier era's reward stays owed until it is paid or the era leaves the 84-era
/// history; then what was not paid (unclaimed, forfeited by mid-era unstaking, rounding)
/// is in the next era's reward.
pub struct SiltEraPayout;
impl pallet_staking::EraPayout<Balance> for SiltEraPayout {
    fn era_payout(_staked: Balance, _issuance: Balance, _duration_ms: u64) -> (Balance, Balance) {
        let ending = pallet_staking::ActiveEra::<Runtime>::get()
            .map(|e| e.index)
            .unwrap_or_default();
        let current = pallet_staking::CurrentEra::<Runtime>::get().unwrap_or_default();
        let oldest = current.saturating_sub(StakingHistoryDepth::get());
        let mut owed = <Balance as From<u64>>::from(0);
        let committed: Vec<(u32, Balance)> =
            pallet_silt_seats::StakingCommitted::<Runtime>::iter().collect();
        for (era, amount) in committed {
            if era < oldest {
                pallet_silt_seats::StakingCommitted::<Runtime>::remove(era);
            } else {
                let paid = pallet_staking::ErasRewardPaid::<Runtime>::get(era);
                owed = owed.saturating_add(amount.saturating_sub(paid));
            }
        }
        let pot = Seats::pot_account();
        let free = Balances::free_balance(&pot).saturating_sub(ExistentialDeposit::get());
        let payout = free.saturating_sub(owed);
        pallet_silt_seats::StakingCommitted::<Runtime>::insert(ending, payout);
        (payout, <Balance as From<u64>>::from(0))
    }
}

/// Staking mints each payout to the staker; this takes the same amount out of the reward
/// pot, so total issuance does not change (the subsidy was minted into the pot already).
pub struct PayFromRewardPot;
impl OnUnbalanced<pallet_staking::PositiveImbalanceOf<Runtime>> for PayFromRewardPot {
    fn on_nonzero_unbalanced(minted: pallet_staking::PositiveImbalanceOf<Runtime>) {
        let amount = minted.peek();
        match <Balances as Balanced<AccountId>>::withdraw(
            &Seats::pot_account(),
            amount,
            Precision::Exact,
            Preservation::Preserve,
            Fortitude::Polite,
        ) {
            Ok(credit) => {
                let _ = minted.offset(credit);
            }
            Err(_) => {
                // Cannot happen: `SiltEraPayout` never commits more than the pot holds.
                log::error!(target: "runtime::npos", "reward pot short of a payout of {amount:?}");
            }
        }
    }
}

/// Slashed SILT is burned (silt/NPOS.md deviation 11); pallet-subtensor's issuance counter
/// follows.
pub struct BurnSlashed;
impl OnUnbalanced<pallet_staking::NegativeImbalanceOf<Runtime>> for BurnSlashed {
    fn on_nonzero_unbalanced(slashed: pallet_staking::NegativeImbalanceOf<Runtime>) {
        let amount = slashed.peek();
        drop(slashed);
        <SeatBurnLowersIssuance as pallet_silt_seats::OnSeatBurn<Balance>>::burned(amount);
    }
}

/// Era points: 20 per authored block, as Polkadot.
pub struct EraPoints;
impl pallet_silt_seats::OnSeatAuthor<AccountId> for EraPoints {
    fn authored(author: &AccountId) {
        <Staking as RewardsReporter<AccountId>>::reward_by_ids(vec![(author.clone(), 20)]);
    }
}

/// `set_validator_key` sets the session keys (the key hash) directly; the `set_keys` call
/// itself is filtered out.
pub struct SetSessionKeys;
impl pallet_silt_seats::OnValidatorKey<AccountId> for SetSessionKeys {
    fn key_set(who: &AccountId, key_hash: sp_silt_consensus::KeyHash) -> sp_runtime::DispatchResult {
        pallet_session::Pallet::<Runtime>::set_keys(
            RuntimeOrigin::signed(who.clone()),
            pallet_silt_seats::SiltSessionKeys { silt: key_hash },
            Vec::new(),
        )
    }
}

/// A proven block or vote equivocation by a validator (from seats).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SiltEquivocationOffence {
    pub session_index: SessionIndex,
    pub validator_set_count: u32,
    pub offender: IdentificationTuple<Runtime>,
}

impl Offence<IdentificationTuple<Runtime>> for SiltEquivocationOffence {
    const ID: Kind = *b"silt:equivocatio";
    type TimeSlot = SessionIndex;

    fn offenders(&self) -> Vec<IdentificationTuple<Runtime>> {
        vec![self.offender.clone()]
    }

    fn session_index(&self) -> SessionIndex {
        self.session_index
    }

    fn validator_set_count(&self) -> u32 {
        self.validator_set_count
    }

    fn time_slot(&self) -> SessionIndex {
        self.session_index
    }

    /// `min((3(k−1)/n)², 1)`, Polkadot's current equivocation formula (Lee, Dec 10): a lone
    /// equivocation (`k = 1`, often a botched failover) costs nothing, and only coordinated
    /// equivocation by several validators in one session is punished, up to 100% once
    /// `k − 1 ≥ n/3`. `from_rational` saturates at 100%, which is the cap.
    fn slash_fraction(&self, offenders_count: u32) -> Perbill {
        Perbill::from_rational(
            offenders_count.saturating_sub(1).saturating_mul(3),
            self.validator_set_count.max(1),
        )
        .square()
    }
}

/// Seats reports equivocations here, dated to the session they happened in (from the
/// evidence's slot or finality set, C-H2), with that session's validator count, so staking
/// slashes the exposure of the era it happened in, even if the validator has since left the
/// set. One offence per validator per session (`pallet-offences` drops duplicates). No
/// reporter is named: the whole slash is burned (NPOS.md 5.3, decision 3).
pub struct ReportEquivocation;
impl pallet_silt_seats::SeatOffence<AccountId> for ReportEquivocation {
    fn report(offender: AccountId, _kind: pallet_silt_seats::EquivocationKind, session: u32, validator_count: u32) {
        let offence = SiltEquivocationOffence {
            session_index: session,
            validator_set_count: validator_count.max(1),
            offender: (offender, ()),
        };
        if let Err(e) = Offences::report_offence(Vec::new(), offence) {
            log::debug!(target: "runtime::npos", "equivocation not reported: {e:?}");
        }
    }
}

/// The stewards' powers (sudo, deferred-slash cancellation) end at this v2 block (day 90).
#[cfg(not(feature = "test-fast-limits"))]
pub const STEWARD_UNTIL: BlockNumber = 2_592_000;
/// TEST ONLY (W6 stress A4): the cutoff at block 200 on a throwaway chain.
#[cfg(feature = "test-fast-limits")]
pub const STEWARD_UNTIL: BlockNumber = 200;

/// Root, but only before [`STEWARD_UNTIL`]: staking's admin origin (cancelling a deferred
/// slash, restoring a ledger). Root is sudo, the stewards' 2-of-3 multisig.
pub struct RootUntilDay90;
impl frame_support::traits::EnsureOrigin<RuntimeOrigin> for RootUntilDay90 {
    type Success = ();

    fn try_origin(o: RuntimeOrigin) -> Result<(), RuntimeOrigin> {
        if System::block_number() >= STEWARD_UNTIL {
            return Err(o);
        }
        EnsureRoot::<AccountId>::try_origin(o)
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn try_successful_origin() -> Result<RuntimeOrigin, ()> {
        Ok(RuntimeOrigin::root())
    }
}

/// The end of the stewards' powers, at the start of v2 block [`STEWARD_UNTIL`]
/// (silt/NPOS.md 5.5): the sudo key is removed, Root-origin scheduled calls are cancelled,
/// safe mode is exited, forced eras are reset and the invulnerables cleared. From then on
/// [`sudo_allowed`] and [`RootUntilDay90`] refuse as well, so nothing can bring them back
/// except a runtime upgrade, which itself needed sudo.
pub struct StewardCutoff;
impl frame_support::traits::PreInherents for StewardCutoff {
    fn pre_inherents() {
        if System::block_number() != STEWARD_UNTIL {
            return;
        }
        pallet_sudo::Key::<Runtime>::kill();
        // An upgrade authorized before the cutoff could otherwise be applied by anyone after it
        // (C-H1). The upgrade calls are also always filtered (see `always_closed`).
        frame_support::storage::unhashed::kill(&frame_support::storage::storage_prefix(b"System", b"AuthorizedUpgrade"));
        pallet_staking::ForceEra::<Runtime>::put(pallet_staking::Forcing::NotForcing);
        pallet_staking::Invulnerables::<Runtime>::kill();
        pallet_safe_mode::EnteredUntil::<Runtime>::kill();
        let root: OriginCaller = frame_system::RawOrigin::Root.into();
        let mut reads = 0u64;
        let mut writes = 5u64;
        let agendas: Vec<_> = pallet_scheduler::Agenda::<Runtime>::iter().collect();
        for (when, mut agenda) in agendas {
            reads = reads.saturating_add(1);
            let mut changed = false;
            for slot in agenda.iter_mut() {
                if slot.as_ref().is_some_and(|s| s.origin == root) {
                    *slot = None;
                    changed = true;
                }
            }
            if changed {
                pallet_scheduler::Agenda::<Runtime>::insert(when, agenda);
                writes = writes.saturating_add(1);
            }
        }
        System::register_extra_weight_unchecked(
            <Runtime as frame_system::Config>::DbWeight::get().reads_writes(reads, writes),
            frame_support::dispatch::DispatchClass::Mandatory,
        );
        log::warn!(target: "runtime::npos", "block {STEWARD_UNTIL}: sudo removed, Root schedules cancelled, safe mode exited");
    }
}

/// Calls nobody may make, not even sudo: governance knobs that would change the rules
/// (silt/NPOS.md 5.5), and ways around the cutoff or the post-quantum rule.
pub fn always_closed(call: &RuntimeCall) -> bool {
    // rc14 (Lee, Dec 15): proof-of-work registration is not part of Silt. Registration burns
    // SILT (`burned_register`); the PoW switch goes with it. The faucet exists only in
    // `pow-faucet` test builds.
    #[cfg(feature = "pow-faucet")]
    if matches!(call, RuntimeCall::SubtensorModule(pallet_subtensor::Call::faucet { .. })) {
        return true;
    }
    matches!(
        call,
        RuntimeCall::SubtensorModule(pallet_subtensor::Call::pow_register { .. })
            | RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_network_pow_registration_allowed { .. })
        // Post-quantum accounts are a constant (`Enabled = ConstBool<true>`, A-H1); the switch
        // and its storage are inert, and the call is refused either way.
            | RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_hashed_accounts_enabled { .. })
        // The authorize/apply upgrade path (C-H1): `apply_authorized_upgrade` needs no origin, so
        // an upgrade authorized before day 90 could be applied after it. Upgrades before day 90
        // go through `sudo(System::set_code)` only, with its checks (below).
            | RuntimeCall::System(
                frame_system::Call::authorize_upgrade { .. }
                    | frame_system::Call::authorize_upgrade_without_checks { .. }
                    | frame_system::Call::apply_authorized_upgrade { .. }
                    // R11-L5 (coordinator, for mainnet): no upgrade skips set_code's checks
                    // (spec_name, and a spec_version above the current one). A rollback
                    // re-releases the old code under a higher spec_version through
                    // `sudo(System::set_code)`. Closed in every build, the testnet's included:
                    // it runs the release wasm.
                    | frame_system::Call::set_code_without_checks { .. }
                    // Raw storage writes could switch any rule off behind every filter (A-H1).
                    | frame_system::Call::set_storage { .. }
                    | frame_system::Call::kill_storage { .. }
                    | frame_system::Call::kill_prefix { .. }
            )
        // Root-only wrappers that would carry a call past these checks (A-H1, C-L1). Nothing in
        // Silt uses them: sudo calls the inner call directly.
            | RuntimeCall::Utility(
                pallet_utility::Call::dispatch_as { .. }
                    | pallet_utility::Call::dispatch_as_fallible { .. }
                    | pallet_utility::Call::with_weight { .. }
                    | pallet_utility::Call::if_else { .. }
            )
            // SM-1: safe mode is never entered. It would filter calls block production
            // needs, and leaving it needs a block. force_exit stays open.
            | RuntimeCall::SafeMode(
                pallet_safe_mode::Call::force_enter { .. } | pallet_safe_mode::Call::force_extend { .. }
            )
            // rc13 (CK-1, audit Dec 14): child keys are not part of Silt. `set_children`
            // is the only call that writes `PendingChildKeys`, whose rows were applied
            // without a limit in one block. The take and cooldown setters go with it.
            | RuntimeCall::SubtensorModule(
                pallet_subtensor::Call::set_children { .. }
                    | pallet_subtensor::Call::set_childkey_take { .. }
                    | pallet_subtensor::Call::set_pending_childkey_cooldown { .. }
                    // rc13 (FW-B1): the fee-free weight batches are not part of Silt; the single
                    // set_weights / commit_weights / reveal_weights calls stay.
                    | pallet_subtensor::Call::batch_set_weights { .. }
                    | pallet_subtensor::Call::batch_commit_weights { .. }
                    | pallet_subtensor::Call::batch_reveal_weights { .. }
            )
            // rc13 (M1, SH-1): sealed (MEV Shield) transactions are not part of Silt. The
            // stored-extrinsic queue and its Root setters are closed here; the carrier,
            // `submit_encrypted`, is refused by [`contains_sealed`]. `announce_next_key` is a
            // mandatory inherent and stays.
            | RuntimeCall::MevShield(
                pallet_shield::Call::store_encrypted { .. }
                    | pallet_shield::Call::set_max_pending_extrinsics_number { .. }
                    | pallet_shield::Call::set_on_initialize_weight { .. }
                    | pallet_shield::Call::set_stored_extrinsic_lifetime { .. }
                    | pallet_shield::Call::set_max_extrinsic_weight { .. }
            )
            // rc13 (M2): child keys are not part of Silt; their Root and owner setters go with
            // them. `sudo_set_ck_burn` stays 0 (C1-9).
            | RuntimeCall::SubtensorModule(
                pallet_subtensor::Call::sudo_set_tx_childkey_take_rate_limit { .. }
                    | pallet_subtensor::Call::sudo_set_min_childkey_take { .. }
                    | pallet_subtensor::Call::sudo_set_max_childkey_take { .. }
            )
            | RuntimeCall::AdminUtils(
                pallet_admin_utils::Call::sudo_set_min_childkey_take_per_subnet { .. }
                    | pallet_admin_utils::Call::sudo_set_ck_burn { .. }
            )
            // rc13 (M3): stake locks are not part of Silt (they served conviction ownership
            // change, which is gone). With the owner's auto-lock switch closed too, no lock can
            // be made. `set_reject_locked_alpha` stays.
            | RuntimeCall::SubtensorModule(
                pallet_subtensor::Call::lock_stake { .. }
                    | pallet_subtensor::Call::move_lock { .. }
                    | pallet_subtensor::Call::set_perpetual_lock { .. }
            )
            | RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_owner_cut_auto_lock_enabled { .. })
            // rc13 (M4): voting-power tracking is not part of Silt: nothing on chain reads it,
            // and it adds work to every epoch of a subnet that enables it.
            | RuntimeCall::SubtensorModule(
                pallet_subtensor::Call::enable_voting_power_tracking { .. }
                    | pallet_subtensor::Call::disable_voting_power_tracking { .. }
                    | pallet_subtensor::Call::sudo_set_voting_power_ema_alpha { .. }
            )
            // rc13 (R3): dead stubs that charge a fee and change nothing (C2-L7). The working
            // tempo setter is AdminUtils `sudo_set_tempo`, which stays. (R6) The subnet
            // emission switch writes a flag nothing reads (C1-7). Not part of Silt.
            | RuntimeCall::SubtensorModule(
                pallet_subtensor::Call::set_tempo { .. } | pallet_subtensor::Call::set_activity_cutoff_factor { .. }
            )
            | RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_subnet_emission_enabled { .. })
            // rc13 (R4): nothing in Silt uses preimages or scheduled calls (upgrades are
            // `sudo(System::set_code)` with the code inline). `note_preimage` was open to any
            // signer. Not part of Silt. Cancel and retry calls stay.
            | RuntimeCall::Preimage(_)
            | RuntimeCall::Scheduler(
                pallet_scheduler::Call::schedule { .. }
                    | pallet_scheduler::Call::schedule_named { .. }
                    | pallet_scheduler::Call::schedule_after { .. }
                    | pallet_scheduler::Call::schedule_named_after { .. }
            )
            // rc13 (R5): Root trust holes no Silt procedure uses: spending or minting anyone's
            // SILT, or moving the issuance the cap reads (C1-10). Not part of Silt.
            // `sudo_unchecked_weight` and `set_heap_pages` stay for now.
            | RuntimeCall::Sudo(pallet_sudo::Call::sudo_as { .. })
            | RuntimeCall::Balances(
                pallet_balances::Call::force_transfer { .. }
                    | pallet_balances::Call::force_set_balance { .. }
                    | pallet_balances::Call::force_adjust_total_issuance { .. }
            )
            // rc13: Root's instant coldkey swap is not part of Silt. The announced swap
            // (announce, wait, `swap_coldkey_announced`) stays.
            | RuntimeCall::SubtensorModule(pallet_subtensor::Call::swap_coldkey { .. })
            // rc13 (R5, after W6's as_multi_safe(sudo(set_code)) proof): sudo_unchecked_weight
            // is not part of Silt; it could under-declare a call's weight. Upgrades use plain sudo.
            | RuntimeCall::Sudo(pallet_sudo::Call::sudo_unchecked_weight { .. })
            | RuntimeCall::Staking(
            pallet_staking::Call::set_invulnerables { .. }
                | pallet_staking::Call::force_unstake { .. }
                | pallet_staking::Call::set_staking_configs { .. }
                | pallet_staking::Call::set_min_commission { .. }
                | pallet_staking::Call::deprecate_controller_batch { .. }
                | pallet_staking::Call::migrate_currency { .. }
                | pallet_staking::Call::manual_slash { .. }
        )
    ) || over_hard_limit(call)
}

/// rc14 (Lee, Dec 15): hard limits on the per-block subnet work until its weight follows
/// the real subnet count (January). No subnet may have more than this many UIDs.
pub const MAX_UIDS_PER_SUBNET: u16 = 256;
/// At most this many subnet epochs run in one block.
pub const MAX_EPOCHS_PER_BLOCK: u8 = 1;
/// At most this many mechanisms in a subnet (each runs its own epoch): the default
/// `MaxMechanismCount`, which no origin may raise.
pub const MAX_MECHANISMS_PER_SUBNET: u8 = 2;

/// The setters, from any origin (sudo and subnet owners), with a value above the hard
/// limits. Together with the defaults (256 UIDs, 1 epoch a block) nothing on chain can
/// raise them.
pub fn over_hard_limit(call: &RuntimeCall) -> bool {
    match call {
        RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_max_allowed_uids { max_allowed_uids, .. }) => {
            *max_allowed_uids > MAX_UIDS_PER_SUBNET
        }
        RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_max_epochs_per_block { max_epochs_per_block }) => {
            *max_epochs_per_block > MAX_EPOCHS_PER_BLOCK
        }
        RuntimeCall::AdminUtils(pallet_admin_utils::Call::sudo_set_max_mechanism_count { max_mechanism_count }) => {
            <u8 as From<subtensor_runtime_common::MechId>>::from(*max_mechanism_count) > MAX_MECHANISMS_PER_SUBNET
        }
        _ => false,
    }
}

/// May a sudo call (with `inner`, if it wraps one) run now? Never from block
/// [`STEWARD_UNTIL`]; never for [`always_closed`] calls, also inside a batch.
pub fn sudo_allowed(inner: Option<&RuntimeCall>) -> bool {
    if System::block_number() >= STEWARD_UNTIL {
        return false;
    }
    !inner.is_some_and(|c| contains_closed(c) || contains_sealed(c))
}

/// The call a sudo call wraps, if any.
pub fn sudo_inner(call: &pallet_sudo::Call<Runtime>) -> Option<&RuntimeCall> {
    match call {
        pallet_sudo::Call::sudo { call } => Some(&**call),
        pallet_sudo::Call::sudo_unchecked_weight { call, .. } => Some(&**call),
        pallet_sudo::Call::sudo_as { call, .. } => Some(&**call),
        _ => None,
    }
}

/// Whether `call` is, or wraps at any depth, an [`always_closed`] call. Every wrapper that
/// carries a call is opened (A-H1): batches, derivatives, the Root wrappers, proxies,
/// multisigs, the scheduler and nested sudo. A wrapper we do not know of is not opened, so a
/// new wrapper pallet must be added here.
pub fn contains_closed(call: &RuntimeCall) -> bool {
    contains_at(call, 0, &|c| always_closed(c) || not_part_of_silt(c))
}

/// `InvalidTransaction::Custom` code for a sealed transaction (SH-1): the pool refuses it and
/// nothing is charged.
pub const SHIELD_OFF_CODE: u8 = 213;

/// The sealed-transaction carrier, MEV Shield `submit_encrypted`. Sealed transactions are not
/// part of Silt (rc13 M1, SH-1). The carrier is not in [`always_closed`]: in a block it is
/// inert (nothing unshields it, `decode_shielded_tx` is `None`), so it is refused only where
/// that costs nothing: in the pool (`SudoTransactionExtension`, every source but a block, with
/// [`SHIELD_OFF_CODE`]) and inside sudo ([`sudo_allowed`]).
pub fn sealed(call: &RuntimeCall) -> bool {
    matches!(call, RuntimeCall::MevShield(pallet_shield::Call::submit_encrypted { .. }))
}

/// Whether `call` is, or wraps at any depth, a [`sealed`] carrier. Opens the same wrappers as
/// [`contains_closed`].
pub fn contains_sealed(call: &RuntimeCall) -> bool {
    contains_at(call, 0, &sealed)
}

/// Contracts are not part of Silt (CN-1, rc13 R1): every contract call is refused inside sudo
/// and every wrapper it opens ([`contains_closed`]), and in the pool. Not in
/// [`always_closed`]: a signed upload or instantiation is refused by its origin check
/// (`EnsureRootAsSudoKey`, a second barrier) with `BadOrigin`.
pub fn not_part_of_silt(call: &RuntimeCall) -> bool {
    matches!(call, RuntimeCall::Contracts(_))
}

/// rc14: how many calls matching `is` `call` carries, opening the same wrappers as
/// [`contains_closed`] (a batch counts each of its calls). Deeper than 8 counts as `u32::MAX`.
pub fn count_at(call: &RuntimeCall, depth: u32, is: &dyn Fn(&RuntimeCall) -> bool) -> u32 {
    if depth > 8 {
        return u32::MAX;
    }
    if is(call) {
        return 1;
    }
    let inner = |c: &RuntimeCall| count_at(c, depth.saturating_add(1), is);
    let sum = |calls: &[RuntimeCall]| calls.iter().map(inner).fold(0u32, u32::saturating_add);
    match call {
        RuntimeCall::Utility(u) => match u {
            pallet_utility::Call::batch { calls }
            | pallet_utility::Call::batch_all { calls }
            | pallet_utility::Call::force_batch { calls } => sum(calls),
            pallet_utility::Call::as_derivative { call, .. }
            | pallet_utility::Call::as_protected_derivative { call, .. }
            | pallet_utility::Call::as_safe_derivative { call, .. }
            | pallet_utility::Call::dispatch_as { call, .. }
            | pallet_utility::Call::dispatch_as_fallible { call, .. }
            | pallet_utility::Call::with_weight { call, .. } => inner(call),
            pallet_utility::Call::if_else { main, fallback } => inner(main).saturating_add(inner(fallback)),
            _ => 0,
        },
        RuntimeCall::Sudo(s) => sudo_inner(s).map_or(0, inner),
        RuntimeCall::Proxy(
            pallet_proxy::Call::proxy { call, .. } | pallet_proxy::Call::proxy_announced { call, .. },
        ) => inner(call),
        RuntimeCall::Multisig(
            pallet_multisig::Call::as_multi { call, .. }
            | pallet_multisig::Call::as_multi_threshold_1 { call, .. }
            | pallet_multisig::Call::as_multi_safe { call, .. }
            | pallet_multisig::Call::as_multi_threshold_1_safe { call, .. },
        ) => inner(call),
        RuntimeCall::Scheduler(
            pallet_scheduler::Call::schedule { call, .. }
            | pallet_scheduler::Call::schedule_named { call, .. }
            | pallet_scheduler::Call::schedule_after { call, .. }
            | pallet_scheduler::Call::schedule_named_after { call, .. },
        ) => inner(call),
        _ => 0,
    }
}

fn contains_at(call: &RuntimeCall, depth: u32, closed: &dyn Fn(&RuntimeCall) -> bool) -> bool {
    // Deeper than any honest use: refuse rather than recurse without bound.
    if depth > 8 || closed(call) {
        return true;
    }
    let inner = |c: &RuntimeCall| contains_at(c, depth.saturating_add(1), closed);
    match call {
        RuntimeCall::Utility(u) => match u {
            pallet_utility::Call::batch { calls }
            | pallet_utility::Call::batch_all { calls }
            | pallet_utility::Call::force_batch { calls } => calls.iter().any(inner),
            pallet_utility::Call::as_derivative { call, .. }
            | pallet_utility::Call::as_protected_derivative { call, .. }
            | pallet_utility::Call::as_safe_derivative { call, .. }
            | pallet_utility::Call::dispatch_as { call, .. }
            | pallet_utility::Call::dispatch_as_fallible { call, .. }
            | pallet_utility::Call::with_weight { call, .. } => inner(call),
            pallet_utility::Call::if_else { main, fallback } => inner(main) || inner(fallback),
            _ => false,
        },
        RuntimeCall::Sudo(s) => sudo_inner(s).is_some_and(inner),
        RuntimeCall::Proxy(
            pallet_proxy::Call::proxy { call, .. } | pallet_proxy::Call::proxy_announced { call, .. },
        ) => inner(call),
        // C3-L12: the `_safe` forms carry a call too.
        RuntimeCall::Multisig(
            pallet_multisig::Call::as_multi { call, .. }
            | pallet_multisig::Call::as_multi_threshold_1 { call, .. }
            | pallet_multisig::Call::as_multi_safe { call, .. }
            | pallet_multisig::Call::as_multi_threshold_1_safe { call, .. },
        ) => inner(call),
        RuntimeCall::Scheduler(
            pallet_scheduler::Call::schedule { call, .. }
            | pallet_scheduler::Call::schedule_named { call, .. }
            | pallet_scheduler::Call::schedule_after { call, .. }
            | pallet_scheduler::Call::schedule_named_after { call, .. },
        ) => inner(call),
        _ => false,
    }
}

/// Signed calls that stay closed (silt/NPOS.md 5.5): the closed staking calls, direct
/// session-key changes (validators use `Seats::set_validator_key`, which also registers the
/// ML-DSA-65 key), and the phase-3 seat bonds.
pub struct NposCallFilter;
impl Contains<RuntimeCall> for NposCallFilter {
    fn contains(call: &RuntimeCall) -> bool {
        // A closed call is closed whatever it is, a sudo call included (rc13 R5: `sudo_as`).
        if always_closed(call) {
            return false;
        }
        // Sudo reached through a multisig, proxy or batch (the stewards' multisig calls it
        // this way) gets the same limits as a direct sudo transaction.
        if let RuntimeCall::Sudo(sudo_call) = call {
            return sudo_allowed(sudo_inner(sudo_call));
        }
        if !crate::hashed_extrinsic::classical_signers_allowed()
            && matches!(
                call,
                // A classical hashed account could never sign (NPOS.md 6.6), so registering
                // one would only lock its 0.1 SILT deposit forever.
                RuntimeCall::HashedAccounts(pallet_hashed_accounts::Call::register {
                    descriptor: pallet_hashed_accounts::RegistrationDescriptor::Classical(_),
                })
            )
        {
            return false;
        }
        !always_closed(call)
            && !matches!(
                call,
                // Keys can be replaced (Seats::set_validator_key) but not removed: a stash
                // that purged its keys after being elected would leave its seat empty (P-1).
                RuntimeCall::Session(
                    pallet_session::Call::set_keys { .. } | pallet_session::Call::purge_keys { .. }
                )
                    | RuntimeCall::Seats(
                        pallet_silt_seats::Call::bond_seat { .. }
                            | pallet_silt_seats::Call::rotate_seat_key { .. }
                    )
            )
    }
}

