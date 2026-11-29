use crate::{account, chain::Result};
use serde::{Deserialize, Serialize};
use sp_core::H256;

/// Public launch configuration distributed by the operators after mining the election.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchManifest {
    genesis: String,
    election_height: u32,
    election_hash: String,
}

impl LaunchManifest {
    pub fn from_anchor(genesis: [u8; 32], height: u32, hash: H256) -> Self {
        Self {
            genesis: hex::encode(genesis),
            election_height: height,
            election_hash: hex::encode(hash),
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        serde_json::from_slice(bytes).map_err(|e| format!("invalid launch manifest: {e}"))
    }

    pub fn genesis(&self) -> Result<[u8; 32]> {
        account(&self.genesis)
    }

    pub fn pin(&self) -> Result<(u32, H256)> {
        Ok((self.election_height, account(&self.election_hash)?.into()))
    }
}
