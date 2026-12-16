//! # Silt seats
//!
//! Permissionless, post-quantum consensus membership for Silt (DESIGN.md "Consensus").
//!
//! - Any account can permanently bond **10 SILT** for one seat (one per account; no cap on
//!   the number of seats; no unbond).
//! - A new seat proves it is online with check-ins over a probation period, then waits for
//!   admission, which is capped per epoch (`max(E / 10, 4)`).
//! - Eligible (`Active`) seats lead slots (**Silt slots**: one leader per 3-second slot,
//!   drawn from a seed fixed one epoch ahead from the last finalized block; after Aura) and
//!   are drawn each epoch into the finality committee (**Silt finality**, after GRANDPA).
//! - Seats that miss led slots or committee votes become inactive until they check in.
//! - Provable equivocation burns the bond and bans the seat's keys.
//! - An offline emergency key may, only after a long finality stall, re-draw the committee
//!   from recent block producers.
//! - Each block's SILT subsidy plus all fees go to a pot, split equally among the seats
//!   seen that epoch.
//!
//! The specification is `silt/PHASE3.md`. All signatures are ML-DSA-65.

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub use pallet::*;

mod draw;
mod finality;
mod rewards;
pub mod session;
pub mod types;
pub mod weights;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod scale;

pub use rewards::RewardSink;
pub use session::{OffenceTime, OnSeatAuthor, OnValidatorKey, SeatOffence, SiltSessionKeys, SILT_KEY_TYPE};
pub use types::*;

use alloc::vec::Vec;
use codec::Encode;
use frame_support::{
    pallet_prelude::*,
    traits::{
        fungible::{Inspect, InspectHold, Mutate, MutateHold, Balanced},
        tokens::{Fortitude, Precision, Preservation, Restriction},
    },
    PalletId,
};
use frame_system::pallet_prelude::*;
use sp_core::H256;
use sp_runtime::traits::{AccountIdConversion, Saturating, Zero};
use sp_silt_consensus::{
    self as primitives, BlockEquivocationProof, ConsensusKey, EmergencyRedraw,
    FinalityCertificate, KeyGen, KeyHash, SeatId, SetId, Signature, VoteEquivocationProof,
    context,
};

pub use weights::WeightInfo;

const LOG_TARGET: &str = "runtime::silt-seats";

/// Most committee members any set may have (the genesis `committee_size` is clamped to it).
pub const MAX_COMMITTEE: u32 = 1_024;
/// Bitmap bytes for [`MAX_COMMITTEE`] members.
pub const MAX_COMMITTEE_BITMAP: u32 = MAX_COMMITTEE / 8;
/// Admission cap: `max(E × ADMISSION_PERCENT / 100, MIN_ADMISSIONS_PER_EPOCH)`.
pub const ADMISSION_PERCENT: u32 = 10;
pub const MIN_ADMISSIONS_PER_EPOCH: u32 = 4;
/// Queue pops (admissions, returns and stale skips) per block.
pub const MAX_ADMISSIONS_PER_BLOCK: u32 = 64;
pub const MAX_MISSED_LED_SLOTS: u8 = 3;
/// Where genesis.py writes the predecessor record of a chain migrated from Silt v1
/// (silt/migration/genesis.py `PREDECESSOR_KEY`).
pub const PREDECESSOR_KEY: &[u8] = b"silt:v2:predecessor";
pub const MAX_MISSED_VOTE_SETS: u8 = 2;
pub const MAX_SKIPPED_SLOTS_COUNTED: u64 = 64;
pub const FORCED_CHANGE_DELAY: u32 = 10;
/// Seed domain of the automatic stall recovery's committee draw.
pub const AUTO_STALL_DOMAIN: &[u8] = b"silt/auto-stall-recovery/v1";
/// Buckets the stall rule's block count is kept in (`window_slots / STALL_BUCKETS` slots each).
pub const STALL_BUCKETS: u64 = 10;

/// Automatic stall recovery (silt/NPOS.md deviation 14; W7 SR-1 to SR-3). All in slots (3 s)
/// or blocks. A forced change needs every one of these:
/// - no checkpoint noted for `stall_slots`, and at least `min_blocks_since_noted` blocks built
///   on the last noted one (slots alone don't make a stall: a node whose clock jumped, or a
///   chain that barely moves, sees many slots and few blocks);
/// - at least `min_blocks_in_window` blocks in the last `window_slots` slots;
/// - the session's validators (all of them, `SessionSeats`) that produced a block in the last
///   `window_slots` are more than half of them (in a split at most one side can have that);
/// - those producers are also more than half of the current (stalled) committee, or else the
///   stall has lasted `long_stall_slots` (the two sides of a long split may have elected
///   different validator sets; only the committee both sides share decides early);
/// - no forced change in the last `repeat_gap_slots`.
#[derive(Clone, Copy, PartialEq, Eq, RuntimeDebug, Encode, Decode, TypeInfo, MaxEncodedLen)]
pub struct StallRules {
    pub stall_slots: u64,
    pub long_stall_slots: u64,
    pub window_slots: u64,
    pub min_blocks_since_noted: u32,
    pub min_blocks_in_window: u32,
    pub repeat_gap_slots: u64,
}
pub const PAYOUT_BATCH: u32 = 256;
pub const COMMITTEE_HISTORY: u64 = 168;
pub const KEY_ROTATION_COOLDOWN: u64 = 1;
/// Epochs after its import during which a keyless founding seat that registers its first
/// key becomes Active at its first check-in, outside the admission queue and cap
/// (DESIGN.md "Founding seats"; Lee, Dec 8). 168 one-hour epochs = 7 days.
pub const FOUNDING_KEY_WINDOW: u64 = 168;
/// `Ready::queued_at` of a seat in the founding queue (never a `ReadyQueue` index).
pub const FOUNDING_QUEUED: u32 = u32::MAX;
/// Certificates may prove blocks this far back (`BlockHashCount`).
pub const MAX_CERT_AGE: u32 = 9_600;
/// Pending payout epochs kept in the queue.
pub const MAX_PAYOUT_QUEUE: u32 = 64;

/// Equivocations older than this many sessions are not slashed: 27 eras of 6 sessions, the
/// staking slash deferral. Within it the offender's stake is still bonded (validators unbond
/// over 28 eras), so staking slashes the exposure of the era it happened in (C-H2).
pub const OFFENCE_MAX_AGE_SESSIONS: u32 = 27 * 6;
/// Transaction priority of check-ins.
pub const CHECK_IN_PRIORITY: TransactionPriority = 1 << 20;
/// Transaction priority of equivocation reports.
pub const REPORT_PRIORITY: TransactionPriority = 1 << 40;

pub type BalanceOf<T> =
    <<T as Config>::Currency as Inspect<<T as frame_system::Config>::AccountId>>::Balance;
pub type CommitteeOf = BoundedVec<(SeatId, KeyGen), ConstU32<MAX_COMMITTEE>>;

/// Called when a seat's bond is burned, so other issuance counters can follow.
pub trait OnSeatBurn<Balance> {
    fn burned(amount: Balance);
}
impl<B> OnSeatBurn<B> for () {
    fn burned(_: B) {}
}

#[frame_support::pallet]
pub mod pallet {
    use super::*;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config:
        frame_system::Config<Hash = H256, RuntimeEvent: From<Event<Self>>>
        + frame_system::offchain::CreateBare<Call<Self>>
    {
        /// SILT.
        type Currency: Inspect<Self::AccountId>
            + InspectHold<Self::AccountId, Reason = Self::RuntimeHoldReason>
            + Mutate<Self::AccountId>
            + MutateHold<Self::AccountId>
            + Balanced<Self::AccountId>;
        type RuntimeHoldReason: From<HoldReason>;
        /// The bond of one seat (10 SILT).
        #[pallet::constant]
        type SeatBond: Get<BalanceOf<Self>>;
        /// Slot duration in milliseconds (3,000).
        #[pallet::constant]
        type SlotDuration: Get<u64>;
        /// Burned bonds are reported here.
        type OnBurn: OnSeatBurn<BalanceOf<Self>>;
        /// Silt v2: membership comes from `pallet-session` (see [`session`]). Bonding,
        /// check-in admission, seat payouts and bond burning are then off.
        #[pallet::constant]
        type SessionDriven: Get<bool>;
        /// Session-driven: equivocations are reported here (to staking's offences).
        type OnOffence: SeatOffence<Self::AccountId>;
        /// Session-driven: each block's author (era points).
        type OnAuthor: OnSeatAuthor<Self::AccountId>;
        /// Session-driven: sets the session keys after `set_validator_key`.
        type OnValidatorKey: OnValidatorKey<Self::AccountId>;
        /// Automatic stall recovery (silt/NPOS.md deviation 14), session-driven mode only:
        /// see [`StallRules`]. `None` turns it off.
        #[pallet::constant]
        type StallRecovery: Get<Option<StallRules>>;
        /// Session-driven redraw (W7 SR-4): `Some(n)` draws each session's committee only from
        /// the eligible seats that produced a block in the last `n` sessions, and keeps the
        /// current committee (retrying next session) unless those are more than half of the
        /// session's validators. `None`: the plain draw from every eligible seat.
        #[pallet::constant]
        type RecentProducerSessions: Get<Option<u32>>;
        /// The most precommits a finality certificate may carry: the largest committee the
        /// runtime can draw. `note_finality` refuses a longer certificate before any
        /// signature is checked, and genesis refuses more initial seats. At most
        /// [`MAX_COMMITTEE`].
        #[pallet::constant]
        type MaxFinalitySigners: Get<u32>;
        type WeightInfo: WeightInfo;
    }

    #[pallet::composite_enum]
    pub enum HoldReason {
        /// The permanent 10-SILT seat bond.
        SeatBond,
    }

    /// The reward pot account.
    pub const POT_ID: PalletId = PalletId(*b"silt/sts");

    // ---------------------------------------------------------------- storage: seats

    #[pallet::storage]
    pub type Params<T> = StorageValue<_, types::SeatParams, ValueQuery>;

    #[pallet::storage]
    pub type NextSeatId<T> = StorageValue<_, SeatId, ValueQuery>;

    #[pallet::storage]
    pub type Seats<T: Config> = StorageMap<_, Twox64Concat, SeatId, Seat<T::AccountId>>;

    #[pallet::storage]
    pub type SeatOf<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, SeatId>;

    #[pallet::storage]
    pub type SeatKeys<T> =
        StorageDoubleMap<_, Twox64Concat, SeatId, Twox64Concat, KeyGen, ConsensusKey>;

    #[pallet::storage]
    pub type KeyOwner<T> = StorageMap<_, Identity, KeyHash, SeatId>;

    #[pallet::storage]
    pub type BannedKeys<T> = StorageMap<_, Identity, KeyHash, ()>;

    #[pallet::storage]
    pub type LastCheckInWindow<T> = StorageMap<_, Twox64Concat, SeatId, u32>;

    #[pallet::storage]
    pub type PendingRotation<T> = StorageMap<_, Twox64Concat, SeatId, ()>;

    #[pallet::storage]
    pub type LastRotationEpoch<T> = StorageMap<_, Twox64Concat, SeatId, u64>;

    #[pallet::storage]
    pub type EligibleCount<T> = StorageValue<_, u32, ValueQuery>;

    #[pallet::storage]
    pub type Eligible<T> = StorageMap<_, Twox64Concat, u32, SeatId>;

    #[pallet::storage]
    pub type ReadyHead<T> = StorageValue<_, u32, ValueQuery>;

    #[pallet::storage]
    pub type ReadyTail<T> = StorageValue<_, u32, ValueQuery>;

