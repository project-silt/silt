use super::*;
pub mod account;
pub mod add_stake;
pub mod auto_parent;
pub mod decrease_take;
pub mod helpers;
pub mod increase_take;
pub mod lock;
pub mod move_stake;
pub mod order_swap;
pub mod recycle_alpha;
pub mod remove_stake;
pub mod set_children;
pub mod stake_utils;

/// Permanent fee-preservation policy for additional authorization and transfer work.
/// Keep its proof-size allowance while excluding its execution time from declared
/// weight, preserving existing fees and gas pricing. The work still executes;
/// this policy permits more actual work per block and is not a measured bound.
pub fn fee_preserving_additional_work(
    weight: frame_support::weights::Weight,
) -> frame_support::weights::Weight {
    frame_support::weights::Weight::from_parts(0, weight.proof_size())
}
