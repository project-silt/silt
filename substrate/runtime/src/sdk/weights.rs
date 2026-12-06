//! Testnet scheduling reservations. SDK CheckWeight records and enforces them
//! along with encoded block length. Fees follow Silt's separate fixed-fee rule.
use super::*;
use frame_support::weights::Weight;

// Weights use picoseconds. Each market leg reserves up to 1,024 price-ordered
// inspections, one lookahead and 256 maker updates, including locator updates.
const MILLISECOND: u64 = 1_000_000_000;
// Shared by FRAME's meter and the automatic scheduler. The 3s consensus target
// is unchanged. Service one full admitted subnet alongside the bounded chain
// staking population, leaving room for both the certificate and ordinary calls.
pub(crate) const BLOCK_LIMIT: Weight = Weight::from_parts(2_500 * MILLISECOND, 16 * 1024 * 1024);
const BOOK_REF_TIME: u64 = 208 * MILLISECOND;
const BOOK_PROOF: u64 = 512 * 1024;

use epochs::scheduler::settlement;

fn roster_call(asset: &subnets::AssetId) -> Weight {
    let load = epochs::load(asset);
    let rows = u64::from(epochs::null_rows::count(asset));
    // Whole-roster calls hydrate and may rewrite separately stored grade rows.
    Weight::from_parts(
        16 * MILLISECOND + u64::from(load.bytes) * 60_000 + rows * 40_000_000,
        32 * 1024 + u64::from(load.bytes) + rows * 1_024,
    )
}

// Secondary grades and bonds share one SCALE value per mechanism. At most one
// (uid, score) per real UID plus the burn target and one u16 bond per real UID
// fit in each row. The allowance includes vector lengths and the burn column.
fn history_bytes(slots: u64) -> u64 {
    2048 + slots * (64 + 6 * (slots + 1))
}

fn grading_extra(call: &epochs::EpochCall) -> Weight {
    use epochs::{lane_grade::Grade, EpochCall::*};
    #[cfg(feature = "serving-v36")]
    if let Some((_, _, direct)) = epochs::weight_delegates::direct(call) {
        // Reserve the same main or secondary history as a direct grade and the
        // grant, active signer and mechanism retirement records.
        return grading_extra(&direct) + Weight::from_parts(3 * MILLISECOND, 24 * 1024);
    }
    #[cfg(feature = "serving-v36")]
    if matches!(call, SetMechWeightDelegate { .. }) {
        return Weight::from_parts(3 * MILLISECOND, 24 * 1024);
    }
    let has_burn = |row: &epochs::Weights| row.iter().any(|(uid, _)| *uid == epochs::BURN_UID);
    let (secondary, commitment, burn) = match call {
        SetWeights { weights, .. } | SetWeightsVersioned { weights, .. } => (None, false, has_burn(weights)),
        SetMechanismWeights { mechanism, weights, .. } => (Some(*mechanism), false, has_burn(weights)),
        CommitWeights { .. } | CommitTimedWeights { .. } => (None, true, false),
        RevealWeights { uids, .. } | RelayTimedWeights { uids, .. } => (None, true, uids.contains(&epochs::BURN_UID)),
        MechanismGrade { mechanism, grade, .. } => {
            let burn = match grade {
                Grade::Reveal(data) | Grade::Relay { data, .. } => data.uids.contains(&epochs::BURN_UID),
                _ => false,
            };
            (Some(*mechanism), true, burn)
        }
        _ => return Weight::zero(),
    };
    let asset = call.asset();
    let load = epochs::load(asset);
    let slots = u64::from(load.slots);
    let mut extra = Weight::zero();
    if secondary.is_some_and(|lane| lane > 0 && lane < epochs::mechanisms::count(asset)) {
        let bytes = history_bytes(slots);
        extra += Weight::from_parts(bytes * 60_000, bytes + 4096);
    }
    if commitment {
        // Ten queued commitments, a possible 4 KiB timed envelope, and their
        // trie paths. Manual reveals can also retire an older timed envelope.
        extra += Weight::from_parts(2 * MILLISECOND, 16 * 1024);
    }
    if burn && !load.null && subnets::get(asset).is_some_and(|net| net.issued == 0) {
        // Before its first issuance, Yuma checks every enrolled validator's
        // backing to determine whether this subnet can honor a burn grade.
        extra += Weight::from_parts(slots * 280_000_000, slots * 4096);
    }
    extra
}