    #[pallet::storage]
    pub type ReadyQueue<T> = StorageMap<_, Twox64Concat, u32, SeatId>;

    #[pallet::storage]
    pub type AdmittedThisEpoch<T> = StorageValue<_, u32, ValueQuery>;

    #[pallet::storage]
    pub type AdmissionCap<T> = StorageValue<_, u32, ValueQuery>;

    /// Admissions of this epoch's batch are still running (more than one block's worth).
    #[pallet::storage]
    pub type AdmissionsOpen<T> = StorageValue<_, bool, ValueQuery>;

    /// Keyless founding seats that may still take the one-time founding fast path: the
    /// first epoch in which they no longer can (import epoch + `FOUNDING_KEY_WINDOW`).
    /// Taken (removed) by the seat's first check-in, inside or outside the window.
    #[pallet::storage]
    pub type FoundingDeadline<T> = StorageMap<_, Twox64Concat, SeatId, u64>;

    /// Founding seats that took the fast path and join `Eligible` at the next epoch start,
    /// ahead of the normal queue and outside the cap (FIFO, `FoundingHead..FoundingTail`).
    #[pallet::storage]
    pub type FoundingQueue<T> = StorageMap<_, Twox64Concat, u32, SeatId>;

    #[pallet::storage]
    pub type FoundingHead<T> = StorageValue<_, u32, ValueQuery>;

    #[pallet::storage]
    pub type FoundingTail<T> = StorageValue<_, u32, ValueQuery>;

    /// The founding-queue entries this epoch admits: the tail at the epoch start. Seats
    /// that check in during the epoch wait for the next boundary.
    #[pallet::storage]
    pub type FoundingDrainTo<T> = StorageValue<_, u32, ValueQuery>;

    // ---------------------------------------------------------------- storage: clock

    /// Slot of block #1.
    #[pallet::storage]
    pub type GenesisSlot<T> = StorageValue<_, u64>;

    /// Genesis hash, written in block #1.
    #[pallet::storage]
    pub type GenesisHash<T> = StorageValue<_, H256, ValueQuery>;

    #[pallet::storage]
    pub type CurrentSlot<T> = StorageValue<_, u64, ValueQuery>;

    #[pallet::storage]
    pub type CurrentEpoch<T> = StorageValue<_, u64, ValueQuery>;

    #[pallet::storage]
    pub type EpochSeeds<T> = StorageMap<_, Twox64Concat, u64, [u8; 32]>;

    /// The author seat of the current block (from the pre-digest).
    #[pallet::storage]
    pub type CurrentAuthor<T> = StorageValue<_, SeatId>;

    // ---------------------------------------------------------------- storage: finality

    #[pallet::storage]
    pub type CurrentSetId<T> = StorageValue<_, SetId, ValueQuery>;

    #[pallet::storage]
    pub type Committee<T> = StorageMap<_, Twox64Concat, SetId, CommitteeOf>;

    #[pallet::storage]
    pub type PendingChange<T> = StorageValue<_, (SetId, u32)>;

    #[pallet::storage]
    pub type PendingForced<T> = StorageValue<_, (SetId, u32, (u32, H256))>;

    #[pallet::storage]
    pub type LastForced<T> = StorageValue<_, (SetId, u32, (u32, H256))>;

    #[pallet::storage]
    pub type SetParticipation<T> =
        StorageMap<_, Twox64Concat, SetId, BoundedVec<u8, ConstU32<MAX_COMMITTEE_BITMAP>>>;

    #[pallet::storage]
    pub type SetCertCount<T> = StorageMap<_, Twox64Concat, SetId, u32, ValueQuery>;

    /// The last finalized block proven on chain: (number, hash, slot).
    #[pallet::storage]
    pub type LastNoted<T> = StorageValue<_, (u32, H256, u64), ValueQuery>;

    #[pallet::storage]
    pub type LastProduced<T> = StorageMap<_, Twox64Concat, SeatId, u64>;

    // ---------------------------------------------------------------- storage: rewards

    #[pallet::storage]
    pub type LastSeenEpoch<T> = StorageMap<_, Twox64Concat, SeatId, u64>;

    #[pallet::storage]
    pub type EpochActive<T> = StorageDoubleMap<_, Twox64Concat, u64, Twox64Concat, u32, SeatId>;

    #[pallet::storage]
    pub type EpochActiveCount<T> = StorageMap<_, Twox64Concat, u64, u32, ValueQuery>;

    #[pallet::storage]
    pub type EpochPot<T: Config> = StorageMap<_, Twox64Concat, u64, BalanceOf<T>, ValueQuery>;

    /// Epochs waiting for payout, oldest first.
    #[pallet::storage]
    pub type PayoutQueue<T> = StorageValue<_, BoundedVec<u64, ConstU32<MAX_PAYOUT_QUEUE>>, ValueQuery>;

    /// Payout in progress: (epoch, next index, per seat).
    #[pallet::storage]
    pub type PayoutCursor<T: Config> = StorageValue<_, (u64, u32, BalanceOf<T>)>;

    /// Everything routed into the pot (subsidy plus fees).
    #[pallet::storage]
    pub type TotalRouted<T: Config> = StorageValue<_, BalanceOf<T>, ValueQuery>;

    /// Everything paid out of the pot.
    #[pallet::storage]
    pub type TotalPaid<T: Config> = StorageValue<_, BalanceOf<T>, ValueQuery>;

    // ---------------------------------------------------------------- storage: emergency

    #[pallet::storage]
    pub type EmergencyKey<T> = StorageValue<_, ConsensusKey>;

    // ---------------------------------------------------------------- storage: v2 (NPoS)

    /// Session-driven: the seat of each session validator, by validator index.
    #[pallet::storage]
    pub type SessionSeats<T> =
        StorageValue<_, BoundedVec<Option<SeatId>, ConstU32<MAX_COMMITTEE>>, ValueQuery>;

    /// Session-driven: the epoch in which the current session started.
    #[pallet::storage]
    pub type LastSessionEpoch<T> = StorageValue<_, u64, ValueQuery>;

    /// Unused since Dec 10 (C-M1: a proof with its halves swapped encodes differently, so
    /// deduplicating by the proof's hash let one equivocation be slashed twice). See
    /// [`ReportedOffences`].
    #[pallet::storage]
    pub type ReportedProofs<T> = StorageMap<_, Identity, H256, ()>;

    /// Session-driven: offences already reported, by the session they happened in and a
    /// canonical key (`(seat, slot)` for blocks, `(seat, set, round, phase)` for votes), so one
    /// equivocation is reported once however its proof is encoded. A session's entries are
    /// dropped once it is older than [`OFFENCE_MAX_AGE_SESSIONS`] (its proofs are refused).
    #[pallet::storage]
    pub type ReportedOffences<T> = StorageDoubleMap<_, Twox64Concat, u32, Identity, H256, ()>;

    /// Session-driven: `(session index, its first epoch, validator count)` of the last
    /// [`OFFENCE_MAX_AGE_SESSIONS`] + 1 sessions, oldest first. Dates a block equivocation by
    /// its slot (C-H2).
    #[pallet::storage]
    pub type SessionHistory<T> =
        StorageValue<_, BoundedVec<(u32, u64, u32), ConstU32<{ OFFENCE_MAX_AGE_SESSIONS + 1 }>>, ValueQuery>;

    /// Session-driven: seats that missed [`MAX_MISSED_LED_SLOTS`] led slots in a row this
    /// session; they are not eligible to lead in the next one (C-M2).
    #[pallet::storage]
    pub type SitOutNextSession<T> = StorageMap<_, Twox64Concat, SeatId, ()>;

    /// Session-driven: the session in which each finality set was enacted. Dates a vote
    /// equivocation by its set (C-H2).
    #[pallet::storage]
    pub type SetSession<T> = StorageMap<_, Twox64Concat, SetId, u32>;

    /// Session-driven: SILT committed from the reward pot to each staking era's payout
    /// (written by the runtime's `EraPayout`).
    #[pallet::storage]
    pub type StakingCommitted<T: Config> = StorageMap<_, Twox64Concat, u32, BalanceOf<T>, ValueQuery>;

    #[pallet::storage]
    pub type EmergencyNonce<T> = StorageValue<_, u32, ValueQuery>;

    /// Session-driven (Lee, Dec 10, review P-1): the genesis validator's stash, which the
    /// runtime's election always includes while this is set. Only that stash can clear it
    /// (`end_guaranteed_seat`), once and for ever; nothing can set it after genesis.
    #[pallet::storage]
    pub type GuaranteedValidator<T: Config> = StorageValue<_, T::AccountId>;

    #[pallet::storage]
    pub type LastEmergencySlot<T> = StorageValue<_, u64, ValueQuery>;

    /// Automatic stall recovery: after a refusal, the first slot it is checked again
    /// (`window_slots` later). 0 = no refusal yet.
    #[pallet::storage]
    pub type NextStallCheck<T> = StorageValue<_, u64, ValueQuery>;

    /// The slot of the last automatic forced change (cancelled ones included).
    #[pallet::storage]
    pub type LastStallForce<T> = StorageValue<_, u64>;

    /// Blocks built per bucket of `window_slots / STALL_BUCKETS` slots (bucket = slot /
    /// bucket length), for the stall rule's "blocks in the window". Old buckets are pruned.
    #[pallet::storage]
    pub type WindowBlocks<T> = StorageMap<_, Twox64Concat, u64, u32, ValueQuery>;

    /// The id of the last cancelled forced set (W7 SR-5). It keeps its id: the next draw
    /// takes a higher one, so a set id never names two committees. (A scheduled change a
    /// force replaces is below the forced id already.)
    #[pallet::storage]
    pub type LastDrawnSetId<T> = StorageValue<_, SetId, ValueQuery>;

    // ---------------------------------------------------------------- genesis

