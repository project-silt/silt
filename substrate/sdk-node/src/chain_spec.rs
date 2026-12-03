use sc_service::{ChainType, GenericChainSpec, Properties};
use silt_runtime::Genesis;

/// Produce a portable raw spec with the actual Wasm stored in genesis.
pub fn build(spec: &Genesis, wasm: Vec<u8>) -> Result<GenericChainSpec, String> {
    // The chosen Wasm must initialize its own genesis. In particular, a new
    // node rebuilding an old chain spec must retain that runtime's version
    // marker and any version-specific storage initialization.
    let parameters = serde_json::to_value(spec).map_err(|e| e.to_string())?;
    build_from_parameters(parameters, wasm)
}

pub fn build_from_parameters(parameters: serde_json::Value, wasm: Vec<u8>) -> Result<GenericChainSpec, String> {
    let mut properties = Properties::new();
    properties.insert("tokenSymbol".into(), "SILT".into());
    properties.insert("tokenDecimals".into(), 9.into());
    properties.insert("ss58Format".into(), 42.into());
    let chain = GenericChainSpec::builder(&wasm, Default::default())
        .with_name("Silt Testnet")
        .with_id("silt-sdk-testnet")
        .with_chain_type(ChainType::Local)
        .with_protocol_id("silt-sdk")
        .with_properties(properties)
        .with_genesis_config(parameters)
        .build();
    Ok(chain)
}