fn child_configuration(asset: &subnets::AssetId, children: usize) -> Weight {
    let slots = u64::from(epochs::load(asset).slots);
    // The active or already proposed whole graph is loaded and rewritten.
    // Every proposed child also checks existing parents, each with up to five links.
    let bytes = 4096 + slots * 256;
    Weight::from_parts(bytes * 60_000 + slots * children as u64 * 10_000_000, bytes)
}

fn retirement(asset: &subnets::AssetId) -> Weight {
    let n = u64::from(epochs::load(asset).slots);
    // Releasing a UID erases its column in each other scoring mechanism.
    // Pending and active child graphs each contain at most five links per UID.
    let others = u64::from(epochs::mechanisms::count(asset).saturating_sub(1));
    let histories = others * history_bytes(n);
    let graphs = 2 * n * 256;
    let weight = Weight::from_parts((histories + graphs) * 60_000, histories + graphs);
    #[cfg(feature = "serving-v36")]
    let weight = weight + Weight::from_parts(250_000_000, 4096);
    weight
}

fn registration(asset: &subnets::AssetId, gated: bool) -> Weight {
    let calls = if gated { 2 } else { 1 };
    let roster = roster_call(asset).saturating_mul(calls);
    if epochs::roster::get(asset).replacement.is_none() {
        return roster;
    }
    let n = u64::from(epochs::load(asset).slots);
    // Owner identity and optional paid-gate checks can touch every occupied UID.
    let extra = if gated {
        Weight::from_parts(n * 500_000_000, n * 6_144)
    } else {
        Weight::from_parts(n * 280_000_000, n * 3_072)
    };
    roster.saturating_add(extra).saturating_add(retirement(asset))
}

// An exit which exhausts the cached self-backed reserve can scan all funded
// candidate bonds and their penalty records. Nomination exits never perform it.
#[cfg(feature = "instant-exit-v29")]
fn self_funding_work(candidates: u64, seats: u16) -> Weight {
    let reads = candidates.saturating_add(u64::from(seats) * 2);
    Weight::from_parts(2 * MILLISECOND + reads * 120_000_000, 8192 + reads * 2048)
}