    #[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct GenesisSeat<AccountId> {
        pub owner: AccountId,
        #[serde(with = "sp_core::bytes")]
        pub key: Vec<u8>,
    }

    /// A founding seat: a bond carried over from the previous chain (DESIGN.md, "Founding
    /// seats"). `key` is the ML-DSA-65 consensus key (1,952 bytes) or empty if the account
    /// has none yet.
    #[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct FoundingSeat<AccountId> {
        pub owner: AccountId,
        #[serde(default, with = "sp_core::bytes")]
        pub key: Vec<u8>,
    }

    #[pallet::genesis_config]
    #[derive(frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        pub epoch_length: u64,
        pub check_in_window: u64,
        pub probation_windows: u8,
        pub committee_size: u32,
        pub cert_note_interval: u32,
        pub round_period_ms: u64,
        pub emergency_stall_slots: u64,
        pub recent_producer_window: u64,
        #[serde(with = "sp_core::bytes")]
        pub emergency_key: Vec<u8>,
        pub initial_seats: Vec<GenesisSeat<T::AccountId>>,
        /// Founding seats: Active from genesis like `initial_seats`, but the key may be
        /// missing. Missing-key seats start Inactive until they register a key and check in
        /// (Active at that first check-in within `FOUNDING_KEY_WINDOW` epochs).
        #[serde(default)]
        pub founding_seats: Vec<FoundingSeat<T::AccountId>>,
        /// Session-driven: the stash whose validator seat is guaranteed (see
        /// [`GuaranteedValidator`]).
        #[serde(default)]
        pub guaranteed_validator: Option<T::AccountId>,
    }

    impl<T: Config> GenesisConfig<T> {
        /// Every field is at its default (zero or empty).
        pub fn is_unconfigured(&self) -> bool {
            self.epoch_length == 0
                && self.check_in_window == 0
                && self.probation_windows == 0
                && self.committee_size == 0
                && self.cert_note_interval == 0
                && self.round_period_ms == 0
                && self.emergency_stall_slots == 0
                && self.recent_producer_window == 0
                && self.emergency_key.is_empty()
                && self.initial_seats.is_empty()
                && self.founding_seats.is_empty()
        }
    }

    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            Pallet::<T>::build_genesis(self);
        }
    }

    // ---------------------------------------------------------------- events, errors

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// The genesis validator gave up its guaranteed seat; elections are now open.
        GuaranteedSeatEnded { stash: T::AccountId },
        SeatBonded { seat: SeatId, owner: T::AccountId, key_hash: KeyHash },
        CheckedIn { seat: SeatId, window: u32 },
        SeatReady { seat: SeatId },
        SeatAdmitted { seat: SeatId, epoch: u64 },
        SeatReturnedToProbation { seat: SeatId },
        SeatInactive { seat: SeatId, reason: InactiveReason },
        SeatKeyRotated { seat: SeatId, key_gen: KeyGen, key_hash: KeyHash },
        /// A founding seat was created (genesis or the v2 migration). `key_hash` is `None`
        /// for a seat with no consensus key yet.
        FoundingSeatImported { seat: SeatId, owner: T::AccountId, key_hash: Option<KeyHash> },
        /// A founding seat without a key registered its first key (generation 0).
        SeatKeyRegistered { seat: SeatId, key_hash: KeyHash },
        /// A keyless founding seat that checked in for the first time within
        /// `FOUNDING_KEY_WINDOW` joined `Eligible` at this epoch start, without the normal
        /// queue or the admission cap.
        FoundingSeatActivated { seat: SeatId, epoch: u64 },
        CommitteeDrawn { set_id: SetId, size: u32 },
        CommitteeEnacted { set_id: SetId },
        FinalityNoted { number: u32, hash: H256, set_id: SetId, signers: u32 },
        SeatSlashed { seat: SeatId, owner: T::AccountId, kind: EquivocationKind, burned: BalanceOf<T> },
        EmergencyRedraw { set_id: SetId, nonce: u32, size: u32 },
        EpochRewarded { epoch: u64, seats: u32, per_seat: BalanceOf<T>, dust: BalanceOf<T> },
        // rc12 (W7 SR-9): new events go last, so existing event indices stay.
        /// Finality stalled: the validators that produced recently (`recent` of the session's
        /// `of`; `committee_recent` of the stalled committee's `committee_size`) became
        /// finality set `set_id` by a forced change (deviation 14).
        StallRecovered { set_id: SetId, size: u32, recent: u32, of: u32, committee_recent: u32, committee_size: u32 },
        /// Finality stalled, but a rule refused the forced change (checked again
        /// `window_slots` later): see [`StallRules`]. `blocks` = blocks in the window;
        /// `drawn` = seats the force would have drawn, `drawn_in_committee` of them in the
        /// stalled committee.
        StallRecoveryRefused {
            recent: u32,
            of: u32,
            committee_recent: u32,
            committee_size: u32,
            blocks: u32,
            drawn: u32,
            drawn_in_committee: u32,
        },
        /// A checkpoint was noted while forced set `set_id` was pending: the stalled set
        /// recovered by itself, so the force is cancelled (W7 SR-5).
        StallRecoveryCancelled { set_id: SetId },
        /// The session redraw found only `producing` of the session's `of` validators
        /// producing: the current committee's members that are still session validators are
        /// renewed as set `set_id` (W7 SR-4, SR-8), and the next session tries again.
        RedrawDeferred { producing: u32, of: u32, set_id: SetId },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// Only the guaranteed validator's own stash can end its guarantee.
        NotGuaranteedValidator,
        AlreadyHasSeat,
        BadKeyScheme,
        BadKeyLength,
        KeyInUse,
        KeyBanned,
        BadProofOfPossession,
        InsufficientBalance,
        SeatNotFound,
        SeatSlashed,
        StaleKey,
        WrongWindow,
        AlreadyCheckedIn,
        BadSignature,
        NotSeatOwner,
        RotationPending,
        RotationCooldown,
        TooManyKeyGens,
        CertWrongSet,
        CertNotAncestor,
        CertTooOld,
        CertNotNewer,
        CertNonMember,
        CertDuplicateSigner,
        CertBadSignature,
        CertBelowThreshold,
        InvalidProof,
        AlreadySlashed,
        UnknownSet,
        NotStalled,
        BadNonce,
        StaleFinalized,
        BadEmergencySignature,
        NoEmergencyKey,
        NoRecentProducers,
        /// Seats come from staking (session-driven): use `set_validator_key`.
        SessionDriven,
        /// `set_validator_key` is only for the session-driven mode.
        NotSessionDriven,
        /// Session-driven: the equivocation happened more than [`OFFENCE_MAX_AGE_SESSIONS`]
        /// sessions ago (or before the kept session history): too old to slash.
        ProofTooOld,
        /// A public dev seat key (anyone can recompute its seed) on a real chain (R-M3).
        DevKey,
        /// The certificate has more precommits than `MaxFinalitySigners`.
        CertTooManyPrecommits,
    }

    // ---------------------------------------------------------------- hooks

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        fn on_initialize(n: BlockNumberFor<T>) -> Weight {
            Self::on_block(Self::block_number_u32(n))
        }
    }

    // ---------------------------------------------------------------- calls

    // Signatures (3,309 bytes) are boxed in calls so `RuntimeCall` stays small (the
    // encoding is the same).
    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Bond exactly `SeatBond` (10 SILT) for one permanent seat with consensus key
        /// `key`. `pop` is the key's signature over `("silt/seat-pop/v1", GenesisHash,
        /// caller, KeyHash)`.
        #[pallet::call_index(0)]
        #[pallet::weight(T::WeightInfo::bond_seat())]
        pub fn bond_seat(origin: OriginFor<T>, key: ConsensusKey, pop: alloc::boxed::Box<Signature>) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(!T::SessionDriven::get(), Error::<T>::SessionDriven);
            if let Some(seat) = SeatOf::<T>::get(&who) {
                if Seats::<T>::get(seat).is_some_and(|s| !s.status.is_slashed()) {
                    return Err(Error::<T>::AlreadyHasSeat.into());
                }
            }
            let key_hash = Self::check_new_key(&who, &key, &pop)?;
            T::Currency::hold(&HoldReason::SeatBond.into(), &who, T::SeatBond::get())
                .map_err(|_| Error::<T>::InsufficientBalance)?;
            let seat = Self::create_seat(who.clone(), key, Self::now(), SeatStatus::Probation {
                streak: 0,
                last_window: None,
            });
            Self::deposit_event(Event::SeatBonded { seat, owner: who, key_hash });
            Ok(())
        }

        /// Prove the seat's node is online in `window` (unsigned, from the node).
        #[pallet::call_index(1)]
        #[pallet::weight(T::WeightInfo::check_in())]
        pub fn check_in(
            origin: OriginFor<T>,
            seat: SeatId,
            window: u32,
            key_gen: KeyGen,
            signature: alloc::boxed::Box<Signature>,
        ) -> DispatchResult {
            ensure_none(origin)?;
            Self::validate_check_in(seat, window, key_gen, &signature)?;
            Self::apply_check_in(seat, window);
            Ok(())
        }

        /// Rotate the seat's consensus key; the new key takes effect next epoch.
        #[pallet::call_index(2)]
        #[pallet::weight(T::WeightInfo::rotate_seat_key())]
        pub fn rotate_seat_key(origin: OriginFor<T>, key: ConsensusKey, pop: alloc::boxed::Box<Signature>) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(!T::SessionDriven::get(), Error::<T>::SessionDriven);
            let seat_id = SeatOf::<T>::get(&who).ok_or(Error::<T>::SeatNotFound)?;
            let mut seat = Seats::<T>::get(seat_id).ok_or(Error::<T>::SeatNotFound)?;
            ensure!(!seat.status.is_slashed(), Error::<T>::SeatSlashed);
            if !SeatKeys::<T>::contains_key(seat_id, seat.key_gen) {
                // A founding seat with no key yet: this registers its first key at once.
                // The seat is Inactive. Its first check-in within `FOUNDING_KEY_WINDOW`
                // makes it Active outside the queue and cap; after that, normal rules.
                let key_hash = Self::check_new_key(&who, &key, &pop)?;
                SeatKeys::<T>::insert(seat_id, seat.key_gen, key);
                KeyOwner::<T>::insert(key_hash, seat_id);
                Self::deposit_event(Event::SeatKeyRegistered { seat: seat_id, key_hash });
                return Ok(());
            }
            ensure!(seat.pending_key_gen.is_none(), Error::<T>::RotationPending);
            let epoch = CurrentEpoch::<T>::get();
            if let Some(last) = LastRotationEpoch::<T>::get(seat_id) {
                ensure!(
                    epoch >= last.saturating_add(KEY_ROTATION_COOLDOWN),
                    Error::<T>::RotationCooldown
                );
            }
            let next_gen = seat.key_gen.checked_add(1).ok_or(Error::<T>::TooManyKeyGens)?;
            let key_hash = Self::check_new_key(&who, &key, &pop)?;
            SeatKeys::<T>::insert(seat_id, next_gen, key);
            KeyOwner::<T>::insert(key_hash, seat_id);
            seat.pending_key_gen = Some((next_gen, epoch.saturating_add(1)));
            Seats::<T>::insert(seat_id, seat);
            PendingRotation::<T>::insert(seat_id, ());
            Self::deposit_event(Event::SeatKeyRotated { seat: seat_id, key_gen: next_gen, key_hash });
            Ok(())
        }

        /// Prove a finalized block on chain (inherent).
        #[pallet::call_index(3)]
        #[pallet::weight((T::WeightInfo::note_finality(cert.precommits.len() as u32), DispatchClass::Mandatory))]
        pub fn note_finality(origin: OriginFor<T>, cert: FinalityCertificate) -> DispatchResult {
            ensure_none(origin)?;
            let signers = Self::check_certificate(&cert)?;
            Self::apply_certificate(&cert, &signers);
            Ok(())
        }

        /// Report two blocks sealed by one seat for one slot (unsigned).
        #[pallet::call_index(4)]
        #[pallet::weight(T::WeightInfo::report_equivocation())]
        pub fn report_block_equivocation(
            origin: OriginFor<T>,
            proof: alloc::boxed::Box<BlockEquivocationProof<HeaderFor<T>>>,
        ) -> DispatchResult {
            ensure_none(origin)?;
            let seat = Self::check_block_equivocation(&proof)?;
            let key = Self::block_offence_key(proof.seat, proof.slot);
            let when = Self::ensure_new_offence(key, OffenceTime::Slot(proof.slot))?;
            Self::slash(seat, EquivocationKind::Block, key, when);
            Ok(())
        }

        /// Report two conflicting finality votes by one committee member (unsigned).
        #[pallet::call_index(5)]
        #[pallet::weight(T::WeightInfo::report_equivocation())]
        pub fn report_vote_equivocation(
            origin: OriginFor<T>,
            proof: alloc::boxed::Box<VoteEquivocationProof>,
        ) -> DispatchResult {
            ensure_none(origin)?;
            let seat = Self::check_vote_equivocation(&proof)?;
            let key = Self::vote_offence_key(proof.seat, proof.set_id, proof.round, proof.first.0.phase());
            let when = Self::ensure_new_offence(key, OffenceTime::Set(proof.set_id))?;
            Self::slash(seat, EquivocationKind::Vote, key, when);
            Ok(())
        }

        /// Emergency re-draw of the committee from recent producers, signed by the offline
        /// emergency key, accepted only when finality has stalled (unsigned).
        #[pallet::call_index(6)]
        #[pallet::weight(T::WeightInfo::emergency_redraw())]
        pub fn emergency_redraw(
            origin: OriginFor<T>,
            msg: EmergencyRedraw,
            signature: alloc::boxed::Box<Signature>,
        ) -> DispatchResult {
            ensure_none(origin)?;
            Self::check_emergency(&msg, &signature)?;
            Self::apply_emergency(&msg)?;
            Ok(())
        }

        /// Silt v2: register or rotate the caller's validator key (ML-DSA-65) and set its
        /// session keys. A new key takes effect for slots and finality from the next
        /// session in which the account is an elected validator. `pop` is as for
        /// `bond_seat`. Bonds and elections are `pallet-staking`'s.
        #[pallet::call_index(7)]
        #[pallet::weight(T::WeightInfo::rotate_seat_key())]
        pub fn set_validator_key(
            origin: OriginFor<T>,
            key: ConsensusKey,
            pop: alloc::boxed::Box<Signature>,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(T::SessionDriven::get(), Error::<T>::NotSessionDriven);
            Self::do_set_validator_key(&who, key, &pop)?;
            Ok(())
        }

        /// Session-driven: the guaranteed validator's stash ends its guaranteed seat. One-way:
        /// no call can set it again. Only that stash (a signed origin, not Root) can do this,
        /// so neither sudo nor the stewards can take the seat away (Lee, Dec 10).
        #[pallet::call_index(8)]
        #[pallet::weight(T::DbWeight::get().reads_writes(1, 1))]
        pub fn end_guaranteed_seat(origin: OriginFor<T>) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(GuaranteedValidator::<T>::get().as_ref() == Some(&who), Error::<T>::NotGuaranteedValidator);
            GuaranteedValidator::<T>::kill();
            Self::deposit_event(Event::GuaranteedSeatEnded { stash: who });
            Ok(())
        }
    }

    // ---------------------------------------------------------------- unsigned

    #[pallet::validate_unsigned]
    impl<T: Config> ValidateUnsigned for Pallet<T> {
        type Call = Call<T>;

        fn validate_unsigned(_source: TransactionSource, call: &Self::Call) -> TransactionValidity {
            match call {
                Call::check_in { seat, window, key_gen, signature } => {
                    Self::validate_check_in(*seat, *window, *key_gen, signature)
                        .map_err(|_| InvalidTransaction::BadProof)?;
                    let longevity = Self::slots_left_in_window(*window).saturating_add(1);
                    ValidTransaction::with_tag_prefix("silt/check-in")
                        .priority(CHECK_IN_PRIORITY)
                        .and_provides((seat, window))
                        .longevity(longevity)
                        .propagate(true)
                        .build()
                }
                Call::report_block_equivocation { proof } => {
                    Self::check_block_equivocation(proof).map_err(|_| InvalidTransaction::BadProof)?;
                    // Duplicates (however encoded) and too-old proofs never enter the pool.
                    let key = Self::block_offence_key(proof.seat, proof.slot);
                    Self::ensure_new_offence(key, OffenceTime::Slot(proof.slot))
                        .map_err(|_| InvalidTransaction::Stale)?;
                    ValidTransaction::with_tag_prefix("silt/equivocation")
                        .priority(REPORT_PRIORITY)
                        .and_provides(key)
                        .longevity(64)
                        .propagate(true)
                        .build()
                }
                Call::report_vote_equivocation { proof } => {
                    Self::check_vote_equivocation(proof).map_err(|_| InvalidTransaction::BadProof)?;
                    let key = Self::vote_offence_key(proof.seat, proof.set_id, proof.round, proof.first.0.phase());
                    Self::ensure_new_offence(key, OffenceTime::Set(proof.set_id))
                        .map_err(|_| InvalidTransaction::Stale)?;
                    ValidTransaction::with_tag_prefix("silt/equivocation")
                        .priority(REPORT_PRIORITY)
                        .and_provides(key)
                        .longevity(64)
                        .propagate(true)
                        .build()
                }
                Call::emergency_redraw { msg, signature } => {
                    Self::check_emergency(msg, signature).map_err(emergency_rejection::<T>)?;
                    ValidTransaction::with_tag_prefix("silt/emergency")
                        .priority(TransactionPriority::MAX)
                        .and_provides(msg.nonce)
                        .longevity(64)
                        .propagate(true)
                        .build()
                }
                _ => InvalidTransaction::Call.into(),
            }
        }

        /// `note_finality` is an inherent: it is checked by `check_inherent` and by the
        /// call itself, never by the pool (FRAME refuses mandatory calls there). Without
        /// this, the default `pre_dispatch` (= `validate_unsigned`) rejects it with
        /// `InvalidTransaction::Call` and the block author drops it.
        fn pre_dispatch(call: &Self::Call) -> Result<(), TransactionValidityError> {
            if matches!(call, Call::note_finality { .. }) {
                return Ok(());
            }
            Self::validate_unsigned(TransactionSource::InBlock, call).map(|_| ())
        }
    }

    // ---------------------------------------------------------------- inherent

    #[pallet::inherent]
    impl<T: Config> ProvideInherent for Pallet<T> {
        type Call = Call<T>;
        type Error = primitives::InherentError;
        const INHERENT_IDENTIFIER: InherentIdentifier = primitives::INHERENT_IDENTIFIER;

        fn create_inherent(data: &InherentData) -> Option<Self::Call> {
            let cert: FinalityCertificate = data
                .get_data(&primitives::INHERENT_IDENTIFIER)
                .ok()
                .flatten()?;
            // Only include a certificate that will dispatch: a failing mandatory inherent
            // would make the block unbuildable.
            match Self::check_certificate(&cert) {
                Ok(_) => Some(Call::note_finality { cert }),
                Err(e) => {
                    log::debug!(target: LOG_TARGET, "skipping finality certificate: {e:?}");
                    None
                }
            }
        }

        fn is_inherent(call: &Self::Call) -> bool {
            matches!(call, Call::note_finality { .. })
        }
    }
}

