//! rc13 (C2-2): timelocked weight commits: admission (permit, per-hotkey limit, queue
//! cap, reveal-round bound, checked by the pool too) and the per-block reveal budget.
//! Each test failed on rc12 (a420d3731) before its fix.
#![allow(clippy::indexing_slicing)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::arithmetic_side_effects)]
use super::mock::*;
use crate::*;
use frame_support::assert_ok;
use sp_core::{Get, U256};
use subtensor_runtime_common::NetUid;
use frame_support::traits::Hooks;
use subtensor_runtime_common::{MechId, NetUidStorageIndex};

/// A Yuma subnet with commit-reveal on and two registered hotkeys (1 and 2, coldkeys 11 and
/// 12), neither of them the owner, under the Silt v2 timelock rules (permit needed, 2
/// unrevealed commits per hotkey).
fn commit_setup(netuid: NetUid) -> (U256, U256) {
    MockTimelockedCommitsNeedPermit::set(true);
    MockInitialMaxTimelockedCommits::set(2);
    add_network(netuid, 5, 0);
    let (a, b) = (U256::from(1), U256::from(2));
    register_ok_neuron(netuid, a, U256::from(11), 100_000);
    register_ok_neuron(netuid, b, U256::from(12), 200_000);
    SubtensorModule::set_commit_reveal_weights_enabled(netuid, true);
    SubtensorModule::set_weights_set_rate_limit(netuid, 0);
    SubtensorModule::set_stake_threshold(0);
    (a, b)
}

fn permit(netuid: NetUid, hotkey: U256) {
    let uid = SubtensorModule::get_uid_for_net_and_hotkey(netuid, &hotkey).unwrap();
    SubtensorModule::set_validator_permit_for_uid(netuid, uid, true);
}

fn commit_call(netuid: NetUid, byte: u8, reveal_round: u64) -> crate::Call<Test> {
    crate::Call::<Test>::commit_timelocked_weights {
        netuid,
        commit: vec![byte; 5].try_into().unwrap(),
        reveal_round,
        commit_reveal_version: SubtensorModule::get_commit_reveal_weights_version(),
    }
}

/// Commits through the transaction extension's check and then dispatch, and checks that
/// they agree: the pool refuses exactly what dispatch refuses (for these rules).
fn commit(netuid: NetUid, hotkey: U256, byte: u8, reveal_round: u64) -> sp_runtime::DispatchResult {
    let pool = crate::guards::CheckWeights::<Test>::check(&hotkey, &commit_call(netuid, byte, reveal_round));
    let dispatched = SubtensorModule::do_commit_timelocked_weights(
        RuntimeOrigin::signed(hotkey),
        netuid,
        vec![byte; 5].try_into().unwrap(),
        reveal_round,
        SubtensorModule::get_commit_reveal_weights_version(),
    );
    if let Err(e) = pool {
        let e = sp_runtime::DispatchError::from(e);
        match &dispatched {
            Err(d) => assert_eq!(e, *d, "the pool and dispatch refuse differently"),
            Ok(()) => panic!("the pool refused ({e:?}) what dispatch accepted"),
        }
    }
    dispatched
}

// A Yuma commit needs a validator permit (or the owner's UID).
#[test]
fn c2_2_yuma_commit_needs_a_validator_permit() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (a, _) = commit_setup(netuid);
        assert_eq!(commit(netuid, a, 1, 1_000), Err(Error::<Test>::NeuronNoValidatorPermit.into()));
        permit(netuid, a);
        assert_ok!(commit(netuid, a, 1, 1_000));
    });
}

// At most 2 unrevealed commits per hotkey per epoch by default; root can raise it.
#[test]
fn c2_2_two_unrevealed_commits_per_hotkey_by_default() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (a, _) = commit_setup(netuid);
        permit(netuid, a);
        assert_ok!(commit(netuid, a, 1, 1_000));
        assert_ok!(commit(netuid, a, 2, 1_000));
        assert_eq!(commit(netuid, a, 3, 1_000), Err(Error::<Test>::TooManyUnrevealedCommits.into()));
        SubtensorModule::set_max_timelocked_commits_per_hotkey(netuid, 3);
        assert_ok!(commit(netuid, a, 3, 1_000));
    });
}

