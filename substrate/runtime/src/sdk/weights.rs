//! Testnet scheduling reservations. SDK CheckWeight records and enforces them
//! along with encoded block length. Fees follow Silt's separate fixed-fee rule.
use super::*;
use frame_support::weights::Weight;

// Weights use picoseconds. A market operation reserves the entire possible
// 256-maker book for each side it can consume, including any fee-sale book.
const MILLISECOND: u64 = 1_000_000_000;
const BOOK_REF_TIME: u64 = 128 * MILLISECOND;
const BOOK_PROOF: u64 = 256 * 1024;

pub(super) fn transaction(tx: &SignedTx) -> Weight {
    let mut time = 5 * MILLISECOND;
    let mut books = 0u64;
    if let Action::Paid { fee, call } = &tx.action {
        if matches!(fee, FeePayment::Book(_)) {
            books += 1;
        }
        match call {
            EconomicCall::Market(market::MarketCall::PathPay { .. }) => books += 2,
            EconomicCall::Market(_) => books += 1,
            EconomicCall::Subnet(
                subnets::SubnetCall::OpenRound { .. }
                | subnets::SubnetCall::SubmitRound { .. }
                | subnets::SubnetCall::VoteRound { .. }
                | subnets::SubnetCall::CloseRound { .. },
            ) => time += 32 * MILLISECOND,
            EconomicCall::Stake(
                staking::StakeCall::Report { .. } | staking::StakeCall::Rotate { .. },
            ) => time += 10 * MILLISECOND,
            EconomicCall::Subnet(_) | EconomicCall::Service(_) => time += 5 * MILLISECOND,
            _ => {}
        }
    }
    Weight::from_parts(time + books * BOOK_REF_TIME, 8 * 1024 + books * BOOK_PROOF)
}

pub(super) fn stage(stage: Stage) -> Weight {
    let totals = transactions::NativeTotals::<Runtime>::get();
    let spec = Params::<Runtime>::get();
    let height = System::block_number();
    let first = FirstElection::<Runtime>::get();
    let minimum = BootstrapHeight::<Runtime>::get();
    let candidates = totals.candidates;
    let positions = candidates.saturating_add(totals.nominators);
    let mut time = MILLISECOND;
    let mut proof = 4096u64;
    let election_possible = match stage {
        Stage::Pow(_) => match first {
            None => height >= minimum,
            Some(first) => {
                first.checked_add(spec.snapshot_height.saturating_sub(minimum)) == Some(height)
            }
        },
        Stage::Pos => {
            // Self-bonds and nominations can be withdrawn while outgoing
            // backing remains productive until the next successful election.
            let elected = transactions::RewardAccounts::<Runtime>::get();
            time = time.saturating_add(elected.saturating_mul(25_000_000));
            proof = proof.saturating_add(elected.saturating_mul(256));
            terminal_height(&spec)
                .and_then(|end| height.checked_sub(end))
                .is_some_and(|offset| offset % staking::SESSION_LENGTH == 0)
        }
    };
    if election_possible {
        // A block can submit at most one newly funded position per SignedTx.
        let max_positions = positions.saturating_add(MAX_BLOCK_TRANSACTIONS as u64);
        let scheduled_per_position = 20_000_000u64 + u64::from(spec.seats) * 3_000_000;
        time = time.saturating_add(max_positions.saturating_mul(scheduled_per_position));
        proof = proof.saturating_add(max_positions.saturating_mul(512));
    }
    Weight::from_parts(time, proof)
}
