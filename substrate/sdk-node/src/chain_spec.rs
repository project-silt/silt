use sc_service::{ChainType, GenericChainSpec, Properties};
use serde_json::{Map, Value};
use silt_runtime::Genesis;

const MAINNET_CANDIDATE: &str = include_str!("../chain-specs/mainnet-candidate.json");

/// Produce a portable raw spec with the actual Wasm stored in genesis.
pub fn build(spec: &Genesis, wasm: Vec<u8>) -> Result<GenericChainSpec, String> {
    // The chosen Wasm must initialize its own genesis. In particular, a new
    // node rebuilding an old chain spec must retain that runtime's version
    // marker and any version-specific storage initialization.
    let parameters = serde_json::to_value(spec).map_err(|e| e.to_string())?;
    build_from_parameters(parameters, wasm)
}

pub fn build_from_parameters(parameters: Value, wasm: Vec<u8>) -> Result<GenericChainSpec, String> {
    Ok(named_spec(
        parameters,
        wasm,
        ChainType::Local,
        "Silt Testnet",
        "silt-sdk-testnet",
        "silt-sdk",
    ))
}

/// Combine the agreed mainnet handoff rules with the operator's explicit
/// genesis inputs. The selected Wasm validates those inputs when building raw storage.
pub fn build_mainnet_candidate(
    parameters: Value,
    wasm: Vec<u8>,
) -> Result<GenericChainSpec, String> {
    Ok(named_spec(
        mainnet_parameters(parameters)?,
        wasm,
        ChainType::Local,
        "Silt Mainnet Candidate",
        "silt-mainnet-candidate",
        "silt-mainnet-candidate",
    ))
}

// Genesis commits the actual runtime bytes. Pin the reviewed artifact so a
// practice build with shorter notice or different consensus cannot seed mainnet.
const MAINNET_WASM: &str = "0x80f62e066ccf3bf2b46de079f4d5c158e2a2d975fa6bfb80dc2339087e674dbc";

pub fn build_mainnet(parameters: Value, wasm: Vec<u8>) -> Result<GenericChainSpec, String> {
    let hash = sp_core::bytes::to_hex(&sp_io::hashing::sha2_256(&wasm), false);
    if hash != MAINNET_WASM {
        return Err(format!("unexpected mainnet genesis runtime SHA-256: {hash}"));
    }
    let parameters = live_parameters(parameters)?;
    Ok(named_spec(parameters, wasm, ChainType::Live, "Silt", "silt-mainnet", "silt-mainnet"))
}

fn live_parameters(input: Value) -> Result<Value, String> {
    let mut parameters = mainnet_parameters(input)?;
    let fields = parameters.as_object_mut().expect("validated object");
    if fields.get("seats").is_some_and(|s| s.as_u64() != Some(4)) {
        return Err("Silt mainnet starts with four validator seats".into());
    }
    fields.insert("seats".into(), Value::from(4));
    if !fields.contains_key("release_stewards") || fields.contains_key("scheduled_upgrade") {
        return Err("mainnet requires three release stewards and no preauthorized upgrade".into());
    }
    // The raw builder executes the pinned Wasm, which checks the steward
    // identities and notice, positive parameters, equal-vote backing and supply.
    Ok(parameters)
}

fn mainnet_parameters(mut parameters: Value) -> Result<Value, String> {
    let fields = parameters
        .as_object_mut()
        .ok_or("expected a genesis parameter object")?;
    for (key, fixed) in serde_json::from_str::<Map<String, Value>>(MAINNET_CANDIDATE)
        .expect("embedded mainnet candidate parameters are valid JSON")
    {
        if fields.get(&key).is_some_and(|supplied| supplied != &fixed) {
            return Err(format!("mainnet candidate requires {key} = {fixed}"));
        }
        fields.insert(key, fixed);
    }
    Ok(parameters)
}

fn named_spec(
    parameters: Value,
    wasm: Vec<u8>,
    chain_type: ChainType,
    name: &str,
    id: &str,
    protocol: &str,
) -> GenericChainSpec {
    let mut properties = Properties::new();
    properties.insert("tokenSymbol".into(), "SILT".into());
    properties.insert("tokenDecimals".into(), 9.into());
    properties.insert("ss58Format".into(), 42.into());
    GenericChainSpec::builder(&wasm, Default::default())
        .with_name(name)
        .with_id(id)
        .with_chain_type(chain_type)
        .with_protocol_id(protocol)
        .with_properties(properties)
        .with_genesis_config(parameters)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn candidate_fixes_heights_and_quorums_but_requires_separate_operating_parameters() {
        let fixed = mainnet_parameters(json!({})).unwrap();
        assert_eq!(fixed["pow_blocks"], 400_000);
        assert_eq!(fixed["bootstrap_height"], 371_200);
        assert_eq!(fixed["snapshot_height"], 385_600);
        assert_eq!(fixed["min_launch_validators"], 4);
        assert_eq!(fixed["min_signers"], 3);
        for key in [
            "seats",
            "difficulty",
            "maturity",
            "mining_start_ms",
            "min_self_bond",
            "min_signing_stake",
            "release_stewards",
        ] {
            assert!(fixed.get(key).is_none(), "{key}");
        }
        let mut supplied = fixed.clone();
        supplied["seats"] = json!(7);
        assert_eq!(mainnet_parameters(supplied.clone()).unwrap(), supplied);
        for key in fixed.as_object().unwrap().keys() {
            let mut conflict = supplied.clone();
            conflict[key] = Value::Null;
            assert!(mainnet_parameters(conflict).unwrap_err().contains(key));
        }
    }

    #[test]
    fn live_genesis_rejects_unknown_code_and_requires_the_founding_policy() {
        let policy = json!({"release_stewards": {"members": [], "notice_blocks": 57600}});
        assert_eq!(live_parameters(policy.clone()).unwrap()["seats"], 4);
        for (key, value) in [("seats", json!(5)), ("scheduled_upgrade", json!({})),
                             ("pow_blocks", json!(32)), ("min_launch_validators", json!(3))] {
            let mut bad = policy.clone();
            bad[key] = value;
            assert!(live_parameters(bad).is_err());
        }
        assert!(live_parameters(json!({})).is_err());
        assert!(build_mainnet(policy, vec![0]).is_err());
    }

    #[test]
    fn candidate_and_localnet_have_distinct_names_and_peer_protocols() {
        let candidate = build_mainnet_candidate(json!({}), vec![]).unwrap();
        let localnet = build_from_parameters(json!({}), vec![]).unwrap();
        assert_eq!(candidate.id(), "silt-mainnet-candidate");
        assert_eq!(localnet.id(), "silt-sdk-testnet");
        assert_ne!(candidate.name(), localnet.name());
        assert_ne!(candidate.protocol_id(), localnet.protocol_id());
    }
}
