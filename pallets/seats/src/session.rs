//! Silt v2 (NPoS): seats driven by `pallet-session` (silt/NPOS.md section 5).
//!
//! With `Config::SessionDriven` set, membership comes from the session's validators, which
//! are elected by `pallet-staking`, instead of seat bonds, check-ins and admissions:
//!
//! - A validator registers its ML-DSA-65 key with `set_validator_key`. This creates a seat
//!   for the account (no bond) or rotates its key, and sets the account's session keys.
//! - At each session start the eligible seats are exactly the seats of the session's
//!   validators, and the finality committee is redrawn from them.
//! - Sessions end with the seats epoch (`ShouldEndSession`).
//! - A disabled validator's seat stops leading slots (never the last one).
//! - Equivocation is reported to staking through `Config::OnOffence` instead of burning a
//!   seat bond. Each authored block is reported through `Config::OnAuthor` (era points).

use super::*;
use pallet_session::{SessionHandler, ShouldEndSession};
use sp_runtime::{KeyTypeId, Permill, traits::OpaqueKeys};

/// The session key type of a Silt validator: the hash of its ML-DSA-65 key.
pub const SILT_KEY_TYPE: KeyTypeId = KeyTypeId(*b"silt");

/// Session keys: the 32-byte hash of the validator's ML-DSA-65 key. The full key and its
/// proof of possession live in this pallet (`SeatKeys`); the node signs from its own seat
/// keystore, since the standard keystore cannot hold ML-DSA keys.
#[derive(
    Clone,
    PartialEq,
    Eq,
    Debug,
    Default,
    Encode,
    codec::Decode,
    codec::DecodeWithMemTracking,
    scale_info::TypeInfo,
    MaxEncodedLen,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct SiltSessionKeys {
    pub silt: KeyHash,
}

impl OpaqueKeys for SiltSessionKeys {
    type KeyTypeIdProviders = ();

    fn key_ids() -> &'static [KeyTypeId] {
        &[SILT_KEY_TYPE]
    }

    fn get_raw(&self, i: KeyTypeId) -> &[u8] {
        if i == SILT_KEY_TYPE { self.silt.as_ref() } else { &[] }
    }
}

/// Equivocation reports go to staking (offences) in session-driven mode.
pub trait SeatOffence<AccountId> {
    /// `session` is the session the offence happened in, and `validator_count` that
    /// session's validator count (C-H2), not the session the report lands in.
    fn report(offender: AccountId, kind: EquivocationKind, session: u32, validator_count: u32);
}
impl<A> SeatOffence<A> for () {
    fn report(_: A, _: EquivocationKind, _: u32, _: u32) {}
}

/// When an equivocation happened, as its evidence says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffenceTime {
    /// A block equivocation's slot.
    Slot(u64),
    /// A vote equivocation's finality set.
    Set(sp_silt_consensus::SetId),
}

/// Each block's author (era points).
pub trait OnSeatAuthor<AccountId> {
    fn authored(author: &AccountId);
}
impl<A> OnSeatAuthor<A> for () {
    fn authored(_: &A) {}
}

/// Sets the account's session keys after `set_validator_key`.
pub trait OnValidatorKey<AccountId> {
    fn key_set(who: &AccountId, key_hash: KeyHash) -> DispatchResult;
}
impl<A> OnValidatorKey<A> for () {
    fn key_set(_: &A, _: KeyHash) -> DispatchResult {
        Ok(())
    }
}

