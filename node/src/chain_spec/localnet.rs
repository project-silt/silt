// Allowed since it's actually better to panic during chain setup when there is an error
#![allow(clippy::unwrap_used)]

//! Built-in Silt test chains (PHASE3.md 11.2). Every key here is a test key derived from a
//! public name; none of them protects anything real.

use super::*;

/// Names a runtime wasm file that replaces the embedded runtime in the built-in chain specs.
/// CI uses it to run a prebuilt node with a pull request's runtime; JSON chain specs never
/// read it.
pub const LOCALNET_RUNTIME_WASM_ENV: &str = "SUBTENSOR_LOCALNET_RUNTIME_WASM";

fn localnet_runtime_wasm() -> Result<std::borrow::Cow<'static, [u8]>, String> {
    let Some(path) = env::var_os(LOCALNET_RUNTIME_WASM_ENV) else {
        return WASM_BINARY
            .map(std::borrow::Cow::Borrowed)
            .ok_or_else(|| "Development wasm not available".to_string());
    };
    let path = std::path::PathBuf::from(path);
    let wasm = std::fs::read(&path)
        .map_err(|error| format!("{LOCALNET_RUNTIME_WASM_ENV}={}: {error}", path.display()))?;
    log::info!(
        "Using runtime wasm from {LOCALNET_RUNTIME_WASM_ENV}={} instead of the embedded runtime",
        path.display()
    );
    Ok(std::borrow::Cow::Owned(wasm))
}

/// Consensus parameters of a built-in chain.
#[derive(Clone, Debug)]
pub struct SeatsSetup {
    pub id: &'static str,
    pub name: &'static str,
    pub chain_type: ChainType,
    /// Seat names; the seat key is `dev_seat_public(name)`, the owner the post-quantum dev
    /// account of the same name.
    pub seats: Vec<String>,
    pub committee_size: u32,
    pub epoch_length: u64,
    pub check_in_window: u64,
    pub probation_windows: u8,
    pub cert_note_interval: u32,
    pub round_period_ms: u64,
    pub emergency_stall_slots: u64,
    pub recent_producer_window: u64,
}

impl SeatsSetup {
    /// `dev`: one seat (One), committee of one, rounds of 3 s.
    pub fn dev() -> Self {
        Self {
            id: "dev",
            name: "Silt Development",
            chain_type: ChainType::Development,
            seats: vec!["One".into()],
            committee_size: 1,
            epoch_length: 1_200,
            check_in_window: 300,
            probation_windows: 4,
            cert_note_interval: 400,
            round_period_ms: 3_000,
            emergency_stall_slots: 28_800,
            recent_producer_window: 2_400,
        }
    }

    /// `local`: three seats (One, Two, Three), rounds of 6 s.
    pub fn local() -> Self {
        Self {
            id: "local",
            name: "Silt Local",
            chain_type: ChainType::Local,
            seats: vec!["One".into(), "Two".into(), "Three".into()],
            committee_size: 3,
            round_period_ms: 6_000,
            ..Self::dev()
        }
    }

    /// 24 seats, 4 on each of 6 nodes: `Node{i}-Seat{j}`.
    fn six_nodes() -> Vec<String> {
        (1..=6).flat_map(|i| (1..=4).map(move |j| format!("Node{i}-Seat{j}"))).collect()
    }

    /// `silt-local-fast`: short epochs and stall timer for the attack tests.
    pub fn local_fast() -> Self {
        Self {
            id: "silt-local-fast",
            name: "Silt Local Fast",
            chain_type: ChainType::Local,
            seats: Self::six_nodes(),
            committee_size: 16,
            epoch_length: 100,
            check_in_window: 25,
            probation_windows: 4,
            cert_note_interval: 25,
            round_period_ms: 6_000,
            emergency_stall_slots: 200,
            recent_producer_window: 100,
        }
    }

    /// `silt-local-long`: mainnet timings (30 s rounds) for the long run.
    pub fn local_long() -> Self {
        Self {
            id: "silt-local-long",
            name: "Silt Local Long",
            chain_type: ChainType::Local,
            seats: Self::six_nodes(),
            committee_size: 16,
            round_period_ms: 30_000,
            ..Self::dev()
        }
    }

    /// `silt-npos-single`: the Dec 19 shape, one validator (One), committee of one, with
    /// 20-slot sessions (an era is 6 sessions, 6 minutes) for the staking tests.
    pub fn npos_single() -> Self {
        Self {
            id: "silt-npos-single",
            name: "Silt NPoS Single",
            chain_type: ChainType::Local,
            seats: vec!["One".into()],
            committee_size: 1,
            epoch_length: 20,
            check_in_window: 5,
            probation_windows: 4,
            cert_note_interval: 10,
            round_period_ms: 6_000,
            emergency_stall_slots: 200,
            recent_producer_window: 20,
        }
    }

