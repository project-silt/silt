//! Opt-in subnet epochs. A bounded scheduler pays the oldest due windows first.
//! A caller can settle the oldest complete window independently of that queue.
//! Participant, stake and commission changes are fenced at unpaid boundaries.
use crate::{
    delegation,
    subnets::{self, AssetId},
    Account,
};
use alloc::{string::String, vec, vec::Vec};
use codec::{Decode, DecodeWithMemTracking, Encode};
use frame_support::{pallet_prelude::*, storage::transactional::with_transaction_opaque_err};
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};
use sp_runtime::TransactionOutcome;

pub mod children;
pub mod commit_reveal;
pub mod discovery;
pub mod grade_policy;
mod hotkeys;
pub mod lane_grade;
pub mod mechanisms;
pub mod miner_income;
pub(crate) mod null_rows;
pub mod roster;
pub(crate) mod scheduler;
mod scoring;
pub mod timed_grades;
pub mod weights_version;
pub use hotkeys::{operator_for, signing_operator};
#[cfg(feature = "key-migration-wire")]
pub(crate) use hotkeys::{change_linked_cold, linked_cold};
pub(crate) use hotkeys::{roles as operator_roles, rotating_from};
#[cfg(test)]
mod tests;

type Result<T> = core::result::Result<T, String>;
pub const MAX_YUMA_UIDS: u16 = 256;
pub const MAX_NULL_UIDS: u16 = 512;
pub type Roster<T> = BoundedVec<T, ConstU32<{ MAX_NULL_UIDS as u32 }>>;
// The burn column is addressable even when every real UID receives a vote.
pub type WeightRow<T> = BoundedVec<T, ConstU32<{ MAX_NULL_UIDS as u32 + 1 }>>;
pub type Weights = WeightRow<(u16, u16)>;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct UidLimits {
    pub roster: u16,
    pub permits: u16,
    pub weight_targets: u16,
}
impl Mode {
    pub fn uid_limits(self) -> UidLimits {
        let roster = if self == Mode::Null {
            MAX_NULL_UIDS
        } else {
            MAX_YUMA_UIDS
        };
        UidLimits {
            roster,
            permits: roster,
            weight_targets: roster + 1,
        }
    }
}
/// A target for a validator's miner incentive weights. No account can enroll here.
pub const BURN_UID: u16 = u16::MAX;

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Mode {
    Yuma,
    Null,
    YumaLiquid {
        low: u16,
        high: u16,
        steepness: i16,
        consensus: Consensus,
    },
}
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Consensus {
    Auto,
    Current,
    Previous,
}

