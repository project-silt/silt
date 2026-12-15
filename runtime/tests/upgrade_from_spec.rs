//! Upgrade rehearsal against a real chain's state (try-runtime style, without the CLI).
//!
//! `SILT_UPGRADE_SPEC=/path/to/raw-spec.json cargo test -p node-subtensor-runtime --test
//! upgrade_from_spec` loads that spec's genesis storage, as the older runtime wrote it, and runs
//! this runtime over it: the first block triggers `on_runtime_upgrade` because the stored
//! spec_version is older, then a few more blocks run. With `--features try-runtime` it also
//! runs every pallet's pre/post-upgrade checks and `try_state`. Without the variable the test
//! does nothing, so CI (which has no testnet spec) stays green.
//!
//! WHY: a bare `set_code` that leaves storage the new code reads differently is how chains
//! stall. Every testnet `set_code` is rehearsed on a copy of its state first.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use node_subtensor_runtime::{Executive, Header, Runtime, RuntimeCall, RuntimeOrigin, Seats, System, VERSION};
use sp_core::H256;
use sp_runtime::traits::{Dispatchable, Header as _};
use sp_silt_consensus::SiltPreDigest;
use subtensor_runtime_common::time::SLOT_DURATION;

fn storage_from_spec(path: &str) -> sp_core::storage::Storage {
    let spec: serde_json::Value = serde_json::from_slice(&std::fs::read(path).expect("spec file")).unwrap();
    let top = spec["genesis"]["raw"]["top"].as_object().expect("a raw spec");
    let unhex = |s: &str| hex::decode(s.trim_start_matches("0x")).unwrap();
    let mut storage = sp_core::storage::Storage::default();
    for (k, v) in top {
        storage.top.insert(unhex(k), unhex(v.as_str().unwrap()));
    }
    assert!(
        spec["genesis"]["raw"]["childrenDefault"].as_object().is_none_or(|c| c.is_empty()),
        "child tries are not loaded by this rehearsal"
    );
    storage
}

/// Every key and value in the current state.
fn snapshot() -> std::collections::BTreeMap<Vec<u8>, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut key = Vec::new();
    while let Some(next) = sp_io::storage::next_key(&key) {
        out.insert(next.clone(), sp_io::storage::get(&next).unwrap().to_vec());
        key = next;
    }
    out
}

fn item(pallet: &str, name: &str) -> Vec<u8> {
    [sp_io::hashing::twox_128(pallet.as_bytes()), sp_io::hashing::twox_128(name.as_bytes())].concat()
}

/// G-C1: the only storage an upgrade may change. Anything else means a migration ran against
/// live v2 state.
fn upgrade_may_change(key: &[u8]) -> bool {
    let allowed = [
        item("SubtensorModule", "HasMigrationRun"),
        // R-M4 (rc7): the child-key suspension flags are re-derived.
        item("SubtensorModule", "ChildkeyThresholdSuspended"),
        // Proxy: announcements made before an upgrade are not valid after it (benign).
        item("Proxy", "AnnouncementValidFrom"),
        // rc11 (spec 504): the per-chain registration floor (0.01 SILT on the testnet only).
        item("SubtensorModule", "NetworkBurnFloor"),
        // rc12 (spec 506): the new voter list is filled once from the existing voters.
        sp_io::hashing::twox_128(b"VoterList").to_vec(),
    ];
    let version = sp_io::hashing::twox_128(b":__STORAGE_VERSION__:");
    // rc10 (spec 503): RemoveGammaAndTwapStorage deletes the items of gamma credits, the TWAP and
    // the auto-buy pallet. Deleting them is the only change it may make.
    let removed = node_subtensor_runtime::remove_gamma_storage::REMOVED_ITEMS
        .iter()
        .map(|(p, i)| item(core::str::from_utf8(p).unwrap(), core::str::from_utf8(i).unwrap()))
        // rc11 (spec 504): the registration cooldown and decay settings became constants.
        .chain(
            node_subtensor_runtime::remove_registration_settings::REMOVED_ITEMS
                .iter()
                .map(|(p, i)| item(core::str::from_utf8(p).unwrap(), core::str::from_utf8(i).unwrap())),
        )
        .chain(
            node_subtensor_runtime::remove_gamma_storage::REMOVED_PALLETS
                .iter()
                .map(|p| sp_io::hashing::twox_128(p).to_vec()),
        )
        .any(|p| key.starts_with(&p));
    allowed.iter().any(|p| key.starts_with(p)) || (key.len() == 32 && key[16..] == version) || removed
}