impl<T: Config> Pallet<T> {
    // ---------------------------------------------------------------- helpers

    pub(crate) fn block_number_u32(n: BlockNumberFor<T>) -> u32 {
        sp_runtime::traits::UniqueSaturatedInto::<u32>::unique_saturated_into(n)
    }

    pub(crate) fn now() -> u32 {
        Self::block_number_u32(frame_system::Pallet::<T>::block_number())
    }

    pub fn pot_account() -> T::AccountId {
        POT_ID.into_account_truncating()
    }

    pub fn params() -> types::SeatParams {
        Params::<T>::get()
    }

    /// Epoch of a slot. Before block #1 everything is epoch 0.
    pub fn epoch_of(slot: u64) -> u64 {
        let p = Self::params();
        match GenesisSlot::<T>::get() {
            Some(g) => slot.saturating_sub(g) / p.epoch_length.max(1),
            None => 0,
        }
    }

    /// Check-in window of a slot.
    pub fn window_of(slot: u64) -> u32 {
        let p = Self::params();
        let g = GenesisSlot::<T>::get().unwrap_or(slot);
        let w = slot.saturating_sub(g) / p.check_in_window.max(1);
        u32::try_from(w).unwrap_or(u32::MAX)
    }

    fn slots_left_in_window(window: u32) -> u64 {
        let p = Self::params();
        let g = GenesisSlot::<T>::get().unwrap_or_default();
        let end = g.saturating_add(u64::from(window).saturating_add(1).saturating_mul(p.check_in_window));
        end.saturating_sub(CurrentSlot::<T>::get())
    }

    /// True on a chain migrated from Silt v1 (mainnet, testnet, rehearsals): genesis.py writes
    /// the predecessor record under this key. Built-in dev and local chains have none.
    pub fn is_real_chain() -> bool {
        frame_support::storage::unhashed::exists(PREDECESSOR_KEY)
    }

    /// Validate a new consensus key and its proof of possession. Returns its hash.
    fn check_new_key(who: &T::AccountId, key: &ConsensusKey, pop: &Signature) -> Result<KeyHash, DispatchError> {
        ensure!(key.scheme == primitives::SCHEME_MLDSA65, Error::<T>::BadKeyScheme);
        ensure!(key.public.len() == primitives::PUBLIC_KEY_LEN, Error::<T>::BadKeyLength);
        let key_hash = key.key_hash();
        ensure!(!BannedKeys::<T>::contains_key(key_hash), Error::<T>::KeyBanned);
        ensure!(!KeyOwner::<T>::contains_key(key_hash), Error::<T>::KeyInUse);
        // R-M3: on a real chain (one migrated from Silt v1: its genesis holds the predecessor
        // record) no seat may rotate to a public dev key. Dev and local chains still can.
        ensure!(
            !(Self::is_real_chain() && primitives::dev_keys::is_dev_seat_key(&key_hash)),
            Error::<T>::DevKey
        );
        let payload = primitives::pop_payload(&GenesisHash::<T>::get(), who, &key_hash);
        ensure!(key.verify(context::SEAT_POP, &payload, pop), Error::<T>::BadProofOfPossession);
        Ok(key_hash)
    }

    fn create_seat(owner: T::AccountId, key: ConsensusKey, at: u32, status: SeatStatus) -> SeatId {
        Self::create_seat_with(owner, Some(key), at, status)
    }

    fn create_seat_with(owner: T::AccountId, key: Option<ConsensusKey>, at: u32, status: SeatStatus) -> SeatId {
        let seat = NextSeatId::<T>::get();
        NextSeatId::<T>::put(seat.saturating_add(1));
        if let Some(key) = key {
            let key_hash = key.key_hash();
            SeatKeys::<T>::insert(seat, 0, key);
            KeyOwner::<T>::insert(key_hash, seat);
        }
        SeatOf::<T>::insert(&owner, seat);
        Seats::<T>::insert(
            seat,
            Seat {
                owner,
                key_gen: 0,
                pending_key_gen: None,
                status,
                bonded_at: at,
                missed_led_slots: 0,
                missed_vote_sets: 0,
            },
        );
        seat
    }

    /// Create a founding seat for `owner` (DESIGN.md, "Founding seats"). Used by genesis
    /// and by the later v2 migration, which imports every v46 bond this way.
    ///
    /// - Holds `SeatBond` from `owner` under `HoldReason::SeatBond`. The caller must first
    ///   release any hold the bond had on the old chain.
    /// - With a key: the seat is Active and in the eligible array at once. It skips
    ///   probation and does not count against this epoch's admission cap, because these
    ///   bonds already exist and the chain needs many independent seats from its first
    ///   block for a safe committee.
    /// - Without a key: the seat is Inactive. It can never lead or be drawn (it has no key
    ///   to sign with). It registers a key with `rotate_seat_key`, then checks in. A first
    ///   check-in within `FOUNDING_KEY_WINDOW` epochs of the import makes it Active at once,
    ///   outside the queue and cap, exactly once; later, the normal rules apply. Its bond
    ///   stays either way.
    /// - The key is not checked for a proof of possession: genesis keys are chosen by the
    ///   chain's creator and imported v46 keys were proven on the old chain.
    ///
    /// Does not redraw the committee; the next epoch's draw includes the new seats.
    pub fn import_founding_seat(
        owner: T::AccountId,
        key: Option<ConsensusKey>,
        bonded_at: u32,
    ) -> Result<SeatId, DispatchError> {
        if let Some(existing) = SeatOf::<T>::get(&owner) {
            if Seats::<T>::get(existing).is_some_and(|s| !s.status.is_slashed()) {
                return Err(Error::<T>::AlreadyHasSeat.into());
            }
        }
        let key_hash = match &key {
            Some(k) => {
                ensure!(k.scheme == primitives::SCHEME_MLDSA65, Error::<T>::BadKeyScheme);
                ensure!(k.public.len() == primitives::PUBLIC_KEY_LEN, Error::<T>::BadKeyLength);
                let h = k.key_hash();
                ensure!(!BannedKeys::<T>::contains_key(h), Error::<T>::KeyBanned);
                ensure!(!KeyOwner::<T>::contains_key(h), Error::<T>::KeyInUse);
                Some(h)
            }
            None => None,
        };
        T::Currency::hold(&HoldReason::SeatBond.into(), &owner, T::SeatBond::get())
            .map_err(|_| Error::<T>::InsufficientBalance)?;
        let seat = if key.is_some() {
            let position = EligibleCount::<T>::get();
            let seat = Self::create_seat_with(owner.clone(), key, bonded_at, SeatStatus::Active { position });
            Eligible::<T>::insert(position, seat);
            EligibleCount::<T>::put(position.saturating_add(1));
            seat
        } else {
            let since_epoch = CurrentEpoch::<T>::get();
            let seat = Self::create_seat_with(owner.clone(), None, bonded_at, SeatStatus::Inactive { since_epoch });
            FoundingDeadline::<T>::insert(seat, since_epoch.saturating_add(FOUNDING_KEY_WINDOW));
            seat
        };
        Self::deposit_event(Event::FoundingSeatImported { seat, owner, key_hash });
        Ok(seat)
    }

