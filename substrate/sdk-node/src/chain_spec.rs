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
    Ok(local_spec(
        parameters,
        wasm,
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
    Ok(local_spec(
        mainnet_parameters(parameters)?,
        wasm,
        "Silt Mainnet Candidate",
        "silt-mainnet-candidate",
        "silt-mainnet-candidate",
    ))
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

fn local_spec(
    parameters: Value,
    wasm: Vec<u8>,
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
        .with_chain_type(ChainType::Local)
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
    fn candidate_and_localnet_have_distinct_names_and_peer_protocols() {
        let candidate = build_mainnet_candidate(json!({}), vec![]).unwrap();
        let localnet = build_from_parameters(json!({}), vec![]).unwrap();
        assert_eq!(candidate.id(), "silt-mainnet-candidate");
        assert_eq!(localnet.id(), "silt-sdk-testnet");
        assert_ne!(candidate.name(), localnet.name());
        assert_ne!(candidate.protocol_id(), localnet.protocol_id());
    }
}
