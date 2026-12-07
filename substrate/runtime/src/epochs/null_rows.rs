//! Primary Null history can outlive the validator permit that created it.
//! Keep each such grade beside the roster and load the winning row for payment.
use super::*;
use alloc::collections::BTreeMap;

const MIGRATE_PER_WRITE: usize = 4;

#[derive(Clone, Encode, Decode, TypeInfo)]
struct Entry {
    bytes: u16,
    hash: [u8; 32],
    has_burn: bool,
}

#[frame_support::storage_alias]
type RowIndex = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, BTreeMap<u16, Entry>, ValueQuery>;
#[frame_support::storage_alias]
type ExternalRows = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, u16, ValueQuery>;
pub(crate) fn count(asset: &AssetId) -> u16 {
    ExternalRows::get(asset)
}

#[frame_support::storage_alias]
type GradeRows =
    StorageDoubleMap<SiltEpochs, Blake2_128Concat, AssetId, Twox64Concat, u16, Weights>;

pub(super) fn hydrate(asset: &AssetId, state: &mut State) {
    for uid in RowIndex::get(asset).keys() {
        let m = state.members[usize::from(*uid)]
            .as_mut()
            .expect("index belongs to an active UID");
        m.weights = GradeRows::get(asset, uid).expect("indexed grade row exists");
    }
}

/// All voters' old burn flags remain visible even when only the elected row is read.
pub(super) fn hydrate_winner(asset: &AssetId, s: &mut State, winner: Option<usize>) -> bool {
    let index = RowIndex::get(asset);
    if let Some(uid) = winner.filter(|i| index.contains_key(&(*i as u16))) {
        s.members[uid]
            .as_mut()
            .expect("elected occupied UID")
            .weights = GradeRows::get(asset, uid as u16).expect("indexed winning row exists");
    }
    index.values().any(|entry| entry.has_burn)
}

pub(super) fn forget(asset: &AssetId) {
    ExternalRows::remove(asset);
    for uid in RowIndex::take(asset).keys() {
        GradeRows::remove(asset, uid);
    }
}

/// For a Null settlement, existing external grades are immutable. In ordinary
/// dispatch, the caller supplies a full roster including retirement's cleanup.
pub(super) fn persist(asset: &AssetId, state: &State, full_rows: bool) {
    let mut index = RowIndex::get(asset);
    if index.is_empty() && state.config.mode != Mode::Null {
        return super::store_roster(asset, state, 0);
    }
    let mut s = state.clone();
    let mut migrated = 0;
    let mut changed = false;
    if full_rows {
        index.retain(|uid, _| {
            if s.members
                .get(usize::from(*uid))
                .and_then(Option::as_ref)
                .is_some_and(|m| !m.weights.is_empty())
            {
                return true;
            }
            GradeRows::remove(asset, uid);
            changed = true;
            false
        });
    }
    for (i, slot) in s.members.iter_mut().enumerate() {
        let Some(member) = slot else { continue };
        let uid = i as u16;
        let existing = index.get(&uid);
        if existing.is_some() && !full_rows {
            member.weights = Default::default();
            continue;
        }
        if member.weights.is_empty() {
            continue;
        }
        if existing.is_none() {
            if s.config.mode != Mode::Null || migrated >= MIGRATE_PER_WRITE {
                continue;
            }
            migrated += 1;
        }
        let row = core::mem::take(&mut member.weights);
        let (hash, bytes) = row.using_encoded(|b| (sp_io::hashing::blake2_256(b), b.len() as u16));
        if existing.is_none_or(|old| old.hash != hash) {
            GradeRows::insert(asset, uid, &row);
            index.insert(
                uid,
                Entry {
                    hash,
                    bytes,
                    has_burn: row.iter().any(|(target, _)| *target == BURN_UID),
                },
            );
            changed = true;
        }
    }
    let extra = index
        .values()
        .map(|entry| u32::from(entry.bytes) + 64)
        .sum();
    if changed {
        if index.is_empty() {
            RowIndex::remove(asset);
            ExternalRows::remove(asset);
        } else {
            ExternalRows::insert(asset, index.len() as u16);
            RowIndex::insert(asset, index);
        }
    }
    super::store_roster(asset, &s, extra);
}

