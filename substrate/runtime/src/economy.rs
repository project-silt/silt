//! Economic transactions secure their exact fee before business execution.
//! A chargeable dispatch failure rolls back business writes but consumes the nonce.
use crate::{
    add_balance, basic_action, debit_free, market, services, subnets, Account, Action, Genesis,
    Runtime, SignedTx, TerminalPow,
};
use alloc::{string::String, vec::Vec};
use codec::{Decode, DecodeWithMemTracking, Encode};
use frame_support::{pallet_prelude::*, storage::transactional::with_transaction_opaque_err};
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};
use sp_runtime::TransactionOutcome;

const HISTORICAL_BASE_FEE: u64 = 1_000_000;
#[cfg(not(feature = "private-fee-v38"))]
pub const BASE_FEE: u64 = HISTORICAL_BASE_FEE;
#[cfg(feature = "private-fee-v38")]
pub const BASE_FEE: u64 = 100_000;
#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum FeePayment {
    Native,
    Book(market::BookFee),
    Service,
    Grant {
        sponsor: Account,
    },
    /// The signed withdrawal returns its net amount after this funded bid sale.
    StakedBook {
        validator: Account,
        limits: market::BookFee,
    },
}
#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum EconomicCall {
    Subnet(subnets::SubnetCall),
    Market(market::MarketCall),
    Service(services::ServiceCall),
    Transfer {
        to: Account,
        amount: u64,
    },
    Grant {
        worker: Account,
        nonce: u64,
        call_hash: [u8; 32],
        expires: u32,
    },
    Revoke {
        worker: Account,
        nonce: u64,
    },
    Stake(crate::staking::StakeCall),
    Delegation(crate::delegation::DelegationCall),
    Epoch(crate::epochs::EpochCall),
    RewardBuy(crate::reward_buy::RewardBuyCall),
    #[cfg(feature = "key-migration-wire")]
    Custody(crate::migration::Call),
    #[cfg(any(feature = "private-scp-v39", feature = "scp-rewards-wire"))]
    #[codec(index = 11)]
    BondScpParticipation,
    #[cfg(feature = "private-scp-v45")]
    #[codec(index = 12)]
    ScheduleScpVotingKey { activate_at: u32, possession: silt_consensus::Vote },
}

impl EconomicCall {
    fn requires_sdk11(&self) -> bool {
        use market::MarketCall;
        use subnets::{Policy, Rules, SubnetCall};
        matches!(
            self,
            Self::Delegation(_)
                | Self::Epoch(_)
                | Self::Subnet(SubnetCall::RegisterUid { .. })
                | Self::RewardBuy(_)
                | Self::Subnet(
                    SubnetCall::Register {
                        rules: Rules {
                            policy: Policy::Epoch { .. },
                            ..
                        },
                        ..
                    } | SubnetCall::Edit {
                        rules: Rules {
                            policy: Policy::Epoch { .. },
                            ..
                        },
                        ..
                    }
                )
                | Self::Market(
                    MarketCall::PassiveSell { .. }
                        | MarketCall::PassiveBuy { .. }
                        | MarketCall::Replace { .. }
                        | MarketCall::Immediate { .. }
                        | MarketCall::PathSend { .. }
                )
        )
    }
}
#[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Serialize,
)]
pub struct Receipt {
    pub tx: [u8; 32],
    pub account: Account,
    pub nonce: u64,
    pub fee: u64,
    pub asset_sold: u64,
    pub native_change: u64,
    pub error: Option<BoundedVec<u8, ConstU32<192>>>,
}
#[frame_support::storage_alias(verbatim)]
type Recent = StorageValue<SiltEconomy, BoundedVec<Receipt, ConstU32<64>>, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type Grants = StorageMap<SiltEconomy, Blake2_128Concat, (Account, Account, u64), ([u8; 32], u32)>;
// A cold v37 grant has only its original Grants row and reserved the historical fee.
// Preserve that wire format. Record the exact reservation alongside every new grant.
#[cfg(feature = "private-fee-v38")]
#[frame_support::storage_alias(verbatim)]
type GrantReserves = StorageMap<SiltEconomy, Blake2_128Concat, (Account, Account, u64), u64>;
#[frame_support::storage_alias(verbatim)]
type GrantEscrow = StorageValue<SiltEconomy, u64, ValueQuery>;

pub fn begin_block() {
    Recent::kill();
}
pub fn receipts() -> Vec<Receipt> {
    Recent::get().into_inner()
}
pub fn sponsor_escrow() -> u64 {
    GrantEscrow::get()
}
pub fn grant_terms(sponsor: Account, worker: Account, nonce: u64) -> Option<([u8; 32], u32)> {
    Grants::get((sponsor, worker, nonce))
}
pub fn call_hash(call: &EconomicCall) -> [u8; 32] {
    sp_io::hashing::blake2_256(&call.encode())
}
pub fn grant_deadline(
    sponsor: &Account,
    actor: &Account,
    nonce: u64,
    call: &EconomicCall,
    height: u32,
) -> Result<u32, String> {
    let (hash, expires) = Grants::get((*sponsor, *actor, nonce)).ok_or("missing fee grant")?;
    if height > expires || hash != call_hash(call) {
        return Err("fee grant does not authorize this call".into());
    }
    Ok(expires)
}
pub fn tx_id(tx: &SignedTx) -> [u8; 32] {
    sp_io::hashing::blake2_256(&tx.encode())
}
fn atomic<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    with_transaction_opaque_err(|| match f() {
        Ok(v) => TransactionOutcome::Commit(Ok(v)),
        Err(e) => TransactionOutcome::Rollback(Err(e)),
    })
    .map_err(|_| "unable to open economic transaction")?
}