pub(super) fn transaction(tx: &SignedTx) -> Weight {
    let mut time = 5 * MILLISECOND;
    let mut books = 0u64;
    let mut epoch_cost = Weight::zero();
    if let Action::Paid { fee, call } = &tx.action {
        if matches!(call, EconomicCall::Delegation(delegation::DelegationCall::Withdraw { .. }
            | delegation::DelegationCall::WithdrawAndSell { .. })) {
            // Reserve the due-window journal even if an earlier transaction in the
            // block changes the amount of work needed to redeem this position.
            epoch_cost = epochs::scheduler::EXIT_WEIGHT;
        }
        match fee {
            FeePayment::Book(_) => books += 1,
            // The position-funded exit quotes the funded book, redeems shares,
            // then executes the standard book fee charge with the same signed limits.
            FeePayment::StakedBook { .. } => books += 2,
            _ => {}
        }
        match call {
            EconomicCall::Market(
                market::MarketCall::PathPay { .. }
                | market::MarketCall::PathSend { .. }
                | market::MarketCall::Replace { .. },
            ) => books += 2,
            EconomicCall::Market(_) => books += 1,
            #[cfg(feature = "key-migration-wire")]
            EconomicCall::Custody(crate::migration::Call::Accept { asset, .. }) => {
                // The acceptance can inspect the epoch and clear an operator’s work records.
                epoch_cost = roster_call(asset).saturating_add(retirement(asset));
                #[cfg(feature = "subnet-start-v35")]
                {
                    // A designated owner handover checks the active coldkey binding of each UID.
                    let n = u64::from(epochs::load(asset).slots);
                    epoch_cost += Weight::from_parts(n * 280_000_000, n * 3_072);
                }
            }
            #[cfg(feature = "key-migration-wire")]
            EconomicCall::Custody(_) => {
                // Offering and canceling only address the subnet, its controller and one offer.
                epoch_cost = Weight::from_parts(32 * MILLISECOND, 128 * 1024);
            }
            EconomicCall::Delegation(
                delegation::DelegationCall::BuyAndStake { .. }
                | delegation::DelegationCall::WithdrawAndSell { .. },
            ) => {
                books += 1;
                time += 16 * MILLISECOND;
            }
            EconomicCall::Epoch(epochs::EpochCall::Settle { asset }) => epoch_cost = settlement(asset),
            #[cfg(feature = "serving-wire")]
            EconomicCall::Subnet(subnets::SubnetCall::SetSubnetOwnerHotkey { .. }) => {
                // Registration terms, the previous per-net update and epoch deadline.
                epoch_cost = Weight::from_parts(8 * MILLISECOND, 64 * 1024);
            }
            EconomicCall::Subnet(subnets::SubnetCall::Edit { id, rules: _rules, .. }) => {
                epoch_cost = settlement(id);
                #[cfg(feature = "serving-v36")]
                if !matches!(_rules.policy, subnets::Policy::Epoch { .. }) {
                    let n = u64::from(epochs::load(id).slots);
                    epoch_cost += Weight::from_parts((n + 1) * 250_000_000, (n + 1) * 4096);
                }
            }
            #[cfg(feature = "serving-wire")]
            EconomicCall::Subnet(subnets::SubnetCall::RegisterNetworkWithIdentity { .. }) => {
                epoch_cost = Weight::from_parts(84 * MILLISECOND, 208 * 1024);
            }
            #[cfg(feature = "serving-wire")]
            EconomicCall::Subnet(subnets::SubnetCall::SetSubnetIdentity { .. }) => {
                epoch_cost = Weight::from_parts(12 * MILLISECOND, 32 * 1024);
            }
            #[cfg(feature = "subnet-start-wire")]
            EconomicCall::Subnet(subnets::SubnetCall::RegisterNetwork { .. } | subnets::SubnetCall::RegisterNamedNetwork { .. }) => {
                // A fresh one-member roster plus registration and ownership records.
                epoch_cost = Weight::from_parts(80 * MILLISECOND, 192 * 1024);
            }
            #[cfg(feature = "subnet-start-wire")]
            EconomicCall::Subnet(subnets::SubnetCall::StartCall { netuid }) => {
                if let Some(asset) = subnets::Symbols::get(netuid) {
                    epoch_cost = roster_call(&asset);
                }
                epoch_cost += Weight::from_parts(8 * MILLISECOND, 16 * 1024);
            }
            EconomicCall::Subnet(subnets::SubnetCall::RegisterUid { id, .. }) => epoch_cost = registration(id, true),
            #[cfg(feature = "subnet-start-wire")]
            EconomicCall::Subnet(subnets::SubnetCall::BurnedRegister { netuid, .. }) => {
                if let Some(asset) = subnets::Symbols::get(netuid) {
                    epoch_cost = registration(&asset, true);
                }
                epoch_cost += Weight::from_parts(8 * MILLISECOND, 16 * 1024);
            }
            EconomicCall::Epoch(call @ (epochs::EpochCall::Enroll { .. } | epochs::EpochCall::AcceptHotkey { .. })) =>
                epoch_cost = registration(call.asset(), false),
            EconomicCall::Epoch(call @ (epochs::EpochCall::Resign { .. } | epochs::EpochCall::RetireHotkey { .. })) =>
                epoch_cost = roster_call(call.asset()).saturating_add(retirement(call.asset())),
            EconomicCall::Epoch(epochs::EpochCall::SetChildren { asset, children, .. }) => {
                epoch_cost = roster_call(asset).saturating_add(child_configuration(asset, children.len()));
            }
            EconomicCall::Epoch(epochs::EpochCall::SetChildTake { asset, .. }) => {
                epoch_cost = roster_call(asset).saturating_add(child_configuration(asset, 0));
            }
            EconomicCall::Epoch(call) => epoch_cost = roster_call(call.asset()).saturating_add(grading_extra(call)),
            EconomicCall::Subnet(subnets::SubnetCall::Leave { id, .. } | subnets::SubnetCall::Freeze { id, .. }) => {
                epoch_cost = roster_call(id)
            }
            EconomicCall::Delegation(_) | EconomicCall::RewardBuy(_) => {
                time += 16 * MILLISECOND
            }
            EconomicCall::Subnet(
                subnets::SubnetCall::OpenRound { .. }
                | subnets::SubnetCall::SubmitRound { .. }
                | subnets::SubnetCall::VoteRound { .. }
                | subnets::SubnetCall::CloseRound { .. },
            ) => time += 32 * MILLISECOND,
            #[cfg(feature = "key-migration-wire")]
            EconomicCall::Stake(staking::StakeCall::BondWithSigner { .. }) => {
                // One ML-DSA possession proof plus a read of the bounded elected exposures.
                epoch_cost += Weight::from_parts(30 * MILLISECOND, 1024 * 1024);
            }
            EconomicCall::Stake(
                staking::StakeCall::Report { .. } | staking::StakeCall::Rotate { .. },
            ) => time += 10 * MILLISECOND,
            EconomicCall::Subnet(_) | EconomicCall::Service(_) => time += 5 * MILLISECOND,
            _ => {}
        }
        #[cfg(feature = "serving-v36")]
        if let EconomicCall::Delegation(
            delegation::DelegationCall::Stake { asset, validator: target, .. }
            | delegation::DelegationCall::BuyAndStake { asset, validator: target, .. }
            | delegation::DelegationCall::Switch { asset, to: target, .. },
        ) = call {
            if !delegation::has_pool(asset, target) {
                // First funding checks the recipient in the bounded encoded roster.
                // It never hydrates the external Null scoring rows.
                let bytes = u64::from(epochs::load(asset).bytes);
                epoch_cost += Weight::from_parts(8 * MILLISECOND + bytes * 60_000, 32 * 1024 + bytes);
            }
        }
    }
    let base = Weight::from_parts(time + books * BOOK_REF_TIME, 32 * 1024 + books * BOOK_PROOF);
    #[cfg(feature = "staking-payee-v34")]
    let base = if matches!(&tx.action, Action::Bond { .. } | Action::Nominate { .. } | Action::Paid {
        call: EconomicCall::Stake(staking::StakeCall::SetPayee { .. } | staking::StakeCall::NominateWithPayee { .. }
            | staking::StakeCall::BondWithSigner { .. } | staking::StakeCall::UnbondSelf { .. }
            | staking::StakeCall::UnbondNomination { .. }), ..
    }) {
        // Changing any role or reward preference may read and rewrite a
        // 1,024-account directory (33 bytes per entry plus trie overhead).
        base.saturating_add(Weight::from_parts(2 * MILLISECOND, 40 * 1024))
    } else { base };
    #[cfg(feature = "stake-layout-v25")]
    let base = if matches!(tx.action, Action::Paid { call: EconomicCall::Delegation(_), .. }) {
        // A switch can update two positions. Holders can exit while the old map is drained.
        base.saturating_add(delegation::member_layout::access_weight(2))
    } else {
        base
    };
    #[cfg(feature = "instant-exit-v29")]
    let base = if matches!(tx.action, Action::Paid { call: EconomicCall::Stake(staking::StakeCall::UnbondSelf { .. }), .. }) && staking::instant::mining() {
        // At most two founding rosters, with 128 total (stash, bond) entries.
        base.saturating_add(Weight::from_parts(2 * MILLISECOND, 16 * 1024))
    } else if matches!(tx.action, Action::Paid { call: EconomicCall::Stake(staking::StakeCall::UnbondSelf { .. }), .. }) {
        // The slow path also reads one bounded signing-history ring. Each row
        // has up to 64 (stash, key) pairs plus its trie and header.
        let history = u64::from(staking::EVIDENCE_WINDOW);
        base.saturating_add(self_funding_work(transactions::NativeTotals::<Runtime>::get().candidates,
            Params::<Runtime>::get().seats))
            .saturating_add(Weight::from_parts(history * MILLISECOND, history * 6144))
    } else { base };
    base.saturating_add(epoch_cost)
}

