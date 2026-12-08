//! Silt: block-height halvings for SILT and alpha (phase 2C, C5).
//!
//! The constants are copied from the Silt runtime (`subsidy`, `issued_through` in
//! `substrate/runtime/src/lib.rs`, `GRAIN_UNIT` and `DECAY_BLOCKS` in `subnets.rs`,
//! `MAX_ISSUED_GRAINS` in `election/src/lib.rs`). They are not chosen here.
//!
//! - SILT follows the schedule by **mainnet height**: `silt_height = block +
//!   SiltHeightOffset`.
//! - Each subnet's alpha follows it by **subnet age**: `block - NetworkRegisteredAt + 1`.
//! - Halvings depend only on height (or age), never on issuance. Each asset has a monotonic
//!   minted counter ([`SiltMinted`], [`AlphaMinted`]); burns and recycles never lower it,
//!   and minting is clipped so the counter never exceeds `issued_through(height)` or
//!   [`MAX_ISSUED_GRAINS`].
use super::*;
use subtensor_runtime_common::NetUid;

/// One SILT (or one alpha): 9 decimals.
pub const GRAIN_UNIT: u64 = 1_000_000_000;
/// Blocks per halving era.
pub const ERA: u64 = 42_000_000;
/// The reward of the first era: 0.25 per block.
pub const INITIAL_SUBSIDY: u64 = 250_000_000;
/// The supply cap of SILT and of each subnet's alpha: 21M.
pub const MAX_ISSUED_GRAINS: u64 = 21_000_000 * GRAIN_UNIT;
/// Blocks over which the subnet registration price falls from twice the last price paid to
/// the last price paid (and on to the 1 SILT floor).
pub const DECAY_BLOCKS: u64 = 9_600;

/// The reward at `height`: 0 at height 0, else `INITIAL_SUBSIDY >> ((height - 1) / ERA)`,
/// 0 once the shift runs out.
pub fn subsidy(height: u64) -> u64 {
    if height == 0 {
        return 0;
    }
    let shift = height.saturating_sub(1) / ERA;
    u32::try_from(shift)
        .ok()
        .and_then(|shift| INITIAL_SUBSIDY.checked_shr(shift))
        .unwrap_or(0)
}

/// The total reward of heights `1..=height`: the closed-form sum over eras.
pub fn issued_through(height: u64) -> u64 {
    let mut remaining = height;
    let mut reward = INITIAL_SUBSIDY;
    let mut total: u64 = 0;
    while remaining > 0 && reward > 0 {
        let blocks = remaining.min(ERA);
        total = total.saturating_add(blocks.saturating_mul(reward));
        remaining = remaining.saturating_sub(blocks);
        reward >>= 1;
    }
    total
}

/// What may be minted at `height` given `minted` so far: the subsidy, clipped so the
/// counter never exceeds `issued_through(height)` or the cap.
pub fn mintable(height: u64, minted: u64) -> u64 {
    let ceiling = issued_through(height).min(MAX_ISSUED_GRAINS);
    subsidy(height).min(ceiling.saturating_sub(minted))
}

impl<T: Config> Pallet<T> {
    /// The mainnet height of the current block: the block number plus the genesis
    /// `SiltHeightOffset`.
    pub fn silt_height() -> u64 {
        Self::get_current_block_as_u64().saturating_add(SiltHeightOffset::<T>::get())
    }

    /// The SILT this block may mint (no state change).
    pub fn silt_block_subsidy() -> u64 {
        mintable(Self::silt_height(), SiltMinted::<T>::get())
    }

    /// A subnet's age at the current block: `block - NetworkRegisteredAt + 1`.
    pub fn subnet_age(netuid: NetUid) -> u64 {
        Self::get_current_block_as_u64()
            .saturating_sub(NetworkRegisteredAt::<T>::get(netuid))
            .saturating_add(1)
    }

    /// The alpha `netuid` may mint this block (no state change).
    pub fn alpha_block_subsidy(netuid: NetUid) -> u64 {
        mintable(Self::subnet_age(netuid), AlphaMinted::<T>::get(netuid))
    }
}