    fn build_genesis(cfg: &GenesisConfig<T>) {
        if let Some(stash) = &cfg.guaranteed_validator {
            GuaranteedValidator::<T>::put(stash);
        }
        let defaults = types::SeatParams::default();
        let pick = |v: u64, d: u64| if v == 0 { d } else { v };
        let params = types::SeatParams {
            epoch_length: pick(cfg.epoch_length, defaults.epoch_length),
            check_in_window: pick(cfg.check_in_window, defaults.check_in_window),
            probation_windows: if cfg.probation_windows == 0 { defaults.probation_windows } else { cfg.probation_windows },
            committee_size: (if cfg.committee_size == 0 { defaults.committee_size } else { cfg.committee_size }).min(MAX_COMMITTEE),
            cert_note_interval: if cfg.cert_note_interval == 0 { defaults.cert_note_interval } else { cfg.cert_note_interval },
            round_period_ms: pick(cfg.round_period_ms, defaults.round_period_ms),
            emergency_stall_slots: pick(cfg.emergency_stall_slots, defaults.emergency_stall_slots),
            recent_producer_window: pick(cfg.recent_producer_window, defaults.recent_producer_window),
        };
        Params::<T>::put(params);
        let keyed_founders = cfg.founding_seats.iter().filter(|s| !s.key.is_empty()).count();
        if cfg.initial_seats.is_empty() && keyed_founders == 0 {
            // An unconfigured (all-default) section is what `RuntimeGenesisConfig::default()`
            // gives: FRAME's generated genesis test and runtime test externalities. It builds
            // no seats. A configured `seats` section must name at least one seat.
            if cfg.is_unconfigured() {
                return;
            }
            panic!("silt seats: genesis needs at least one initial or founding seat with a key");
        }
        if !cfg.emergency_key.is_empty() {
            let key = ConsensusKey::mldsa65_from_slice(&cfg.emergency_key)
                .expect("emergency key must be 1,952 bytes (ML-DSA-65)");
            EmergencyKey::<T>::put(key);
        }
        // The pot holds the existential deposit forever.
        let pot = Self::pot_account();
        let ed = T::Currency::minimum_balance();
        if T::Currency::balance(&pot).is_zero() {
            let _ = T::Currency::mint_into(&pot, ed);
        }
        assert!(
            cfg.initial_seats.len() <= T::MaxFinalitySigners::get() as usize,
            "silt seats: more initial seats than MaxFinalitySigners"
        );
        for s in &cfg.initial_seats {
            let key = ConsensusKey::mldsa65_from_slice(&s.key).expect("seat key must be 1,952 bytes");
            assert!(!KeyOwner::<T>::contains_key(key.key_hash()), "duplicate genesis seat key");
            assert!(!SeatOf::<T>::contains_key(&s.owner), "one genesis seat per account");
            if !T::SessionDriven::get() {
                T::Currency::hold(&HoldReason::SeatBond.into(), &s.owner, T::SeatBond::get())
                    .expect("genesis seat owner must hold at least the seat bond plus ED");
            }
            let position = EligibleCount::<T>::get();
            let seat = Self::create_seat(s.owner.clone(), key, 0, SeatStatus::Active { position });
            Eligible::<T>::insert(position, seat);
            EligibleCount::<T>::put(position.saturating_add(1));
        }
        for s in &cfg.founding_seats {
            let key = (!s.key.is_empty())
                .then(|| ConsensusKey::mldsa65_from_slice(&s.key).expect("founding seat key must be 1,952 bytes"));
            Self::import_founding_seat(s.owner.clone(), key, 0).expect("founding seat: one per account, unique key, bond plus ED");
        }
        EpochSeeds::<T>::insert(0, Self::epoch_seed(0, &H256::zero()));
        let members = Self::draw_committee(EligibleCount::<T>::get(), &Self::committee_seed(0, 0));
        Committee::<T>::insert(0, members);
        CurrentSetId::<T>::put(0);
    }

    /// Mark a seat as seen (active) in `epoch`, for rewards.
    pub(crate) fn mark_seen(seat: SeatId, epoch: u64) {
        if LastSeenEpoch::<T>::get(seat) == Some(epoch) {
            return;
        }
        if Seats::<T>::get(seat).is_none_or(|s| s.status.is_slashed()) {
            return;
        }
        LastSeenEpoch::<T>::insert(seat, epoch);
        let idx = EpochActiveCount::<T>::get(epoch);
        EpochActive::<T>::insert(epoch, idx, seat);
        EpochActiveCount::<T>::insert(epoch, idx.saturating_add(1));
    }

    // ---------------------------------------------------------------- check-ins

    pub(crate) fn validate_check_in(
        seat_id: SeatId,
        window: u32,
        key_gen: KeyGen,
        signature: &Signature,
    ) -> Result<(), Error<T>> {
        let seat = Seats::<T>::get(seat_id).ok_or(Error::<T>::SeatNotFound)?;
        ensure!(!seat.status.is_slashed(), Error::<T>::SeatSlashed);
        ensure!(seat.key_gen == key_gen, Error::<T>::StaleKey);
        let now = Self::window_of(CurrentSlot::<T>::get());
        ensure!(window == now || window == now.saturating_add(1), Error::<T>::WrongWindow);
        if let Some(last) = LastCheckInWindow::<T>::get(seat_id) {
            ensure!(window > last, Error::<T>::AlreadyCheckedIn);
        }
        let key = SeatKeys::<T>::get(seat_id, key_gen).ok_or(Error::<T>::StaleKey)?;
        let payload = primitives::check_in_payload(&GenesisHash::<T>::get(), seat_id, window, key_gen);
        ensure!(key.verify(context::CHECK_IN, &payload, signature), Error::<T>::BadSignature);
        Ok(())
    }

    pub(crate) fn apply_check_in(seat_id: SeatId, window: u32) {
        let Some(mut seat) = Seats::<T>::get(seat_id) else { return };
        LastCheckInWindow::<T>::insert(seat_id, window);
        Self::mark_seen(seat_id, CurrentEpoch::<T>::get());
        Self::deposit_event(Event::CheckedIn { seat: seat_id, window });
        if T::SessionDriven::get() {
            // Membership is the session's; a check-in only marks the seat seen.
            return;
        }
        let p = Self::params();
        match seat.status {
            SeatStatus::Probation { streak, last_window } => {
                let streak = if last_window.is_some() && last_window == window.checked_sub(1) {
                    streak.saturating_add(1)
                } else {
                    1
                };
                if streak >= p.probation_windows {
                    seat.status = Self::enqueue(seat_id);
                } else {
                    seat.status = SeatStatus::Probation { streak, last_window: Some(window) };
                }
            }
            SeatStatus::Inactive { .. } => {
                // A keyless founding seat's first check-in (it needed a key for it). Inside its
                // window it joins the founding queue, admitted at the next epoch start (never
                // mid-epoch, so check-in timing cannot reshape the leader schedule). The
                // deadline is taken either way, so the fast path is used at most once.
                let epoch = CurrentEpoch::<T>::get();
                if FoundingDeadline::<T>::take(seat_id).is_some_and(|deadline| epoch < deadline) {
                    seat.status = Self::enqueue_founding(seat_id);
                } else {
                    seat.status = Self::enqueue(seat_id);
                }
            }
            _ => {}
        }
        Seats::<T>::insert(seat_id, seat);
    }

    fn enqueue(seat: SeatId) -> SeatStatus {
        let tail = ReadyTail::<T>::get();
        ReadyQueue::<T>::insert(tail, seat);
        ReadyTail::<T>::put(tail.saturating_add(1));
        Self::deposit_event(Event::SeatReady { seat });
        SeatStatus::Ready { queued_at: tail }
    }

    fn enqueue_founding(seat: SeatId) -> SeatStatus {
        let tail = FoundingTail::<T>::get();
        FoundingQueue::<T>::insert(tail, seat);
        FoundingTail::<T>::put(tail.saturating_add(1));
        Self::deposit_event(Event::SeatReady { seat });
        SeatStatus::Ready { queued_at: FOUNDING_QUEUED }
    }

    /// Admit founding-queue entries up to `FoundingDrainTo` (fixed at the epoch start), at
    /// most `MAX_ADMISSIONS_PER_BLOCK` pops per block; the rest carry into the next block.
    /// Not counted in `AdmittedThisEpoch`; no stale-check-in return to probation (a
    /// founding seat proved its key and node with the check-in that queued it).
    fn process_founding() -> Weight {
        let mut head = FoundingHead::<T>::get();
        let to = FoundingDrainTo::<T>::get();
        if head >= to {
            return T::DbWeight::get().reads(2);
        }
        let epoch = CurrentEpoch::<T>::get();
        let mut pops = 0u32;
        while head < to && pops < MAX_ADMISSIONS_PER_BLOCK {
            let idx = head;
            head = head.saturating_add(1);
            pops = pops.saturating_add(1);
            let Some(seat_id) = FoundingQueue::<T>::take(idx) else { continue };
            let Some(mut seat) = Seats::<T>::get(seat_id) else { continue };
            if seat.status != (SeatStatus::Ready { queued_at: FOUNDING_QUEUED }) {
                continue; // slashed meanwhile
            }
            let position = EligibleCount::<T>::get();
            Eligible::<T>::insert(position, seat_id);
            EligibleCount::<T>::put(position.saturating_add(1));
            seat.status = SeatStatus::Active { position };
            seat.missed_led_slots = 0;
            seat.missed_vote_sets = 0;
            Seats::<T>::insert(seat_id, seat);
            Self::deposit_event(Event::FoundingSeatActivated { seat: seat_id, epoch });
        }
        FoundingHead::<T>::put(head);
        let pops = u64::from(pops);
        T::DbWeight::get().reads_writes(pops.saturating_mul(4).saturating_add(3), pops.saturating_mul(4).saturating_add(1))
    }

    /// `max(E / 10, 4)`.
    pub fn admission_cap(eligible: u32) -> u32 {
        (eligible.saturating_mul(ADMISSION_PERCENT) / 100).max(MIN_ADMISSIONS_PER_EPOCH)
    }