fn default_kappa() -> u16 {
    u16::MAX / 2
}
fn full_penalty() -> u16 {
    u16::MAX
}

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Config {
    pub mode: Mode,
    pub tempo: u32,
    pub permits: u16,
    pub activity_cutoff: u32,
    /// Prior bond weight in millionths, as in Subtensor.
    pub bonds_moving_average: u32,
    #[serde(default = "default_kappa")]
    pub kappa: u16,
    #[serde(default = "full_penalty")]
    pub bonds_penalty: u16,
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        if let Mode::YumaLiquid { low, high, .. } = self.mode {
            if low < 1_639 || high < low {
                return Err("invalid Yuma liquid-alpha range".into());
            }
        }
        if self.tempo < 2
            || self.permits == 0
            || self.permits > self.mode.uid_limits().permits
            || self.activity_cutoff < self.tempo
            || self.bonds_moving_average >= 1_000_000
            || self.kappa == 0
        {
            return Err("invalid epoch tempo, permits, cutoff, kappa or bond smoothing".into());
        }
        Ok(())
    }
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum EpochCall {
    Enroll {
        asset: AssetId,
    },
    SetWeights {
        asset: AssetId,
        weights: Weights,
    },
    Settle {
        asset: AssetId,
    },
    Resign {
        asset: AssetId,
    },
    ScheduleConfig {
        asset: AssetId,
        version: u32,
        config: Config,
    },
    CancelConfig {
        asset: AssetId,
        version: u32,
    },
    ServeAxon {
        asset: AssetId,
        endpoint: discovery::Endpoint,
    },
    #[codec(index = 7)]
    PrepareHotkey {
        asset: AssetId,
        hotkey: Account,
        operator: Option<Account>,
    },
    #[codec(index = 8)]
    AcceptHotkey {
        asset: AssetId,
        coldkey: Account,
    },
    #[codec(index = 9)]
    CancelHotkey {
        asset: AssetId,
    },
    #[codec(index = 10)]
    RetireHotkey {
        asset: AssetId,
        operator: Account,
    },
    #[codec(index = 11)]
    SetHotkeyCommission {
        asset: AssetId,
        operator: Account,
        take: u16,
    },
    #[codec(index = 16)]
    ScheduleCommitReveal {
        asset: AssetId,
        version: u32,
        period: u16,
    },
    #[codec(index = 17)]
    CommitWeights {
        asset: AssetId,
        commit_hash: [u8; 32],
    },
    #[codec(index = 18)]
    RevealWeights {
        asset: AssetId,
        hotkey: Account,
        uids: WeightRow<u16>,
        values: WeightRow<u16>,
        salt: commit_reveal::Salt,
        version_key: u64,
    },
    #[codec(index = 19)]
    ScheduleWeightsVersion {
        asset: AssetId,
        version: u32,
        minimum: u64,
    },
    #[codec(index = 21)]
    SetRosterPolicy {
        asset: AssetId,
        version: u32,
        policy: roster::Policy,
    },
    #[codec(index = 20)]
    SetWeightsVersioned {
        asset: AssetId,
        weights: Weights,
        version_key: u64,
    },
    #[codec(index = 24)]
    ScheduleGradePolicy {
        asset: AssetId,
        version: u32,
        limits: grade_policy::Limits,
    },
    #[codec(index = 25)]
    CommitTimedWeights {
        asset: AssetId,
        commit_hash: [u8; 32],
        round: u64,
        ciphertext: timed_grades::Ciphertext,
    },
    #[codec(index = 26)]
    RelayTimedWeights {
        asset: AssetId,
        operator: Account,
        hotkey: Account,
        uids: WeightRow<u16>,
        values: WeightRow<u16>,
        salt: commit_reveal::Salt,
        version_key: u64,
    },
    #[codec(index = 30)]
    ScheduleMechanisms {
        asset: AssetId,
        version: u32,
        split: mechanisms::Shares,
    },
    #[codec(index = 31)]
    SetMechanismWeights {
        asset: AssetId,
        mechanism: u8,
        weights: Weights,
        version_key: u64,
    },
    #[codec(index = 32)]
    SetChildren {
        asset: AssetId,
        operator: Account,
        children: children::Links,
    },
    #[codec(index = 33)]
    SetChildTake {
        asset: AssetId,
        operator: Account,
        take: u16,
    },
    #[codec(index = 34)]
    MechanismGrade {
        asset: AssetId,
        mechanism: u8,
        grade: lane_grade::Grade,
    },
}
impl EpochCall {
    pub fn asset(&self) -> &AssetId {
        match self {
            Self::Enroll { asset }
            | Self::ScheduleMechanisms { asset, .. }
            | Self::SetMechanismWeights { asset, .. }
            | Self::MechanismGrade { asset, .. }
            | Self::SetChildren { asset, .. }
            | Self::SetChildTake { asset, .. }
            | Self::SetWeights { asset, .. }
            | Self::Settle { asset }
            | Self::Resign { asset }
            | Self::ScheduleConfig { asset, .. }
            | Self::CancelConfig { asset, .. }
            | Self::ServeAxon { asset, .. }
            | Self::PrepareHotkey { asset, .. }
            | Self::AcceptHotkey { asset, .. }
            | Self::CancelHotkey { asset }
            | Self::RetireHotkey { asset, .. }
            | Self::SetHotkeyCommission { asset, .. }
            | Self::ScheduleCommitReveal { asset, .. }
            | Self::CommitWeights { asset, .. }
            | Self::ScheduleWeightsVersion { asset, .. }
            | Self::SetRosterPolicy { asset, .. }
            | Self::SetWeightsVersioned { asset, .. }
            | Self::ScheduleGradePolicy { asset, .. }
            | Self::CommitTimedWeights { asset, .. }
            | Self::RelayTimedWeights { asset, .. }
            | Self::RevealWeights { asset, .. } => asset,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Member {
    pub account: Account,
    pub registered: u32,
    pub updated: u32,
    pub permitted: bool,
    pub weights: Weights,
    pub bonds: Roster<u16>,
}
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Receipt {
    pub through: u32,
    pub scheduled: u64,
    pub issued: u64,
    pub owner_reward: u64,
    /// (account, miner income, gross validator dividends)
    pub payouts: Roster<(Account, u64, u64)>,
}
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Pending {
    pub version: u32,
    pub config: Config,
    pub effective_after: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct State {
    pub pending: Option<Pending>,
    pub config: Config,
    /// Last consumed height. The next settlement covers (through, through+tempo].
    pub through: u32,
    pub consensus: Roster<u16>,
    pub members: Roster<Option<Member>>,
    pub last: Option<Receipt>,
}
impl State {
    /// UIDs remain stable when an owner schedules a switch to a smaller scoring mechanism.
    #[cfg(test)]
    fn add_member(&mut self, member: Member) -> Result<()> {
        let limit = self
            .pending
            .as_ref()
            .map_or(self.config.mode.uid_limits().roster, |p| {
                self.config
                    .mode
                    .uid_limits()
                    .roster
                    .min(p.config.mode.uid_limits().roster)
            });
        self.add_member_below(member, usize::from(limit))
    }
    fn add_member_below(&mut self, member: Member, limit: usize) -> Result<()> {
        if let Some(slot) = self.members.iter_mut().take(limit).find(|m| m.is_none()) {
            *slot = Some(member);
        } else if self.members.len() < limit {
            self.members
                .try_push(Some(member))
                .map_err(|_| "epoch roster is full")?;
        } else {
            return Err("epoch roster is full".into());
        }
        Ok(())
    }
    fn fits_uid_limit(&self, limit: u16) -> bool {
        self.members
            .iter()
            .skip(usize::from(limit))
            .all(Option::is_none)
    }
    fn fits(&self, config: &Config) -> Result<()> {
        if !self.fits_uid_limit(config.mode.uid_limits().roster) {
            return Err("active UIDs exceed the requested consensus capacity".into());
        }
        Ok(())
    }
}
#[frame_support::storage_alias]
type Epochs = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, State>;
#[derive(Clone, Copy, Encode, Decode, TypeInfo)]
pub(crate) struct Load {
    pub slots: u16,
    pub bytes: u32,
    pub null: bool,
}
#[frame_support::storage_alias]
type EpochLoads = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, Load>;

fn save(asset: &AssetId, s: &State) {
    null_rows::persist(asset, s, true)
}

fn store_roster(asset: &AssetId, s: &State, external_bytes: u32) {
    s.using_encoded(|bytes| {
        let load = Load {
            slots: s.members.len() as u16,
            bytes: bytes.len() as u32 + external_bytes,
            null: s.config.mode == Mode::Null,
        };
        EpochLoads::insert(asset, load);
        sp_io::storage::set(&Epochs::hashed_key_for(asset), bytes);
    });
}

/// v16 has at most 32 members, 32 weights and 32 bonds per row.
/// Newly written states always record their actual size beside the epoch.
pub(crate) fn load(asset: &AssetId) -> Load {
    EpochLoads::get(asset).unwrap_or(Load {
        slots: 32,
        bytes: 16 * 1024,
        null: false,
    })
}
// Keeping the virtual target in separate storage preserves the encoding of
// every existing roster, bond row and public epoch receipt.
#[derive(Default, Clone, Encode, Decode, TypeInfo)]
struct BurnColumn {
    consensus: u16,
    bonds: Roster<u16>,
}
#[frame_support::storage_alias]
type BurnColumns = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, BurnColumn>;
#[frame_support::storage_alias]
pub(crate) type LastBurn = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, u64, ValueQuery>;
#[frame_support::storage_alias]
type NextClose = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, u32>;
#[frame_support::storage_alias]
type Closed = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, u32>;
// Legacy v17 ring. The deadline migration retires these keys in bounded batches.
#[frame_support::storage_alias]
type Head = StorageValue<SiltEpochs, AssetId>;
#[frame_support::storage_alias]
type Links = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, (AssetId, AssetId)>;

pub fn state(asset: &AssetId) -> Option<State> {
    let mut s = Epochs::get(asset)?;
    null_rows::hydrate(asset, &mut s);
    Some(s)
}
pub fn pending(asset: &AssetId) -> Option<Pending> {
    Epochs::get(asset).and_then(|s| s.pending)
}
pub fn enrolled(asset: &AssetId, who: &Account) -> bool {
    let active = signing_operator(asset, who).ok();
    Epochs::get(asset).is_some_and(|s| {
        s.members
            .iter()
            .flatten()
            .any(|m| m.account == *who || Some(m.account) == active)
    })
}
pub fn closed_at(asset: &AssetId, height: u32) -> bool {
    Closed::get(asset) == Some(height)
}
pub(crate) fn overdue(asset: &AssetId, height: u32) -> bool {
    NextClose::get(asset).is_some_and(|due| due <= height)
}
pub fn ensure_current(asset: &AssetId, height: u32) -> Result<()> {
    if overdue(asset, height) {
        return Err("settle the completed subnet epoch first".into());
    }
    if delegation::deferred::ready(asset) {
        return Err("finishing subnet withdrawals at the previous boundary".into());
    }
    Ok(())
}

pub fn activate(asset: &AssetId, height: u32, config: &Config) -> Result<()> {
    config.validate()?;
    if Epochs::contains_key(asset) {
        return Err("epoch already active".into());
    }
    let next = height
        .checked_add(config.tempo)
        .ok_or("epoch deadline overflow")?;
    save(
        asset,
        &State {
            config: *config,
            pending: None,
            through: height,
            consensus: Default::default(),
            members: Default::default(),
            last: None,
        },
    );
    scheduler::reschedule(asset, Some(next));
    Ok(())
}

pub fn deactivate(asset: &AssetId, height: u32) -> Result<()> {
    if delegation::deferred::has_pending(asset) {
        return Err("subnet withdrawals are still settling".into());
    }
    let s = state(asset).ok_or("epoch not active")?;
    if s.through != height {
        return Err("epoch policy can only change at a settled boundary".into());
    }
    // v17 may still have an unvisited directory entry during the lazy migration.
    Links::remove(asset);
    children::deactivate(asset);
    commit_reveal::deactivate(asset);
    roster::deactivate(asset);
    weights_version::remove(asset);
    grade_policy::deactivate(asset);
    null_rows::forget(asset);
    Epochs::remove(asset);
    EpochLoads::remove(asset);
    #[cfg(feature = "key-migration-v31")]
    OwnerSeat::remove(asset);
    discovery::LastScores::remove(asset);
    discovery::LastMetrics::remove(asset);
    for member in s.members.iter().flatten() {
        commit_reveal::forget(asset, &member.account);
        grade_policy::forget_submissions(asset, &member.account);
        discovery::remove(asset, &member.account);
        hotkeys::detach(asset, &member.account);
    }
    mechanisms::remove(asset);
    BurnColumns::remove(asset);
    LastBurn::remove(asset);
    scheduler::reschedule(asset, None);
    Ok(())
}
pub fn reconfigure(asset: &AssetId, height: u32, config: &Config) -> Result<()> {
    config.validate()?;
    let mut s = state(asset).ok_or("epoch not active")?;
    s.fits(config)?;
    mechanisms::fits(asset, &s, config)?;
    if s.through != height {
        return Err("epoch policy can only change at a settled boundary".into());
    }
    let next = height
        .checked_add(config.tempo)
        .ok_or("epoch deadline overflow")?;
    s.config = *config;
    mechanisms::trim_for_mode(asset, &mut s);
    let stakes = children::Allocation::new(asset, &s, backing(asset, &s)).effective;
    set_permits(
        asset, &mut s,
        &stakes,
        &subnets::get(asset).ok_or("unknown subnet")?.owner,
    );
    save(asset, &s);
    scheduler::reschedule(asset, Some(next));
    Ok(())
}
#[cfg(feature = "sdk")]
pub(crate) fn preview_window(asset: &AssetId, height: u32) -> Result<()> {
    settle(asset, height)
}

pub fn on_height(height: u32) -> Result<()> {
    #[cfg(feature = "sdk")]
    let plan = crate::sdk::weights::epoch_plan(height);
    #[cfg(not(feature = "sdk"))]
    let plan = scheduler::plan(height, scheduler::MAX_BUDGET);
    delegation::deferred::drain_ready()?;
    subnets::index_existing();
    scheduler::execute(height, plan)
}

pub fn scoring_stake(asset: &AssetId) -> Option<Vec<u64>> {
    let s = state(asset)?;
    Some(children::Allocation::new(asset, &s, backing(asset, &s)).effective)
}
fn backing(asset: &AssetId, s: &State) -> Vec<u64> {
    s.members
        .iter()
        .map(|m| {
            m.as_ref()
                .and_then(|m| delegation::historical_validator(asset, &m.account))
                .map_or(0, |v| v.stake)
        })
        .collect()
}
#[cfg(feature = "key-migration-wire")]
#[frame_support::storage_alias]
type OwnerSeat = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, (Account, bool)>;

#[cfg(feature = "key-migration-wire")]
pub(crate) fn transfer_owner_permit(asset: &AssetId, previous: &Account, successor: &Account) -> Result<()> {
    let Some(mut s) = Epochs::get(asset) else { return Ok(()) };
    if s.config.mode == Mode::Null { return Ok(()) }
    let mut modifies_roster = false;
    let mut next_seat = None;
    for member in s.members.iter_mut().flatten() {
        if member.account == *previous {
            // A v30 permit merged these two reasons. Wait for one v31 election
            // rather than inventing an answer from today's backing.
            let (_, earned) = OwnerSeat::get(asset).filter(|(a, _)| a == previous)
                .ok_or("wait for the first v31 subnet permit election before transferring this owner's UID")?;
            member.permitted = earned;
            modifies_roster = true;
        } else if member.account == *successor {
            next_seat = Some((*successor, member.permitted));
            member.permitted = true;
            modifies_roster = true;
        }
    }
    if modifies_roster {
        // A permit is one fixed-size byte. Encoded roster length and external rows are unchanged.
        Epochs::insert(asset, s);
    }
    OwnerSeat::set(asset, next_seat);
    Ok(())
}

fn set_permits(_asset: &AssetId, s: &mut State, stakes: &[u64], owner: &Account) {
    let mut permit = vec![false; s.members.len()];
    if s.config.mode == Mode::Null {
        let eligible: Vec<_> = s.members.iter().map(Option::is_some).collect();
        if let Some(w) = scoring::winner(stakes, &eligible) {
            permit[w] = true;
        }
    } else {
        // Upstream's stable ascending is_topk_nonzero favors the later UID at a tie.
        let total: u64 = stakes.iter().sum();
        let weight: Vec<_> = stakes
            .iter()
            .map(|s| {
                ((u128::from(*s) << 32)
                    .checked_div(u128::from(total))
                    .unwrap_or(0)) as u64
            })
            .collect();
        let mut order: Vec<_> = (0..stakes.len()).filter(|&i| weight[i] > 0).collect();
        order.sort_by_key(|&i| weight[i]);
        for i in order.into_iter().rev().take(usize::from(s.config.permits)) {
            permit[i] = true;
        }
    }
    for (member, yes) in s.members.iter_mut().zip(permit) {
        if let Some(m) = member {
            let owner_seat = s.config.mode != Mode::Null && &m.account == owner;
            #[cfg(feature = "key-migration-v31")]
            if owner_seat {
                OwnerSeat::insert(_asset, (*owner, yes));
            }
            m.permitted = yes || owner_seat;
        }
    }
}
pub(crate) fn weights_change_pending(asset: &AssetId) -> bool {
    mechanisms::pending(asset)
        || commit_reveal::pending(asset)
        || weights_version::get(asset).pending.is_some()
        || grade_policy::get(asset).pending.is_some()
}

fn authorize_weights_change(
    asset: &AssetId,
    actor: &Account,
    state: &State,
    version: u32,
) -> Result<()> {
    let net = subnets::get(asset).ok_or("unknown subnet")?;
    if net.owner != *actor
        || net.fixed
        || net.version != version
        || version == u32::MAX
        || state.pending.is_some()
        || weights_change_pending(asset)
    {
        return Err(
            "current editable subnet owner and version with no pending weight policy required"
                .into(),
        );
    }
    Ok(())
}

pub fn dispatch(actor: &Account, height: u32, call: &EpochCall) -> Result<()> {
    with_transaction_opaque_err(|| {
        let result = apply(actor, height, call);
        if result.is_ok() {
            TransactionOutcome::Commit(result)
        } else {
            TransactionOutcome::Rollback(result)
        }
    })
    .map_err(|_| String::from("cannot start epoch transaction"))?
}
fn apply(actor: &Account, height: u32, call: &EpochCall) -> Result<()> {
    let asset = call.asset();
    if matches!(call, EpochCall::Settle { .. }) {
        return settle(asset, height);
    }
    ensure_current(asset, height)?;
    weights_version::check(call)?;
    let mut s = state(asset).ok_or("epoch not active")?;
    let signer = signing_operator(asset, actor).ok();
    let uid = s
        .members
        .iter()
        .position(|m| m.as_ref().is_some_and(|m| Some(m.account) == signer));
    match call {
        EpochCall::ScheduleMechanisms { version, split, .. } => {
            return mechanisms::schedule(asset, &s, actor, *version, split)
        }
        EpochCall::SetMechanismWeights {
            mechanism, weights, ..
        } => {
            return mechanisms::write(
                asset,
                &s,
                uid.ok_or("account not enrolled")?,
                height,
                *mechanism,
                weights,
            )
        }
        EpochCall::SetChildren {
            operator, children, ..
        } => return children::configure(asset, &s, actor, operator, Some(children), None),
        EpochCall::SetChildTake { operator, take, .. } => {
            return children::configure(asset, &s, actor, operator, None, Some(*take))
        }
        EpochCall::PrepareHotkey {
            hotkey, operator, ..
        } => {
            return hotkeys::prepare(asset, &s, actor, hotkey, operator.as_ref());
        }
        EpochCall::AcceptHotkey { coldkey, .. } => {
            hotkeys::accept(asset, &mut s, height, actor, coldkey)?;
        }
        EpochCall::CancelHotkey { .. } => return hotkeys::cancel(asset, actor),
        EpochCall::SetHotkeyCommission { operator, take, .. } => {
            hotkeys::ensure_cold(asset, operator, actor)?;
            return delegation::set_commission(asset, operator, height, *take);
        }
        EpochCall::SetRosterPolicy {
            version, policy, ..
        } => {
            return roster::configure(asset, &s, actor, *version, *policy);
        }
        EpochCall::Enroll { .. } => {
            let net = subnets::get(asset).ok_or("unknown subnet")?;
            if uid.is_some()
                || operator_for(asset, actor) != *actor
                || (!matches!(net.rules.admission, subnets::Admission::Open)
                    && !subnets::admitted(asset, actor))
            {
                return Err("epoch account already enrolled or admission required".into());
            }
            let permitted = s.config.mode != Mode::Null && *actor == net.owner;
            #[cfg(feature = "key-migration-v31")]
            if permitted { OwnerSeat::insert(asset, (*actor, false)); }
            roster::insert(
                asset,
                &mut s,
                &net.owner,
                Member {
                    account: *actor,
                    registered: height,
                    updated: height,
                    permitted,
                    weights: Default::default(),
                    bonds: Default::default(),
                },
            )?;
        }
        EpochCall::RetireHotkey { .. } | EpochCall::Resign { .. } => {
            let uid = if let EpochCall::RetireHotkey { operator, .. } = call {
                hotkeys::ensure_cold(asset, operator, actor)?;
                let index = s
                    .members
                    .iter()
                    .position(|m| m.as_ref().is_some_and(|m| m.account == *operator))
                    .ok_or("operator not enrolled")?;
                index
            } else {
                if operator_for(asset, actor) != *actor {
                    return Err("the coldkey controls linked UID retirement".into());
                }
                uid.ok_or("account not enrolled")?
            };
            roster::retire(asset, &mut s, uid, false)?;
        }
        EpochCall::ServeAxon { endpoint, .. } => {
            uid.ok_or("axon hotkey is not registered on this subnet")?;
            discovery::serve(asset, &operator_for(asset, actor), height, endpoint)?;
            return Ok(());
        }
        EpochCall::SetWeights { weights, .. } | EpochCall::SetWeightsVersioned { weights, .. } => {
            if commit_reveal::policy(asset).period != 0 {
                return Err("submit committed weights through reveal".into());
            }
            let index = uid.ok_or("account not enrolled")?;
            grade_policy::note_submission(
                asset,
                &s.members[index].as_ref().unwrap().account,
                0,
                height,
            )?;
            write_weights(asset, &mut s, index, height, weights)?;
        }
        EpochCall::ScheduleCommitReveal {
            version, period, ..
        } => {
            return commit_reveal::schedule(asset, actor, &s, *version, *period);
        }
        EpochCall::ScheduleWeightsVersion {
            version, minimum, ..
        } => {
            return weights_version::schedule(asset, actor, &s, *version, *minimum);
        }
        EpochCall::ScheduleGradePolicy {
            version, limits, ..
        } => {
            return grade_policy::schedule(asset, actor, &s, *version, *limits);
        }
        EpochCall::CommitWeights { .. }
        | EpochCall::CommitTimedWeights { .. }
        | EpochCall::RevealWeights { .. }
        | EpochCall::RelayTimedWeights { .. } => {
            lane_grade::apply(asset, &mut s, actor, height, 0, call)?
        }
        EpochCall::MechanismGrade {
            mechanism, grade, ..
        } => return lane_grade::apply_secondary(asset, &s, actor, height, *mechanism, grade),
        EpochCall::ScheduleConfig { version, .. } | EpochCall::CancelConfig { version, .. } => {
            let net = subnets::get(asset).ok_or("unknown subnet")?;
            if net.owner != *actor || net.fixed || net.version != *version {
                return Err("editable subnet owner and current version required".into());
            }
            if let EpochCall::ScheduleConfig { config, .. } = call {
                config.validate()?;
                s.fits(config)?;
                mechanisms::fits(asset, &s, config)?;
                if weights_change_pending(asset) {
                    return Err("finish the commit/reveal policy change first".into());
                }
                let due = NextClose::get(asset).ok_or("no further epoch")?;
                due.checked_add(config.tempo)
                    .ok_or("scheduled tempo overflow")?;
                (*version)
                    .checked_add(1)
                    .ok_or("policy version exhausted")?;
                s.pending = Some(Pending {
                    version: *version,
                    config: *config,
                    effective_after: due,
                });
            } else if s.pending.take().is_none() {
                return Err("no pending epoch configuration".into());
            }
        }
        EpochCall::Settle { .. } => unreachable!(),
    }
    save(asset, &s);
    Ok(())
}

fn write_weights(
    asset: &AssetId,
    s: &mut State,
    uid: usize,
    height: u32,
    weights: &Weights,
) -> Result<()> {
    if !s.members[uid].as_ref().is_some_and(|m| m.permitted) {
        return Err("validator has no epoch permit".into());
    }
    if weights.len() > usize::from(s.config.mode.uid_limits().weight_targets) {
        return Err("too many targets for the subnet consensus".into());
    }
    // In a fresh Yuma subnet the no-stake bootstrap allocates to real
    // miners. Refuse a burn vote that this window could never honor.
    // Mature subnets cannot return to bootstrap: gross issuance is monotonic.
    if s.config.mode != Mode::Null
        && weights.iter().any(|(target, _)| *target == BURN_UID)
        && subnets::get(asset).is_some_and(|net| net.issued == 0)
        && backing(asset, s).iter().all(|&stake| stake == 0)
    {
        return Err(
            "Yuma burn weights require a funded validator after fair-launch bootstrap".into(),
        );
    }
    let mut weights = weights.to_vec();
    weights.sort_unstable_by_key(|(uid, _)| *uid);
    if weights.windows(2).any(|p| p[0].0 == p[1].0)
        || weights.iter().any(|(target, _)| {
            *target != BURN_UID
                && !s
                    .members
                    .get(usize::from(*target))
                    .is_some_and(Option::is_some)
        })
    {
        return Err("duplicate or unknown weight target".into());
    }
    if s.config.mode != Mode::Null {
        scoring::upscale_row(&mut weights);
    }
    grade_policy::validate(asset, s, uid, &weights)?;
    let m = s.members[uid].as_mut().ok_or("account not enrolled")?;
    m.weights = weights.try_into().map_err(|_| "too many weights")?;
    m.updated = height;
    Ok(())
}

fn valid_weights<'a>(
    s: &'a State,
    owner: &'a Account,
    uid: usize,
    member: &'a Member,
    earliest: Option<u32>,
) -> impl Iterator<Item = (usize, u16)> + 'a {
    member.weights.iter().filter_map(move |&(target, weight)| {
        if target == BURN_UID {
            return Some((s.members.len(), weight));
        }
        let j = usize::from(target);
        let other = s.members.get(j)?.as_ref()?;
        (member.updated > other.registered
            && earliest.is_none_or(|h| h >= other.registered)
            && (uid != j || member.account == *owner))
            .then_some((j, weight))
    })
}

fn yuma_scores(
    asset: &AssetId,
    s: &State,
    owner: &Account,
    stakes: &[u64],
    eligible: &[bool],
    end: u32,
    targets: usize,
    mechanism: u8,
    old_burn: Option<&BurnColumn>,
) -> scoring::Scores {
    let n = s.members.len();
    let has_burn = targets > n;
    let mut active = vec![false; n];
    let mut rows = vec![vec![0; targets]; n];
    let mut previous = vec![vec![0; targets]; n];
    let mut present = vec![vec![false; targets]; n];
    let mut consensus = s.consensus.to_vec();
    if has_burn && !consensus.is_empty() {
        consensus.resize(n, 0);
        consensus.push(old_burn.as_ref().map_or(0, |history| history.consensus));
    }
    let reveal_policy = commit_reveal::policy(asset);
    for (i, member) in s.members.iter().enumerate() {
        let Some(m) = member else { continue };
        active[i] = m.permitted && m.updated.saturating_add(s.config.activity_cutoff) >= end;
        for (j, &bond) in m.bonds.iter().enumerate().take(n) {
            previous[i][j] = bond;
        }
        if let Some(history) = &old_burn {
            previous[i][n] = history.bonds.get(i).copied().unwrap_or(0);
        }
        if !m.permitted {
            continue;
        }
        let earliest = commit_reveal::earliest(
            asset,
            &lane_grade::queue_id(&m.account, mechanism),
            &reveal_policy,
        );
        for (j, weight) in valid_weights(s, owner, i, m, earliest) {
            rows[i][j] = weight;
            present[i][j] = true;
        }
    }
    scoring::evaluate(
        &s.config,
        &scoring::Inputs {
            eligible,
            stakes,
            active: &active,
            rows: &rows,
            previous: &previous,
            present: &present,
            consensus: &consensus,
        },
        false,
    )
}

struct TrackResult {
    miners: Vec<u64>,
    validators: Vec<u64>,
    burn: u64,
    metrics: Vec<discovery::Metrics>,
    visible: Roster<(u64, u64)>,
}
#[allow(clippy::too_many_arguments)]
fn score_track(
    asset: &AssetId,
    s: &mut State,
    owner: &Account,
    stakes: &[u64],
    eligible: &[bool],
    end: u32,
    first_epoch: bool,
    miner_budget: u64,
    dividend_budget: u64,
    mechanism: u8,
    display_budget: u64,
    old_burn: Option<BurnColumn>,
    external_burn: bool,
) -> Result<(TrackResult, Option<BurnColumn>)> {
    let n = s.members.len();
    let has_burn = external_burn
        || old_burn.is_some()
        || s.members
            .iter()
            .flatten()
            .any(|m| m.weights.iter().any(|(uid, _)| *uid == BURN_UID));
    let targets = n + usize::from(has_burn);
    let no_stake = stakes.iter().all(|&v| v == 0);
    let bootstrap = s.config.mode != Mode::Null && first_epoch && no_stake;
    let scores = if s.config.mode == Mode::Null || bootstrap {
        let mut row = vec![0; targets];
        if let Some(i) = scoring::winner(&stakes, &eligible).filter(|_| !bootstrap) {
            let member = s.members[i].as_ref().expect("eligible registered winner");
            let policy = commit_reveal::policy(asset);
            let earliest = commit_reveal::earliest(
                asset,
                &lane_grade::queue_id(&member.account, mechanism),
                &policy,
            );
            for (target, weight) in valid_weights(s, owner, i, member, earliest) {
                row[target] = u64::from(weight);
            }
        }
        scoring::null_scores(&stakes, &eligible, row, targets)
    } else {
        yuma_scores(
            asset,
            s,
            owner,
            &stakes,
            &eligible,
            end,
            targets,
            mechanism,
            old_burn.as_ref(),
        )
    };
    let total_miner: u128 = scores.miner.iter().copied().map(u128::from).sum();
    let total_dividend: u128 = scores.validator.iter().copied().map(u128::from).sum();
    let fraction =
        |score: u64, total| ((u128::from(score) << 32).checked_div(total).unwrap_or(0)) as u64;
    let visible = (0..n)
        .map(|uid| {
            (
                fraction(scores.miner[uid], total_miner),
                fraction(scores.validator[uid], total_dividend),
            )
        })
        .collect::<Vec<_>>();
    let visible = Roster::try_from(visible).map_err(|_| "epoch score roster overflow")?;
    s.consensus = scores.consensus[..n]
        .to_vec()
        .try_into()
        .map_err(|_| "epoch consensus too large")?;
    let miners = scoring::apportion(&scores.miner, miner_budget);
    let burn = miners.get(n).copied().unwrap_or(0);
    let validators = scoring::apportion(&scores.validator, dividend_budget);
    let metrics: Vec<_> = (0..n)
        .map(|uid| discovery::Metrics {
            emission: scores
                .display
                .emission(uid, display_budget, miners[uid] + validators[uid]),
            incentive: scores.display.incentive[uid],
            dividends: scores.display.dividends[uid],
            validator_trust: scores.display.validator_trust[uid],
        })
        .collect();
    set_permits(asset, s, stakes, owner);
    for (i, m) in s
        .members
        .iter_mut()
        .enumerate()
        .filter_map(|(i, m)| Some((i, m.as_mut()?)))
    {
        if s.config.mode != Mode::Null && !bootstrap {
            m.bonds = if m.permitted {
                scores.bonds[i][..n]
                    .to_vec()
                    .try_into()
                    .map_err(|_| "epoch bonds too large")?
            } else {
                Default::default()
            };
        }
    }
    let history = if has_burn {
        let mut history = old_burn.unwrap_or_default();
        history.consensus = scores.consensus.get(n).copied().unwrap_or(0);
        if s.config.mode != Mode::Null && !bootstrap {
            history.bonds = s
                .members
                .iter()
                .enumerate()
                .map(|(i, member)| {
                    if member.as_ref().is_some_and(|m| m.permitted) {
                        scores.bonds[i][n]
                    } else {
                        0
                    }
                })
                .collect::<Vec<_>>()
                .try_into()
                .map_err(|_| "burn bond roster too large")?;
        }
        if history.consensus != 0 || history.bonds.iter().any(|&bond| bond != 0) {
            Some(history)
        } else {
            None
        }
    } else {
        None
    };
    Ok((
        TrackResult {
            miners,
            validators,
            burn,
            metrics,
            visible,
        },
        history,
    ))
}

fn settle(asset: &AssetId, height: u32) -> Result<()> {
    if delegation::deferred::ready(asset) {
        return Err("finishing subnet withdrawals at the previous boundary".into());
    }
    let end = NextClose::get(asset).ok_or("epoch not scheduled")?;
    if height < end {
        return Err("epoch is not due".into());
    }
    let mut s = Epochs::get(asset).ok_or("epoch not active")?;
    let net = subnets::get(asset).ok_or("unknown subnet")?;
    let n = s.members.len();
    let inheritance = children::Allocation::new(asset, &s, backing(asset, &s));
    let stakes = &inheritance.effective;
    let no_stake = stakes.iter().all(|&v| v == 0);
    let bootstrap = s.config.mode != Mode::Null && net.issued == 0 && no_stake;
    let eligible: Vec<_> = s.members.iter().map(Option::is_some).collect();
    let full_rows = s.config.mode != Mode::Null;
    let external_burn = if full_rows {
        null_rows::hydrate(asset, &mut s);
        false
    } else {
        let winner = scoring::winner(stakes, &eligible);
        null_rows::hydrate_winner(asset, &mut s, winner)
    };
    let first_age = s
        .through
        .checked_sub(net.born)
        .ok_or("epoch precedes subnet")?
        .checked_add(1)
        .ok_or("invalid subnet age")?;
    let end_age = end
        .checked_sub(net.born)
        .ok_or("epoch precedes subnet")?
        .checked_add(1)
        .ok_or("invalid subnet age")?;
    let start_allowance = crate::issued_through(first_age);
    let end_allowance = crate::issued_through(end_age);
    let scheduled = end_allowance - start_allowance;
    // Differences of cumulative entitlements conserve grains across windows and halvings.
    let prior = subnets::role_entitlements(net.rules.split, start_allowance);
    let through = subnets::role_entitlements(net.rules.split, end_allowance);
    let [mut miner_budget, mut owner_budget, mut dividend_budget] =
        core::array::from_fn(|i| through[i] - prior[i]);
    if no_stake && (s.config.mode == Mode::Null || bootstrap) {
        miner_budget += dividend_budget;
        dividend_budget = 0;
    }
    if !eligible.iter().any(|&m| m) {
        owner_budget = 0;
    }
    let split = mechanisms::get(asset).split;
    let miner_parts = mechanisms::budgets(&split, miner_budget);
    let dividend_parts = mechanisms::budgets(&split, dividend_budget);
    let term_budgets = mechanisms::budgets(&split, miner_budget + dividend_budget);
    let mut miners = vec![0; n];
    let mut gross_validators = vec![0; n];
    let mut burn = 0;
    let mut metrics = vec![discovery::Metrics::default(); n];
    let mut visible = vec![(0u64, 0u64); n];
    // The primary mechanism mutates the shared roster's permit cache; score it last
    // so all mechanisms observe the same pre-settlement permits and stake.
    for idx in (0..split.len()).rev() {
        let part = if s.config.mode == Mode::Null {
            miner_parts[idx] + dividend_parts[idx]
        } else {
            term_budgets[idx]
        };
        let result = if idx == 0 {
            let (result, history) = score_track(
                asset,
                &mut s,
                &net.owner,
                stakes,
                &eligible,
                end,
                net.issued == 0,
                miner_parts[idx],
                dividend_parts[idx],
                0,
                part,
                BurnColumns::get(asset),
                external_burn,
            )?;
            if let Some(h) = history {
                BurnColumns::insert(asset, h);
            } else {
                BurnColumns::remove(asset);
            }
            result
        } else {
            let (mut track, old) = mechanisms::open(asset, idx as u8, &s);
            let (result, history) = score_track(
                asset,
                &mut track,
                &net.owner,
                stakes,
                &eligible,
                end,
                net.issued == 0,
                miner_parts[idx],
                dividend_parts[idx],
                idx as u8,
                part,
                old,
                false,
            )?;
            mechanisms::save_history(asset, idx as u8, track, history);
            result
        };
        if split.len() > 1 {
            let payouts = s
                .members
                .iter()
                .enumerate()
                .filter_map(|(i, m)| {
                    Some((m.as_ref()?.account, result.miners[i], result.validators[i]))
                })
                .collect::<Vec<_>>();
            mechanisms::LastTerms::insert(
                asset,
                idx as u8,
                mechanisms::Terms {
                    through: end,
                    miner_budget: miner_parts[idx],
                    dividend_budget: dividend_parts[idx],
                    burned: result.burn,
                    scores: result.visible.clone(),
                    metrics: result
                        .metrics
                        .clone()
                        .try_into()
                        .map_err(|_| "metric capacity")?,
                    payouts: payouts.try_into().map_err(|_| "payout capacity")?,
                },
            );
        }
        let weighted = |x: u64| {
            if split.len() == 1 {
                x
            } else {
                mechanisms::weighted(x, part, miner_budget + dividend_budget, idx == 0)
            }
        };
        burn += result.burn;
        for i in 0..n {
            miners[i] += result.miners[i];
            gross_validators[i] += result.validators[i];
            let m = &result.metrics[i];
            metrics[i].emission += if s.config.mode == Mode::Null {
                m.emission
            } else {
                weighted(m.emission)
            };
            // Subtensor's aggregate initializes incentive from mechanism zero.
            if idx == 0 {
                metrics[i].incentive += weighted(u64::from(m.incentive)) as u16;
            }
            metrics[i].dividends += weighted(u64::from(m.dividends)) as u16;
            metrics[i].validator_trust += weighted(u64::from(m.validator_trust)) as u16;
            visible[i].0 += weighted(result.visible[i].0);
            visible[i].1 += weighted(result.visible[i].1);
        }
    }
    discovery::LastScores::insert(
        asset,
        Roster::try_from(visible).map_err(|_| "epoch score roster overflow")?,
    );
    discovery::LastMetrics::insert(
        asset,
        Roster::try_from(metrics).map_err(|_| "epoch metrics roster overflow")?,
    );
    let validators = inheritance.distribute(&gross_validators);
    let mut payouts = Roster::default();
    // Burn is gross issuance with no credit to any account. It consumes the
    // exact same scheduled allocation and cap headroom as a paid miner.
    let mut issued = owner_budget
        .checked_add(burn)
        .ok_or("epoch burn overflow")?;
    // Snapshot and pay dividends before compounding this period's new miner stake.
    for (i, member) in s.members.iter().enumerate() {
        let Some(m) = member else { continue };
        if validators[i] > 0 {
            if delegation::historical_validator(asset, &m.account).is_none_or(|pool| pool.shares == 0) {
                // A child can earn a take entirely from borrowed scoring weight.
                // Its work key never controls the coldkey's spendable reward.
                subnets::credit(asset, &operator_roles(asset, &m.account).0, validators[i])?;
                continue;
            }
            delegation::pay_dividend_at(
                asset,
                &m.account,
                validators[i],
                s.through.max(m.registered),
            )?;
        }
    }
    for (i, member) in s.members.iter_mut().enumerate() {
        let Some(m) = member else { continue };
        if miners[i] > 0 {
            delegation::credit_miner_reward(asset, &m.account, miners[i])?;
        }
        issued = issued
            .checked_add(miners[i])
            .and_then(|x| x.checked_add(validators[i]))
            .ok_or("epoch payout overflow")?;
        payouts
            .try_push((m.account, miners[i], validators[i]))
            .map_err(|_| "epoch payout roster overflow")?;
    }
    subnets::credit(asset, &net.owner, owner_budget)?;
    subnets::record_epoch_issuance(asset, issued, burn)?;
    if burn == 0 {
        LastBurn::remove(asset);
    } else {
        LastBurn::insert(asset, burn);
    }
    if children::advance(asset) {
        let new_stakes = children::Allocation::new(asset, &s, backing(asset, &s)).effective;
        set_permits(asset, &mut s, &new_stakes, &net.owner);
    }
    mechanisms::advance(asset, &mut s)?;
    commit_reveal::advance(asset, &s)?;
    weights_version::advance(asset, s.config)?;
    grade_policy::advance(asset, s.config)?;
    s.through = end;
    s.last = Some(Receipt {
        through: end,
        scheduled,
        issued,
        owner_reward: owner_budget,
        payouts,
    });
    if let Some(change) = s.pending.take() {
        subnets::apply_epoch_config(asset, change.version, change.config)?;
        s.config = change.config;
        mechanisms::trim_for_mode(asset, &mut s);
        let new_stakes = children::Allocation::new(asset, &s, backing(asset, &s)).effective;
        set_permits(asset, &mut s, &new_stakes, &net.owner);
    }
    let next = end.checked_add(s.config.tempo);
    scheduler::reschedule(asset, next);
    delegation::deferred::after_window(asset, next)?;
    Closed::insert(asset, end);
    null_rows::persist(asset, &s, full_rows);
    Ok(())
}