/// Run the full upgrade (every pallet's `on_runtime_upgrade` plus the runtime's `Migrations`)
/// and fail on any change outside [`upgrade_may_change`].
fn upgrade_changes_only_allowed_keys() {
    let before = snapshot();
    Executive::execute_on_runtime_upgrade();
    let after = snapshot();
    let mut bad = Vec::new();
    for key in before.keys().chain(after.keys()) {
        if before.get(key) != after.get(key) && !upgrade_may_change(key) && !bad.contains(key) {
            bad.push(key.clone());
        }
    }
    for key in &bad {
        eprintln!("changed by the upgrade: 0x{}", hex::encode(key));
    }
    // The allowed changes too, so a release note can list exactly what the upgrade wrote.
    for key in before.keys().chain(after.keys().filter(|k| !before.contains_key(*k))) {
        if before.get(key) != after.get(key) && upgrade_may_change(key) {
            eprintln!("allowed change: 0x{}", hex::encode(key));
        }
    }
    assert!(bad.is_empty(), "{} keys outside the allow list changed (G-C1)", bad.len());
    eprintln!("upgrade diff: {} keys before, {} after, only allowed keys changed", before.len(), after.len());
}

#[test]
fn the_first_upgrade_of_a_fresh_v2_genesis_changes_only_allowed_keys() {
    use frame_support::genesis_builder_helper::build_state;
    let mut ext = sp_io::TestExternalities::new_empty();
    fn merge(base: &mut serde_json::Value, patch: serde_json::Value) {
        match (base, patch) {
            (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
                for (k, v) in p {
                    merge(b.entry(k).or_insert(serde_json::Value::Null), v);
                }
            }
            (b, p) => *b = p,
        }
    }
    let mut full = serde_json::to_value(node_subtensor_runtime::RuntimeGenesisConfig::default()).unwrap();
    merge(&mut full, serde_json::from_slice(&node_subtensor_runtime::generate_genesis_json()).unwrap());
    ext.execute_with(|| {
        build_state::<node_subtensor_runtime::RuntimeGenesisConfig>(serde_json::to_vec(&full).unwrap())
            .expect("genesis builds");
        assert!(
            pallet_subtensor::HasMigrationRun::<Runtime>::get(b"migrate_set_first_emission_block_number".to_vec()),
            "the v2 genesis stamps upstream migrations as done"
        );
        // The version-gated upstream steps (v1..v7: foundation ownership, deleting netuids 3
        // and 21, ...) skip because the genesis writes the in-code storage version 7.
        use frame_support::traits::GetStorageVersion;
        assert_eq!(pallet_subtensor::Pallet::<Runtime>::on_chain_storage_version(), 7);
    });
    ext.execute_with(upgrade_changes_only_allowed_keys);
}

#[test]
fn the_v2_runtime_has_no_migrations_tuple_entries() {
    // G-C1: Silt v2 migrations run from the pallets' hooks, each with a state test. The only
    // runtime entries are spec-gated (R10-L2): the storage removals of gamma/TWAP/auto-buy (rc10,
    // spec 503) and the registration settings (rc11, spec 504), and the one-time fill of the new
    // voter list (rc12, spec 506). Each changes only its own items' keys (see
    // `upgrade_may_change`).
    assert!(include_str!("../src/lib.rs").contains(
        "\ntype Migrations = (\n    upgrade_gate::FromSpecBelow<503, remove_gamma_storage::RemoveGammaAndTwapStorage<Runtime>, Runtime>,\n    upgrade_gate::FromSpecBelow<504, remove_registration_settings::RemoveRegistrationSettings<Runtime>, Runtime>,\n    upgrade_gate::FromSpecBelow<504, remove_registration_settings::SetNetworkBurnFloor, Runtime>,\n    upgrade_gate::FromSpecBelow<506, populate_voter_list::PopulateVoterList, Runtime>,\n);\n"
    ));
}

