//! Compact v25 positions. Existing stake may be spent throughout the conversion.
//! The two maps have identical key suffixes. All v25 writers target the new map,
//! so the number of unmigrated positions can only decrease.
use super::*;
use codec::DecodeAll;
use frame_support::storage::StoragePrefixedMap;

#[derive(Encode, Decode, TypeInfo)]
struct CompactMember {
    #[codec(compact)]
    shares: u128,
    #[codec(compact)]
    deposited: u128,
    #[codec(compact)]
    withdrawn: u128,
}

impl From<Member> for CompactMember {
    fn from(m: Member) -> Self {
        Self {
            shares: m.shares,
            deposited: m.deposited,
            withdrawn: m.withdrawn,
        }
    }
}
impl From<CompactMember> for Member {
    fn from(m: CompactMember) -> Self {
        Self {
            shares: m.shares,
            deposited: m.deposited,
            withdrawn: m.withdrawn,
        }
    }
}

#[frame_support::storage_alias(verbatim)]
type MemberSharesV2 = StorageDoubleMap<
    SiltDelegation,
    Blake2_128Concat,
    AssetId,
    Blake2_128Concat,
    (Account, Account),
    CompactMember,
>;
#[frame_support::storage_alias(verbatim)]
type MemberLayoutComplete = StorageValue<SiltDelegation, ()>;

pub(crate) fn pending() -> bool {
    !MemberLayoutComplete::exists()
}

pub(crate) fn initialize_genesis() {
    MemberLayoutComplete::put(());
}

pub(crate) fn access_weight(positions: u64) -> frame_support::weights::Weight {
    use frame_support::weights::Weight;
    // The global status key is shared. During conversion a credit or debit can
    // read and remove a separate old row for each affected position.
    let status = Weight::from_parts(250_000_000, 4_096);
    if positions > 0 && pending() {
        status.saturating_add(Weight::from_parts(250_000_000, 4_096).saturating_mul(positions))
    } else {
        status
    }
}

pub(crate) fn step_weight() -> frame_support::weights::Weight {
    use frame_support::weights::Weight;
    if pending() {
        Weight::from_parts(6_000_000_000, 24 * 1_024)
    } else {
        Weight::from_parts(250_000_000, 4_096)
    }
}

pub(super) fn get(asset: &AssetId, key: (Account, Account)) -> Member {
    if let Some(m) = MemberSharesV2::get(asset, key) {
        m.into()
    } else if pending() {
        old_layout::Members::get(asset, key)
    } else {
        Member::default()
    }
}

pub(super) fn write(asset: &AssetId, key: (Account, Account), member: Member) -> Result<()> {
    if pending() {
        let old_key = old_layout::Members::hashed_key_for(asset, key);
        if let Some(raw) = sp_io::storage::get(&old_key) {
            // Never overwrite an ambiguous or unreadable funded position.
            Member::decode_all(&mut raw.as_ref()).map_err(|_| "invalid old stake row")?;
            if MemberSharesV2::contains_key(asset, key) {
                return Err("duplicate stake position during migration".into());
            }
            sp_io::storage::clear(&old_key);
        }
    }
    MemberSharesV2::insert(asset, key, CompactMember::from(member));
    Ok(())
}

// Only the full offline ledger audit enumerates positions.
pub(super) fn iter_prefix(asset: &AssetId) -> impl Iterator<Item = ((Account, Account), Member)> {
    old_layout::Members::iter_prefix(asset)
        .chain(MemberSharesV2::iter_prefix(asset).map(|(key, value)| (key, value.into())))
}