// The queue per mechanism and epoch holds at most 128 commits, whatever root sets.
#[test]
fn c2_2_timelocked_queue_is_capped_at_128() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (a, _) = commit_setup(netuid);
        permit(netuid, a);
        SubtensorModule::set_max_timelocked_commits_per_hotkey(netuid, u8::MAX);
        let epoch = SubtensorModule::current_epoch_with_lookahead(netuid);
        let idx = SubtensorModule::get_mechanism_storage_index(netuid, MechId::MAIN);
        let filler: sp_std::collections::vec_deque::VecDeque<_> = (0..128u64)
            .map(|i| (U256::from(500 + i), 0u64, vec![0u8; 5].try_into().unwrap(), 1_000u64))
            .collect();
        TimelockedWeightCommits::<Test>::insert(idx, epoch, filler);
        assert_eq!(commit(netuid, a, 1, 1_000), Err(Error::<Test>::TimelockedCommitQueueFull.into()));
        assert_eq!(TimelockedWeightCommits::<Test>::get(idx, epoch).len(), 128);
    });
}

// reveal_round can't be later than the reveal epoch's end plus one epoch.
#[test]
fn c2_2_reveal_round_must_be_in_reach() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (a, _) = commit_setup(netuid);
        permit(netuid, a);
        assert_ok!(SubtensorModule::set_reveal_period(netuid, 1));
        pallet_drand::LastStoredRound::<Test>::put(10_000);
        // tempo 5, reveal period 1: (1 + 2) epochs x 6 blocks x 4 rounds + 64 = 136 rounds.
        assert_eq!(commit(netuid, a, 1, 10_137), Err(Error::<Test>::RevealRoundTooFar.into()));
        assert!(commit(netuid, a, 1, u64::MAX).is_err());
        assert_ok!(commit(netuid, a, 1, 10_136));
    });
}

// The bound counts from the last stored drand round: while drand is behind, a round the SDK
// picks from wall-clock time can be refused; once pulses catch up the same commit works.
#[test]
fn c2_2_commits_work_again_once_drand_catches_up() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        let (a, _) = commit_setup(netuid);
        permit(netuid, a);
        assert_ok!(SubtensorModule::set_reveal_period(netuid, 1));
        // drand stalled 1,000 rounds behind the round the client aims at.
        pallet_drand::LastStoredRound::<Test>::put(9_000);
        assert_eq!(commit(netuid, a, 1, 10_100), Err(Error::<Test>::RevealRoundTooFar.into()));
        pallet_drand::LastStoredRound::<Test>::put(10_000);
        assert_ok!(commit(netuid, a, 1, 10_100));
    });
}

// The rounds the SDK picks (sdk/bittensor-core timelock::generate_commit_v2: the first
// reveal block plus SECURITY_BLOCK_OFFSET, moved to 12 by K5, times the block time, in 3 s
// drand rounds) fit inside the bound, with drand up to 12 rounds behind, for the default and
// shortest owner tempo (1,440), the longest (65,535), reveal periods 1 and 100, 3 s and 12 s
// blocks, and a commit made just after an epoch started (the longest wait).
#[test]
fn c2_2_sdk_reveal_rounds_fit_the_bound() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        commit_setup(netuid);
        let last_round = 50_000_000u64;
        pallet_drand::LastStoredRound::<Test>::put(last_round);
        for tempo in [crate::MIN_TEMPO, 5, u16::MAX] {
            for reveal_period in [1u64, crate::MAX_COMMIT_REVEAL_PEROIDS] {
                SubtensorModule::set_tempo_unchecked(netuid, tempo);
                assert_ok!(SubtensorModule::set_reveal_period(netuid, reveal_period));
                for block_secs in [3u64, 12] {
                    let epoch = u64::from(tempo) + 1;
                    // inclusion offset 1, then the rest of this epoch and `reveal_period` more.
                    let blocks = 1 + epoch + reveal_period * epoch + 12;
                    let drand_lag = 12;
                    let sdk_round = last_round + drand_lag + blocks * block_secs / 3;
                    assert_ok!(SubtensorModule::ensure_reveal_round_in_reach(netuid, sdk_round));
                }
            }
        }
    });
}

