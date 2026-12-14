use super::*;
use ark_serialize::CanonicalDeserialize;
use codec::{Decode, Encode};
use frame_support::{dispatch, traits::OriginTrait};
use scale_info::prelude::collections::VecDeque;
use subtensor_runtime_common::{MechId, NetUid};
use tle::{
    curves::drand::TinyBLS381,
    stream_ciphers::AESGCMStreamCipherProvider,
    tlock::{TLECiphertext, tld},
};
use w3f_bls::EngineBLS;

/// Contains all necessary information to set weights.
///
/// In the context of commit-reveal v3, this is the payload which should be
/// encrypted, compressed, serialized, and submitted to the `commit_crv3_weights`
/// extrinsic.
#[derive(Encode, Decode)]
#[freeze_struct("b6833b5029be4127")]
pub struct WeightsTlockPayload {
    pub hotkey: Vec<u8>,
    pub uids: Vec<u16>,
    pub values: Vec<u16>,
    pub version_key: u64,
}

/// For the old structure
#[derive(Encode, Decode)]
#[freeze_struct("304e55f41267caa")]
pub struct LegacyWeightsTlockPayload {
    pub uids: Vec<u16>,
    pub values: Vec<u16>,
    pub version_key: u64,
}

/// rc13 (C2-2): ref_time of one timelocked reveal that reaches decryption: a BLS pairing to
/// decrypt, decoding, and applying the weight row. The wasm benchmark of one timelock
/// decryption (`pallet_commitments` `reveal_timelocked_commitments`: 11.06 ms, 11.5 ms with
/// its storage access); natively it measures 1.7-3.1 ms
/// (`rc13_load_c2_2_timelock_decrypt_cost`).
pub fn timelock_reveal_ref_time<T: frame_system::Config>() -> u64 {
    <pallet_commitments::weights::SubstrateWeight<T> as pallet_commitments::WeightInfo>::reveal_timelocked_commitments()
        .ref_time()
}

/// rc13 (C2-2): reveals that reach decryption per block, across all subnets and mechanisms:
/// subtensor's 22 of the 28 timelock decryptions a block's hooks share with
/// `pallet_commitments` (22 x 11.5 ms = 253 ms; all 28 = 322 ms). The rest stay queued and
/// are tried in the next block; a commit still queued when its reveal epoch ends expires as
/// before.
pub const MAX_TIMELOCK_REVEALS_PER_BLOCK: u32 = pallet_commitments::SUBNET_WEIGHT_REVEALS_PER_BLOCK;

/// rc13 (C2-2): ref_time per encoded byte of a reveal queue that is loaded or written back
/// (decoding/encoding, hashing and I/O of a value that can be hundreds of KB), on top of the
/// per-access DB weight. Conservative placeholder (2 ns a byte) until it is measured.
pub const TIMELOCK_QUEUE_BYTE_REF_TIME: u64 = 2_000;

/// rc13 (C2-2): weight of moving `bytes` of a reveal queue to or from storage.
fn queue_bytes_weight(bytes: usize) -> Weight {
    let bytes = bytes as u64;
    Weight::from_parts(bytes.saturating_mul(TIMELOCK_QUEUE_BYTE_REF_TIME), bytes)
}

impl<T: Config> Pallet<T> {
    /// The `reveal_crv3_commits` function is run at the very beginning of epoch `n`,
    pub fn reveal_crv3_commits_for_subnet(netuid: NetUid) -> dispatch::DispatchResult {
        let mut budget = u32::MAX;
        let mut weight = Weight::zero();
        Self::reveal_crv3_commits_for_subnet_bounded(netuid, &mut budget, &mut weight)
    }

