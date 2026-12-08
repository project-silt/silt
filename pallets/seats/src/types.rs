//! Seat types.

use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use scale_info::TypeInfo;
use sp_silt_consensus::{KeyGen, SeatState};

/// Where a seat stands.
#[derive(
    Clone, Copy, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen,
    Debug,
)]
pub enum SeatStatus {
    /// Bonded, proving it is online: `streak` consecutive check-in windows so far.
    Probation { streak: u8, last_window: Option<u32> },
    /// Passed probation, waiting in the admission queue at index `queued_at`.
    Ready { queued_at: u32 },
    /// Eligible: leads slots and can be drawn; `position` in the eligible array.
    Active { position: u32 },
    /// Missed slots or votes; must check in again to be re-queued. The bond stays.
    Inactive { since_epoch: u64 },
    /// Equivocated: the bond was burned. Tombstone, kept forever.
    Slashed { at: u32 },
}

impl SeatStatus {
    pub fn as_state(&self) -> SeatState {
        match *self {
            Self::Probation { streak, .. } => SeatState::Probation { streak },
            Self::Ready { .. } => SeatState::Ready,
            Self::Active { .. } => SeatState::Active,
            Self::Inactive { .. } => SeatState::Inactive,
            Self::Slashed { .. } => SeatState::Slashed,
        }
    }
    pub fn is_slashed(&self) -> bool {
        matches!(self, Self::Slashed { .. })
    }
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Active { .. })
    }
}

/// A seat.
#[derive(Clone, PartialEq, Eq, Encode, Decode, TypeInfo, MaxEncodedLen, Debug)]
pub struct Seat<AccountId> {
    pub owner: AccountId,
    pub key_gen: KeyGen,
    /// Next key generation and the epoch it takes effect.
    pub pending_key_gen: Option<(KeyGen, u64)>,
    pub status: SeatStatus,
    pub bonded_at: u32,
    pub missed_led_slots: u8,
    pub missed_vote_sets: u8,
}

/// Why a seat became inactive.
#[derive(Clone, Copy, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Debug)]
pub enum InactiveReason {
    MissedSlots,
    MissedVotes,
}

/// What was double-signed.
#[derive(Clone, Copy, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Debug)]
pub enum EquivocationKind {
    Block,
    Vote,
}

/// Seat parameters set in genesis (changeable only by runtime upgrade).
#[derive(Clone, PartialEq, Eq, Encode, Decode, TypeInfo, MaxEncodedLen, Debug)]
pub struct SeatParams {
    pub epoch_length: u64,
    pub check_in_window: u64,
    pub probation_windows: u8,
    pub committee_size: u32,
    pub cert_note_interval: u32,
    pub round_period_ms: u64,
    pub emergency_stall_slots: u64,
    pub recent_producer_window: u64,
}

impl Default for SeatParams {
    /// Mainnet values (PHASE3.md section 2).
    fn default() -> Self {
        Self {
            epoch_length: 1_200,
            check_in_window: 300,
            probation_windows: 4,
            committee_size: 150,
            cert_note_interval: 400,
            round_period_ms: 30_000,
            emergency_stall_slots: 28_800,
            recent_producer_window: 2_400,
        }
    }
}