// Each block decrypts at most a fixed number of queued commits; the rest wait for the next
// block, and the work is in the hook's weight.
#[test]
fn c2_2_reveals_are_bounded_per_block_and_weighed() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        commit_setup(netuid);
        assert_ok!(SubtensorModule::set_reveal_period(netuid, 1));
        SubnetEpochIndex::<Test>::insert(netuid, 5);
        let reveal_epoch = SubtensorModule::current_epoch_with_lookahead(netuid) - 1;
        let idx = SubtensorModule::get_mechanism_storage_index(netuid, MechId::MAIN);
        pallet_drand::Pulses::<Test>::insert(
            7u64,
            pallet_drand::types::Pulse {
                round: 7,
                randomness: vec![0; 32].try_into().unwrap(),
                signature: vec![1; 48].try_into().unwrap(),
            },
        );
        let block = System::block_number();
        let idle = SubtensorModule::on_initialize(block);
        // 100 commits whose pulse exists (undecryptable, so each is dropped once tried).
        let queue: sp_std::collections::vec_deque::VecDeque<_> = (0..100u64)
            .map(|i| (U256::from(500 + i), 0u64, vec![0u8; 5].try_into().unwrap(), 7u64))
            .collect();
        TimelockedWeightCommits::<Test>::insert(idx, reveal_epoch, queue);
        let busy = SubtensorModule::on_initialize(block);
        let left = TimelockedWeightCommits::<Test>::get(idx, reveal_epoch).len();
        assert!(left > 0 && left < 100, "one block tried {} of 100 queued commits", 100 - left);
        assert!(busy.ref_time() > idle.ref_time(), "reveals are not in the hook weight");
    });
}

type TimelockQueue = sp_std::collections::vec_deque::VecDeque<(
    U256,
    u64,
    frame_support::BoundedVec<u8, sp_core::ConstU32<{ crate::MAX_CRV3_COMMIT_SIZE_BYTES }>>,
    u64,
)>;

/// `n` real timelock commits by `who` to drand round 1000 (the quicknet test vector).
fn real_queue(n: u64, who: U256) -> TimelockQueue {
    use ark_serialize::{CanonicalDeserialize, CanonicalSerialize};
    use codec::Encode;
    use rand_chacha::{ChaCha20Rng, rand_core::SeedableRng};
    use sha2::Digest;
    use tle::{
        curves::drand::TinyBLS381, ibe::fullident::Identity,
        stream_ciphers::AESGCMStreamCipherProvider, tlock::tle,
    };
    use w3f_bls::EngineBLS;
    let round: u64 = 1000;
    let pk_bytes = hex::decode("83cf0f2896adee7eb8b5f01fcad3912212c437e0073e911fb90022d3e760183c8c4b450b6a0a6c3ac6a5776a2d1064510d1fec758c921cc22b0e17e63aaf4bcb5ed66304de9cf809bd274ca73bab4af5a6e9c76a4bc09e76eae8991ef5ece45a").unwrap();
    let pub_key =
        <TinyBLS381 as EngineBLS>::PublicKeyGroup::deserialize_compressed(&*pk_bytes).unwrap();
    (0..n)
        .map(|i| {
            let payload = crate::coinbase::reveal_commits::WeightsTlockPayload {
                hotkey: who.encode(),
                uids: vec![0, 1],
                values: vec![1, 2],
                version_key: i,
            };
            let msg = sha2::Sha256::digest(round.to_be_bytes()).to_vec();
            let ct = tle::<TinyBLS381, AESGCMStreamCipherProvider, ChaCha20Rng>(
                pub_key,
                [2; 32],
                &payload.encode(),
                Identity::new(b"", vec![msg]),
                ChaCha20Rng::seed_from_u64(i),
            )
            .unwrap();
            let mut bytes = Vec::new();
            ct.serialize_compressed(&mut bytes).unwrap();
            (who, 0u64, bytes.try_into().unwrap(), round)
        })
        .collect()
}

/// The quicknet pulse for round 1000, which decrypts `real_queue`.
fn insert_pulse_1000() {
    let sig = hex::decode("b44679b9a59af2ec876b1a6b1ad52ea9b1615fc3982b19576350f93447cb1125e342b73a8dd2bacbe47e4b6b63ed5e39").unwrap();
    pallet_drand::Pulses::<Test>::insert(
        1000u64,
        pallet_drand::types::Pulse {
            round: 1000,
            randomness: vec![0; 32].try_into().unwrap(),
            signature: sig.try_into().unwrap(),
        },
    );
}