fn consume_grant(sponsor: &Account, worker: &Account, nonce: u64) -> Result<u64, String> {
    let key = (*sponsor, *worker, nonce);
    Grants::take(key).ok_or("unknown fee grant")?;
    #[cfg(feature = "private-fee-v38")]
    let reserved = GrantReserves::take(key).unwrap_or(HISTORICAL_BASE_FEE);
    #[cfg(not(feature = "private-fee-v38"))]
    let reserved = BASE_FEE;
    GrantEscrow::try_mutate(|n| {
        *n = n.checked_sub(reserved).ok_or("fee grant custody mismatch")?;
        Ok(reserved)
    })
}
fn dispatch(
    genesis: &[u8; 32],
    spec: &Genesis,
    height: u32,
    actor: &Account,
    call: &EconomicCall,
    sponsored: bool,
) -> Result<(), String> {
    match call {
        #[cfg(feature = "key-migration-wire")]
        EconomicCall::Custody(c) => crate::migration::dispatch(actor, height, c),
        #[cfg(feature = "private-scp-v39")]
        EconomicCall::BondScpParticipation => crate::sdk::scp::bond(actor, height),
        #[cfg(all(feature = "scp-rewards-wire", not(feature = "private-scp-v39")))]
        EconomicCall::BondScpParticipation => Err("SCP participation requires an active SCP chain".into()),
        #[cfg(feature = "private-scp-v45")]
        EconomicCall::ScheduleScpVotingKey { activate_at, possession } =>
            crate::sdk::scp::bonded::rotation::schedule(actor, height, *activate_at, possession),
        EconomicCall::Delegation(c) => crate::delegation::dispatch(actor, height, c),
        EconomicCall::Epoch(c) => crate::epochs::dispatch(actor, height, c),
        EconomicCall::RewardBuy(c) => crate::reward_buy::dispatch(actor, height, c),
        EconomicCall::Stake(c) if crate::SessionsEnabled::<Runtime>::get() => {
            crate::staking::dispatch(genesis, spec, height, actor, c)
        }
        EconomicCall::Stake(_) => Err("staking changes require a session-enabled chain".into()),
        EconomicCall::Subnet(c) => subnets::dispatch(actor, genesis, height, c),
        EconomicCall::Market(c) => market::dispatch(actor, height, c),
        EconomicCall::Service(c) => services::dispatch(actor, genesis, height, c, sponsored),
        EconomicCall::Transfer { to, amount } => basic_action(
            spec,
            actor,
            &Action::Transfer {
                to: *to,
                amount: *amount,
            },
        ),
        EconomicCall::Grant {
            worker,
            nonce,
            call_hash,
            expires,
        } => {
            let key = (*actor, *worker, *nonce);
            if height > *expires
                || *nonce < crate::NextNonce::<Runtime>::get(worker)
                || Grants::contains_key(key)
            {
                return Err("invalid fee grant".into());
            }
            debit_free(actor, BASE_FEE)?;
            GrantEscrow::try_mutate(|n| {
                *n = n.checked_add(BASE_FEE).ok_or("fee grant overflow")?;
                Ok::<_, String>(())
            })?;
            Grants::insert(key, (*call_hash, *expires));
            #[cfg(feature = "private-fee-v38")]
            GrantReserves::insert(key, BASE_FEE);
            Ok(())
        }
        EconomicCall::Revoke { worker, nonce } => {
            let reserved = consume_grant(actor, worker, *nonce)?;
            add_balance(actor, reserved)
        }
    }
}