/// Seed a mature, fully migrated history for the SDK mixed-load regression.
#[cfg(all(test, feature = "sdk"))]
pub(crate) fn seed_historical_rows(asset: &AssetId, state: &State) {
    for _ in 0..state.members.len().div_ceil(MIGRATE_PER_WRITE) {
        persist(asset, state, true);
    }
    assert_eq!(usize::from(count(asset)), state.members.len());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epochs::tests::{account, config, create, enroll};
    use sp_core::storage::StateVersion;

    #[test]
    fn v17_rows_migrate_four_at_a_time_and_null_reads_only_the_winning_row() {
        let mut legacy =
            sp_io::TestExternalities::new_with_state_version(Default::default(), StateVersion::V1);
        let (id, rows) = legacy.execute_with(|| {
            let id = create(b"ROWTEST", Mode::Null, 10);
            for i in 0..32 {
                enroll(&id, i, 11);
            }
            let mut s = state(&id).unwrap();
            let rows: Vec<_> = (0..32)
                .map(|i| {
                    let mut row: Vec<(u16, u16)> = (0..32).map(|j| (j, (i * 32 + j + 1))).collect();
                    if i == 31 {
                        row.push((BURN_UID, 500));
                    } // non-winning burn column is still recorded
                    let m = s.members[i as usize].as_mut().unwrap();
                    m.updated = 12;
                    m.weights = row.try_into().unwrap();
                    m.weights.clone()
                })
                .collect();
            store_roster(&id, &s, 0); // exact v17 inline member representation
            (id, rows)
        });
        legacy.commit_all().unwrap();
        let (raw, root) = legacy.into_raw_snapshot();
        let mut old =
            sp_io::TestExternalities::from_raw_snapshot(raw.clone(), root, StateVersion::V1);
        let mut split = sp_io::TestExternalities::from_raw_snapshot(raw, root, StateVersion::V1);
        split.execute_with(|| {
            for batch in 1..=8 {
                let s = state(&id).unwrap();
                save(&id, &s);
                assert_eq!(RowIndex::get(&id).len(), MIGRATE_PER_WRITE * batch);
                assert_eq!(state(&id).unwrap(), s);
            }
        });
        split.commit_all().unwrap();
        let (_, full_read) = split.execute_and_prove(|| state(&id).unwrap());
        assert!(full_read.iter_nodes().any(|n| n == &rows[31].encode()));
        let (_, payment_read) = split.execute_and_prove(|| on_height(14).unwrap());
        assert!(payment_read.iter_nodes().any(|n| n == &rows[0].encode()));
        assert!(rows
            .iter()
            .skip(1)
            .all(|r| !payment_read.iter_nodes().any(|n| n == &r.encode())));
        let expected = old.execute_with(|| {
            on_height(14).unwrap();
            (
                state(&id).unwrap(),
                LastBurn::get(&id),
                subnets::get(&id).unwrap().issued,
            )
        });
        split.execute_with(|| {
            assert_eq!(
                (
                    state(&id).unwrap(),
                    LastBurn::get(&id),
                    subnets::get(&id).unwrap().issued
                ),
                expected
            );
            let mut cfg = config(Mode::Yuma);
            cfg.permits = 1;
            reconfigure(&id, 14, &cfg).unwrap();
            assert_eq!(
                state(&id).unwrap().members[31].as_ref().unwrap().weights,
                rows[31]
            );
            dispatch(&account(31), 15, &EpochCall::Resign { asset: id.clone() }).unwrap();
            assert!(!GradeRows::contains_key(&id, 31));
            assert!(state(&id)
                .unwrap()
                .members
                .iter()
                .flatten()
                .all(|m| m.weights.iter().all(|(uid, _)| *uid != 31)));
            on_height(18).unwrap();
            deactivate(&id, 18).unwrap();
            assert!(GradeRows::iter_prefix(&id).next().is_none());
            assert!(RowIndex::get(&id).is_empty());
        });
    }
}
