//! Mined-history checkpoints for Silt mainnet.
//!
//! Mined blocks have no finality until the SCP handoff, so without these a
//! miner with more hash power than the network could privately mine a
//! heavier chain and replace history, including balances and SCP bonds.
//! A node refuses any mainnet block at a checkpoint height whose hash differs.
//! A competing branch must contain a block at that height, so it is refused
//! there and nothing built on it can be imported.
//!
//! Add a recent canonical block to each release, well below the tip.

/// Mainnet launch release runtime (v45 consensus with closed SCP admission).
/// v47 adds no block subsidy after the last mined block.
pub(crate) const MAINNET_SCP_SPEC: u32 = if cfg!(feature = "mainnet-scp-v47") { 47 } else { 46 };

/// A node refuses any branch that forks more than this many blocks below its
/// own best block. Checkpoints protect old history; this protects recent
/// history from a heavier privately mined chain. At ~3.2 s blocks this is
/// about five minutes. A node left on a minority branch by a longer partition
/// recovers with `revert` (see `packages/mainnet/V47-PLAN.md`).
pub(crate) const MAX_REORG_DEPTH: u32 = 100;

/// The lowest canonical height that a new block's branch may fork from,
/// or `None` while the chain is too short for any reorg to be deep.
pub(crate) fn fork_floor(best: u32) -> Option<u32> {
    best.checked_sub(MAX_REORG_DEPTH).filter(|floor| *floor > 0)
}

const MAINNET_GENESIS: &str = "3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b";

/// (height, block hash without 0x), ascending.
const MAINNET: &[(u32, &str)] = &[
    // Archive checkpoint verified for the v45 activation plan.
    (61_233, "61e3333bef0ff04efe7a18172701a613600d0e11354639396eb0583f5fc74b49"),
    // Confirmed on Dec 7, 2026 against the founding miner, both mainnet observers
    // and the public history index.
    (80_000, "7a0d50f4c8c7fb492c6ea3c9b5dabdaa566e836efbb83692d135a60c0b2bcb37"),
    (82_000, "babea9693c354c7fe5b153644408bc357e215980a37680e7a7cb7a2430654f60"),
    // v47: confirmed on Dec 8, 2026 against the founding miner and the local observer.
    (100_000, "0641730125f27798879c5df0d3bb5b9fa4985d6c34a66c49ce323581dbc439c6"),
    // Confirmed on Dec 8, 2026 against the founding miner, the local observer and
    // the droplet archive behind rpc.siltnetwork.org.
    (105_000, "135d57232cd89188157e062f02d1980bedd32d61beaac84a099f1bd5813d0ad6"),
];

/// Rejects a mainnet block that conflicts with a checkpoint.
pub(crate) fn check(genesis: &str, height: u32, hash: &str) -> Result<(), String> {
    if genesis != MAINNET_GENESIS {
        return Ok(());
    }
    match MAINNET.iter().find(|(h, _)| *h == height) {
        Some((_, expected)) if *expected != hash => Err(format!(
            "block {height} conflicts with the mainnet checkpoint; refusing to rewrite mined history"
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoints_are_ascending_and_well_formed() {
        assert!(MAINNET.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(MAINNET
            .iter()
            .all(|(_, h)| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())));
    }

    #[test]
    fn reorg_floor_trails_the_best_block_by_the_limit() {
        assert_eq!(fork_floor(0), None);
        assert_eq!(fork_floor(MAX_REORG_DEPTH), None);
        assert_eq!(fork_floor(MAX_REORG_DEPTH + 1), Some(1));
        assert_eq!(fork_floor(400_000), Some(400_000 - MAX_REORG_DEPTH));
    }

    #[test]
    fn mainnet_rejects_only_a_conflicting_checkpoint_block() {
        let (height, hash) = MAINNET[0];
        assert!(check(MAINNET_GENESIS, height, hash).is_ok());
        assert!(check(MAINNET_GENESIS, height, &"0".repeat(64)).is_err());
        assert!(check(MAINNET_GENESIS, height + 1, &"0".repeat(64)).is_ok());
        assert!(check(&"1".repeat(64), height, &"0".repeat(64)).is_ok());
    }
}
