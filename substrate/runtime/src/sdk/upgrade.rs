//! A genesis commitment or a release approved by the configured stewards.
//! Any participant can supply the authorized code after the gate.
use super::*;
use frame_support::weights::Weight;
use sp_core::H256;

pub type Code = BoundedVec<u8, ConstU32<{ 3 * 1024 * 1024 }>>;

#[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo, Serialize, Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub code_hash: H256,
    pub spec_version: u32,
    pub earliest_height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
pub struct Record {
    pub height: u32,
    pub from_version: u32,
    pub to_version: u32,
    pub code_hash: H256,
}

pub type Status = (u32, Option<Plan>, Option<Record>);

sp_api::decl_runtime_apis! {
    pub trait SiltUpgradeApi {
        fn status() -> Status;
    }
}

sp_api::decl_runtime_apis! {
    /// A receipt becomes active once a block has actually executed the successor.
    pub trait SiltUpgradeAuditApi {
        fn active_receipt() -> Option<Record>;
    }
}

#[cfg(not(feature = "pre-upgrade-v23"))]
pub(super) fn active_receipt() -> Option<Record> {
    transactions::AppliedUpgrade::<Runtime>::get().filter(|record| {
        record.to_version == VERSION.spec_version
            && System::last_runtime_upgrade_spec_version() == VERSION.spec_version
    })
}

pub fn status() -> Status {
    (
        VERSION.spec_version,
        transactions::ScheduledUpgrade::<Runtime>::get(),
        transactions::AppliedUpgrade::<Runtime>::get(),
    )
}

pub fn launch_parameters(mut value: serde_json::Value) -> Result<(Genesis, Option<Plan>), String> {
    let raw_plan = value
        .as_object_mut()
        .ok_or("expected genesis parameters")?
        .remove("scheduled_upgrade");
    let plan: Option<Plan> = raw_plan
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| e.to_string())?;
    if plan.as_ref().is_some_and(|p| {
        p.code_hash == H256::zero()
            || p.earliest_height == 0
            || p.spec_version <= VERSION.spec_version
    }) {
        return Err("invalid scheduled runtime upgrade".into());
    }
    Ok((
        serde_json::from_value(value).map_err(|e| e.to_string())?,
        plan,
    ))
}

pub fn enact_weight() -> Weight {
    // Above FRAME's apply_authorized_upgrade reference time; CheckWeight also
    // charges encoded length. An upgrade has its own operational body slot.
    Weight::from_parts(410_000_000_000, 3 * 1024 * 1024 + 128 * 1024)
}

pub fn extrinsic(code: Vec<u8>) -> Result<Extrinsic, &'static str> {
    Ok(Extrinsic::new_bare(RuntimeCall::SiltTransactions(
        transactions::Call::enact_upgrade {
            code: code
                .try_into()
                .map_err(|_| "runtime exceeds 3 MiB upgrade limit")?,
        },
    )))
}

fn authorized(code: &[u8], height: u32) -> Result<Plan, &'static str> {
    let plan = transactions::ScheduledUpgrade::<Runtime>::get().ok_or("no scheduled upgrade")?;
    if !TerminalPow::<Runtime>::exists() || height < plan.earliest_height {
        return Err("upgrade height or NPoS gate not reached");
    }
    #[cfg(feature = "release-stewards-v26")]
    stewards::check_scheduled_plan(&plan)?;
    if H256::from(sp_io::hashing::blake2_256(code)) != plan.code_hash {
        return Err("unexpected runtime hash");
    }
    Ok(plan)
}