impl<T: Config> Pallet<T> {
    /// `set_validator_key`: create a seat (no bond) or rotate its key (next epoch).
    pub(crate) fn do_set_validator_key(
        who: &T::AccountId,
        key: ConsensusKey,
        pop: &Signature,
    ) -> Result<KeyHash, DispatchError> {
        let key_hash = Self::check_new_key(who, &key, pop)?;
        match SeatOf::<T>::get(who) {
            None => {
                let since_epoch = CurrentEpoch::<T>::get();
                let seat =
                    Self::create_seat(who.clone(), key, Self::now(), SeatStatus::Inactive { since_epoch });
                Self::deposit_event(Event::SeatKeyRegistered { seat, key_hash });
            }
            Some(seat_id) => {
                let mut seat = Seats::<T>::get(seat_id).ok_or(Error::<T>::SeatNotFound)?;
                ensure!(seat.pending_key_gen.is_none(), Error::<T>::RotationPending);
                let epoch = CurrentEpoch::<T>::get();
                if let Some(last) = LastRotationEpoch::<T>::get(seat_id) {
                    ensure!(
                        epoch >= last.saturating_add(KEY_ROTATION_COOLDOWN),
                        Error::<T>::RotationCooldown
                    );
                }
                let next_gen = seat.key_gen.checked_add(1).ok_or(Error::<T>::TooManyKeyGens)?;
                SeatKeys::<T>::insert(seat_id, next_gen, key);
                KeyOwner::<T>::insert(key_hash, seat_id);
                seat.pending_key_gen = Some((next_gen, epoch.saturating_add(1)));
                Seats::<T>::insert(seat_id, seat);
                PendingRotation::<T>::insert(seat_id, ());
                Self::deposit_event(Event::SeatKeyRotated { seat: seat_id, key_gen: next_gen, key_hash });
            }
        }
        T::OnValidatorKey::key_set(who, key_hash)?;
        Ok(key_hash)
    }

    /// Make the seats of `validators` (in order) exactly the eligible seats. Validators with
    /// no usable seat are skipped. If none has one, the eligible seats stay as they are, so
    /// slots always have a leader.
    pub(crate) fn set_session_validators(validators: &[T::AccountId]) {
        let aligned: Vec<Option<SeatId>> = validators
            .iter()
            .map(|a| {
                let seat_id = SeatOf::<T>::get(a)?;
                let seat = Seats::<T>::get(seat_id)?;
                (!seat.status.is_slashed() && SeatKeys::<T>::contains_key(seat_id, seat.key_gen))
                    .then_some(seat_id)
            })
            .collect();
        let all: Vec<SeatId> = aligned.iter().flatten().copied().collect();
        // R-M6: a seat whose current key is banned (it equivocated) is left out until it sets
        // a new key, so it neither leads nor joins the committee nor counts toward the
        // finality threshold. Seats that kept missing their slots last session sit this one
        // out too (C-M2). Neither rule may leave no leader (R-H1): if every validator's key is
        // banned they all stay; if every unbanned one should sit out, those stay.
        let unbanned: Vec<SeatId> = all.iter().copied().filter(|s| !Self::current_key_banned(*s)).collect();
        let present: Vec<SeatId> =
            unbanned.iter().copied().filter(|s| !SitOutNextSession::<T>::contains_key(s)).collect();
        let _ = SitOutNextSession::<T>::clear(u32::MAX, None);
        let seats = if !present.is_empty() {
            present
        } else if !unbanned.is_empty() {
            unbanned
        } else {
            all
        };
        SessionSeats::<T>::put(BoundedVec::truncate_from(aligned));
        if seats.is_empty() {
            log::error!(target: LOG_TARGET, "no session validator has a seat key; keeping the old set");
            return;
        }
        let since_epoch = CurrentEpoch::<T>::get();
        let old = EligibleCount::<T>::get();
        for i in 0..old {
            if let Some(s) = Eligible::<T>::take(i) {
                Seats::<T>::mutate(s, |seat| {
                    if let Some(seat) = seat {
                        if seat.status.is_active() {
                            seat.status = SeatStatus::Inactive { since_epoch };
                        }
                    }
                });
            }
        }
        let mut position = 0u32;
        for s in seats {
            Eligible::<T>::insert(position, s);
            Seats::<T>::mutate(s, |seat| {
                if let Some(seat) = seat {
                    seat.status = SeatStatus::Active { position };
                    seat.missed_led_slots = 0;
                    seat.missed_vote_sets = 0;
                }
            });
            position = position.saturating_add(1);
        }
        EligibleCount::<T>::put(position);
    }