    /// Admit queued seats, at most `MAX_ADMISSIONS_PER_BLOCK` pops per block and
    /// `AdmissionCap` admissions per epoch.
    fn process_admissions() -> Weight {
        if !AdmissionsOpen::<T>::get() {
            return T::DbWeight::get().reads(1);
        }
        let cap = AdmissionCap::<T>::get();
        let mut admitted = AdmittedThisEpoch::<T>::get();
        let mut head = ReadyHead::<T>::get();
        let tail = ReadyTail::<T>::get();
        let mut pops = 0u32;
        let epoch = CurrentEpoch::<T>::get();
        let now_window = Self::window_of(CurrentSlot::<T>::get());
        while admitted < cap && head < tail && pops < MAX_ADMISSIONS_PER_BLOCK {
            let idx = head;
            head = head.saturating_add(1);
            pops = pops.saturating_add(1);
            let Some(seat_id) = ReadyQueue::<T>::take(idx) else { continue };
            let Some(mut seat) = Seats::<T>::get(seat_id) else { continue };
            if seat.status != (SeatStatus::Ready { queued_at: idx }) {
                continue; // stale
            }
            let last = LastCheckInWindow::<T>::get(seat_id).unwrap_or(0);
            if last < now_window.saturating_sub(2) {
                seat.status = SeatStatus::Probation { streak: 0, last_window: None };
                Seats::<T>::insert(seat_id, seat);
                Self::deposit_event(Event::SeatReturnedToProbation { seat: seat_id });
                continue;
            }
            let position = EligibleCount::<T>::get();
            Eligible::<T>::insert(position, seat_id);
            EligibleCount::<T>::put(position.saturating_add(1));
            seat.status = SeatStatus::Active { position };
            seat.missed_led_slots = 0;
            seat.missed_vote_sets = 0;
            Seats::<T>::insert(seat_id, seat);
            admitted = admitted.saturating_add(1);
            Self::deposit_event(Event::SeatAdmitted { seat: seat_id, epoch });
        }
        ReadyHead::<T>::put(head);
        AdmittedThisEpoch::<T>::put(admitted);
        // Only a full block of pops carries the batch into the next block.
        if pops < MAX_ADMISSIONS_PER_BLOCK || admitted >= cap || head >= tail {
            AdmissionsOpen::<T>::put(false);
        }
        T::DbWeight::get().reads_writes(u64::from(pops).saturating_mul(4).saturating_add(4), u64::from(pops).saturating_mul(4).saturating_add(2))
    }

    /// Remove an active seat from the eligible array (swap-remove).
    pub(crate) fn remove_eligible(seat_id: SeatId, position: u32) {
        let count = EligibleCount::<T>::get();
        if count == 0 {
            return;
        }
        let last = count.saturating_sub(1);
        if position != last {
            if let Some(moved) = Eligible::<T>::get(last) {
                Eligible::<T>::insert(position, moved);
                Seats::<T>::mutate(moved, |s| {
                    if let Some(s) = s {
                        s.status = SeatStatus::Active { position };
                    }
                });
            }
        }
        Eligible::<T>::remove(last);
        EligibleCount::<T>::put(last);
        let _ = seat_id;
    }

    /// Make an active seat inactive (never the last eligible seat).
    pub(crate) fn deactivate(seat_id: SeatId, reason: InactiveReason) -> bool {
        let Some(mut seat) = Seats::<T>::get(seat_id) else { return false };
        let SeatStatus::Active { position } = seat.status else { return false };
        if EligibleCount::<T>::get() <= 1 {
            return false;
        }
        Self::remove_eligible(seat_id, position);
        seat.status = SeatStatus::Inactive { since_epoch: CurrentEpoch::<T>::get() };
        seat.missed_led_slots = 0;
        seat.missed_vote_sets = 0;
        Seats::<T>::insert(seat_id, seat);
        Self::deposit_event(Event::SeatInactive { seat: seat_id, reason });
        true
    }

    // ---------------------------------------------------------------- per-block

    fn on_block(n: u32) -> Weight {
        let db = T::DbWeight::get();
        let mut weight = db.reads(2);
        let digest = frame_system::Pallet::<T>::digest();
        let Some(pre) = primitives::find_pre_digest(digest.logs()) else {
            // No Silt slot digest (tests, benchmarks). Rewards still flow.
            CurrentAuthor::<T>::kill();
            return weight.saturating_add(Self::process_payouts());
        };
        let parent_slot = CurrentSlot::<T>::get();
        let first_block = GenesisSlot::<T>::get().is_none();
        if !first_block {
            assert!(pre.slot > parent_slot, "silt slots: slot must increase");
        }
        // Leader and missed slots are evaluated on the parent state.
        let mut all_banned = None;
        let (leader, mut leader_reads) = Self::slot_leader_counted(pre.slot, &mut all_banned);
        assert!(
            leader.as_ref().map(|(s, g, _)| (*s, *g)) == Some((pre.seat, pre.key_gen)),
            "silt slots: block author is not the slot leader"
        );
        let missed: Vec<SeatId> = if first_block {
            Vec::new()
        } else {
            let from = parent_slot.saturating_add(1).max(pre.slot.saturating_sub(MAX_SKIPPED_SLOTS_COUNTED));
            (from..pre.slot)
                .filter_map(|s| {
                    // A banned seat's empty slots are not missed slots (C-L2): no leader.
                    let (leader, reads) = Self::slot_leader_counted(s, &mut all_banned);
                    leader_reads = leader_reads.saturating_add(reads);
                    leader.map(|l| l.0)
                })
                .collect()
        };
        weight = weight.saturating_add(db.reads(leader_reads.saturating_add((missed.len() as u64).saturating_mul(3))));

        if first_block {
            GenesisSlot::<T>::put(pre.slot);
            let genesis = frame_system::Pallet::<T>::parent_hash();
            GenesisHash::<T>::put(genesis);
            LastNoted::<T>::put((0u32, genesis, pre.slot));
        }
        CurrentSlot::<T>::put(pre.slot);
        CurrentAuthor::<T>::put(pre.seat);

        // Epoch start.
        let epoch = Self::epoch_of(pre.slot);
        let prev_epoch = CurrentEpoch::<T>::get();
        if first_block {
            Self::start_epoch(0, None);
        } else if epoch > prev_epoch {
            weight = weight.saturating_add(Self::start_epoch(epoch, Some(prev_epoch)));
        }

        // Missed led slots.
        for seat_id in missed {
            if seat_id == pre.seat {
                continue;
            }
            if let Some(mut seat) = Seats::<T>::get(seat_id) {
                if seat.status.is_active() {
                    seat.missed_led_slots = seat.missed_led_slots.saturating_add(1);
                    let out = seat.missed_led_slots >= MAX_MISSED_LED_SLOTS;
                    Seats::<T>::insert(seat_id, seat);
                    if out && T::SessionDriven::get() {
                        // C-M2: within a session the leader schedule depends only on the
                        // session's start, so a private fork that leaves honest leaders' slots
                        // empty cannot drop them and take every slot. A seat that keeps
                        // missing sits out from the next session instead.
                        SitOutNextSession::<T>::insert(seat_id, ());
                    } else if out {
                        Self::deactivate(seat_id, InactiveReason::MissedSlots);
                    }
                }
            }
        }
        Seats::<T>::mutate(pre.seat, |s| {
            if let Some(s) = s {
                s.missed_led_slots = 0;
            }
        });
        LastProduced::<T>::insert(pre.seat, pre.slot);
        Self::mark_seen(pre.seat, epoch);
        if T::SessionDriven::get() {
            if let Some(seat) = Seats::<T>::get(pre.seat) {
                T::OnAuthor::authored(&seat.owner);
            }
        }

        // Emergency change enactment.
        if let Some((set_id, enact_at, base)) = PendingForced::<T>::get() {
            if n >= enact_at {
                Self::enact_set(set_id);
                PendingForced::<T>::kill();
                // W7 SR-12: a standard change still pending is replaced only now, when the
                // force takes effect (a checkpoint before this cancels the force instead).
                PendingChange::<T>::kill();
                LastForced::<T>::put((set_id, n, base));
            }
        }

        weight = weight.saturating_add(Self::recover_stall(n));
        weight = weight.saturating_add(Self::process_founding());
        weight = weight.saturating_add(Self::process_admissions());
        weight = weight.saturating_add(Self::process_payouts());
        weight.saturating_add(db.reads_writes(8, 8))
    }

    /// Every validator of the session with a seat, sorted (W7 SR-1: never just the eligible
    /// seats, which already leave out the seats that missed slots: in a split each side
    /// would see all of its own list producing).
    pub(crate) fn session_set() -> Vec<SeatId> {
        let mut set: Vec<SeatId> = SessionSeats::<T>::get().iter().flatten().copied().collect();
        set.sort_unstable();
        set.dedup();
        set
    }

    /// The next unused set id.
    pub(crate) fn next_set_id() -> SetId {
        let pending = PendingChange::<T>::get().map(|(s, _)| s).unwrap_or_default();
        let forced = PendingForced::<T>::get().map(|(s, _, _)| s).unwrap_or_default();
        CurrentSetId::<T>::get().max(pending).max(forced).max(LastDrawnSetId::<T>::get()).saturating_add(1)
    }

    fn stall_bucket_len(r: &StallRules) -> u64 {
        (r.window_slots / STALL_BUCKETS).max(1)
    }

    /// Count this block in its bucket; on a new bucket, drop the ones out of the window.
    fn count_window_block(r: &StallRules, slot: u64) -> u64 {
        let len = Self::stall_bucket_len(r);
        let bucket = slot / len;
        let mut ops = 2u64;
        if !WindowBlocks::<T>::contains_key(bucket) {
            let keep_from = bucket.saturating_sub(STALL_BUCKETS.saturating_add(1));
            let old: Vec<u64> = WindowBlocks::<T>::iter_keys().filter(|b| *b < keep_from).collect();
            ops = ops.saturating_add(STALL_BUCKETS.saturating_add(2)).saturating_add(old.len() as u64);
            for b in old {
                WindowBlocks::<T>::remove(b);
            }
        }
        WindowBlocks::<T>::mutate(bucket, |c| *c = c.saturating_add(1));
        ops
    }

    /// Blocks in the whole buckets inside the last `window_slots` (and the current one): an
    /// undercount by at most one bucket, which only makes the rule stricter.
    pub fn blocks_in_window(r: &StallRules, slot: u64) -> u32 {
        let len = Self::stall_bucket_len(r);
        let first = slot.saturating_sub(r.window_slots).div_ceil(len);
        (first..=slot / len).fold(0u32, |n, b| n.saturating_add(WindowBlocks::<T>::get(b)))
    }