fn base(stage: Stage, height: u32) -> Weight {
    let totals = transactions::NativeTotals::<Runtime>::get();
    let spec = Params::<Runtime>::get();
    let first = FirstElection::<Runtime>::get();
    let minimum = BootstrapHeight::<Runtime>::get();
    let candidates = totals.candidates;
    let positions = candidates.saturating_add(totals.nominators);
    let mut time = MILLISECOND;
    let mut proof = 4096u64;
    #[cfg(feature = "serving-v36")]
    {
        // One cursor read on every block; an upgrade additionally mirrors up to
        // eight historical ticker, registration-height and identity records.
        // Include the bounded subnet policy, settlement and both identity keys.
        proof += 2 * 4096;
        if crate::subtensor_compat::backfill_pending() {
            time += 24 * MILLISECOND;
            proof += 8 * 96 * 1024;
        }
    }
    let election_possible = match stage {
        Stage::Pow(_) => match first {
            None => height >= minimum,
            Some(first) => {
                first.checked_add(spec.snapshot_height.saturating_sub(minimum)) == Some(height)
            }
        },
        Stage::Pos => {
            #[cfg(feature = "aligned-slots-v33")]
            {
                // Schedule state read/write plus the terminal timestamp read at handoff.
                time += MILLISECOND;
                proof += 2 * 4096;
            }
            let work = maintenance(delegation::deferred::has_ready(), subnets::index_pending(),
                                   reward_buy::due(height));
            #[cfg(feature = "stake-layout-v25")]
            let work = work
                .saturating_add(delegation::member_layout::step_weight())
                .saturating_add(delegation::member_layout::access_weight(
                    if delegation::deferred::has_ready() { delegation::deferred::RELEASES_PER_BLOCK as u64 } else { 0 },
                ));
            time += work.ref_time();
            proof += work.proof_size();
            // Self-bonds and nominations can be withdrawn while outgoing
            // backing remains productive until the next successful election.
            let elected = transactions::RewardAccounts::<Runtime>::get()
                .max(participation::outgoing_count(height));
            // With a full proof, every elected allocation is processed. One
            // owner may self-bond and also allocate across MAX_NOMINEES seats.
            // Dense 1,024-owner/16-seat first enqueues exceeded the sparse budget.
            #[cfg(feature = "staking-payee-v34")]
            {
                // One bounded directory read replaces lookup per owner; bucket totals
                // are updated once per block. Compared with a free payout a nomination
                // row adds at most 16 targets, and a dual-role owner adds a second row.
                time += 2 * MILLISECOND;
                let dual = elected.min((positions + MAX_BLOCK_TRANSACTIONS as u64) / 2);
                proof += 36 * 1024 + elected * 544 + dual * 2048;
            }
            let extra_seats = u64::from(spec.seats.saturating_sub(1)).min(MAX_NOMINEES as u64);
            let per_owner = 350_000_000 + extra_seats * 20_000_000;
            time = time.saturating_add(elected.saturating_mul(per_owner));
            proof = proof.saturating_add(elected.saturating_mul(2048));
            terminal_height(&spec)
                .and_then(|end| height.checked_sub(end))
                .is_some_and(|offset| offset % staking::SESSION_LENGTH == 0)
        }
    };
    if election_possible {
        // A block can submit at most one newly funded position per SignedTx.
        let max_positions = positions.saturating_add(MAX_BLOCK_TRANSACTIONS as u64);
        // A 64-seat founding election on 1,024 funded positions, each nominator
        // approving 16 candidates, took up to 459 ms in the compiled guest.
        // Budget the full voter scan even when the outgoing set is tiny.
        let scheduled_per_position = 120_000_000u64 + u64::from(spec.seats) * 8_000_000;
        time = time.saturating_add(max_positions.saturating_mul(scheduled_per_position));
        // The targets alone can occupy 512 bytes, before the funded balance,
        // map key and trie branches. Size for distinct nomination rows.
        proof = proof.saturating_add(max_positions.saturating_mul(2_048));
    }
    let weight = Weight::from_parts(time, proof);
    #[cfg(feature = "instant-exit-v29")]
    if election_possible || (matches!(stage, Stage::Pos) && staking::session().is_none()) {
        // New candidates in this same block can enter a reserve scan.
        return weight.saturating_add(self_funding_work(candidates.saturating_add(MAX_BLOCK_TRANSACTIONS as u64), spec.seats));
    }
    weight
}