    /// Redraw the committee (a scheduled change), as an epoch start does in seat mode.
    /// Skipped while a change is pending.
    pub(crate) fn redraw_committee() {
        if PendingChange::<T>::get().is_some() || PendingForced::<T>::get().is_some() {
            return;
        }
        let epoch = CurrentEpoch::<T>::get();
        let set_id = Self::next_set_id();
        let seed = Self::committee_seed(set_id, epoch);
        let (members, deferred) = Self::session_committee(&seed);
        let drawn = !members.is_empty();
        if drawn {
            Self::store_new_set(set_id, members, None);
            PendingChange::<T>::put((set_id, Self::now()));
        }
        if let Some((producing, of)) = deferred {
            let set_id = if drawn { set_id } else { CurrentSetId::<T>::get() };
            Self::deposit_event(Event::RedrawDeferred { producing, of, set_id });
        }
    }

    /// The session committee (W7 SR-4), and `Some((producing, of))` if the redraw was deferred.
    ///
    /// With `RecentProducerSessions = Some(k)`: drawn only from the eligible seats that
    /// produced a block in the last `k` sessions (slot leaders are unchanged), and only if
    /// those are more than half of the session's validators (a validator whose key is banned
    /// is not counted). A validator that was offline joins finality one session after it
    /// produces again, so a returning validator can't stall finality, and one that never
    /// returns can't hold the committee.
    ///
    /// Deferred (half or fewer producing): the current committee is renewed under a new set
    /// id, keeping only members that are still session validators, each with its current key,
    /// and only if that key isn't banned (W7 SR-8, SR-10). So a kept committee's set id is always recent, and its members' double votes
    /// stay reportable and dated to a session in which they were elected; a member that is no
    /// longer elected leaves at the renewal. If no member qualifies, the committee is kept
    /// as it is. The renewal is a scheduled change: the current committee must finalize it.
    ///
    /// With `None`: every eligible seat, as before.
    pub(crate) fn session_committee(seed: &[u8; 32]) -> (CommitteeOf, Option<(u32, u32)>) {
        let count = EligibleCount::<T>::get();
        let Some(k) = T::RecentProducerSessions::get() else {
            return (Self::draw_committee(count, seed), None);
        };
        let floor = CurrentSlot::<T>::get()
            .saturating_sub(Self::params().epoch_length.saturating_mul(u64::from(k)));
        let list: Vec<SeatId> = (0..count)
            .filter_map(Eligible::<T>::get)
            .filter(|s| LastProduced::<T>::get(s).is_some_and(|at| at >= floor))
            .collect();
        // The session's validators, less those whose current key is banned (R-M6: they can sit
        // on no committee). Safe for this rule, unlike the forced change: this is a scheduled
        // change, so the current committee must still finalize it.
        let session = Self::session_set();
        let unbanned = session.iter().filter(|s| !Self::current_key_banned(**s)).count() as u32;
        let of = if unbanned == 0 { session.len() as u32 } else { unbanned };
        let producing = list.len() as u32;
        let current = Committee::<T>::get(CurrentSetId::<T>::get()).unwrap_or_default();
        let reads = u64::from(count)
            .saturating_mul(2)
            .saturating_add((session.len() as u64).saturating_mul(3))
            .saturating_add((current.len() as u64).saturating_mul(2))
            .saturating_add(8);
        frame_system::Pallet::<T>::register_extra_weight_unchecked(
            T::DbWeight::get().reads_writes(reads, 4),
            DispatchClass::Mandatory,
        );
        if list.is_empty() || producing.saturating_mul(2) <= of {
            // W7 SR-10: each kept seat with its CURRENT key (a rotation during a deferral takes
            // effect at the renewal; a replaced key loses its vote), dropped only if that
            // current key is banned.
            let renewal: Vec<(SeatId, KeyGen)> = current
                .iter()
                .filter(|(s, _)| session.binary_search(s).is_ok())
                .filter_map(|(s, _)| {
                    let kg = Seats::<T>::get(s)?.key_gen;
                    let key = SeatKeys::<T>::get(s, kg)?;
                    (!BannedKeys::<T>::contains_key(key.key_hash())).then_some((*s, kg))
                })
                .collect();
            return (BoundedVec::truncate_from(renewal), Some((producing, of)));
        }
        (Self::draw_from(&list, Self::params().committee_size, seed), None)
    }
}

