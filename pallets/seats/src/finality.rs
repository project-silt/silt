//! Finality on chain: `note_finality`, participation, committee enactment and vote
//! inactivity.

use super::*;
use sp_silt_consensus::CertError;

impl<T: Config> Pallet<T> {
    /// Check a certificate against chain state. Returns the counted signers.
    pub fn check_certificate(cert: &FinalityCertificate) -> Result<Vec<SeatId>, Error<T>> {
        // Before any other work: no committee the runtime draws is larger.
        ensure!(
            cert.precommits.len() <= T::MaxFinalitySigners::get() as usize,
            Error::<T>::CertTooManyPrecommits
        );
        let current = CurrentSetId::<T>::get();
        let set_ok = cert.set_id == current
            || PendingChange::<T>::get()
                .is_some_and(|(s, b)| s == cert.set_id && cert.target_number >= b);
        ensure!(set_ok, Error::<T>::CertWrongSet);
        let now = Self::now();
        ensure!(cert.target_number < now, Error::<T>::CertNotAncestor);
        ensure!(now.saturating_sub(cert.target_number) <= MAX_CERT_AGE, Error::<T>::CertTooOld);
        let (noted, _, _) = LastNoted::<T>::get();
        ensure!(cert.target_number > noted, Error::<T>::CertNotNewer);
        ensure!(
            Self::block_hash(cert.target_number) == cert.target_hash,
            Error::<T>::CertNotAncestor
        );
        let members = Committee::<T>::get(cert.set_id).ok_or(Error::<T>::CertWrongSet)?;
        let keyed: Vec<(SeatId, ConsensusKey)> = Self::committee_with_keys(&members)
            .into_iter()
            .map(|(s, _, k)| (s, k))
            .collect();
        let target = cert.target_number;
        cert.check(&GenesisHash::<T>::get(), &keyed, |h, n| {
            n >= target && n < now && Self::block_hash(n) == *h
        })
        .map_err(|e| match e {
            CertError::NonMember => Error::<T>::CertNonMember,
            CertError::DuplicateSigner => Error::<T>::CertDuplicateSigner,
            CertError::BadSignature => Error::<T>::CertBadSignature,
            CertError::BelowThreshold => Error::<T>::CertBelowThreshold,
        })
    }

    fn block_hash(n: u32) -> H256 {
        frame_system::Pallet::<T>::block_hash(BlockNumberFor::<T>::from(n))
    }

    /// Record a checked certificate.
    pub(crate) fn apply_certificate(cert: &FinalityCertificate, signers: &[SeatId]) {
        let slot = CurrentSlot::<T>::get();
        LastNoted::<T>::put((cert.target_number, cert.target_hash, slot));
        // W7 SR-5: the stalled set finalized again before a forced change took effect, so
        // the force is no longer needed. Its set id stays used (`LastDrawnSetId`).
        if let Some((set_id, _, _)) = PendingForced::<T>::take() {
            LastDrawnSetId::<T>::mutate(|l| *l = (*l).max(set_id));
            Self::deposit_event(Event::StallRecoveryCancelled { set_id });
        }
        let epoch = CurrentEpoch::<T>::get();
        if let Some(members) = Committee::<T>::get(cert.set_id) {
            let mut bits = SetParticipation::<T>::get(cert.set_id)
                .map(|b| b.into_inner())
                .unwrap_or_default();
            bits.resize(members.len().div_ceil(8), 0);
            for seat in signers {
                if Seats::<T>::get(seat).is_none_or(|s| s.status.is_slashed()) {
                    continue;
                }
                if let Ok(i) = members.binary_search_by_key(seat, |(s, _)| *s) {
                    if let Some(byte) = bits.get_mut(i / 8) {
                        *byte |= 1u8 << (i % 8);
                    }
                }
                Self::mark_seen(*seat, epoch);
            }
            SetParticipation::<T>::insert(cert.set_id, BoundedVec::truncate_from(bits));
        }
        SetCertCount::<T>::mutate(cert.set_id, |c| *c = c.saturating_add(1));
        Self::deposit_event(Event::FinalityNoted {
            number: cert.target_number,
            hash: cert.target_hash,
            set_id: cert.set_id,
            signers: signers.len() as u32,
        });
        // A noted block at or past the pending change block enacts the change.
        if let Some((set_id, at)) = PendingChange::<T>::get() {
            if cert.target_number >= at {
                PendingChange::<T>::kill();
                Self::enact_set(set_id);
            }
        }
    }

    /// Make `set_id` the current set and settle the replaced set's vote inactivity.
    pub(crate) fn enact_set(set_id: SetId) {
        let old = CurrentSetId::<T>::get();
        if set_id <= old {
            return;
        }
        Self::settle_votes(old);
        CurrentSetId::<T>::put(set_id);
        if T::SessionDriven::get() {
            SetSession::<T>::insert(set_id, Self::current_session());
        }
        Self::deposit_event(Event::CommitteeEnacted { set_id });
    }

    /// Members of `set_id` with no precommit in any noted certificate get a missed vote set
    /// (only if the set finalized something, so a whole-committee stall punishes nobody).
    fn settle_votes(set_id: SetId) {
        if SetCertCount::<T>::get(set_id) == 0 {
            return;
        }
        let Some(members) = Committee::<T>::get(set_id) else { return };
        let bits = SetParticipation::<T>::get(set_id).map(|b| b.into_inner()).unwrap_or_default();
        for (i, (seat_id, _)) in members.iter().enumerate() {
            let voted = bits.get(i / 8).is_some_and(|b| b & (1u8 << (i % 8)) != 0);
            let Some(mut seat) = Seats::<T>::get(seat_id) else { continue };
            if seat.status.is_slashed() {
                continue;
            }
            if voted {
                seat.missed_vote_sets = 0;
                Seats::<T>::insert(seat_id, seat);
            } else {
                seat.missed_vote_sets = seat.missed_vote_sets.saturating_add(1);
                let out = seat.missed_vote_sets >= MAX_MISSED_VOTE_SETS && seat.status.is_active();
                Seats::<T>::insert(seat_id, seat);
                if out {
                    Self::deactivate(*seat_id, InactiveReason::MissedVotes);
                }
            }
        }
    }
}
