//! Opt-in purchases use only an owner's newly credited native chain staking payout.
//! One due account can cross one funded ask book per PoS block. The FIFO contains
//! only funded plans; cancellation unlinks immediately and requires no later cleanup.
use crate::{add_balance, market, subnets, subnets::AssetId, Account};
use alloc::string::String;
use codec::{Decode, DecodeWithMemTracking, Encode};
use frame_support::{
    pallet_prelude::{Blake2_128Concat, OptionQuery, ValueQuery},
    storage::transactional::with_transaction_opaque_err,
};
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};
use sp_runtime::TransactionOutcome;

type Result<T> = core::result::Result<T, String>;
pub const DAY_BLOCKS: u32 = 28_800;
/// The accelerated profile is a separate Wasm artifact selected at genesis.
pub const INTERVAL_BLOCKS: u32 = if cfg!(feature = "localnet-reward-buy") {
    12
} else {
    DAY_BLOCKS
};
const BASIS: u64 = 10_000;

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
pub enum RewardBuyCall {
    Configure {
        asset: AssetId,
        bps: u16,
        max_price: u64,
        max_spend: u64,
    },
    Cancel,
    #[cfg(feature = "scp-rewards-wire")]
    ConfigureAttendance { asset: AssetId, bps: u16, max_price: u64, max_spend: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Execution {
    pub height: u32,
    pub spent: u64,
    pub bought: u64,
    pub refunded: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Plan {
    pub asset: AssetId,
    pub bps: u16,
    /// SILT grains per market lot.
    pub max_price: u64,
    /// Maximum SILT grains reserved per execution.
    pub max_spend: u64,
    pub pending: u64,
    /// Fraction of one SILT grain, in ten-thousandths. No funds are held for this.
    pub carry: u16,
    pub next_execution: Option<u32>,
    pub last: Option<Execution>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, TypeInfo)]
struct Link {
    previous: Option<Account>,
    next: Option<Account>,
}

#[frame_support::storage_alias(verbatim)]
type Plans = StorageMap<SiltRewardBuy, Blake2_128Concat, Account, Plan, OptionQuery>;
#[frame_support::storage_alias(verbatim)]
type Escrow = StorageValue<SiltRewardBuy, u64, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type Queue = StorageMap<SiltRewardBuy, Blake2_128Concat, Account, Link, OptionQuery>;
#[frame_support::storage_alias(verbatim)]
type Head = StorageValue<SiltRewardBuy, Account, OptionQuery>;
#[frame_support::storage_alias(verbatim)]
type Tail = StorageValue<SiltRewardBuy, Account, OptionQuery>;

#[cfg(feature = "private-scp-v41")]
#[frame_support::storage_alias(verbatim)]
type AttendancePlans = StorageMap<SiltRewardBuy, Blake2_128Concat, Account, (), OptionQuery>;

#[cfg(feature = "private-scp-v41")]
pub(crate) fn uses_attendance(owner: &Account) -> bool {
    AttendancePlans::contains_key(owner)
}

pub fn plan(owner: &Account) -> Option<Plan> {
    Plans::get(owner)
}
pub fn native_escrow() -> u64 {
    Escrow::get()
}
pub fn due(height: u32) -> bool {
    Head::get()
        .and_then(Plans::get)
        .and_then(|p| p.next_execution)
        .is_some_and(|h| h <= height)
}

fn atomic<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    with_transaction_opaque_err(|| match f() {
        Ok(result) => TransactionOutcome::Commit(Ok(result)),
        Err(error) => TransactionOutcome::Rollback(Err(error)),
    })
    .map_err(|_| "could not open staking reward purchase transaction")?
}

fn enqueue(owner: &Account) -> Result<()> {
    let previous = Tail::get();
    if let Some(previous) = previous {
        Queue::try_mutate(previous, |link| -> Result<()> {
            link.as_mut().ok_or("missing reward purchase tail")?.next = Some(*owner);
            Ok(())
        })?;
    } else {
        Head::put(owner);
    }
    Queue::insert(
        owner,
        Link {
            previous,
            next: None,
        },
    );
    Tail::put(owner);
    Ok(())
}

fn unlink(owner: &Account) -> Result<()> {
    let link = Queue::take(owner).ok_or("missing queued reward purchase")?;
    if let Some(previous) = link.previous {
        Queue::try_mutate(previous, |row| -> Result<()> {
            row.as_mut().ok_or("missing previous reward purchase")?.next = link.next;
            Ok(())
        })?;
    } else {
        Head::set(link.next);
    }
    if let Some(next) = link.next {
        Queue::try_mutate(next, |row| -> Result<()> {
            row.as_mut().ok_or("missing next reward purchase")?.previous = link.previous;
            Ok(())
        })?;
    } else {
        Tail::set(link.previous);
    }
    Ok(())
}

fn release(owner: &Account, plan: &mut Plan) -> Result<u64> {
    if plan.next_execution.take().is_none() {
        return Ok(0);
    }
    unlink(owner)?;
    let pending = core::mem::take(&mut plan.pending);
    Escrow::put(
        native_escrow()
            .checked_sub(pending)
            .ok_or("staking reward escrow underflow")?,
    );
    add_balance(owner, pending)?;
    Ok(pending)
}

pub fn dispatch(owner: &Account, _height: u32, call: &RewardBuyCall) -> Result<()> {
    atomic(|| {
        #[cfg(feature = "scp-rewards-wire")]
        let attendance = matches!(call, RewardBuyCall::ConfigureAttendance { .. });
        #[cfg(feature = "private-scp-v41")]
        {
            if !matches!(call, RewardBuyCall::Cancel) && attendance != crate::sdk::scp::active() {
                return Err("purchase plan reward source does not match consensus".into());
            }
            if attendance { AttendancePlans::insert(owner, ()); } else { AttendancePlans::remove(owner); }
        }
        #[cfg(all(feature = "scp-rewards-wire", not(feature = "private-scp-v41")))]
        if attendance { return Err("attendance purchases require SCP v41".into()); }
        let previous = Plans::take(owner);
        if let Some(mut previous) = previous {
            release(owner, &mut previous)?;
        } else if matches!(call, RewardBuyCall::Cancel) {
            return Err("no staking reward purchase plan".into());
        }
        let terms = match call {
            RewardBuyCall::Configure { asset, bps, max_price, max_spend } => Some((asset,bps,max_price,max_spend)),
            #[cfg(feature = "scp-rewards-wire")]
            RewardBuyCall::ConfigureAttendance { asset, bps, max_price, max_spend } => Some((asset,bps,max_price,max_spend)),
            RewardBuyCall::Cancel => None,
        };
        if let Some((asset,bps,max_price,max_spend)) = terms {
            subnets::lot_size(asset)?;
            if *bps == 0 || u64::from(*bps) > BASIS || *max_price == 0 || *max_spend == 0 {
                return Err("reward purchase needs 1 to 10000 basis points and positive price and spending limits".into());
            }
            Plans::insert(
                owner,
                Plan {
                    asset: asset.clone(),
                    bps: *bps,
                    max_price: *max_price,
                    max_spend: *max_spend,
                    pending: 0,
                    carry: 0,
                    next_execution: None,
                    last: None,
                },
            );
        }
        Ok(())
    })
}

/// Called only from the PoS elected-exposure payout, inside block execution's
/// storage transaction. Existing wallet balances, transfers and PoW rewards never enter here.
pub(crate) fn reserve_purchase(owner: &Account, payout: u64, height: u32) -> Result<u64> {
    let Some(mut plan) = Plans::get(owner) else {
        return Ok(payout);
    };
    let scaled = u128::from(payout) * u128::from(plan.bps) + u128::from(plan.carry);
    let whole = (scaled / u128::from(BASIS)) as u64;
    let carry = (scaled % u128::from(BASIS)) as u16;
    let reserve = whole.min(plan.max_spend - plan.pending);
    if reserve == 0 && carry == plan.carry {
        return Ok(payout);
    }
    if reserve > 0 {
        if plan.next_execution.is_none() {
            let Some(due) = height.checked_add(INTERVAL_BLOCKS - 1) else {
                // There is no representable future settlement period.
                return Ok(payout);
            };
            enqueue(owner)?;
            plan.next_execution = Some(due);
        }
        Escrow::put(
            native_escrow()
                .checked_add(reserve)
                .ok_or("staking reward escrow overflow")?,
        );
        plan.pending += reserve;
    }
    plan.carry = carry;
    Plans::insert(owner, plan);
    Ok(payout - reserve)
}

#[cfg(any(test, not(feature = "staking-payee-v34")))]
pub fn credit_staking_reward(owner: &Account, payout: u64, height: u32) -> Result<()> {
    let liquid = reserve_purchase(owner, payout, height)?;
    #[cfg(feature = "staking-payee-v34")]
    {
        let mut batch = crate::staking::payee::Payout::new();
        batch.credit(owner, liquid)?;
        batch.finish()
    }
    #[cfg(not(feature = "staking-payee-v34"))]
    add_balance(owner, liquid)
}

/// If several owners are due together they execute in FIFO order over successive
/// blocks. An empty book refunds the reserved amount, leaving the opt-in active.
pub fn on_block(height: u32) -> Result<()> {
    let Some(owner) = Head::get() else {
        return Ok(());
    };
    let mut plan = Plans::get(owner).ok_or("missing queued purchase plan")?;
    if height
        < plan
            .next_execution
            .ok_or("queued purchase has no execution height")?
    {
        return Ok(());
    }
    atomic(|| {
        let pending = release(&owner, &mut plan)?;
        let (spent, bought) =
            market::buy_with_budget(&owner, &plan.asset, plan.max_price, pending)?;
        plan.last = Some(Execution {
            height,
            spent,
            bought,
            refunded: pending - spent,
        });
        Plans::insert(owner, plan);
        Ok(())
    })
}

#[cfg(test)]
mod tests;