impl<T: Config> SessionHandler<T::AccountId> for Pallet<T> {
    const KEY_TYPE_IDS: &'static [KeyTypeId] = &[SILT_KEY_TYPE];

    fn on_genesis_session<Ks: OpaqueKeys>(validators: &[(T::AccountId, Ks)]) {
        let accounts: Vec<T::AccountId> = validators.iter().map(|(a, _)| a.clone()).collect();
        Self::set_session_validators(&accounts);
        Self::note_session(accounts.len() as u32);
        SetSession::<T>::insert(0, 0);
        // Set 0 is the genesis committee: redraw it from the session's validators.
        let members = Self::draw_committee(EligibleCount::<T>::get(), &Self::committee_seed(0, 0));
        if !members.is_empty() {
            Committee::<T>::insert(0, members);
        }
    }

    fn on_new_session<Ks: OpaqueKeys>(
        _changed: bool,
        validators: &[(T::AccountId, Ks)],
        _queued_validators: &[(T::AccountId, Ks)],
    ) {
        LastSessionEpoch::<T>::put(CurrentEpoch::<T>::get());
        let accounts: Vec<T::AccountId> = validators.iter().map(|(a, _)| a.clone()).collect();
        Self::set_session_validators(&accounts);
        Self::note_session(accounts.len() as u32);
        Self::redraw_committee();
    }

    fn on_before_session_ending() {}

    fn on_disabled(validator_index: u32) {
        let seat = SessionSeats::<T>::get().get(validator_index as usize).copied().flatten();
        if let Some(seat) = seat {
            Self::deactivate(seat, InactiveReason::MissedSlots);
        }
    }
}

/// A session ends when the seats epoch changes (the first block of a new epoch).
impl<T: Config> ShouldEndSession<BlockNumberFor<T>> for Pallet<T> {
    fn should_end_session(_now: BlockNumberFor<T>) -> bool {
        T::SessionDriven::get() && CurrentEpoch::<T>::get() > LastSessionEpoch::<T>::get()
    }
}

impl<T: Config> frame_support::traits::EstimateNextSessionRotation<BlockNumberFor<T>> for Pallet<T> {
    fn average_session_length() -> BlockNumberFor<T> {
        let len = u32::try_from(Self::params().epoch_length).unwrap_or(u32::MAX);
        len.into()
    }

    fn estimate_current_session_progress(_now: BlockNumberFor<T>) -> (Option<Permill>, Weight) {
        let p = Self::params();
        let g = GenesisSlot::<T>::get().unwrap_or_default();
        let into = CurrentSlot::<T>::get().saturating_sub(g) % p.epoch_length.max(1);
        (
            Some(Permill::from_rational(into, p.epoch_length.max(1))),
            T::DbWeight::get().reads(3),
        )
    }

    fn estimate_next_session_rotation(now: BlockNumberFor<T>) -> (Option<BlockNumberFor<T>>, Weight) {
        // Slots, not blocks: with every slot filled this is exact; with gaps it is early.
        let p = Self::params();
        let g = GenesisSlot::<T>::get().unwrap_or_default();
        let into = CurrentSlot::<T>::get().saturating_sub(g) % p.epoch_length.max(1);
        let left = u32::try_from(p.epoch_length.saturating_sub(into)).unwrap_or(u32::MAX);
        (Some(now.saturating_add(left.into())), T::DbWeight::get().reads(3))
    }
}