    /// rc13 (C2-2): reveal at most `budget` commits that reach decryption, keeping the rest
    /// queued, and add the work to `weight`. A queue is loaded only when its lowest waiting
    /// round (`TimelockedQueueNextRound`) has a pulse (or drand is past it), and written back
    /// only when an entry left it. The per-subnet reads that find nothing to do are in the
    /// hook's fixed envelope, as before.
    pub fn reveal_crv3_commits_for_subnet_bounded(
        netuid: NetUid,
        budget: &mut u32,
        weight: &mut Weight,
    ) -> dispatch::DispatchResult {
        let db = T::DbWeight::get();
        let last_round = pallet_drand::LastStoredRound::<T>::get();
        let reveal_period = Self::get_reveal_period(netuid);
        // If the subnet is deferred past this block the
        // commits are taken once here and the later block(s) become no-ops.
        let cur_epoch = Self::current_epoch_with_lookahead(netuid);

        // Weights revealed must have been committed during epoch `cur_epoch - reveal_period`.
        let reveal_epoch = cur_epoch.saturating_sub(reveal_period);

        // All mechanisms share the same epoch, so the reveal_period/reveal_epoch are also the same
        // Reveal for all mechanisms
        for mecid in 0..MechanismCountCurrent::<T>::get(netuid).into() {
            let netuid_index = Self::get_mechanism_storage_index(netuid, mecid.into());

            // Clean expired commits (at most `reveal_period + 1` epochs are kept per mechanism).
            for epoch in TimelockedWeightCommits::<T>::iter_key_prefix(netuid_index) {
                weight.saturating_accrue(db.reads(1));
                if epoch < reveal_epoch {
                    TimelockedWeightCommits::<T>::remove(netuid_index, epoch);
                    weight.saturating_accrue(db.writes(1));
                }
            }
            for epoch in TimelockedQueueNextRound::<T>::iter_key_prefix(netuid_index) {
                weight.saturating_accrue(db.reads(1));
                if epoch < reveal_epoch {
                    TimelockedQueueNextRound::<T>::remove(netuid_index, epoch);
                    weight.saturating_accrue(db.writes(1));
                }
            }

            // No commits to reveal until at least epoch reveal_period.
            if cur_epoch < reveal_period {
                log::trace!("Failed to reveal commit for mechanism {netuid_index} Too early");
                return Ok(());
            }

            // rc13 (C2-2): load the queue only when its lowest round can have a pulse and the
            // block has budget left. A queue without a recorded round (queued before rc13)
            // is loaded, and gets one.
            // The gate's own reads (the round, a key check) are in the hook's fixed envelope,
            // like the queue read they replace (W7, rc13: confirmed; subnets grow by at most
            // one a day). If the block_step envelope (760 ms) is lowered later, charge these
            // per subnet and mechanism instead.
            let next_round = TimelockedQueueNextRound::<T>::get(netuid_index, reveal_epoch);
            let ripe = match next_round {
                Some(round) => {
                    round <= last_round || pallet_drand::Pulses::<T>::contains_key(round)
                }
                None => TimelockedWeightCommits::<T>::contains_key(netuid_index, reveal_epoch),
            };
            if !ripe || *budget == 0 {
                continue;
            }
            let mut entries = TimelockedWeightCommits::<T>::get(netuid_index, reveal_epoch);
            weight.saturating_accrue(db.reads(2));
            weight.saturating_accrue(queue_bytes_weight(entries.encoded_size()));
            if entries.is_empty() {
                if next_round.is_some() {
                    TimelockedQueueNextRound::<T>::remove(netuid_index, reveal_epoch);
                    weight.saturating_accrue(db.writes(1));
                }
                continue;
            }
            let mut unrevealed = VecDeque::new();
            let mut changed = false;
            let mut lowest_waiting: Option<u64> = None;

            // Keep popping items off the front of the queue until we successfully reveal a commit.
            while let Some((who, commit_block, serialized_compresssed_commit, round_number)) =
                entries.pop_front()
            {
                // rc13 (C2-2): over this block's budget, the entry waits for the next block.
                if *budget == 0 {
                    lowest_waiting =
                        Some(lowest_waiting.map_or(round_number, |r| r.min(round_number)));
                    unrevealed.push_back((
                        who,
                        commit_block,
                        serialized_compresssed_commit,
                        round_number,
                    ));
                    continue;
                }
                // Try to get the round number from pallet_drand.
                weight.saturating_accrue(db.reads(1));
                let pulse = match pallet_drand::Pulses::<T>::get(round_number) {
                    Some(p) => p,
                    None => {
                        // rc13 (C2-2): drand stores rounds in sequence, so a round at or below
                        // the last stored one that has no pulse (pruned) never gets one.
                        if round_number <= last_round {
                            changed = true;
                            continue;
                        }
                        // Round number used was not found on the chain. Skip this commit.
                        log::trace!(
                            "Failed to reveal commit for mechanism {netuid_index} submitted by {who:?} on block {commit_block} due to missing round number {round_number}; will retry every block in reveal epoch."
                        );
                        lowest_waiting =
                            Some(lowest_waiting.map_or(round_number, |r| r.min(round_number)));
                        unrevealed.push_back((
                            who,
                            commit_block,
                            serialized_compresssed_commit,
                            round_number,
                        ));
                        continue;
                    }
                };
                // The entry leaves the queue from here on, revealed or dropped.
                *budget = budget.saturating_sub(1);
                changed = true;
                weight.saturating_accrue(Weight::from_parts(timelock_reveal_ref_time::<T>(), 0));

                let reader = &mut &serialized_compresssed_commit[..];
                let commit = match TLECiphertext::<TinyBLS381>::deserialize_compressed(reader) {
                    Ok(c) => c,
                    Err(e) => {
                        log::trace!(
                            "Failed to reveal commit for mechanism {netuid_index} submitted by {who:?} due to error deserializing the commit: {e:?}"
                        );
                        continue;
                    }
                };

                let signature_bytes = pulse
                    .signature
                    .strip_prefix(b"0x")
                    .unwrap_or(&pulse.signature);

                let sig_reader = &mut &signature_bytes[..];
                let sig = match <TinyBLS381 as EngineBLS>::SignatureGroup::deserialize_compressed(
                    sig_reader,
                ) {
                    Ok(s) => s,
                    Err(e) => {
                        log::trace!(
                            "Failed to reveal commit for mechanism {netuid_index} submitted by {who:?} due to error deserializing signature from drand pallet: {e:?}"
                        );
                        continue;
                    }
                };

                if commit.header.v.len() != 32 || commit.header.w.len() != 32 {
                    log::trace!(
                        "Failed to reveal commit for mechanism {netuid_index} submitted by {who:?} due to invalid ciphertext header"
                    );
                    continue;
                }

                let decrypted_bytes: Vec<u8> = match tld::<TinyBLS381, AESGCMStreamCipherProvider>(
                    commit, sig,
                ) {
                    Ok(d) => d,
                    Err(e) => {
                        log::trace!(
                            "Failed to reveal commit for mechanism {netuid_index} submitted by {who:?} due to error decrypting the commit: {e:?}"
                        );
                        continue;
                    }
                };

                // ------------------------------------------------------------------
                // Try to decode payload with the new and legacy formats.
                // ------------------------------------------------------------------
                let (uids, values, version_key) = {
                    let mut reader_new = &decrypted_bytes[..];
                    if let Ok(payload) = WeightsTlockPayload::decode(&mut reader_new) {
                        // Verify hotkey matches committer
                        let mut hk_reader = &payload.hotkey[..];
                        match T::AccountId::decode(&mut hk_reader) {
                            Ok(decoded_hotkey) if decoded_hotkey == who => {
                                (payload.uids, payload.values, payload.version_key)
                            }
                            Ok(_) => {
                                log::trace!(
                                    "Failed to reveal commit for mechanism {netuid_index} submitted by {who:?} due to hotkey mismatch in payload"
                                );
                                continue;
                            }
                            Err(e) => {
                                let mut reader_legacy = &decrypted_bytes[..];
                                match LegacyWeightsTlockPayload::decode(&mut reader_legacy) {
                                    Ok(legacy) => (legacy.uids, legacy.values, legacy.version_key),
                                    Err(_) => {
                                        log::trace!(
                                            "Failed to reveal commit for mechanism {netuid_index} submitted by {who:?} due to error deserializing hotkey: {e:?}"
                                        );
                                        continue;
                                    }
                                }
                            }
                        }
                    } else {
                        // Fallback to legacy payload
                        let mut reader_legacy = &decrypted_bytes[..];
                        match LegacyWeightsTlockPayload::decode(&mut reader_legacy) {
                            Ok(legacy) => (legacy.uids, legacy.values, legacy.version_key),
                            Err(e) => {
                                log::trace!(
                                    "Failed to reveal commit for mechanism {netuid_index} submitted by {who:?} due to error deserializing both payload formats: {e:?}"
                                );
                                continue;
                            }
                        }
                    }
                };

                // ------------------------------------------------------------------
                //                          Apply weights
                // ------------------------------------------------------------------
                if let Err(e) = Self::do_set_mechanism_weights(
                    OriginFor::<T>::signed(who.clone()),
                    netuid,
                    MechId::from(mecid),
                    uids,
                    values,
                    version_key,
                ) {
                    log::trace!(
                        "Failed to `do_set_mechanism_weights` for mechanism {netuid_index} submitted by {who:?}: {e:?}"
                    );
                    continue;
                }

                Self::deposit_event(Event::TimelockedWeightsRevealed(netuid_index, who));
            }

            if changed {
                weight.saturating_accrue(db.writes(1));
                if unrevealed.is_empty() {
                    TimelockedWeightCommits::<T>::remove(netuid_index, reveal_epoch);
                } else {
                    weight.saturating_accrue(queue_bytes_weight(unrevealed.encoded_size()));
                    TimelockedWeightCommits::<T>::insert(netuid_index, reveal_epoch, unrevealed);
                }
            }
            if lowest_waiting != next_round {
                weight.saturating_accrue(db.writes(1));
                TimelockedQueueNextRound::<T>::set(netuid_index, reveal_epoch, lowest_waiting);
            }
        }

        Ok(())
    }
}
