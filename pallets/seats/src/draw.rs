//! Deterministic draws: epoch seeds, slot leaders and committees.

use super::*;
use alloc::collections::BTreeMap;
use sp_silt_consensus::domain;

fn u64_le(bytes: &[u8; 32]) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(bytes.get(..8).unwrap_or(&[0u8; 8]));
    u64::from_le_bytes(b)
}

impl<T: Config> Pallet<T> {
    /// `blake2_256("silt/leader-seed/v1" ‖ epoch ‖ finalized hash)`.
    pub fn epoch_seed(epoch: u64, finalized: &H256) -> [u8; 32] {
        let mut buf = domain::LEADER_SEED.to_vec();
        buf.extend_from_slice(&epoch.encode());
        buf.extend_from_slice(finalized.as_bytes());
        sp_io::hashing::blake2_256(&buf)
    }

    /// The seed of `epoch`: stored, or derived from the latest stored seed for epochs that
    /// were skipped with no blocks.
    pub fn seed_for(epoch: u64) -> [u8; 32] {
        if let Some(s) = EpochSeeds::<T>::get(epoch) {
            return s;
        }
        let latest = EpochSeeds::<T>::iter()
            .filter(|(e, _)| *e < epoch)
            .max_by_key(|(e, _)| *e)
            .map(|(_, s)| s)
            .unwrap_or_default();
        let mut buf = domain::LEADER_SEED_SKIP.to_vec();
        buf.extend_from_slice(&latest);
        buf.extend_from_slice(&epoch.encode());
        sp_io::hashing::blake2_256(&buf)
    }

    /// The leader of `slot` on the current state: `Eligible[H(seed ‖ slot) mod E]` with the
    /// seat's current key generation and key.
    ///
    /// C-L2: a seat whose current key is banned (it equivocated) leads none of its slots;
    /// they stay empty, are not counted as missed, and the seat leaves the eligible set at the
    /// next session (R-M6). Its slots are never handed to another seat, so double-signing on
    /// purpose cannot steer leadership to an accomplice (W7, R-H1 review).
    ///
    /// R-H1: the one exception is when EVERY eligible seat's key is banned. Then the drawn
    /// seat leads anyway, so the chain keeps going: with one validator, as at mainnet launch,
    /// a botched failover that double-seals would otherwise halt the chain for good, since no
    /// block could carry the `set_validator_key` that replaces the key.
    pub fn slot_leader(slot: u64) -> Option<(SeatId, KeyGen, ConsensusKey)> {
        Self::slot_leader_counted(slot, &mut None).0
    }

    /// [`Self::slot_leader`] with the storage reads it made, for block weights. `all_banned`
    /// caches the "every eligible key is banned" scan across calls in one block.
    pub(crate) fn slot_leader_counted(
        slot: u64,
        all_banned: &mut Option<bool>,
    ) -> (Option<(SeatId, KeyGen, ConsensusKey)>, u64) {
        let count = EligibleCount::<T>::get();
        let mut reads = 2u64; // EligibleCount and the epoch seed
        if count == 0 {
            return (None, reads);
        }
        let seed = Self::seed_for(Self::epoch_of(slot));
        let mut buf = domain::LEADER.to_vec();
        buf.extend_from_slice(&seed);
        buf.extend_from_slice(&slot.encode());
        let idx = (u64_le(&sp_io::hashing::blake2_256(&buf)) % u64::from(count)) as u32;
        reads = reads.saturating_add(4); // Eligible, Seats, SeatKeys, BannedKeys
        let Some(leader) = Self::eligible_leader(idx) else { return (None, reads) };
        if !BannedKeys::<T>::contains_key(leader.2.key_hash()) {
            return (Some(leader), reads);
        }
        let every = match *all_banned {
            Some(every) => every,
            None => {
                reads = reads.saturating_add(u64::from(count).saturating_mul(4));
                let every = (0..count).all(|p| {
                    Eligible::<T>::get(p).is_none_or(Self::current_key_banned)
                });
                *all_banned = Some(every);
                every
            }
        };
        (every.then_some(leader), reads)
    }

    /// The seat at `Eligible[position]` with its current key generation and key.
    fn eligible_leader(position: u32) -> Option<(SeatId, KeyGen, ConsensusKey)> {
        let seat_id = Eligible::<T>::get(position)?;
        let seat = Seats::<T>::get(seat_id)?;
        let key = SeatKeys::<T>::get(seat_id, seat.key_gen)?;
        Some((seat_id, seat.key_gen, key))
    }

    /// `blake2_256("silt/committee/v1" ‖ set_id ‖ seed_for(epoch))`.
    pub fn committee_seed(set_id: SetId, epoch: u64) -> [u8; 32] {
        let mut buf = domain::COMMITTEE.to_vec();
        buf.extend_from_slice(&set_id.encode());
        buf.extend_from_slice(&Self::seed_for(epoch));
        sp_io::hashing::blake2_256(&buf)
    }

    /// Draw `min(CommitteeSize, n)` of the first `n` eligible seats (partial Fisher–Yates
    /// over a virtual copy of `Eligible`), sorted by seat id, with current key generations.
    pub fn draw_committee(n: u32, seed: &[u8; 32]) -> CommitteeOf {
        let k = Self::params().committee_size.min(n);
        let mut overlay: BTreeMap<u32, u32> = BTreeMap::new();
        let mut out: Vec<(SeatId, KeyGen)> = Vec::with_capacity(k as usize);
        for i in 0..k {
            let j = Self::fy_index(seed, i, n);
            let vi = *overlay.get(&i).unwrap_or(&i);
            let vj = *overlay.get(&j).unwrap_or(&j);
            overlay.insert(i, vj);
            overlay.insert(j, vi);
            if let Some(seat) = Eligible::<T>::get(vj) {
                let kg = Seats::<T>::get(seat).map(|s| s.key_gen).unwrap_or_default();
                out.push((seat, kg));
            }
        }
        out.sort_unstable();
        BoundedVec::truncate_from(out)
    }

    /// Same draw over an explicit list (the emergency re-draw).
    pub fn draw_from(list: &[SeatId], size: u32, seed: &[u8; 32]) -> CommitteeOf {
        let n = list.len() as u32;
        let k = size.min(n);
        let mut v: Vec<SeatId> = list.to_vec();
        for i in 0..k {
            let j = Self::fy_index(seed, i, n);
            v.swap(i as usize, j as usize);
        }
        let mut out: Vec<(SeatId, KeyGen)> = v
            .into_iter()
            .take(k as usize)
            .map(|s| (s, Seats::<T>::get(s).map(|x| x.key_gen).unwrap_or_default()))
            .collect();
        out.sort_unstable();
        BoundedVec::truncate_from(out)
    }

    /// `j = i + H(seed ‖ i) mod (n − i)`.
    fn fy_index(seed: &[u8; 32], i: u32, n: u32) -> u32 {
        let mut buf = seed.to_vec();
        buf.extend_from_slice(&i.encode());
        let r = u64_le(&sp_io::hashing::blake2_256(&buf)) % u64::from(n.saturating_sub(i).max(1));
        i.saturating_add(r as u32)
    }
}