fn produce_led_block(n: u32, first_slot: u64) -> u64 {
    // The next slot with a leader under the stored seats.
    let mut slot = first_slot;
    let (seat, key_gen, _) = loop {
        if let Some(l) = Seats::slot_leader(slot) {
            break l;
        }
        slot += 1;
        assert!(slot < first_slot + 10_000, "no leader found");
    };
    let parent = if n == 1 { H256::repeat_byte(0x11) } else { System::parent_hash() };
    let digest = sp_runtime::Digest { logs: vec![SiltPreDigest { slot, seat, key_gen }.to_digest_item()] };
    Executive::initialize_block(&Header::new(n, Default::default(), Default::default(), parent, digest));
    RuntimeCall::Timestamp(pallet_timestamp::Call::set { now: slot * SLOT_DURATION })
        .dispatch(RuntimeOrigin::none())
        .unwrap();
    Executive::finalize_block();
    slot + 1
}

#[test]
fn this_runtime_upgrades_the_state_of_the_given_spec() {
    let Ok(path) = std::env::var("SILT_UPGRADE_SPEC") else {
        eprintln!("SILT_UPGRADE_SPEC not set: nothing to rehearse");
        return;
    };
    sp_tracing::try_init_simple();
    let mut ext = sp_io::TestExternalities::new(storage_from_spec(&path));
    ext.execute_with(|| {
        let before = frame_system::LastRuntimeUpgrade::<Runtime>::get().expect("genesis records its spec");
        let before_version = before.spec_version.0;
        eprintln!("stored spec_version {before_version}, this runtime {}", VERSION.spec_version);
        assert!(before_version < VERSION.spec_version, "bump spec_version, or the upgrade never runs");
        // The C-H2 session records exist already (the rc6 genesis wrote them), so this
        // upgrade seeds nothing there.
        assert!(!pallet_silt_seats::SessionHistory::<Runtime>::get().is_empty(), "SessionHistory present");

        for (netuid, added) in pallet_subtensor::NetworksAdded::<Runtime>::iter() {
            eprintln!(
                "subnet {netuid:?}: added {added}, SubnetState {:?}, FirstEmissionBlockNumber {:?}, SubtokenEnabled {}",
                pallet_subtensor::SubnetState::<Runtime>::get(netuid),
                pallet_subtensor::FirstEmissionBlockNumber::<Runtime>::get(netuid),
                pallet_subtensor::SubtokenEnabled::<Runtime>::get(netuid),
            );
        }
        for (netuid, state) in pallet_subtensor::SubnetState::<Runtime>::iter() {
            eprintln!("SubnetState {netuid:?} = {state:?}");
        }
        // Nothing upstream ever ran here: no migration was stamped at genesis (rc6), and no
        // on_idle continuation had a cursor to work from. From rc7 (spec 501) on, the only
        // stamp is rc7's own R-M4 re-check, which does not run again.
        let stamped: Vec<Vec<u8>> = pallet_subtensor::HasMigrationRun::<Runtime>::iter_keys().collect();
        if before_version < 501 {
            assert!(stamped.is_empty(), "an rc6 state has no migration stamps");
        } else if before_version >= 506 {
            // G-C1 (rc12 on): a v2 genesis is born with every migration stamped done.
            // (rc14: approved by Lee Dec 15.)
            eprintln!("v2 genesis: {} migrations stamped done (G-C1)", stamped.len());
            assert!(stamped.contains(&b"migrate_recheck_child_thresholds_r_m4".to_vec()), "G-C1 stamps present");
        } else {
            assert_eq!(stamped, vec![b"migrate_recheck_child_thresholds_r_m4".to_vec()], "only rc7's stamp");
        }
        // rc9 (spec 502): `SmallNominationSweep` is new and needs no migration: absent means no
        // sweep, and only sudo raising the nominator minimum starts one.
        assert!(pallet_subtensor::SmallNominationSweep::<Runtime>::get().is_none());
        {
            use frame_support::traits::GetStorageVersion;
            assert_eq!(pallet_subtensor::Pallet::<Runtime>::on_chain_storage_version(), 7);
        }
        upgrade_changes_only_allowed_keys();
        #[cfg(feature = "try-runtime")]
        {
            let w = Executive::try_runtime_upgrade(frame_try_runtime::UpgradeCheckSelect::All).unwrap();
            eprintln!("try-runtime upgrade checks passed, weight {w:?}");
        }
        assert_eq!(
            pallet_silt_seats::SessionHistory::<Runtime>::get().last().map(|h| h.0),
            Some(pallet_session::CurrentIndex::<Runtime>::get()),
            "the seats session record follows pallet-session (C-H2)"
        );

        // Block 1 runs the upgrade (spec_version moved), then a few ordinary blocks.
        let mut slot = pallet_silt_seats::CurrentSlot::<Runtime>::get() + 1;
        for n in 1..=5 {
            slot = produce_led_block(n, slot);
        }
        assert_eq!(
            pallet_silt_seats::SessionHistory::<Runtime>::get().last().map(|h| h.0),
            Some(pallet_session::CurrentIndex::<Runtime>::get()),
            "the seats session record follows pallet-session (C-H2)"
        );
        let after = frame_system::LastRuntimeUpgrade::<Runtime>::get().unwrap();
        // rc10 (spec 503): no gamma, TWAP or auto-buy key is left.
        for (p, i) in node_subtensor_runtime::remove_gamma_storage::REMOVED_ITEMS {
            let prefix = item(core::str::from_utf8(p).unwrap(), core::str::from_utf8(i).unwrap());
            assert!(sp_io::storage::next_key(&prefix).is_none_or(|k| !k.starts_with(&prefix)), "removed item left");
        }
        // rc11 (spec 504): the registration settings are gone; the constants rule.
        for (p, i) in node_subtensor_runtime::remove_registration_settings::REMOVED_ITEMS {
            let prefix = item(core::str::from_utf8(p).unwrap(), core::str::from_utf8(i).unwrap());
            assert!(sp_io::storage::get(&prefix).is_none(), "rc11 removed item left");
        }
        let genesis = frame_system::BlockHash::<Runtime>::get(0);
        let floor = subtensor_runtime_common::Token::to_u64(&pallet_subtensor::NetworkBurnFloor::<Runtime>::get());
        eprintln!("registration floor after the upgrade: {floor} rao (genesis 0x{})", hex::encode(genesis));
        if genesis.as_ref() == pallet_subtensor::TESTNET_GENESIS_HASH.as_slice() {
            assert_eq!(floor, pallet_subtensor::TESTNET_NETWORK_BURN_FLOOR);
        }
        assert_eq!(after.spec_version.0, VERSION.spec_version, "the upgrade was recorded");
        assert!(pallet_subtensor::HasMigrationRun::<Runtime>::get(b"migrate_recheck_child_thresholds_r_m4".to_vec()));
        assert!(pallet_subtensor::SmallNominationSweep::<Runtime>::get().is_none(), "the upgrade starts no sweep");
        eprintln!("upgraded and produced 5 blocks; R-M4 migration stamped");
        // W7 (rc11 rollback): the upgraded state, as a raw spec, so the rollback runtime can be
        // rehearsed over a state this runtime wrote (`SILT_UPGRADE_SPEC=<dump>` in its tree).
        if let Ok(out) = std::env::var("SILT_UPGRADE_DUMP") {
            let top: serde_json::Map<String, serde_json::Value> = snapshot()
                .into_iter()
                .map(|(k, v)| (format!("0x{}", hex::encode(k)), format!("0x{}", hex::encode(v)).into()))
                .collect();
            let spec = serde_json::json!({ "genesis": { "raw": { "top": top, "childrenDefault": {} } } });
            std::fs::write(&out, serde_json::to_vec(&spec).unwrap()).expect("write the dump");
            eprintln!("upgraded state written to {out} ({} keys)", top.len());
        }
    });
}

#[test]
fn the_sudo_set_code_call_prefix() {
    // The testnet upgrade call is `0x0c000002 ++ compact(len) ++ wasm`: Sudo (pallet 12)
    // `sudo` (0) wrapping System (0) `set_code` (2). Pinned here so the hand-built call file
    // cannot drift from the runtime's real call indices.
    use codec::Encode;
    let call = RuntimeCall::Sudo(pallet_sudo::Call::sudo {
        call: Box::new(RuntimeCall::System(frame_system::Call::set_code { code: vec![0xab; 3] })),
    });
    assert_eq!(call.encode(), vec![12, 0, 0, 2, 3 << 2, 0xab, 0xab, 0xab]);
}
