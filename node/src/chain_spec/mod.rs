// Allowed since it's actually better to panic during chain setup when there is an error
#![allow(clippy::expect_used, clippy::unwrap_used)]

// Silt: the Bittensor `finney`, `test_finney` and `devnet` specs (Aura/GRANDPA genesis) were
// removed in phase 3; Silt's own mainnet spec arrives with the migration phase.
pub mod localnet;

use node_subtensor_runtime::{Block, WASM_BINARY};
use sc_chain_spec_derive::ChainSpecExtension;
use sc_service::ChainType;
use serde::{Deserialize, Serialize};
use sp_core::{H256, Pair, Public, sr25519};
use sp_runtime::traits::{IdentifyAccount, Verify};
use std::collections::HashSet;
use std::env;
use std::str::FromStr;
use subtensor_runtime_common::{AccountId, Signature};

/// Node `ChainSpec` extensions.
#[derive(Default, Clone, Serialize, Deserialize, ChainSpecExtension)]
#[serde(rename_all = "camelCase")]
pub struct Extensions {
    /// Block numbers with known hashes.
    pub fork_blocks: sc_client_api::ForkBlocks<Block>,
    /// Known bad block hashes.
    pub bad_blocks: sc_client_api::BadBlocks<Block>,
}

/// Specialized `ChainSpec`. This is a specialization of the general Substrate ChainSpec type.
pub type ChainSpec = sc_service::GenericChainSpec<Extensions>;

/// Generate a crypto pair from seed.
pub fn get_from_seed<TPublic: Public>(seed: &str) -> <TPublic::Pair as Pair>::Public {
    TPublic::Pair::from_string(&format!("//{seed}"), None)
        .expect("static values are valid; qed")
        .public()
}

type AccountPublic = <Signature as Verify>::Signer;

/// Generate an account ID from seed.
pub fn get_account_id_from_seed<TPublic: Public>(seed: &str) -> AccountId
where
    AccountPublic: From<<TPublic::Pair as Pair>::Public>,
{
    AccountPublic::from(get_from_seed::<TPublic>(seed)).into_account()
}

/// The ML-DSA-65 seat key of a dev seat name (`"One"` → seed
/// `blake2_256("silt-dev-seat/v1" ‖ "//One")`). Test keys only.
pub fn dev_seat_signer(name: &str) -> sp_silt_consensus::Signer {
    sp_silt_consensus::Signer::from_seed(sp_silt_consensus::dev_seed(&format!("//{name}")))
}

/// The public seat key (1,952 bytes) of a dev seat name.
pub fn dev_seat_public(name: &str) -> Vec<u8> {
    dev_seat_signer(name).public().public.into_inner()
}