    /// `silt-a13`: the A13 multi-validator test chain (silt/localnet/a13). The genesis
    /// validator One (guaranteed seat) plus 8 funded stashes `//A13-1..8` that W6 bonds and
    /// gives keys; committee of up to 16; 6-minute eras as on `silt-npos-single`. Sudo is the
    /// ML-DSA-65 dev key `//Alice` (test keys only; never a real network).
    pub fn a13() -> Self {
        Self { id: "silt-a13", name: "Silt A13", committee_size: 16, ..Self::npos_single() }
    }

    pub fn by_id(id: &str) -> Option<Self> {
        Some(match id {
            "dev" => Self::dev(),
            "local" => Self::local(),
            "silt-local-fast" => Self::local_fast(),
            "silt-local-long" => Self::local_long(),
            "silt-npos-single" => Self::npos_single(),
            "silt-a13" => Self::a13(),
            _ => return None,
        })
    }
}

/// Build a built-in chain spec.
pub fn silt_config(setup: SeatsSetup) -> Result<ChainSpec, String> {
    let wasm_binary = localnet_runtime_wasm()?;

    let mut properties = sc_service::Properties::new();
    properties.insert("tokenSymbol".into(), "SILT".into());
    properties.insert("tokenDecimals".into(), 9.into());
    properties.insert("ss58Format".into(), 42.into());

    Ok(ChainSpec::builder(
        &wasm_binary,
        Extensions {
            bad_blocks: Some(HashSet::from_iter(vec![
                // Example bad block
                H256::from_str(
                    "0xc174d485de4bc3813ac249fe078af605c74ff91d07b0a396cf75fa04f81fa312",
                )
                .unwrap(),
            ])),
            ..Default::default()
        },
    )
    .with_name(setup.name)
    .with_protocol_id("silt")
    .with_id(setup.id)
    .with_chain_type(setup.chain_type.clone())
    .with_genesis_config_patch(localnet_genesis(&setup))
    .with_properties(properties)
    .build())
}

/// TEST KEYS ONLY. The dev accounts of the built-in chains: fixed ML-DSA-65 keys of the dev
/// URIs `//Alice`, `//One`, `//A13-3`, … (master seed `blake2_256("silt/dev-uri/v1" ‖ uri)`,
/// `bittensor_core::keys::dev_uri_seed`). Silt accepts only post-quantum signers, at genesis
/// and on every chain (silt/NPOS.md 6.6), so the classical sr25519 `//Alice` keys can't sign;
/// these replace them. Anyone can recompute the seeds: never use them on testnet or mainnet.
/// The table is generated by `silt_pq address` and checked by the SDK test `dev_accounts`.
const DEV_ACCOUNTS: &str = include_str!("dev_accounts.json");

/// The dev account of a name (`"Alice"` is the URI `//Alice`).
pub fn dev_account(name: &str) -> AccountId {
    let table: serde_json::Value = serde_json::from_str(DEV_ACCOUNTS).expect("dev_accounts.json");
    let uri = format!("//{name}");
    let ss58 = table["accounts"]
        .as_array()
        .expect("accounts")
        .iter()
        .find(|a| a["uri"] == uri.as_str())
        .and_then(|a| a["ss58"].as_str())
        .unwrap_or_else(|| panic!("no dev account {uri} in dev_accounts.json"));
    <AccountId as sp_core::crypto::Ss58Codec>::from_ss58check(ss58).expect("valid SS58")
}

/// The v1 test vector account (seed 0x01..0x20; primitives/hashed/src/mldsa_tests.rs).
pub const LEGACY_V1_TEST_ACCOUNT: &str = "5D6FeUcf4HZVV7oJq6FaGoHKwCjjWSPgvoDyu5fUtLXBugsH";

/// Endowment of a validator: its 1,000 SILT self-stake plus room for fees.
const SEAT_OWNER_ENDOWMENT: u128 = 2_000_000_000_000; // 2,000 SILT

/// Each genesis validator's self-stake: the 1,000 SILT minimum (silt/NPOS.md 2A.3).
const VALIDATOR_SELF_STAKE: u128 = 1_000_000_000_000;
const MIN_VALIDATOR_BOND: u128 = 1_000_000_000_000; // 1,000 SILT
const MIN_NOMINATOR_BOND: u128 = 1_000_000_000; // 1 SILT

