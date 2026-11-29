use sc_service::{ChainSpec, ChainType, GenericChainSpec, Properties};
use silt_runtime::Genesis;

/// Produce a portable raw spec with the actual Wasm stored in genesis.
pub fn build(spec: &Genesis, wasm: Vec<u8>) -> Result<GenericChainSpec, String> {
    let storage = silt_runtime::sdk::genesis_storage(spec, wasm.clone())?;
    let mut properties = Properties::new();
    properties.insert("tokenSymbol".into(), "SILT".into());
    properties.insert("tokenDecimals".into(), 9.into());
    properties.insert("ss58Format".into(), 42.into());
    let mut chain = GenericChainSpec::builder(&wasm, Default::default())
        .with_name("Silt Testnet")
        .with_id("silt-sdk-testnet")
        .with_chain_type(ChainType::Local)
        .with_protocol_id("silt-sdk")
        .with_properties(properties)
        .build();
    chain.set_storage(storage);
    Ok(chain)
}