/// Puts `netuid` in its reveal epoch for commits of the epoch before (reveal period 1) and
/// returns that commit epoch and the main mechanism's queue index.
fn reveal_epoch_setup(netuid: NetUid) -> (u64, NetUidStorageIndex) {
    assert_ok!(SubtensorModule::set_reveal_period(netuid, 1));
    SubnetEpochIndex::<Test>::insert(netuid, 5);
    let reveal_epoch = SubtensorModule::current_epoch_with_lookahead(netuid) - 1;
    (reveal_epoch, SubtensorModule::get_mechanism_storage_index(netuid, MechId::MAIN))
}

// A queue is not even loaded until drand reaches its lowest waiting round, so a commit for a
// far round costs nothing per block while it waits; a queue from before rc13 (no recorded
// round) is loaded once and then waits the same way.
#[test]
fn c2_2_waiting_queue_is_not_loaded_until_its_round() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        commit_setup(netuid);
        let (reveal_epoch, idx) = reveal_epoch_setup(netuid);
        pallet_drand::LastStoredRound::<Test>::put(900);
        let block = System::block_number();
        let idle = SubtensorModule::on_initialize(block);
        TimelockedWeightCommits::<Test>::insert(idx, reveal_epoch, real_queue(128, U256::from(1)));
        // No recorded round yet: loaded once, which records round 1000.
        let first = SubtensorModule::on_initialize(block);
        assert!(first.ref_time() > idle.ref_time());
        assert_eq!(TimelockedQueueNextRound::<Test>::get(idx, reveal_epoch), Some(1000));
        // Waiting for round 1000: not loaded again (only the expiry walk's two key reads).
        let waiting = SubtensorModule::on_initialize(block);
        assert_eq!(waiting, idle + <Test as frame_system::Config>::DbWeight::get().reads(2));
        assert_eq!(TimelockedWeightCommits::<Test>::get(idx, reveal_epoch).len(), 128);
        // drand reaches it: revealed.
        pallet_drand::LastStoredRound::<Test>::put(1000);
        insert_pulse_1000();
        assert!(SubtensorModule::on_initialize(block).ref_time() > idle.ref_time());
        assert!(TimelockedWeightCommits::<Test>::get(idx, reveal_epoch).len() < 128);
    });
}

// Subnets take turns at the per-block budget: two subnets whose full queues (128 real
// commits each) ripen in the same block are both worked on from the second block, and both
// are fully revealed long before their reveal epoch ends, so no commit expires because of
// the budget.
#[test]
fn c2_2_reveal_budget_is_shared_fairly_between_subnets() {
    new_test_ext(1).execute_with(|| {
        let (one, two) = (NetUid::from(1), NetUid::from(2));
        commit_setup(one);
        add_network(two, 5, 0);
        SubtensorModule::set_commit_reveal_weights_enabled(two, true);
        let (epoch_one, idx_one) = reveal_epoch_setup(one);
        let (epoch_two, idx_two) = reveal_epoch_setup(two);
        TimelockedWeightCommits::<Test>::insert(idx_one, epoch_one, real_queue(128, U256::from(1)));
        TimelockedWeightCommits::<Test>::insert(idx_two, epoch_two, real_queue(128, U256::from(2)));
        pallet_drand::LastStoredRound::<Test>::put(1000);
        insert_pulse_1000();
        let left = || {
            (
                TimelockedWeightCommits::<Test>::get(idx_one, epoch_one).len(),
                TimelockedWeightCommits::<Test>::get(idx_two, epoch_two).len(),
            )
        };
        let budget = crate::coinbase::reveal_commits::MAX_TIMELOCK_REVEALS_PER_BLOCK as usize;
        // Each call is one block's reveal pass (the epoch does not move).
        SubtensorModule::reveal_crv3_commits();
        assert_eq!(left(), (128 - budget, 128));
        SubtensorModule::reveal_crv3_commits();
        assert_eq!(left(), (128 - budget, 128 - budget));
        let blocks = (256 + budget - 1) / budget;
        for _ in 2..blocks {
            SubtensorModule::reveal_crv3_commits();
        }
        assert_eq!(left(), (0, 0));
        // 12 blocks against a reveal epoch of tempo + 1 blocks (1,441 on Silt v2).
        assert!(blocks < usize::from(crate::MIN_TEMPO));
        assert_eq!(SubnetEpochIndex::<Test>::get(one), 5);
    });
}