    /// Automatic stall recovery (silt/NPOS.md deviation 14; replaces the emergency key).
    ///
    /// When every rule of [`StallRules`] holds, the session's validators that produced a block
    /// in the last `window_slots` (and are eligible) become the finality set by a forced change,
    /// enacted `FORCED_CHANGE_DELAY` blocks later from the last noted checkpoint. A standard
    /// change can't help: the stalled set would have to finalize it. A refusal is checked
    /// again `window_slots` later. A checkpoint noted before enactment cancels the force.
    ///
    /// Limits (documented in NPOS.md): 2 of 4 validators lost is not "more than half", so it
    /// waits for an election to change the set; validators that produce blocks but refuse to
    /// vote are counted as present.
    pub(crate) fn recover_stall(n: u32) -> Weight {
        let db = T::DbWeight::get();
        let Some(r) = T::StallRecovery::get() else {
            return Weight::zero();
        };
        if !T::SessionDriven::get() {
            return db.reads(1);
        }
        let now = CurrentSlot::<T>::get();
        let mut ops = Self::count_window_block(&r, now);
        if PendingForced::<T>::get().is_some() {
            return db.reads_writes(ops.saturating_add(1), 1);
        }
        let (num, hash, noted_slot) = LastNoted::<T>::get();
        ops = ops.saturating_add(4);
        if now < noted_slot.saturating_add(r.stall_slots)
            || n.saturating_sub(num) < r.min_blocks_since_noted
            || now < NextStallCheck::<T>::get()
            || LastStallForce::<T>::get().is_some_and(|f| now < f.saturating_add(r.repeat_gap_slots))
        {
            return db.reads_writes(ops, 1);
        }
        let set = Self::session_set();
        let floor = now.saturating_sub(r.window_slots);
        let produced = |s: &SeatId| LastProduced::<T>::get(s).is_some_and(|at| at >= floor);
        let recent: Vec<SeatId> = set.iter().copied().filter(produced).collect();
        let committee: Vec<SeatId> = Committee::<T>::get(CurrentSetId::<T>::get())
            .map(|m| m.iter().map(|(s, _)| *s).collect())
            .unwrap_or_default();
        let committee_recent = committee.iter().filter(|s| produced(s)).count() as u32;
        let committee_size = committee.len() as u32;
        let (recent_n, of) = (recent.len() as u32, set.len() as u32);
        let blocks = Self::blocks_in_window(&r, now);
        // The draw takes only seats that may sit on a committee now (no banned key).
        let count = EligibleCount::<T>::get();
        let eligible: Vec<SeatId> = (0..count).filter_map(Eligible::<T>::get).filter(|s| recent.contains(s)).collect();
        ops = ops
            .saturating_add(4)
            .saturating_add(u64::from(of).saturating_mul(2))
            .saturating_add(u64::from(committee_size))
            .saturating_add(u64::from(count))
            .saturating_add(STALL_BUCKETS.saturating_add(1));
        let long = now >= noted_slot.saturating_add(r.long_stall_slots);
        let committee_ok = committee_recent.saturating_mul(2) > committee_size || long;
        let mut buf = AUTO_STALL_DOMAIN.to_vec();
        buf.extend_from_slice(hash.as_bytes());
        buf.extend_from_slice(&now.encode());
        let seed = sp_io::hashing::blake2_256(&buf);
        let members = Self::draw_from(&eligible, Self::params().committee_size, &seed);
        // W7 SR-7: the seats actually drawn (not just the producers) must be more than half
        // of all the session's validators and, before the long stall, more than half of the
        // stalled committee. Producers that sit this session out, or whose key is banned,
        // can't be drawn, so a majority of producers alone could hand finality to a few keys.
        let drawn = members.len() as u32;
        let drawn_in_committee = members.iter().filter(|(s, _)| committee.contains(s)).count() as u32;
        let drawn_ok = drawn.saturating_mul(2) > of
            && (drawn_in_committee.saturating_mul(2) > committee_size || long);
        if blocks < r.min_blocks_in_window || recent_n.saturating_mul(2) <= of || !committee_ok || !drawn_ok {
            NextStallCheck::<T>::put(now.saturating_add(r.window_slots.max(1)));
            Self::deposit_event(Event::StallRecoveryRefused {
                recent: recent_n,
                of,
                committee_recent,
                committee_size,
                blocks,
                drawn,
                drawn_in_committee,
            });
            return db.reads_writes(ops, 3);
        }
        let set_id = Self::next_set_id();
        let enact_at = Self::now().saturating_add(FORCED_CHANGE_DELAY);
        let size = members.len() as u32;
        Self::store_new_set(set_id, members, Some((enact_at, (num, hash))));
        // W7 SR-12: keep any pending standard change. Its nodes may already have finalized
        // its change block and moved to it; a checkpoint noted before the force takes effect
        // cancels the force and then enacts this change as usual. Deleting it here left the
        // chain on the old set while every voter's watermark was already on the new one.
        PendingForced::<T>::put((set_id, enact_at, (num, hash)));
        LastStallForce::<T>::put(now);
        Self::deposit_event(Event::StallRecovered { set_id, size, recent: recent_n, of, committee_recent, committee_size });
        db.reads_writes(ops.saturating_add(8), 10)
    }

    /// First block of epoch `epoch` (coming from `prev`).
    fn start_epoch(epoch: u64, prev: Option<u64>) -> Weight {
        let db = T::DbWeight::get();
        let mut weight = Weight::zero();
        // Fix this epoch's seed first (it may have been derived for a skipped epoch).
        if !EpochSeeds::<T>::contains_key(epoch) {
            EpochSeeds::<T>::insert(epoch, Self::seed_for(epoch));
        }
        CurrentEpoch::<T>::put(epoch);
        let (_, noted_hash, _) = LastNoted::<T>::get();
        EpochSeeds::<T>::insert(epoch.saturating_add(1), Self::epoch_seed(epoch.saturating_add(1), &noted_hash));
        let old: Vec<u64> = EpochSeeds::<T>::iter_keys().filter(|e| *e < epoch).collect();
        for e in old {
            EpochSeeds::<T>::remove(e);
        }

        // Key rotations due.
        let due: Vec<SeatId> = PendingRotation::<T>::iter_keys().collect();
        for seat_id in due {
            Seats::<T>::mutate(seat_id, |s| {
                if let Some(s) = s {
                    if let Some((kg, at)) = s.pending_key_gen {
                        if at <= epoch {
                            s.key_gen = kg;
                            s.pending_key_gen = None;
                            PendingRotation::<T>::remove(seat_id);
                            LastRotationEpoch::<T>::insert(seat_id, epoch);
                        }
                    }
                }
            });
        }

        if T::SessionDriven::get() {
            // Rewards are staking's; the committee is redrawn at the session change.
            let _ = prev;
            return weight.saturating_add(db.reads_writes(8, 8));
        }

        // Rewards of the epochs that ended.
        if let Some(prev) = prev {
            Self::queue_payout(prev, epoch);
        }

        // Founding seats queued during the previous epoch join first (outside the cap).
        FoundingDrainTo::<T>::put(FoundingTail::<T>::get());
        weight = weight.saturating_add(Self::process_founding());

        // Admissions.
        AdmissionCap::<T>::put(Self::admission_cap(EligibleCount::<T>::get()));
        AdmittedThisEpoch::<T>::put(0);
        AdmissionsOpen::<T>::put(true);
        weight = weight.saturating_add(Self::process_admissions());

        // Committee draw (set 0 comes from genesis).
        if epoch > 0 && PendingChange::<T>::get().is_none() && PendingForced::<T>::get().is_none() {
            let set_id = Self::next_set_id();
            let seed = Self::committee_seed(set_id, epoch);
            let members = Self::draw_committee(EligibleCount::<T>::get(), &seed);
            if !members.is_empty() {
                Self::store_new_set(set_id, members, None);
                PendingChange::<T>::put((set_id, Self::now()));
            }
        }
        weight.saturating_add(db.reads_writes(12, 12))
    }

    /// Store committee `set_id` and deposit its consensus log.
    pub(crate) fn store_new_set(set_id: SetId, members: CommitteeOf, forced: Option<(u32, (u32, H256))>) {
        let size = members.len() as u32;
        let with_keys = Self::committee_with_keys(&members);
        let root = primitives::committee_root(&with_keys);
        Committee::<T>::insert(set_id, members);
        let log = match forced {
            None => primitives::ConsensusLog::ScheduledChange { set_id, committee_root: root, size },
            Some((enact_at, base)) => primitives::ConsensusLog::ForcedChange {
                set_id,
                committee_root: root,
                size,
                enact_at,
                base,
            },
        };
        frame_system::Pallet::<T>::deposit_log(log.to_digest_item());
        Self::deposit_event(Event::CommitteeDrawn { set_id, size });
        if let Some(old) = set_id.checked_sub(COMMITTEE_HISTORY) {
            let stale: Vec<SetId> = Committee::<T>::iter_keys().filter(|s| *s <= old).collect();
            for s in stale {
                Committee::<T>::remove(s);
                SetParticipation::<T>::remove(s);
                SetCertCount::<T>::remove(s);
            }
        }
    }

    /// Members with their keys as stored. A key banned after its set was drawn still counts
    /// in that set (R-M5): the committee root, voters' key sets and certificates all fix the
    /// keys once per set, so a ban takes effect from the next set, where the banned seat is
    /// no longer eligible (`set_session_validators`).
    pub fn committee_with_keys(members: &[(SeatId, KeyGen)]) -> Vec<(SeatId, KeyGen, ConsensusKey)> {
        members
            .iter()
            .filter_map(|(s, g)| SeatKeys::<T>::get(s, g).map(|k| (*s, *g, k)))
            .collect()
    }

    /// True when `seat`'s current key is banned (it equivocated, C-L2).
    pub fn current_key_banned(seat: SeatId) -> bool {
        Seats::<T>::get(seat)
            .and_then(|s| SeatKeys::<T>::get(seat, s.key_gen))
            .is_some_and(|k| BannedKeys::<T>::contains_key(k.key_hash()))
    }

    /// The author seat's owner of the current block.
    pub fn author_account() -> Option<T::AccountId> {
        let seat = CurrentAuthor::<T>::get()?;
        Seats::<T>::get(seat).map(|s| s.owner)
    }

    // ---------------------------------------------------------------- equivocation

    pub(crate) fn check_block_equivocation(
        proof: &BlockEquivocationProof<HeaderFor<T>>,
    ) -> Result<SeatId, Error<T>> {
        let seat = Seats::<T>::get(proof.seat).ok_or(Error::<T>::SeatNotFound)?;
        ensure!(!seat.status.is_slashed(), Error::<T>::AlreadySlashed);
        let key = SeatKeys::<T>::get(proof.seat, proof.key_gen).ok_or(Error::<T>::InvalidProof)?;
        ensure!(proof.check(&GenesisHash::<T>::get(), &key), Error::<T>::InvalidProof);
        Ok(proof.seat)
    }

    /// The canonical identity of a block equivocation: one seat, one slot.
    pub fn block_offence_key(seat: SeatId, slot: u64) -> H256 {
        H256(sp_io::hashing::blake2_256(&(b"silt/offence/block", seat, slot).encode()))
    }

    /// The canonical identity of a vote equivocation: one seat, set, round and phase.
    pub fn vote_offence_key(seat: SeatId, set_id: SetId, round: u64, phase: u8) -> H256 {
        H256(sp_io::hashing::blake2_256(&(b"silt/offence/vote", seat, set_id, round, phase).encode()))
    }

    /// Session-driven: the session an equivocation happened in (from its slot, or its set),
    /// with that session's validator count, if it is recent enough to slash (C-H2).
    pub fn offence_session(evidence: OffenceTime) -> Result<(u32, u32), Error<T>> {
        let history = SessionHistory::<T>::get();
        let current = history.last().map(|h| h.0).unwrap_or(0);
        let entry = match evidence {
            OffenceTime::Slot(slot) => {
                ensure!(slot <= CurrentSlot::<T>::get(), Error::<T>::InvalidProof);
                let epoch = Self::epoch_of(slot);
                history.iter().rev().find(|h| h.1 <= epoch).copied()
            }
            OffenceTime::Set(set_id) => {
                let session = SetSession::<T>::get(set_id).ok_or(Error::<T>::ProofTooOld)?;
                history.iter().find(|h| h.0 == session).copied()
            }
        };
        let (session, _, count) = entry.ok_or(Error::<T>::ProofTooOld)?;
        ensure!(current.saturating_sub(session) <= OFFENCE_MAX_AGE_SESSIONS, Error::<T>::ProofTooOld);
        Ok((session, count))
    }

