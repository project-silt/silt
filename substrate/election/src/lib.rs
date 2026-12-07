//! Elect Silt validators from a snapshot of separately funded stake positions.
#![no_std]

extern crate alloc;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use sp_arithmetic::Perquintill;
use sp_npos_elections::{assignment_ratio_to_staked_normalized, seq_phragmen};

pub type Account = [u8; 32];
pub const MAX_ISSUED_GRAINS: u64 = 21_000_000 * 1_000_000_000;
pub const MAX_NOMINEES: usize = 16;
pub const MAX_SEATS: u16 = 64;

/// Each entry represents a distinct balance already locked by the staking ledger.
/// A self-bond names its owner's validator account as its sole target.
pub struct BondedPosition {
    pub owner: Account,
    pub id: u32,
    pub grains: u64,
    pub targets: Vec<Account>,
}

/// For each elected validator, the grains assigned to it by each owner.
/// Summing the inner map gives the validator's economic backing.
pub type Exposures = BTreeMap<Account, BTreeMap<Account, u64>>;

#[derive(Debug, PartialEq, Eq)]
pub enum ElectionError {
    InvalidSeatCount,
    DuplicateCandidate,
    DuplicatePosition,
    TooManyTargets,
    InvalidBudget,
    Solver,
}

/// Elect at most `seats` validators using the Polkadot SDK's sequential Phragmén.
/// The caller supplies eligible candidates and a size-bounded snapshot of locked
/// positions. Positions backing only retired or unelected candidates stay idle.
/// A tiny split position can also stay idle if all SDK edges round to zero.
pub fn elect(
    seats: u16,
    mut candidates: Vec<Account>,
    mut positions: Vec<BondedPosition>,
) -> Result<Exposures, ElectionError> {
    if seats == 0 || seats > MAX_SEATS {
        return Err(ElectionError::InvalidSeatCount);
    }
    candidates.sort_unstable();
    if candidates.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(ElectionError::DuplicateCandidate);
    }
    positions.sort_unstable_by_key(|p| (p.owner, p.id));
    if positions
        .windows(2)
        .any(|p| (p[0].owner, p[0].id) == (p[1].owner, p[1].id))
    {
        return Err(ElectionError::DuplicatePosition);
    }

    // SDK voter identifiers index separate funded positions, so one owner can
    // self-bond and separately nominate without merging those two budgets.
    let mut total = 0_u64;
    let mut voters = Vec::with_capacity(positions.len());
    for (index, position) in positions.iter().enumerate() {
        if position.targets.len() > MAX_NOMINEES {
            return Err(ElectionError::TooManyTargets);
        }
        total = total
            .checked_add(position.grains)
            .ok_or(ElectionError::InvalidBudget)?;
        if position.grains == 0 || total > MAX_ISSUED_GRAINS {
            return Err(ElectionError::InvalidBudget);
        }
        let approvals: BTreeSet<u64> = position
            .targets
            .iter()
            .filter_map(|who| candidates.binary_search(who).ok().map(|i| i as u64))
            .collect();
        voters.push((index as u64, position.grains, approvals));
    }
    let election = seq_phragmen::<u64, Perquintill>(
        usize::from(seats),
        (0..candidates.len() as u64).collect(),
        voters,
        None,
    )
    .map_err(|_| ElectionError::Solver)?;
    let assignments = assignment_ratio_to_staked_normalized(election.assignments, |index| {
        positions[*index as usize].grains
    })
    .map_err(|_| ElectionError::Solver)?;

    let mut exposures = Exposures::new();
    for assignment in assignments {
        let owner = positions[assignment.who as usize].owner;
        for (validator_index, grains) in assignment.distribution {
            if grains > 0 {
                let validator = candidates[validator_index as usize];
                let allocated = exposures
                    .entry(validator)
                    .or_default()
                    .entry(owner)
                    .or_default();
                *allocated += u64::try_from(grains).map_err(|_| ElectionError::InvalidBudget)?;
            }
        }
    }
    Ok(exposures)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn account(n: u8) -> Account {
        [n; 32]
    }

    fn position(owner: u8, id: u32, grains: u64, targets: &[u8]) -> BondedPosition {
        BondedPosition {
            owner: account(owner),
            id,
            grains,
            targets: targets.iter().copied().map(account).collect(),
        }
    }

    #[test]
    fn sdk_three_candidate_example_preserves_each_budget() {
        // Same election graph as the SDK's phragmen_core_poc_works test.
        let result = elect(
            2,
            vec![account(3), account(1), account(2)],
            vec![
                position(20, 0, 20, &[3, 1]),
                position(10, 0, 10, &[2, 1]),
                position(30, 0, 30, &[2, 3]),
            ],
        )
        .unwrap();
        assert_eq!(
            result,
            BTreeMap::from([
                (
                    account(2),
                    BTreeMap::from([(account(10), 10), (account(30), 15)])
                ),
                (
                    account(3),
                    BTreeMap::from([(account(20), 20), (account(30), 15)])
                ),
            ])
        );
    }

    #[test]
    fn self_bond_and_separate_nomination_aggregate_without_double_counting() {
        let result = elect(
            1,
            vec![account(1), account(2)],
            vec![
                position(1, 0, 20, &[1]),
                position(1, 1, 5, &[1, 2, 2]),
                position(2, 0, 10, &[2]),
                position(3, 0, 2, &[9]),
            ],
        )
        .unwrap();
        assert_eq!(
            result,
            BTreeMap::from([(account(1), BTreeMap::from([(account(1), 25)]))])
        );
    }

    #[test]
    fn reject_duplicate_position_and_supply_overflow() {
        assert_eq!(
            elect(
                1,
                vec![account(1)],
                vec![position(1, 0, 1, &[1]), position(1, 0, 1, &[1]),]
            ),
            Err(ElectionError::DuplicatePosition)
        );
        assert_eq!(
            elect(
                1,
                vec![account(1)],
                vec![
                    position(1, 0, MAX_ISSUED_GRAINS, &[1]),
                    position(2, 0, 1, &[1]),
                ]
            ),
            Err(ElectionError::InvalidBudget)
        );
    }

    #[test]
    fn tiny_split_budget_matches_sdk_rounding() {
        let result = elect(
            2,
            vec![account(1), account(2)],
            vec![
                position(1, 0, 10, &[1]),
                position(2, 0, 10, &[2]),
                position(3, 0, 1, &[1, 2]),
            ],
        )
        .unwrap();
        assert_eq!(
            result,
            BTreeMap::from([
                (account(1), BTreeMap::from([(account(1), 10)])),
                (account(2), BTreeMap::from([(account(2), 10)])),
            ])
        );
    }

    #[test]
    fn reject_invalid_snapshot_limits() {
        assert_eq!(
            elect(MAX_SEATS + 1, vec![], vec![]),
            Err(ElectionError::InvalidSeatCount)
        );
        assert_eq!(
            elect(1, vec![account(1), account(1)], vec![]),
            Err(ElectionError::DuplicateCandidate)
        );
        assert_eq!(
            elect(
                1,
                vec![account(1)],
                vec![position(2, 0, 1, &[1; MAX_NOMINEES + 1])]
            ),
            Err(ElectionError::TooManyTargets)
        );
    }
}