// C2-2 timing: native time of real timelock decryptions in one reveal call.
#[test]
#[ignore]
fn rc13_load_c2_2_timelock_decrypt_cost() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        commit_setup(netuid);
        let (reveal_epoch, idx) = reveal_epoch_setup(netuid);
        let n = 128u64;
        TimelockedWeightCommits::<Test>::insert(idx, reveal_epoch, real_queue(n, U256::from(1)));
        insert_pulse_1000();
        let start = std::time::Instant::now();
        assert_ok!(SubtensorModule::reveal_crv3_commits_for_subnet(netuid));
        let ms = start.elapsed().as_secs_f64() * 1e3;
        println!("C2-2: {n} timelock reveals in one call: {ms:.1} ms native, {:.2} ms each", ms / n as f64);
        assert!(TimelockedWeightCommits::<Test>::get(idx, reveal_epoch).is_empty());
    });
}

// C2-2 (W7): subnet weight reveals share one per-block budget of timelock decryptions with
// pallet_commitments' hook: 22 + 4 legacy + 2 channel = 28, at the 11.06 ms wasm benchmark
// each (about 310 ms).
#[test]
fn c2_2_shared_timelock_budget_is_28_decryptions() {
    use pallet_commitments::WeightInfo as _;
    let unit = pallet_commitments::weights::SubstrateWeight::<Test>::reveal_timelocked_commitments();
    // The 11.06 ms benchmark plus the unit's own 6 reads and 3 writes.
    assert!(unit.ref_time() >= 11_055_697_000);
    assert_eq!(
        crate::coinbase::reveal_commits::timelock_reveal_ref_time::<Test>(),
        unit.ref_time()
    );
    assert_eq!(crate::coinbase::reveal_commits::MAX_TIMELOCK_REVEALS_PER_BLOCK, 22);
    assert_eq!(
        crate::coinbase::reveal_commits::MAX_TIMELOCK_REVEALS_PER_BLOCK
            + pallet_commitments::MAX_TIMELOCK_REVEALS_PER_BLOCK
            + pallet_commitments::MAX_CHANNEL_REVEALS_ON_INITIALIZE,
        pallet_commitments::MAX_TIMELOCK_DECRYPTIONS_PER_BLOCK
    );
    let ms = u64::from(pallet_commitments::MAX_TIMELOCK_DECRYPTIONS_PER_BLOCK) * unit.ref_time()
        / 1_000_000_000;
    assert!((250..=350).contains(&ms), "{ms} ms");
}