fn maintenance(exits: bool, index: bool, purchases: bool) -> Weight {
    let mut work = Weight::zero();
    if exits {
        work += epochs::scheduler::EXIT_WEIGHT
            .saturating_mul(delegation::deferred::RELEASES_PER_BLOCK as u64);
    }
    if index {
        work += Weight::from_parts(16 * MILLISECOND, 32 * 1024);
    }
    if purchases {
        work += Weight::from_parts(BOOK_REF_TIME, BOOK_PROOF);
    }
    work
}

fn available(base: Weight, purchase_due: bool, _height: u32) -> Weight {
    // Leave room for ordinary transactions, the deadline index probes and the
    // configured committee's largest certificate. The same choice is available
    // to the pool at the parent head before next-block votes are known.
    let signers = u64::from(Params::<Runtime>::get().seats);
    // A due reward purchase shares 32 ms of ordinary headroom with its
    // enlarged book reservation. Even at full staking participation, the
    // remaining 68 ms covers a native transfer plus a direct alpha withdrawal.
    let ordinary_ms = if purchase_due { 68 } else { 100 };
    let reserved = Weight::from_parts(
        // FRAME adds encoded extrinsic length to the declared proof weight.
        // Leave space for both that wire certificate and its verification.
        (ordinary_ms + 10 * signers) * MILLISECOND, (128 + 12 * signers) * 1024,
    );
    #[cfg(feature = "instant-exit-v29")]
    let reserved = if staking::session().is_some_and(|s|
        _height.checked_sub(s.first_pos).is_some_and(|h| h % staking::SESSION_LENGTH == staking::SESSION_LENGTH / 2)
    ) {
        // Leave an inclusion opportunity even when old reward exposures, the
        // new candidate population and subnet work all peak together. Other
        // ordinary blocks retain full capacity for an indivisible subnet job.
        let candidates = transactions::NativeTotals::<Runtime>::get().candidates
            .saturating_add(MAX_BLOCK_TRANSACTIONS as u64);
        let history = u64::from(staking::EVIDENCE_WINDOW);
        reserved.saturating_add(self_funding_work(candidates, signers as u16))
            .saturating_add(Weight::from_parts(history * MILLISECOND, history * 6144))
    } else { reserved };
    let budget = BLOCK_LIMIT.saturating_sub(base).saturating_sub(reserved);
    budget.min(epochs::scheduler::MAX_BUDGET)
}

