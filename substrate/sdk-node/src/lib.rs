//! Polkadot SDK service and consensus import queue for Silt.

pub mod chain_spec;
mod checkpoints;
mod commit;
pub mod consensus;
mod finality;
mod journal_retention;
mod mining;
#[cfg(feature = "steward-wire")]
mod release_pool;
mod retained;
mod saved_commits;
#[cfg(feature = "private-scp-v43")]
mod private_ballots;
#[cfg(feature = "private-scp")]
mod private_scp;
pub mod service;

/// The node transports the exact SCALE bytes of an extrinsic. The runtime
/// decodes its call and signature, and standard JSON-RPC returns hex bytes.
pub type Block = sp_runtime::generic::Block<silt_runtime::Header, sp_runtime::OpaqueExtrinsic>;

#[cfg(test)]
mod tests {
    use super::Block;
    use codec::{DecodeAll, Encode};
    use silt_runtime::sdk::{stage_extrinsic, Stage};
    use sp_runtime::traits::Header as _;

    #[test]
    fn rpc_returns_hex_extrinsics_with_the_runtime_block_encoding() {
        let typed = silt_runtime::sdk::Block {
            header: silt_runtime::Header::new(
                33,
                Default::default(),
                Default::default(),
                Default::default(),
                Default::default(),
            ),
            extrinsics: vec![stage_extrinsic(Stage::Pos)],
        };
        let bytes = typed.encode();
        let opaque = Block::decode_all(&mut &bytes[..]).unwrap();
        assert_eq!(opaque.encode(), bytes);
        let json = serde_json::to_value(&opaque).unwrap();
        let hex = json["extrinsics"][0].as_str().unwrap();
        let wire: sp_core::Bytes = serde_json::from_value(json["extrinsics"][0].clone()).unwrap();
        assert!(hex.starts_with("0x"));
        assert_eq!(wire.0, typed.extrinsics[0].encode());
        assert_eq!(serde_json::from_value::<Block>(json).unwrap(), opaque);
    }
}