/// One trie seek and at most one legacy row, atomically with the stage inherent.
/// Always seek the first remaining row. Crash recovery needs no external cursor.
/// Checking the raw row prevents a decoding error from silently skipping a balance.
pub(crate) fn step() -> core::result::Result<(), &'static str> {
    if !pending() {
        return Ok(());
    }
    let prefix = old_layout::Members::final_prefix();
    let Some(old_key) = sp_io::storage::next_key(&prefix).filter(|k| k.starts_with(&prefix)) else {
        MemberLayoutComplete::put(());
        return Ok(());
    };
    // Verify the concatenated Blake2_128 hashes and both SCALE keys before retiring a row.
    let invalid = "invalid old stake key";
    let mut suffix = old_key.get(prefix.len() + 16..).ok_or(invalid)?;
    let asset = AssetId::decode(&mut suffix).map_err(|_| invalid)?;
    let pair = <(Account, Account)>::decode_all(&mut suffix.get(16..).ok_or(invalid)?)
        .map_err(|_| invalid)?;
    if old_key != old_layout::Members::hashed_key_for(&asset, pair) {
        return Err(invalid);
    }
    let bytes = sp_io::storage::get(&old_key).ok_or("missing old stake row")?;
    let member = Member::decode_all(&mut bytes.as_ref()).map_err(|_| "invalid old stake row")?;
    let mut new_key = old_key.clone();
    new_key[..prefix.len()].copy_from_slice(&MemberSharesV2::final_prefix());
    if sp_io::storage::exists(&new_key) {
        return Err("duplicate stake position during migration");
    }
    sp_io::storage::set(&new_key, &CompactMember::from(member).encode());
    sp_io::storage::clear(&old_key);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(ticker: &[u8]) -> AssetId {
        ticker.to_vec().try_into().unwrap()
    }

    fn accounts(n: u8) -> (Account, Account) {
        ([3; 32], [n; 32])
    }

    #[test]
    fn one_old_row_per_step_full_width_history_and_concurrent_holder_writes() {
        sp_io::TestExternalities::default().execute_with(|| {
            let a = asset(b"A");
            let b = asset(b"B");
            // Include an empty, previously withdrawn position whose lifetime history must survive.
            let members = [
                Member {
                    shares: 0,
                    deposited: u128::MAX,
                    withdrawn: u128::MAX,
                },
                Member {
                    shares: u128::MAX,
                    deposited: (1 << 64) + 99,
                    withdrawn: 1 << 80,
                },
                Member {
                    shares: 123 << 64,
                    deposited: 123,
                    withdrawn: 2,
                },
                Member {
                    shares: 1,
                    deposited: 2,
                    withdrawn: 3,
                },
            ];
            for (i, m) in members.iter().enumerate() {
                old_layout::Members::insert(if i % 2 == 0 { &a } else { &b }, accounts(i as u8), m);
            }
            let logical = || {
                members
                    .iter()
                    .enumerate()
                    .map(|(i, _)| get(if i % 2 == 0 { &a } else { &b }, accounts(i as u8)))
                    .collect::<Vec<_>>()
            };
            assert_eq!(logical(), members);
            step().unwrap();
            assert_eq!(old_layout::Members::iter().count(), 3);
            assert_eq!(MemberSharesV2::iter().count(), 1);
            assert_eq!(logical(), members);
            let (asset, key, mut value) = old_layout::Members::iter().next().unwrap();
            value.withdrawn = value.withdrawn.saturating_add(1);
            write(&asset, key, value.clone()).unwrap();
            assert_eq!(get(&asset, key), value);
            assert!(!old_layout::Members::contains_key(&asset, key));
            let new_key = accounts(90);
            write(&a, new_key, Member::default()).unwrap();
            assert_eq!(old_layout::Members::iter().count(), 2);
            for remaining in [1, 0] {
                step().unwrap();
                assert_eq!(old_layout::Members::iter().count(), remaining);
            }
            step().unwrap();
            assert!(!pending());
            let root = sp_io::storage::root(sp_runtime::StateVersion::V1);
            step().unwrap();
            assert_eq!(root, sp_io::storage::root(sp_runtime::StateVersion::V1));
            assert_eq!(MemberSharesV2::iter().count(), 5);
            assert_eq!(get(&asset, key), value);
        });
    }

    #[test]
    fn neither_background_nor_holder_write_retires_ambiguous_or_malformed_stake() {
        sp_io::TestExternalities::default().execute_with(|| {
            let a = asset(b"A");
            let key = accounts(1);
            let m = Member {
                shares: u128::MAX,
                deposited: 17,
                withdrawn: 99,
            };
            let old = old_layout::Members::hashed_key_for(&a, key);
            let new = MemberSharesV2::hashed_key_for(&a, key);
            sp_io::storage::set(&old, &[8; 47]);
            assert_eq!(step(), Err("invalid old stake row"));
            assert!(write(&a, key, m.clone()).is_err());
            assert!(sp_io::storage::exists(&old));
            assert!(!sp_io::storage::exists(&new));
            old_layout::Members::insert(&a, key, &m);
            MemberSharesV2::insert(&a, key, CompactMember::from(m.clone()));
            assert_eq!(step(), Err("duplicate stake position during migration"));
            assert!(write(&a, key, Member::default()).is_err());
            assert_eq!(old_layout::Members::get(&a, key), m);
            assert_eq!(get(&a, key), m);
            sp_io::storage::clear(&old);
            let mut invalid = old.clone();
            invalid[32] ^= 1;
            sp_io::storage::set(&invalid, &m.encode());
            assert_eq!(step(), Err("invalid old stake key"));
            assert!(sp_io::storage::exists(&invalid));
            assert!(pending());
        });
    }
}

#[cfg(test)]
pub(crate) fn seed_old_position(asset: &AssetId, key: (Account, Account)) {
    let value = Member::from(MemberSharesV2::take(asset, key).expect("funded test position"));
    old_layout::Members::insert(asset, key, value);
    MemberLayoutComplete::kill();
}

#[cfg(test)]
#[test]
fn proof_for_one_migration_in_a_dense_mixed_trie() {
    let id: AssetId = b"PROOF".to_vec().try_into().unwrap();
    let mut ext = sp_io::TestExternalities::default();
    ext.execute_with(|| {
        for n in 0..16384u32 {
            let holder = sp_io::hashing::blake2_256(&n.to_le_bytes());
            let member = Member {
                shares: u128::MAX - u128::from(n),
                deposited: u128::from(n),
                withdrawn: 0,
            };
            if n % 2 == 0 {
                old_layout::Members::insert(&id, (holder, holder), member);
            } else {
                MemberSharesV2::insert(&id, (holder, holder), CompactMember::from(member));
            }
        }
    });
    ext.commit_all().unwrap();
    let ceiling = ext.execute_with(step_weight);
    let (_, proof) = ext.execute_and_prove(|| step().unwrap());
    assert!(proof.encoded_size() as u64 <= ceiling.proof_size());
    std::println!(
        "one moved position among 16,384 mixed rows: {} proof bytes / {} allowance",
        proof.encoded_size(),
        ceiling.proof_size()
    );
}