// C2-2 (W7): with the subnet queues and both commitment kinds saturated in the same block,
// the two hooks together decrypt at most 28 and are charged for each.
#[test]
fn c2_2_subnet_and_commitment_reveals_saturated_in_one_block() {
    use frame_support::traits::Hooks;
    use pallet_commitments::{CommitmentInfo, Data};
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        commit_setup(netuid);
        let (reveal_epoch, idx) = reveal_epoch_setup(netuid);
        TimelockedWeightCommits::<Test>::insert(idx, reveal_epoch, real_queue(128, U256::from(1)));
        // Real round-1000 ciphertexts, reused as commitment fields.
        let cts: Vec<Vec<u8>> =
            real_queue(16, U256::from(9)).into_iter().map(|(_, _, ct, _)| ct.into_inner()).collect();
        let field = |i: usize| Data::TimelockEncrypted {
            encrypted: cts[i].clone().try_into().unwrap(),
            reveal_round: 1000,
        };
        assert_ok!(pallet_commitments::Pallet::<Test>::set_max_space(RuntimeOrigin::root(), u32::MAX));
        // 8 legacy commitments (one timelocked field each) from 8 registered hotkeys.
        for i in 0..8u64 {
            let hotkey = U256::from(1_000 + i);
            let coldkey = U256::from(2_000 + i);
            if i >= 2 {
                register_ok_neuron(netuid, hotkey, coldkey, 10 + i);
            }
            let hotkey = if i < 2 { U256::from(i + 1) } else { hotkey };
            assert_ok!(pallet_commitments::Pallet::<Test>::set_commitment(
                RuntimeOrigin::signed(hotkey),
                netuid,
                Box::new(CommitmentInfo { fields: vec![field(i as usize)].try_into().unwrap() }),
            ));
        }
        // 6 channel commitments of hotkey 1 (coldkey 11).
        for channel in 0..6u8 {
            assert_ok!(pallet_commitments::Pallet::<Test>::set_commitment_to(
                RuntimeOrigin::signed(U256::from(11)),
                netuid,
                MechId::MAIN,
                channel,
                U256::from(1),
                Box::new(CommitmentInfo {
                    fields: vec![field(8 + channel as usize)].try_into().unwrap()
                }),
                0u64.into(),
            ));
        }
        pallet_drand::LastStoredRound::<Test>::put(1000);
        insert_pulse_1000();
        System::reset_events();

        let block = System::block_number();
        let subnet_weight = SubtensorModule::reveal_crv3_commits();
        let commitments_weight =
            <pallet_commitments::Pallet<Test> as Hooks<u64>>::on_initialize(block);

        let subnet = 128 - TimelockedWeightCommits::<Test>::get(idx, reveal_epoch).len();
        let (mut legacy, mut channel) = (0usize, 0usize);
        for record in System::events() {
            match record.event {
                RuntimeEvent::Commitments(
                    pallet_commitments::Event::CommitmentRevealed { .. }
                    | pallet_commitments::Event::CommitmentRevealFailed { .. },
                ) => legacy += 1,
                RuntimeEvent::Commitments(
                    pallet_commitments::Event::ChannelCommitmentRevealed { .. },
                ) => channel += 1,
                _ => {}
            }
        }
        assert_eq!(subnet, 22);
        assert_eq!(legacy, 4);
        assert_eq!(channel, 2);
        assert_eq!(
            subnet + legacy + channel,
            pallet_commitments::MAX_TIMELOCK_DECRYPTIONS_PER_BLOCK as usize
        );
        // Every decryption is charged the benchmarked unit.
        let unit = crate::coinbase::reveal_commits::timelock_reveal_ref_time::<Test>();
        assert!(subnet_weight.ref_time() >= 22 * unit);
        assert!(commitments_weight.ref_time() >= 6 * unit);
        // Together within the shared budget, plus the commitment hook's fixed base charge
        // (one unit) and storage access.
        let db = <Test as frame_system::Config>::DbWeight::get();
        let ceiling = Weight::from_parts(29 * unit, 0).saturating_add(db.reads_writes(1_000, 200));
        assert!((subnet_weight + commitments_weight).ref_time() <= ceiling.ref_time());
    });
}

// C2-2 (W7): a loaded queue and its write-back are charged by encoded size, so several full
// queues with one ripe entry each cost what moving them costs, not 2 reads and 1 write.
#[test]
fn c2_2_loaded_queues_are_charged_by_size() {
    use codec::Encode;
    new_test_ext(1).execute_with(|| {
        let mut queues = Vec::new();
        for n in 1..=3u16 {
            let netuid = NetUid::from(n);
            if n == 1 {
                commit_setup(netuid);
            } else {
                add_network(netuid, 5, 0);
                SubtensorModule::set_commit_reveal_weights_enabled(netuid, true);
            }
            let (epoch, idx) = reveal_epoch_setup(netuid);
            // 127 large commits waiting for a far round, one ripe at round 1000.
            let mut queue: TimelockQueue = (0..127u64)
                .map(|i| (U256::from(700 + i), 0u64, vec![7u8; 5_000].try_into().unwrap(), 5_000u64))
                .collect();
            queue.extend(real_queue(1, U256::from(1)));
            let bytes = queue.encoded_size();
            TimelockedWeightCommits::<Test>::insert(idx, epoch, queue);
            queues.push((idx, epoch, bytes));
        }
        pallet_drand::LastStoredRound::<Test>::put(1000);
        insert_pulse_1000();
        let weight = SubtensorModule::reveal_crv3_commits();
        let per_byte = crate::coinbase::reveal_commits::TIMELOCK_QUEUE_BYTE_REF_TIME;
        let mut moved = 0u64;
        for (idx, epoch, loaded) in queues {
            let left = TimelockedWeightCommits::<Test>::get(idx, epoch);
            assert_eq!(left.len(), 127, "the ripe entry left each queue");
            moved += (loaded + left.encoded_size()) as u64;
        }
        let unit = crate::coinbase::reveal_commits::timelock_reveal_ref_time::<Test>();
        assert!(moved > 3 * 2 * 600_000);
        assert!(weight.ref_time() >= 3 * unit + moved * per_byte);
        assert!(weight.proof_size() >= moved);
    });
}