pub(super) fn validate(code: &[u8]) -> TransactionValidity {
    let height = System::block_number()
        .checked_add(1)
        .ok_or(InvalidTransaction::ExhaustsResources)?;
    #[cfg(feature = "release-stewards-v26")]
    if transactions::ReleaseStewards::<Runtime>::exists() {
        use sp_runtime::transaction_validity::UnknownTransaction;
        match transactions::ScheduledUpgrade::<Runtime>::get() {
            None => {
                if transactions::AppliedUpgrade::<Runtime>::get().is_some_and(|previous|
                    H256::from(sp_io::hashing::blake2_256(code)) == previous.code_hash) {
                    return InvalidTransaction::Stale.into();
                }
                return UnknownTransaction::CannotLookup.into();
            }
            Some(plan) if height < plan.earliest_height || !TerminalPow::<Runtime>::exists() => {
                if H256::from(sp_io::hashing::blake2_256(code)) == plan.code_hash {
                    return UnknownTransaction::CannotLookup.into();
                }
                return InvalidTransaction::Call.into();
            }
            _ => (),
        }
    }
    let plan = authorized(code, height).map_err(|_| InvalidTransaction::Call)?;
    ValidTransaction::with_tag_prefix("silt/runtime-upgrade")
        .and_provides(plan.code_hash)
        .priority(u64::MAX)
        .longevity(64)
        .build()
}

fn compatible(next: &sp_version::RuntimeVersion, plan: &Plan) -> bool {
    next.spec_name == VERSION.spec_name
        && next.spec_version > VERSION.spec_version
        && next.spec_version == plan.spec_version
        && next.authoring_version == VERSION.authoring_version
        && next.transaction_version == VERSION.transaction_version
        && next.system_version == VERSION.system_version
        && VERSION
            .apis
            .iter()
            .all(|(id, v)| next.apis.iter().any(|(n, m)| n == id && m == v))
}

