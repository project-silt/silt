//! A subnet's public owner profile can be replaced without changing its ticker,
//! economic rules, participants or emission clock.
use super::*;

#[derive(
    Clone,
    Default,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Identity {
    pub subnet_name: Vec<u8>,
    pub github_repo: Vec<u8>,
    pub subnet_contact: Vec<u8>,
    pub subnet_url: Vec<u8>,
    pub discord: Vec<u8>,
    pub description: Vec<u8>,
    pub logo_url: Vec<u8>,
    pub additional: Vec<u8>,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct NamedNetwork {
    pub id: AssetId,
    pub rules: Rules,
    pub fixed: bool,
    pub lot_size: u64,
}

#[cfg(feature = "serving-v36")]
mod active {
    use super::*;

    #[frame_support::storage_alias]
    pub(super) type SubnetIdentities = StorageMap<SiltSubnets, Twox64Concat, u64, Identity>;

    fn validate(identity: &Identity) -> Result<(), String> {
        if identity.subnet_name.len() > 256
            || identity.discord.len() > 256
            || [
                &identity.github_repo,
                &identity.subnet_contact,
                &identity.subnet_url,
                &identity.description,
                &identity.logo_url,
                &identity.additional,
            ]
            .iter()
            .any(|bytes| bytes.len() > 1024)
        {
            return Err("subnet identity exceeds its per-field byte limit".into());
        }
        Ok(())
    }

    pub fn read(netuid: u64) -> Option<Identity> {
        u16::try_from(netuid)
            .ok()
            .and_then(crate::subtensor_compat::pallet::SubnetIdentitiesV3::<Runtime>::get)
            .or_else(|| SubnetIdentities::get(netuid))
    }

    pub(super) fn store(netuid: u64, identity: &Identity) {
        if let Ok(id) = u16::try_from(netuid) {
            crate::subtensor_compat::pallet::SubnetIdentitiesV3::<Runtime>::insert(id, identity);
        } else {
            SubnetIdentities::insert(netuid, identity);
        }
    }

    pub(crate) fn migrate_identity(netuid: u16) {
        use crate::subtensor_compat::pallet::SubnetIdentitiesV3;
        if let Some(previous) = SubnetIdentities::take(u64::from(netuid)) {
            // An owner update can precede its historical record's migration.
            if !SubnetIdentitiesV3::<Runtime>::contains_key(netuid) {
                SubnetIdentitiesV3::<Runtime>::insert(netuid, previous);
            }
        }
    }

    pub(in crate::subnets) fn set(
        owner: &Account,
        netuid: u64,
        identity: &Identity,
    ) -> Result<(), String> {
        let asset = Symbols::get(netuid).ok_or("unknown subnet netuid")?;
        if get(&asset).ok_or("unknown subnet")?.owner != *owner {
            return Err("current subnet owner signature required".into());
        }
        validate(identity)?;
        store(netuid, identity);
        Ok(())
    }

    pub(in crate::subnets) fn register(
        ctx: &WorkContext<'_>,
        hotkey: &Account,
        max_burn: u64,
        named: Option<&NamedNetwork>,
        identity: Option<&Identity>,
    ) -> Result<(), String> {
        if let Some(data) = identity {
            validate(data)?;
        }
        match named {
            None => lifecycle::register_network(ctx, hotkey, max_burn)?,
            Some(terms) => lifecycle::register_named(
                ctx,
                hotkey,
                &terms.id,
                &terms.rules,
                terms.fixed,
                terms.lot_size,
                max_burn,
            )?,
        }
        if let Some(data) = identity {
            // Registration and its immutable ID are assigned in this same atomic dispatch.
            store(LastNetuid::get(), data);
        }
        Ok(())
    }
}

#[cfg(feature = "serving-v36")]
pub(crate) use active::migrate_identity;
#[cfg(feature = "serving-v36")]
pub use active::read;
#[cfg(feature = "serving-v36")]
pub(super) use active::{register, set};

#[cfg(all(test, feature = "serving-v36"))]
mod tests {
    use super::*;
    use crate::holder::{self, Answer, Query};

    fn all_fields(full: u8) -> Identity {
        Identity {
            subnet_name: vec![full; 256],
            discord: vec![full; 256],
            github_repo: vec![full; 1024],
            subnet_contact: vec![full; 1024],
            subnet_url: vec![full; 1024],
            description: vec![full; 1024],
            logo_url: vec![full; 1024],
            additional: vec![full; 1024],
        }
    }

    #[test]
    fn stock_identity_layout_preserves_raw_fields_edits_and_full_native_ids() {
        use crate::subtensor_compat::{self, pallet::SubnetIdentitiesV3};
        sp_io::TestExternalities::default().execute_with(|| {
            let legacy = Identity {
                subnet_name: vec![0xff, 1],
                github_repo: vec![2],
                subnet_contact: vec![3],
                subnet_url: vec![4],
                discord: vec![5],
                description: vec![6],
                logo_url: vec![7],
                additional: vec![8, 0],
            };
            let expected_bytes = (
                &legacy.subnet_name,
                &legacy.github_repo,
                &legacy.subnet_contact,
                &legacy.subnet_url,
                &legacy.discord,
                &legacy.description,
                &legacy.logo_url,
                &legacy.additional,
            )
                .encode();
            let ticker: AssetId = b"OLD".to_vec().try_into().unwrap();
            for n in [1u64, 2] {
                Symbols::insert(n, &ticker);
                active::SubnetIdentities::insert(n, &legacy);
            }
            LastNetuid::put(2);
            // State from the earlier v36 candidate already contains the root token.
            subtensor_compat::pallet::TokenSymbol::<Runtime>::insert(0, b"SILT".as_slice());
            assert_eq!(read(1), Some(legacy.clone()));
            let newer = Identity::default();
            active::store(2, &newer);
            subtensor_compat::initialize_symbols();
            subtensor_compat::backfill_step();
            assert_eq!(read(1), Some(legacy.clone()));
            assert_eq!(read(2), Some(newer.clone()));
            assert_eq!(SubnetIdentitiesV3::<Runtime>::get(2), Some(newer));
            assert!(!active::SubnetIdentities::contains_key(1));
            assert!(!active::SubnetIdentities::contains_key(2));
            assert!(!subtensor_compat::backfill_pending());
            let id = 1u16.to_le_bytes();
            let mut key = sp_io::hashing::twox_128(b"SubtensorModule").to_vec();
            key.extend(sp_io::hashing::twox_128(b"SubnetIdentitiesV3"));
            key.extend(sp_io::hashing::blake2_128(&id));
            key.extend(id);
            assert_eq!(SubnetIdentitiesV3::<Runtime>::hashed_key_for(1), key);
            assert_eq!(sp_io::storage::get(&key).unwrap().as_ref(), expected_bytes);
            active::store(65536, &legacy);
            assert_eq!(read(65536), Some(legacy));
            assert_eq!(SubnetIdentitiesV3::<Runtime>::get(0), None);
            assert_eq!(SubnetIdentitiesV3::<Runtime>::get(3), None);
        });
    }

    #[test]
    fn atomic_registration_and_owner_replacement_enforce_all_byte_limits() {
        sp_io::TestExternalities::default().execute_with(|| {
            let cold = [44; 32];
            let hot = [45; 32];
            crate::add_balance(&cold, 10 * GRAIN_UNIT).unwrap();
            let initial = all_fields(0xff); // profiles can carry arbitrary bytes
            let register = |named, identity| SubnetCall::RegisterNetworkWithIdentity {
                hotkey: hot,
                max_burn: 10 * GRAIN_UNIT,
                named,
                identity,
            };
            let mut invalid = all_fields(7);
            invalid.additional.push(0);
            assert!(dispatch(&cold, &[0; 32], 5, &register(None, Some(invalid))).is_err());
            assert_eq!(LastNetuid::get(), 0);
            assert_eq!(crate::Free::<Runtime>::get(cold), 10 * GRAIN_UNIT);
            dispatch(&cold, &[0; 32], 5, &register(None, Some(initial.clone()))).unwrap();
            assert_eq!(
                holder::execute(Query::SubnetIdentity { netuid: 1 }),
                Answer::SubnetIdentity(Some(initial.clone()))
            );
            let asset = Symbols::get(1).unwrap();
            let net = get(&asset).unwrap();
            let profile = Identity {
                subnet_name: b"lab".to_vec(),
                ..Identity::default()
            };
            let change = |key: &Account, identity| {
                dispatch(
                    key,
                    &[0; 32],
                    6,
                    &SubnetCall::SetSubnetIdentity {
                        netuid: 1,
                        identity,
                    },
                )
            };
            assert!(change(&hot, profile.clone()).is_err());
            for index in 0..8 {
                let mut bad = all_fields(7);
                let fields = [
                    &mut bad.subnet_name,
                    &mut bad.github_repo,
                    &mut bad.subnet_contact,
                    &mut bad.subnet_url,
                    &mut bad.discord,
                    &mut bad.description,
                    &mut bad.logo_url,
                    &mut bad.additional,
                ];
                fields.into_iter().nth(index).unwrap().push(0);
                assert!(change(&cold, bad).is_err());
                assert_eq!(read(1), Some(initial.clone()));
            }
            change(&cold, profile.clone()).unwrap();
            assert_eq!(read(1), Some(profile));
            assert_eq!(get(&asset), Some(net.clone()));
            let named = NamedNetwork {
                id: b"LAB".to_vec().try_into().unwrap(),
                rules: net.rules.clone(),
                fixed: true,
                lot_size: 1,
            };
            dispatch(&cold, &[0; 32], 7, &register(Some(named), None)).unwrap();
            assert_eq!(read(2), None);
            let frozen = SubnetCall::SetSubnetIdentity {
                netuid: 2,
                identity: Identity::default(),
            };
            dispatch(&cold, &[0; 32], 7, &frozen).unwrap();
            assert_eq!(read(2), Some(Identity::default()));
            assert_eq!(Query::SubnetIdentity { netuid: 1 }.encode()[0], 106);
            assert_eq!(frozen.encode()[0], 38);
        });
    }
}