    /// Session-driven: refuse an offence already reported (C-M1) or too old (C-H2).
    pub fn ensure_new_offence(key: H256, at: OffenceTime) -> Result<(u32, u32), Error<T>> {
        if !T::SessionDriven::get() {
            return Ok((0, 0));
        }
        let (session, count) = Self::offence_session(at)?;
        ensure!(!ReportedOffences::<T>::contains_key(session, key), Error::<T>::AlreadySlashed);
        Ok((session, count))
    }

    /// Session-driven: record a new session (called by the session handler).
    pub(crate) fn note_session(validator_count: u32) {
        let epoch = CurrentEpoch::<T>::get();
        SessionHistory::<T>::mutate(|h| {
            let index = h.last().map(|l| l.0.saturating_add(1)).unwrap_or(0);
            if h.is_full() {
                let (old, _, _) = h.remove(0);
                let _ = ReportedOffences::<T>::clear_prefix(old, u32::MAX, None);
            }
            let _ = h.try_push((index, epoch, validator_count));
        });
    }

    /// The current session index (session-driven), as recorded by [`Self::note_session`].
    pub fn current_session() -> u32 {
        SessionHistory::<T>::get().last().map(|h| h.0).unwrap_or(0)
    }

    pub(crate) fn check_vote_equivocation(proof: &VoteEquivocationProof) -> Result<SeatId, Error<T>> {
        let members = Committee::<T>::get(proof.set_id).ok_or(Error::<T>::UnknownSet)?;
        let (_, key_gen) = members
            .iter()
            .find(|(s, _)| *s == proof.seat)
            .copied()
            .ok_or(Error::<T>::InvalidProof)?;
        let seat = Seats::<T>::get(proof.seat).ok_or(Error::<T>::SeatNotFound)?;
        ensure!(!seat.status.is_slashed(), Error::<T>::AlreadySlashed);
        let key = SeatKeys::<T>::get(proof.seat, key_gen).ok_or(Error::<T>::InvalidProof)?;
        ensure!(proof.check(&GenesisHash::<T>::get(), &key), Error::<T>::InvalidProof);
        Ok(proof.seat)
    }

    /// Burn the bond, tombstone the seat and ban its keys. No reporter reward.
    pub(crate) fn slash(seat_id: SeatId, kind: EquivocationKind, key: H256, when: (u32, u32)) {
        let Some(mut seat) = Seats::<T>::get(seat_id) else { return };
        if seat.status.is_slashed() {
            return;
        }
        if T::SessionDriven::get() {
            let (session, validator_count) = when;
            ReportedOffences::<T>::insert(session, key, ());
            // A key that signed two blocks or votes may have leaked: it never signs again
            // (C-L2). The validator sets a new key with `set_validator_key`.
            for (_, k) in SeatKeys::<T>::iter_prefix(seat_id) {
                BannedKeys::<T>::insert(k.key_hash(), ());
            }
            // Staking slashes the validator's own stake as it was in the session the
            // offence happened in (and disables it).
            T::OnOffence::report(seat.owner.clone(), kind, session, validator_count);
            return;
        }
        let bond = T::SeatBond::get();
        let burned = T::Currency::burn_held(
            &HoldReason::SeatBond.into(),
            &seat.owner,
            bond,
            Precision::BestEffort,
            Fortitude::Force,
        )
        .unwrap_or_default();
        T::OnBurn::burned(burned);
        if let SeatStatus::Active { position } = seat.status {
            Self::remove_eligible(seat_id, position);
        }
        seat.status = SeatStatus::Slashed { at: Self::now() };
        seat.pending_key_gen = None;
        PendingRotation::<T>::remove(seat_id);
        for (_, key) in SeatKeys::<T>::iter_prefix(seat_id) {
            BannedKeys::<T>::insert(key.key_hash(), ());
        }
        if SeatOf::<T>::get(&seat.owner) == Some(seat_id) {
            SeatOf::<T>::remove(&seat.owner);
        }
        let owner = seat.owner.clone();
        Seats::<T>::insert(seat_id, seat);
        Self::deposit_event(Event::SeatSlashed { seat: seat_id, owner, kind, burned });
    }

    // ---------------------------------------------------------------- emergency

    pub(crate) fn check_emergency(msg: &EmergencyRedraw, sig: &Signature) -> Result<(), Error<T>> {
        let key = EmergencyKey::<T>::get().ok_or(Error::<T>::NoEmergencyKey)?;
        let p = Self::params();
        let (num, hash, noted_slot) = LastNoted::<T>::get();
        let since = noted_slot.max(LastEmergencySlot::<T>::get());
        ensure!(
            CurrentSlot::<T>::get().saturating_sub(since) >= p.emergency_stall_slots,
            Error::<T>::NotStalled
        );
        ensure!(msg.nonce == EmergencyNonce::<T>::get(), Error::<T>::BadNonce);
        ensure!(msg.finalized_number == num && msg.finalized_hash == hash, Error::<T>::StaleFinalized);
        let payload = primitives::emergency_payload(&GenesisHash::<T>::get(), msg.nonce, num, &hash);
        ensure!(key.verify(context::EMERGENCY_REDRAW, &payload, sig), Error::<T>::BadEmergencySignature);
        Ok(())
    }

    fn apply_emergency(msg: &EmergencyRedraw) -> Result<(), Error<T>> {
        let p = Self::params();
        let now_slot = CurrentSlot::<T>::get();
        let floor = now_slot.saturating_sub(p.recent_producer_window);
        let count = EligibleCount::<T>::get();
        let mut recent: Vec<SeatId> = (0..count)
            .filter_map(Eligible::<T>::get)
            .filter(|s| LastProduced::<T>::get(s).is_some_and(|at| at >= floor))
            .collect();
        recent.sort_unstable();
        ensure!(!recent.is_empty(), Error::<T>::NoRecentProducers);
        let (_, noted_hash, _) = LastNoted::<T>::get();
        let mut buf = primitives::domain::EMERGENCY_COMMITTEE.to_vec();
        buf.extend_from_slice(&msg.nonce.encode());
        buf.extend_from_slice(noted_hash.as_bytes());
        let seed = sp_io::hashing::blake2_256(&buf);
        let members = Self::draw_from(&recent, p.committee_size, &seed);
        let set_id = Self::next_set_id();
        let enact_at = Self::now().saturating_add(FORCED_CHANGE_DELAY);
        let (num, hash, _) = LastNoted::<T>::get();
        let size = members.len() as u32;
        Self::store_new_set(set_id, members, Some((enact_at, (num, hash))));
        // W7 SR-12: as in `recover_stall`, a pending standard change is kept until the force
        // takes effect.
        PendingForced::<T>::put((set_id, enact_at, (num, hash)));
        EmergencyNonce::<T>::put(msg.nonce.saturating_add(1));
        LastEmergencySlot::<T>::put(now_slot);
        Self::deposit_event(Event::EmergencyRedraw { set_id, nonce: msg.nonce, size });
        Ok(())
    }

    // ---------------------------------------------------------------- API helpers

    pub fn seat_info(seat_id: SeatId) -> Option<primitives::SeatInfo> {
        let seat = Seats::<T>::get(seat_id)?;
        Some(primitives::SeatInfo {
            seat: seat_id,
            key_gen: seat.key_gen,
            state: seat.status.as_state(),
            last_check_in_window: LastCheckInWindow::<T>::get(seat_id),
            last_seen_epoch: LastSeenEpoch::<T>::get(seat_id),
        })
    }

    pub fn seats_for_keys(keys: Vec<KeyHash>) -> Vec<(KeyHash, primitives::SeatInfo)> {
        keys.into_iter()
            .filter_map(|k| {
                let seat = KeyOwner::<T>::get(k)?;
                Some((k, Self::seat_info(seat)?))
            })
            .collect()
    }

    pub fn clock() -> primitives::ChainClock {
        let p = Self::params();
        primitives::ChainClock {
            genesis_slot: GenesisSlot::<T>::get().unwrap_or_default(),
            current_slot: CurrentSlot::<T>::get(),
            current_epoch: CurrentEpoch::<T>::get(),
            epoch_length: p.epoch_length,
            check_in_window: p.check_in_window,
        }
    }

    pub fn finality_config() -> primitives::FinalityConfig {
        let p = Self::params();
        primitives::FinalityConfig {
            round_period_ms: p.round_period_ms,
            cert_note_interval: p.cert_note_interval,
            committee_size: p.committee_size,
        }
    }

    pub fn finality_state() -> primitives::FinalityState {
        primitives::FinalityState {
            current_set_id: CurrentSetId::<T>::get(),
            pending_change: PendingChange::<T>::get(),
            pending_forced: PendingForced::<T>::get().map(|(s, at, _)| (s, at)),
            last_forced: LastForced::<T>::get(),
            last_noted: LastNoted::<T>::get(),
        }
    }

    pub fn committee(set_id: SetId) -> Option<Vec<(SeatId, KeyGen, ConsensusKey)>> {
        Committee::<T>::get(set_id).map(|m| Self::committee_with_keys(&m))
    }

    /// Submit an unsigned call through the offchain transaction pool.
    fn submit(call: Call<T>) -> bool {
        use frame_system::offchain::{CreateBare, SubmitTransaction};
        let xt = <T as CreateBare<Call<T>>>::create_bare(call.into());
        SubmitTransaction::<T, Call<T>>::submit_transaction(xt).is_ok()
    }

    pub fn submit_check_in(seat: SeatId, window: u32, key_gen: KeyGen, signature: Signature) -> bool {
        Self::submit(Call::check_in { seat, window, key_gen, signature: alloc::boxed::Box::new(signature) })
    }

    pub fn submit_block_equivocation_report(proof: BlockEquivocationProof<HeaderFor<T>>) -> bool {
        Self::submit(Call::report_block_equivocation { proof: alloc::boxed::Box::new(proof) })
    }

    pub fn submit_vote_equivocation_report(proof: VoteEquivocationProof) -> bool {
        Self::submit(Call::report_vote_equivocation { proof: alloc::boxed::Box::new(proof) })
    }
}

/// `pallet_timestamp` hook: the timestamp must fall in the block's slot (Aura's rule).
impl<T: Config> frame_support::traits::OnTimestampSet<u64> for Pallet<T> {
    fn on_timestamp_set(moment: u64) {
        let digest = frame_system::Pallet::<T>::digest();
        let Some(pre) = primitives::find_pre_digest(digest.logs()) else { return };
        let slot_ms = T::SlotDuration::get().max(1);
        assert_eq!(moment / slot_ms, pre.slot, "silt slots: timestamp slot must match the pre-digest slot");
    }
}

// Silence unused-import warnings for traits only some configurations use.
#[allow(unused_imports)]
use {Preservation as _, Restriction as _, Saturating as _};

/// Pool error for a refused emergency re-draw, so the person submitting it sees why:
/// `Custom(1)` not stalled long enough, `Custom(2)` wrong nonce (a replay), `Custom(3)` the
/// finalized block in the message is not the last one noted on chain, `Custom(4)` no
/// emergency key; a bad signature is `BadProof`.
pub fn emergency_rejection<T: pallet::Config>(e: pallet::Error<T>) -> sp_runtime::transaction_validity::TransactionValidityError {
    use pallet::Error as E;
    use sp_runtime::transaction_validity::InvalidTransaction as I;
    match e {
        E::NotStalled => I::Custom(1),
        E::BadNonce => I::Custom(2),
        E::StaleFinalized => I::Custom(3),
        E::NoEmergencyKey => I::Custom(4),
        _ => I::BadProof,
    }
    .into()
}
