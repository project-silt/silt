//! Seat rewards: each block's SILT subsidy plus all fees go to the pot of the current
//! epoch, which is split equally among the seats seen in that epoch and paid during the
//! next epoch in batches.

use super::*;
use frame_support::traits::{
    OnUnbalanced,
    fungible::Credit,
    tokens::imbalance::Imbalance,
};

/// Routes SILT credits (block subsidy, fees, tips) into the seat reward pot.
pub struct RewardSink<T>(core::marker::PhantomData<T>);

impl<T: Config> OnUnbalanced<Credit<T::AccountId, T::Currency>> for RewardSink<T> {
    fn on_nonzero_unbalanced(credit: Credit<T::AccountId, T::Currency>) {
        let amount = credit.peek();
        let pot = Pallet::<T>::pot_account();
        match T::Currency::resolve(&pot, credit) {
            Ok(()) => {
                if !T::SessionDriven::get() {
                    let epoch = CurrentEpoch::<T>::get();
                    EpochPot::<T>::mutate(epoch, |p| *p = p.saturating_add(amount));
                }
                TotalRouted::<T>::mutate(|t| *t = t.saturating_add(amount));
            }
            Err(dropped) => {
                // Cannot happen while the pot holds the existential deposit; if it does,
                // the credit is burned.
                log::error!(target: LOG_TARGET, "reward pot refused a credit of {:?}", dropped.peek());
            }
        }
    }
}

impl<T: Config> Pallet<T> {
    /// Queue the payout of the epoch that just ended and fold pots of skipped epochs into
    /// the new one.
    pub(crate) fn queue_payout(prev: u64, now: u64) {
        let mut skipped = BalanceOf::<T>::zero();
        let mut e = prev.saturating_add(1);
        while e < now {
            skipped = skipped.saturating_add(EpochPot::<T>::take(e));
            e = e.saturating_add(1);
            if e.saturating_sub(prev) > 1_000 {
                break; // Bounded: very long gaps leave old dust where it is.
            }
        }
        if !skipped.is_zero() {
            EpochPot::<T>::mutate(now, |p| *p = p.saturating_add(skipped));
        }
        PayoutQueue::<T>::mutate(|q| {
            if q.try_push(prev).is_err() {
                // Queue full: fold this epoch's pot into the next one instead.
                let pot = EpochPot::<T>::take(prev);
                EpochPot::<T>::mutate(now, |p| *p = p.saturating_add(pot));
            }
        });
    }

    /// Pay up to `PAYOUT_BATCH` seats this block.
    pub(crate) fn process_payouts() -> Weight {
        let db = T::DbWeight::get();
        let mut weight = db.reads(2);
        let mut budget = PAYOUT_BATCH;
        while budget > 0 {
            let cursor = match PayoutCursor::<T>::get() {
                Some(c) => c,
                None => {
                    let mut q = PayoutQueue::<T>::get();
                    if q.is_empty() {
                        break;
                    }
                    let epoch = q.remove(0);
                    PayoutQueue::<T>::put(q);
                    match Self::start_payout(epoch) {
                        Some(c) => c,
                        None => continue,
                    }
                }
            };
            let (epoch, mut idx, per_seat) = cursor;
            let n = EpochActiveCount::<T>::get(epoch);
            let pot = Self::pot_account();
            while idx < n && budget > 0 {
                if let Some(seat_id) = EpochActive::<T>::take(epoch, idx) {
                    match Seats::<T>::get(seat_id) {
                        Some(seat) if !seat.status.is_slashed() => {
                            if T::Currency::transfer(&pot, &seat.owner, per_seat, Preservation::Preserve)
                                .is_ok()
                            {
                                TotalPaid::<T>::mutate(|t| *t = t.saturating_add(per_seat));
                            } else {
                                Self::carry(epoch.saturating_add(2), per_seat);
                            }
                        }
                        _ => {
                            // Slashed: the share stays in the pot for a later epoch.
                            Self::carry(epoch.saturating_add(2), per_seat);
                        }
                    }
                }
                idx = idx.saturating_add(1);
                budget = budget.saturating_sub(1);
                weight = weight.saturating_add(db.reads_writes(4, 4));
            }
            if idx >= n {
                PayoutCursor::<T>::kill();
                EpochActiveCount::<T>::remove(epoch);
            } else {
                PayoutCursor::<T>::put((epoch, idx, per_seat));
            }
        }
        weight
    }

    /// Add `amount` to the pot of `epoch`, or of the current epoch if `epoch` was already
    /// queued for payout (so nothing is stranded).
    fn carry(epoch: u64, amount: BalanceOf<T>) {
        if amount.is_zero() {
            return;
        }
        let e = epoch.max(CurrentEpoch::<T>::get());
        EpochPot::<T>::mutate(e, |p| *p = p.saturating_add(amount));
    }

    /// Start paying `epoch`: fix the per-seat share and carry dust forward. `None` if there
    /// is nothing to pay (the pot, if any, rolls forward).
    fn start_payout(epoch: u64) -> Option<(u64, u32, BalanceOf<T>)> {
        let n = EpochActiveCount::<T>::get(epoch);
        let total = EpochPot::<T>::take(epoch);
        let next = epoch.saturating_add(1);
        if n == 0 {
            Self::carry(next, total);
            Self::deposit_event(Event::EpochRewarded {
                epoch,
                seats: 0,
                per_seat: Zero::zero(),
                dust: total,
            });
            return None;
        }
        let n_bal: BalanceOf<T> = n.into();
        let per_seat = total / n_bal;
        let dust = total.saturating_sub(per_seat.saturating_mul(n_bal));
        Self::carry(next, dust);
        Self::deposit_event(Event::EpochRewarded { epoch, seats: n, per_seat, dust });
        Some((epoch, 0, per_seat))
    }
}