/// The genesis patch, including `seats` (PHASE3.md 11.1).
pub fn localnet_genesis(setup: &SeatsSetup) -> serde_json::Value {
    let mut balances = vec![
        (dev_account("Alice"), 1000000000000000u128),
        (dev_account("Bob"), 1000000000000000u128),
        (dev_account("Charlie"), 1000000000000000u128),
        (dev_account("Dave"), 2000000000000u128),
        (dev_account("Eve"), 2000000000000u128),
        (dev_account("Ferdie"), 2000000000000u128),
        (dev_account("One"), 2000000000000u128),
        (dev_account("Two"), 2000000000000u128),
        (dev_account("Three"), 2000000000000u128),
    ];
    // A Silt v1 ("legacy") ML-DSA-65 test account, so test chains can exercise the legacy
    // signer (silt/V2-MIGRATION.md section 6). Its key is the public test seed 0x01..0x20.
    let legacy_v1 = <AccountId as sp_core::crypto::Ss58Codec>::from_ss58check(LEGACY_V1_TEST_ACCOUNT).expect("valid SS58");
    balances.push((legacy_v1.clone(), 1_000_000_000_000u128));
    // A13: 8 stashes with 10,000 SILT each, enough to bond above the 1,000 SILT minimum.
    if setup.id == "silt-a13" {
        for i in 1..=8 {
            balances.push((dev_account(&format!("A13-{i}")), 10_000_000_000_000u128));
        }
    }
    for name in &setup.seats {
        let who = dev_account(name);
        if !balances.iter().any(|(a, _)| a == &who) {
            balances.push((who, SEAT_OWNER_ENDOWMENT));
        }
    }

    // Check if the environment variable is set
    if let Ok(bt_wallet) = env::var("BT_DEFAULT_TOKEN_WALLET") {
        use sp_core::crypto::Ss58Codec;
        if let Ok(decoded_wallet) = Ss58Codec::from_ss58check(&bt_wallet) {
            if let Some(existing) = balances.iter_mut().find(|(acc, _)| acc == &decoded_wallet) {
                existing.1 = 1_000_000_000_000_000u128;
            } else {
                balances.push((decoded_wallet, 1_000_000_000_000_000u128));
            }
        } else {
            eprintln!("Invalid format for BT_DEFAULT_TOKEN_WALLET.");
        }
    }

    let seats: Vec<serde_json::Value> = setup
        .seats
        .iter()
        .map(|name| {
            serde_json::json!({
                "owner": dev_account(name),
                "key": format!("0x{}", hex::encode(dev_seat_public(name))),
            })
        })
        .collect();

    // Silt v2: every named seat is a genesis validator with the minimum self-stake, and its
    // session key is the hash of its test seat key (silt/NPOS.md 5.6).
    let stakers: Vec<serde_json::Value> = setup
        .seats
        .iter()
        .map(|name| {
            let who = dev_account(name);
            serde_json::json!([who, who, VALIDATOR_SELF_STAKE, "Validator"])
        })
        .collect();
    let session_keys: Vec<serde_json::Value> = setup
        .seats
        .iter()
        .map(|name| {
            let who = dev_account(name);
            let key = sp_silt_consensus::ConsensusKey::mldsa65_from_slice(&dev_seat_public(name))
                .expect("dev seat key is ML-DSA-65");
            serde_json::json!([who, who, { "silt": key.key_hash() }])
        })
        .collect();

    serde_json::json!({
        "balances": { "balances": balances },
        "autoBuy": { "endowPot": true },
        "hashedAccounts": { "legacyAccounts": [legacy_v1] },
        "session": { "keys": session_keys },
        "staking": {
            "validatorCount": setup.seats.len(),
            "minimumValidatorCount": 1,
            "stakers": stakers,
            "minValidatorBond": MIN_VALIDATOR_BOND,
            "minNominatorBond": MIN_NOMINATOR_BOND,
            "slashRewardFraction": 100_000_000, // 10%
            "maxValidatorCount": 1_000,
            "maxNominatorCount": 50_000,
        },
        "sudo": {
            "key": Some(dev_account("Alice"))
        },
        "seats": {
            "epochLength": setup.epoch_length,
            "checkInWindow": setup.check_in_window,
            "probationWindows": setup.probation_windows,
            "committeeSize": setup.committee_size,
            "certNoteInterval": setup.cert_note_interval,
            "roundPeriodMs": setup.round_period_ms,
            "emergencyStallSlots": setup.emergency_stall_slots,
            "recentProducerWindow": setup.recent_producer_window,
            // The dev emergency key is the test key `//Emergency`.
            "emergencyKey": format!("0x{}", hex::encode(dev_seat_public("Emergency"))),
            "initialSeats": seats,
            // The first genesis validator's seat is guaranteed until it ends it (silt/NPOS.md,
            // review P-1), as on mainnet.
            "guaranteedValidator": setup.seats.first().map(|name| dev_account(name)),
        },
        // Silt: subnet registration is open from genesis on local chains.
        "subtensorModule": {
            "subnetRegistrationStartBlock": 0,
            "siltHeightOffset": 0,
        },
    })
}