pub(crate) fn epoch_plan(height: u32) -> epochs::scheduler::Plan {
    epochs::scheduler::plan(height, available(base(Stage::Pos, height), reward_buy::due(height), height))
}

pub(super) fn stage(stage: Stage) -> Weight {
    let height = System::block_number();
    let core = base(stage, height);
    if stage == Stage::Pos {
        return core.saturating_add(epochs::scheduler::plan(height, available(core, reward_buy::due(height), height)).weight);
    }
    core
}

/// Covers ML-DSA commit verification and the in-body key/signature bytes.
pub(super) fn signed_stage(votes: usize) -> Weight {
    stage(Stage::Pos).saturating_add(Weight::from_parts(
        10 * MILLISECOND * votes as u64,
        6 * 1024 * votes as u64,
    ))
}

#[cfg(test)]
#[test]
fn busiest_ordinary_staking_block_reserves_the_whole_epoch_budget() {
    sp_io::TestExternalities::default().execute_with(|| {
        Params::<Runtime>::put(Genesis { seats: MAX_SEATS, ..Genesis::default() });
        let funded = crate::accounting::MAX_FUNDED_POSITIONS;
        transactions::NativeTotals::<Runtime>::put(NativeHoldings {
            candidates: u64::from(MAX_SEATS), nominators: funded - u64::from(MAX_SEATS),
            ..Default::default()
        });
        transactions::RewardAccounts::<Runtime>::put(funded);
        // Model an established staking session with no founding gate due.
        staking::turnover(&Params::<Runtime>::get(), 1).unwrap();
        // This empty fixture already charges the initial index scan in base().
        // Add precisely the other two jobs that a busy production block can owe.
        assert!(subnets::index_pending());
        assert!(!delegation::deferred::has_ready() && !reward_buy::due(1));
        #[cfg(feature = "staking-payee-v34")]
        for index in 0..funded {
            let owner = sp_io::hashing::blake2_256(&index.to_le_bytes());
            if index < u64::from(MAX_SEATS) {
                Bonds::<Runtime>::insert(owner, 1);
            } else {
                let target = sp_io::hashing::blake2_256(&0u64.to_le_bytes());
                Nominees::<Runtime>::insert(owner, (1u64, vec![target]));
            }
            staking::payee::set(&owner, staking::payee::Destination::Staked).unwrap();
        }
        let busy = base(Stage::Pos, 1).saturating_add(maintenance(true, false, true));
        #[cfg(feature = "stake-layout-v25")]
        let busy = busy.saturating_add(delegation::member_layout::access_weight(
            delegation::deferred::RELEASES_PER_BLOCK as u64,
        ));
        let epoch = available(busy,true,1);
        assert_eq!(epoch, epochs::scheduler::MAX_BUDGET);
        let signer=silt_consensus::Signer::from_seed(&[8;32]);
        let signed_weight=|action| {
            let auth=signer.sign_action(&[7;32], &(0u64,&action).encode());
            let tx=SignedTx {nonce:0,action,auth};
            let weight=transaction(&tx);
            let bytes=transaction_extrinsic(tx).encode().len() as u64;
            weight.saturating_add_proof_size(bytes)
        };
        let transfer=signed_weight(Action::Transfer {to:[1;32],amount:1});
        let withdraw=signed_weight(Action::Paid {fee:FeePayment::Native,
            call:EconomicCall::Delegation(delegation::DelegationCall::Withdraw {
                asset:b"ALPHA".to_vec().try_into().unwrap(),validator:[1;32],amount:None})});
        let seats=u64::from(MAX_SEATS);
        let certificate=Weight::from_parts(10*seats*MILLISECOND,(12*seats+1)*1024);
        use frame_support::dispatch::DispatchClass;
        let limits=SdkBlockWeights::get();
        let overhead=limits.base_block + limits.get(DispatchClass::Mandatory).base_extrinsic
                     + limits.get(DispatchClass::Normal).base_extrinsic.saturating_mul(2);
        assert!((busy+epoch+certificate+overhead+transfer+withdraw).all_lte(BLOCK_LIMIT));
    });
}