pub(super) fn enact(code: Code) -> Result<(), &'static str> {
    let mut pending = transactions::Current::<Runtime>::get().ok_or("missing stage")?;
    if pending.stage != Stage::Pos
        || pending.transactions != 0
        || System::extrinsic_index() != Some(1)
    {
        return Err("upgrade requires a dedicated NPoS block");
    }
    let height = System::block_number();
    let plan = authorized(&code, height)?;
    let next = sp_io::misc::runtime_version(&code)
        .and_then(|v| sp_version::RuntimeVersion::decode_all(&mut &v[..]).ok())
        .ok_or("invalid runtime version")?;
    if !compatible(&next, &plan) {
        return Err("incompatible runtime version or APIs");
    }
    // FRAME independently checks the spec name, increasing version and migration state.
    // Only the exact authorized code can reach this call.
    System::set_code(frame_system::RawOrigin::Root.into(), code.into_inner())
        .map_err(|_| "FRAME rejected code")?;
    pending.upgraded = true;
    transactions::Current::<Runtime>::put(pending);
    transactions::ScheduledUpgrade::<Runtime>::kill();
    #[cfg(feature = "release-stewards-v26")]
    if transactions::ReleaseStewards::<Runtime>::exists() {
        transactions::StewardProposal::<Runtime>::kill();
    }
    transactions::AppliedUpgrade::<Runtime>::put(Record {
        height,
        from_version: VERSION.spec_version,
        to_version: next.spec_version,
        code_hash: plan.code_hash,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sp_core::traits::{Externalities, ReadRuntimeVersion, ReadRuntimeVersionExt};

    struct VersionReader(sp_version::RuntimeVersion);
    impl ReadRuntimeVersion for VersionReader {
        fn read_runtime_version(
            &self,
            _: &[u8],
            _: &mut dyn Externalities,
        ) -> Result<Vec<u8>, String> {
            Ok(self.0.encode())
        }
    }

    fn setup() -> (sp_io::TestExternalities, Code, Plan) {
        let code: Code = vec![1, 2, 3, 4].try_into().unwrap();
        let version = VERSION.spec_version + 1;
        let plan = Plan {
            code_hash: H256::from(sp_io::hashing::blake2_256(&code)),
            spec_version: version,
            earliest_height: 10,
        };
        let mut ext = sp_io::TestExternalities::default();
        ext.register_extension(ReadRuntimeVersionExt::new(VersionReader(
            sp_version::RuntimeVersion {
                spec_version: version,
                ..VERSION
            },
        )));
        ext.execute_with(|| {
            transactions::Enabled::<Runtime>::put(true);
            transactions::ScheduledUpgrade::<Runtime>::put(&plan);
        });
        (ext, code, plan)
    }

    #[test]
    fn height_hash_phase_dedicated_slot_then_one_use() {
        let (mut ext, code, plan) = setup();
        ext.execute_with(|| {
            System::set_block_number(9);
            assert!(validate(&code).is_err());
            TerminalPow::<Runtime>::put([8; 32]);
            assert!(authorized(&code, 9).is_err());
            assert!(validate(&code).is_ok());
            assert!(validate(&[1, 2]).is_err());
            System::set_block_number(10);
            System::set_extrinsic_index(1);
            assert!(enact(code.clone()).is_err());
            let mut stage = Pending {
                stage: Stage::Pos,
                signed: Default::default(),
                fees: 0,
                transactions: 1,
                bytes: 1,
                changed_stake: false,
                upgraded: false,
            };
            transactions::Current::<Runtime>::put(&stage);
            assert!(enact(code.clone()).is_err());
            stage.transactions = 0;
            transactions::Current::<Runtime>::put(&stage);
            assert!(enact(vec![5].try_into().unwrap()).is_err());
            assert_eq!(
                transactions::ScheduledUpgrade::<Runtime>::get(),
                Some(plan.clone())
            );
            enact(code.clone()).unwrap();
            assert!(transactions::Current::<Runtime>::get().unwrap().upgraded);
            assert_eq!(
                sp_io::storage::get(sp_core::storage::well_known_keys::CODE)
                    .unwrap()
                    .as_ref(),
                code.as_slice()
            );
            assert_eq!(
                System::digest().logs,
                vec![DigestItem::RuntimeEnvironmentUpdated]
            );
            assert_eq!(status().2.unwrap().code_hash, plan.code_hash);
            assert!(!transactions::ScheduledUpgrade::<Runtime>::exists());
            assert!(enact(code).is_err());
        });
    }

    #[test]
    fn mismatched_version_spec_api_or_transaction_format_cannot_apply() {
        let (mut ext, code, mut plan) = setup();
        ext.execute_with(|| {
            let mut candidate = sp_version::RuntimeVersion {
                spec_version: plan.spec_version,
                ..VERSION
            };
            assert!(compatible(&candidate, &plan));
            candidate.transaction_version += 1;
            assert!(!compatible(&candidate, &plan));
            candidate.transaction_version = VERSION.transaction_version;
            candidate.spec_name = if VERSION.spec_name == "silt-pq" { "silt-sdk" } else { "silt-pq" }.into();
            assert!(!compatible(&candidate, &plan));
            candidate.spec_name = VERSION.spec_name;
            let mut changed_abis = VERSION.apis.to_vec();
            changed_abis[0].1 += 1;
            candidate.apis = Cow::Owned(changed_abis);
            assert!(!compatible(&candidate, &plan));
            candidate.apis = Cow::Borrowed(&[]);
            assert!(!compatible(&candidate, &plan));
            plan.spec_version += 1;
            assert!(!compatible(
                &sp_version::RuntimeVersion {
                    spec_version: VERSION.spec_version + 1,
                    ..VERSION
                },
                &plan
            ));
            transactions::ScheduledUpgrade::<Runtime>::put(&plan);
            transactions::Current::<Runtime>::put(Pending {
                stage: Stage::Pos,
                signed: Default::default(),
                fees: 0,
                transactions: 0,
                bytes: 0,
                changed_stake: false,
                upgraded: false,
            });
            System::set_block_number(10);
            System::set_extrinsic_index(1);
            TerminalPow::<Runtime>::put([8; 32]);
            assert!(enact(code).is_err());
            assert_eq!(transactions::ScheduledUpgrade::<Runtime>::get(), Some(plan));
            assert!(!transactions::AppliedUpgrade::<Runtime>::exists());
        });
    }
}