pub(super) fn execute_signed(
    genesis: &[u8; 32],
    spec: &Genesis,
    height: u32,
    actor: &Account,
    tx: &SignedTx,
) -> Result<(u64, bool), String> {
    let mut sold = 0;
    let mut change = 0;
    if let Action::Paid { fee, call } = &tx.action {
        // Outdated validator software can reject a score before spending a
        // balance, consuming a fee grant, or crossing the alpha order book.
        if let EconomicCall::Epoch(grade) = call {
            crate::epochs::weights_version::check(grade)?;
            crate::epochs::timed_grades::check_open(grade)?;
        }
        if (call.requires_sdk11() || matches!(fee, FeePayment::StakedBook { .. }))
            && !crate::sdk_economy()
        {
            return Err("this call requires the SDK subnet staking runtime".into());
        }
    }
    if let Action::Paid {
        call: EconomicCall::Subnet(call),
        ..
    } = &tx.action
    {
        if call.requires_parallel_work() && !subnets::parallel_work_enabled() {
            return Err("parallel work is unavailable on this chain".into());
        }
    }
    let result = match &tx.action {
        Action::Paid { fee, call } => {
            #[cfg(feature = "instant-exit-v29")]
            let early_exit = crate::staking::instant::mining() && crate::staking::instant::mining_call(&tx.action);
            #[cfg(not(feature = "instant-exit-v29"))]
            let early_exit = false;
            #[cfg(feature = "private-scp-v39")]
            let early_exit = early_exit || (crate::sdk::scp::active() && matches!(call, EconomicCall::BondScpParticipation) && matches!(fee, FeePayment::Native));
            if !TerminalPow::<Runtime>::exists() && !early_exit {
                return Err("subnet economy opens after the first finalized PoS block".into());
            }
            match fee {
                FeePayment::StakedBook { validator, limits } => {
                    let EconomicCall::Delegation(withdrawal) = call else {
                        return Err("staked book fees require a subnet stake withdrawal".into());
                    };
                    let quote = atomic(|| {
                        crate::delegation::withdraw_with_staked_fee(
                            actor, height, withdrawal, validator, limits, BASE_FEE,
                        )
                    })?;
                    sold = quote.tokens_sold;
                    change = quote.native_change;
                    Ok(())
                }
                FeePayment::Service => {
                    if !matches!(
                        call,
                        EconomicCall::Service(
                            services::ServiceCall::Buy { .. }
                                | services::ServiceCall::Refund { .. }
                        )
                    ) {
                        return Err("service sponsorship unavailable for this call".into());
                    }
                    // Never spend a provider's budget on an invalid order or refund.
                    atomic(|| dispatch(genesis, spec, height, actor, call, true))?;
                    Ok(())
                }
                _ => {
                    match fee {
                        FeePayment::Native => debit_free(actor, BASE_FEE)?,
                        FeePayment::Book(limits) => {
                            let q = market::charge_book_fee(actor, height, limits, BASE_FEE)?;
                            sold = q.tokens_sold;
                            change = q.native_change;
                        }
                        FeePayment::Grant { sponsor } => {
                            grant_deadline(sponsor, actor, tx.nonce, call, height)?;
                            let reserved = consume_grant(sponsor, actor, tx.nonce)?;
                            let change = reserved.checked_sub(BASE_FEE).ok_or("fee grant is underfunded")?;
                            if change > 0 {
                                add_balance(sponsor, change)?;
                            }
                        }
                        FeePayment::Service | FeePayment::StakedBook { .. } => unreachable!(),
                    }
                    atomic(|| dispatch(genesis, spec, height, actor, call, false))
                }
            }
        }
        simple => {
            debit_free(actor, BASE_FEE)?;
            atomic(|| basic_action(spec, actor, simple))
        }
    };
    let succeeded = result.is_ok();
    let failure = result
        .err()
        .map(|e| BoundedVec::truncate_from(e.into_bytes()));
    let receipt = Receipt {
        tx: tx_id(tx),
        account: *actor,
        nonce: tx.nonce,
        fee: BASE_FEE,
        asset_sold: sold,
        native_change: change,
        error: failure,
    };
    #[cfg(feature = "sdk")]
    if crate::sdk::transactions::Enabled::<Runtime>::get() {
        crate::sdk::transactions::Pallet::<Runtime>::deposit_event(
            crate::sdk::transactions::Event::TransactionSettled {
                receipt: receipt.clone(),
            },
        );
    }
    Recent::try_mutate(|rows| {
        rows.try_push(receipt)
            .map_err(|_| "too many transaction receipts")
    })?;
    Ok((BASE_FEE, succeeded))
}

#[derive(Serialize)]
pub struct SubnetView {
    pub id: subnets::AssetId,
    pub subnet: subnets::Subnet,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<subnets::Round>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_round: Option<subnets::RoundSettlement>,
    pub balances: Vec<(Account, u64)>,
    pub book: market::Book,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partial_book: Option<market::BookDepth>,
    pub service_escrow: u64,
}
#[derive(Serialize)]
pub struct Snapshot {
    pub height: u32,
    pub next_registration: Option<u64>,
    pub fee: u64,
    pub subnets: Vec<SubnetView>,
    pub offers: Vec<(services::Id, services::Offer)>,
    pub purchases: Vec<(services::Id, services::Purchase)>,
    pub receipts: Vec<Receipt>,
}
pub fn snapshot() -> Result<Snapshot, String> {
    let height = crate::System::block_number();
    let subnets = subnets::entries()
        .map(|(id, subnet)| {
            let (book, partial_book) = market::snapshot_book(&id)?;
            Ok(SubnetView {
                round: subnets::round(&id),
                last_round: subnets::last_round(&id),
                book,
                partial_book,
                balances: subnets::balances(&id),
                service_escrow: services::token_escrow(&id),
                id,
                subnet,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Snapshot {
        height,
        next_registration: height
            .checked_add(1)
            .and_then(|h| subnets::registration_price(h).ok()),
        fee: BASE_FEE,
        subnets,
        offers: services::offers(),
        purchases: services::orders(),
        receipts: receipts(),
    })
}

#[cfg(all(test, feature = "private-fee-v38"))]
mod private_fee_tests;