#[cfg(all(test, feature = "instant-exit-v29"))]
#[test]
fn ordinary_block_can_include_a_self_exit_with_maximum_pending_subnet_work() {
    sp_io::TestExternalities::default().execute_with(|| {
        let spec = Genesis { seats: MAX_SEATS, ..Genesis::default() };
        Params::<Runtime>::put(&spec);
        staking::turnover(&spec, 1).unwrap();
        let signer = silt_consensus::Signer::from_seed(&[4; 32]);
        let action = Action::Paid {
            fee: FeePayment::Native,
            call: EconomicCall::Stake(staking::StakeCall::UnbondSelf { amount: 1 })
        };
        let auth = signer.sign_action(&[3; 32], &(0u64,&action).encode());
        let tx = SignedTx { nonce: 0, action, auth };
        let funded = crate::accounting::MAX_FUNDED_POSITIONS;
        let seats = u64::from(MAX_SEATS);
        use frame_support::dispatch::DispatchClass;
        let limits = SdkBlockWeights::get();
        let overhead = limits.base_block + limits.get(DispatchClass::Mandatory).base_extrinsic
            + limits.get(DispatchClass::Normal).base_extrinsic;
        let certificate = Weight::from_parts(10 * seats * MILLISECOND, (12 * seats + 1) * 1024);
        for candidates in [seats, funded/2, funded] {
            transactions::NativeTotals::<Runtime>::put(NativeHoldings {
                candidates, nominators: funded - candidates, ..Default::default()
            });
            // The outgoing epoch can still contain the maximum number of
            // owners while a different mix has funded the next election.
            transactions::RewardAccounts::<Runtime>::put(funded);
            let height = 1 + staking::SESSION_LENGTH / 2;
            let busy = base(Stage::Pos, height) + maintenance(true, false, true)
                + delegation::member_layout::access_weight(delegation::deferred::RELEASES_PER_BLOCK as u64);
            let epoch = available(busy, true, height);
            assert_eq!(available(busy, true, height + 1), epochs::scheduler::MAX_BUDGET);
            let exit = transaction(&tx).saturating_add_proof_size(transaction_extrinsic(tx.clone()).encode().len() as u64);
            assert!((busy + epoch + certificate + overhead + exit).all_lte(BLOCK_LIMIT),
                "v29 self exit at {candidates} candidates: busy={busy:?} epoch={epoch:?} exit={exit:?}");
        }
    });
}
