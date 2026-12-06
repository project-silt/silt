//! Subnet-denominated staking. Share units are internal accounting and cannot be traded.
//! Closed rounds use their historical backing. Deposits and exits never mint an asset.
use crate::{
    market,
    subnets::{self, Admission, AssetId},
    Account,
};
use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};
use codec::{Decode, DecodeWithMemTracking, Encode};
use frame_support::{pallet_prelude::*, storage::transactional::with_transaction_opaque_err};
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize, Serializer};
use sp_core::U256;
use sp_runtime::TransactionOutcome;

type Result<T> = core::result::Result<T, String>;
pub(crate) mod deferred;
pub const MAX_TAKE: u16 = 11_796; // 18% in Subtensor's PerU16 representation.
pub const TAKE_INCREASE_INTERVAL: u32 = 864_000; // 30 days at the 3-second target.
const INITIAL_SHARES: u128 = 1u128 << 64;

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
pub enum DelegationCall {
    SetCommission {
        asset: AssetId,
        take: u16,
    },
    Stake {
        asset: AssetId,
        validator: Account,
        amount: u64,
    },
    Switch {
        asset: AssetId,
        from: Account,
        to: Account,
        amount: Option<u64>,
    },
    Withdraw {
        asset: AssetId,
        validator: Account,
        amount: Option<u64>,
    },
    BuyAndStake {
        asset: AssetId,
        validator: Account,
        amount: u64,
        max_price: u64,
        max_spend: u64,
    },
    SetRewardDestination {
        asset: AssetId,
        validator: Option<Account>,
    },
    /// Redeem exactly this stake and sell it only against bids at the signed minimum.
    WithdrawAndSell {
        asset: AssetId,
        validator: Account,
        amount: u64,
        min_price: u64,
    },
}

impl DelegationCall {
    pub fn asset(&self) -> &AssetId {
        match self {
            Self::SetCommission { asset, .. }
            | Self::Stake { asset, .. }
            | Self::Switch { asset, .. }
            | Self::Withdraw { asset, .. }
            | Self::BuyAndStake { asset, .. }
            | Self::SetRewardDestination { asset, .. }
            | Self::WithdrawAndSell { asset, .. } => asset,
        }
    }
}

// Valid share counts routinely exceed u64 and the precise range of JavaScript numbers.
fn decimal<S: Serializer>(value: &u128, serializer: S) -> core::result::Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Validator {
    pub take: u16,
    pub last_take_change: u32,
    pub stake: u64,
    #[serde(serialize_with = "decimal")]
    pub shares: u128,
    pub commission_earned: u64,
}

impl Validator {
    fn new(take: u16, height: u32) -> Self {
        Self {
            take,
            last_take_change: height,
            stake: 0,
            shares: 0,
            commission_earned: 0,
        }
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Member {
    #[serde(serialize_with = "decimal")]
    pub shares: u128,
    #[serde(serialize_with = "decimal")]
    pub deposited: u128,
    #[serde(serialize_with = "decimal")]
    pub withdrawn: u128,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Position {
    pub stake: u64,
    #[serde(serialize_with = "decimal")]
    pub shares: u128,
    #[serde(serialize_with = "decimal")]
    pub deposited: u128,
    #[serde(serialize_with = "decimal")]
    pub withdrawn: u128,
    #[serde(serialize_with = "decimal")]
    pub earned: u128,
    /// Largest debit that can leave shares in this position. A full exit uses `stake`.
    pub max_partial: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct ValidatorPage {
    pub entries: Vec<(Account, Validator)>,
    pub next_after: Option<Account>,
    pub max_take: u16,
    /// Current earning window, and the effective take for each enrolled entry in order.
    pub window_after: Option<u32>,
    pub epoch_takes: Vec<Option<u16>>,
}

#[frame_support::storage_alias(verbatim)]
type Pools = StorageDoubleMap<
    SiltDelegation,
    Blake2_128Concat,
    AssetId,
    Blake2_128Concat,
    Account,
    Validator,
>;
mod old_layout {
    use super::*;
    #[frame_support::storage_alias(verbatim)]
    pub(super) type Members = StorageDoubleMap<
        SiltDelegation,
        Blake2_128Concat,
        AssetId,
        Blake2_128Concat,
        (Account, Account),
        Member,
        ValueQuery,
    >;
}
#[cfg(not(feature = "stake-layout-v25"))]
use old_layout::Members;
#[cfg(feature = "stake-layout-v25")]
pub(crate) mod member_layout;
#[cfg(feature = "stake-layout-v25")]
use member_layout as Members;
fn save_member(asset: &AssetId, key: (Account, Account), member: Member) -> Result<()> {
    #[cfg(feature = "stake-layout-v25")]
    { member_layout::write(asset, key, member) }
    #[cfg(not(feature = "stake-layout-v25"))]
    { Members::insert(asset, key, member); Ok(()) }
}

#[frame_support::storage_alias(verbatim)]
type TotalStaked = StorageMap<SiltDelegation, Blake2_128Concat, AssetId, u64, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type RewardDestinations =
    StorageDoubleMap<SiltDelegation, Blake2_128Concat, AssetId, Blake2_128Concat, Account, Account>;

// Commission belongs to the validator operational account across every subnet.
// Pools retain the terms observed on their last write; reads use the global terms.
#[frame_support::storage_alias(verbatim)]
type GlobalTerms = StorageMap<SiltDelegation, Blake2_128Concat, Account, (u16, u32)>;
#[frame_support::storage_alias(verbatim)]
type TakeHistory =
    StorageDoubleMap<SiltDelegation, Blake2_128Concat, Account, Identity, [u8; 4], u16>;

fn global_terms(who: &Account) -> (u16, u32) {
    GlobalTerms::get(who).unwrap_or((MAX_TAKE, 0))
}

/// Newest rule effective no later than the opening height. Reverse big-endian keys
/// put the preceding change immediately after the seek key, even after a long delay.
pub fn take_at(who: &Account, height: u32) -> u16 {
    let (current, changed) = global_terms(who);
    if changed <= height {
        return current;
    }
    let key = (!height).to_be_bytes();
    TakeHistory::get(who, key)
        .or_else(|| {
            TakeHistory::iter_prefix_from(who, TakeHistory::hashed_key_for(who, key))
                .next()
                .map(|(_, take)| take)
        })
        .unwrap_or(MAX_TAKE)
}
fn publish_terms(who: &Account, height: u32, new_take: u16) -> Result<()> {
    if new_take > MAX_TAKE {
        return Err("validator commission exceeds maximum take".into());
    }
    let prior = GlobalTerms::get(who);
    if let Some((old, changed)) = prior {
        if height < changed {
            return Err("commission height went backwards".into());
        }
        if old == new_take {
            return Ok(());
        }
        if new_take > old && height - changed < TAKE_INCREASE_INTERVAL {
            return Err("validator commission increase is rate limited".into());
        }
    }
    GlobalTerms::insert(who, (new_take, height));
    TakeHistory::insert(who, (!height).to_be_bytes(), new_take);
    Ok(())
}
fn current_terms(who: &Account, mut ledger: Validator) -> Validator {
    (ledger.take, ledger.last_take_change) = global_terms(who);
    ledger
}
pub fn validator(asset: &AssetId, who: &Account) -> Option<Validator> {
    historical_validator(asset, who).map(|v| deferred::active_pool(asset, who, v))
}
pub(crate) fn historical_validator(asset: &AssetId, who: &Account) -> Option<Validator> {
    Pools::get(asset, who).map(|v| current_terms(who, v))
}
pub fn validators(asset: &AssetId, after: Option<&Account>, limit: u32) -> Result<ValidatorPage> {
    if !(1..=64).contains(&limit) {
        return Err("validator page size must be between 1 and 64".into());
    }
    if !subnets::exists(asset) {
        return Err("unknown subnet asset".into());
    }
    let mut iter = match after {
        None => Pools::iter_prefix(asset),
        Some(account) if Pools::contains_key(asset, account) => {
            Pools::iter_prefix_from(asset, Pools::hashed_key_for(asset, account))
        }
        Some(_) => return Err("unknown validator cursor".into()),
    };
    let entries: Vec<_> = iter
        .by_ref()
        .take(limit as usize)
        .map(|(who, v)| (who, deferred::active_pool(asset, &who, current_terms(&who, v))))
        .collect();
    let next_after = iter.next().and_then(|_| entries.last().map(|(a, _)| *a));
    let epoch = crate::epochs::state(asset);
    let epoch_takes = entries
        .iter()
        .map(|(account, _)| {
            epoch.as_ref().and_then(|s| {
                s.members
                    .iter()
                    .flatten()
                    .find(|m| m.account == *account)
                    .map(|m| take_at(account, s.through.max(m.registered)))
            })
        })
        .collect();
    Ok(ValidatorPage {
        entries,
        next_after,
        max_take: MAX_TAKE,
        window_after: epoch.map(|s| s.through),
        epoch_takes,
    })
}
pub fn token_escrow(asset: &AssetId) -> u64 {
    TotalStaked::get(asset)
}
pub fn reward_destination(asset: &AssetId, owner: &Account) -> Account {
    let operator = crate::epochs::operator_for(asset, owner);
    payout_route(asset, &operator).1
}

fn payout_route(asset: &AssetId, operator: &Account) -> (Account, Account) {
    let cold = crate::epochs::operator_roles(asset, operator).0;
    (cold, RewardDestinations::get(asset, cold).unwrap_or(*operator))
}

fn belongs(asset: &AssetId, who: &Account) -> bool {
    let Some(hot) = crate::epochs::operator_roles(asset, who).1 else {
        return false;
    };
    subnets::get(asset).is_some_and(|subnet| {
        matches!(subnet.rules.admission, Admission::Open) || subnets::admitted(asset, &hot)
    })
}
fn empty_pool(operator: &Account) -> Validator {
    let (take, changed) = global_terms(operator);
    Validator::new(take, changed)
}

#[cfg(feature = "serving-v36")]
pub(crate) fn has_pool(asset: &AssetId, target: &Account) -> bool {
    Pools::contains_key(asset, crate::epochs::operator_for(asset, target))
}

fn ensure_destination(asset: &AssetId, who: &Account, _funded_target: Option<&Account>) -> Result<Validator> {
    if !belongs(asset, who) {
        return Err("validator is outside the subnet admission policy".into());
    }
    if let Some(pool) = historical_validator(asset, who) {
        return Ok(pool);
    }
    #[cfg(feature = "serving-v36")]
    if let Some(target) = _funded_target {
        if let Some(hot) = crate::epochs::operator_roles(asset, who).1 {
            if (target == who || *target == hot) && crate::epochs::enrolled(asset, &hot) {
                // The first funded deposit establishes exactly the terms already
                // applied when this operator receives its first miner reward.
                return Ok(empty_pool(who));
            }
        }
    }
    Err("unknown subnet validator".into())
}
fn redeemable(pool: &Validator, shares: u128) -> u64 {
    if pool.shares == 0 {
        return 0;
    }
    (U256::from(pool.stake) * U256::from(shares) / U256::from(pool.shares)).low_u64()
}
pub fn position(asset: &AssetId, holder: &Account, vali: &Account) -> Position {
    let vali = &crate::epochs::operator_for(asset, vali);
    let member = Members::get(asset, (*vali, *holder));
    let shares = member.shares - deferred::reserved(asset, vali, holder);
    let (stake, max_partial) = historical_validator(asset, vali).map_or((0, 0), |pool| {
        (
            redeemable(&pool, shares),
            redeemable(&pool, shares.saturating_sub(1)),
        )
    });
    let earned = member
        .withdrawn
        .saturating_add(u128::from(stake))
        .saturating_sub(member.deposited);
    Position {
        stake,
        shares,
        deposited: member.deposited,
        withdrawn: member.withdrawn,
        earned,
        max_partial,
    }
}

// Floor on entry prevents a late member from taking previously earned dividends.
// Ceiling on a partial debit ensures nobody can repeatedly redeem an underpriced fraction.
fn share_units(pool: &Validator, amount: u64, round_up: bool) -> Result<u128> {
    if pool.shares == 0 && pool.stake == 0 {
        return Ok(u128::from(amount) * INITIAL_SHARES);
    }
    if pool.shares == 0 || pool.stake == 0 {
        return Err("inconsistent subnet stake shares".into());
    }
    let numerator = U256::from(amount) * U256::from(pool.shares);
    let denominator = U256::from(pool.stake);
    let quotient = numerator / denominator;
    let units = if round_up && numerator % denominator != U256::zero() {
        quotient + U256::one()
    } else {
        quotient
    };
    u128::try_from(units).map_err(|_| "subnet stake share overflow".into())
}
fn increase_custody(asset: &AssetId, amount: u64) -> Result<()> {
    TotalStaked::try_mutate(asset, |v| {
        *v = v.checked_add(amount).ok_or("subnet stake overflow")?;
        Ok(())
    })
}
fn store_stake(
    asset: &AssetId,
    vali: &Account,
    holder: &Account,
    mut pool: Validator,
    amount: u64,
    is_deposit: bool,
) -> Result<bool> {
    let units = share_units(&pool, amount, false)?;
    let key = (*vali, *holder);
    let mut member = Members::get(asset, key);
    let before = redeemable(&pool, member.shares);
    pool.stake = pool
        .stake
        .checked_add(amount)
        .ok_or("subnet stake overflow")?;
    pool.shares = pool
        .shares
        .checked_add(units)
        .ok_or("subnet share overflow")?;
    member.shares = member
        .shares
        .checked_add(units)
        .ok_or("member share overflow")?;
    // Do not round an entire credit out of a holder's visible position.
    if units == 0 || redeemable(&pool, member.shares) <= before {
        return Ok(false);
    }
    if is_deposit {
        member.deposited = member
            .deposited
            .checked_add(u128::from(amount))
            .ok_or("stake deposit history overflow")?;
    }
    increase_custody(asset, amount)?;
    Pools::insert(asset, vali, pool);
    save_member(asset, key, member)?;
    Ok(true)
}
fn debit_and_stake(asset: &AssetId, target: &Account, holder: &Account, amount: u64) -> Result<()> {
    let vali = &crate::epochs::operator_for(asset, target);
    if amount == 0 {
        return Err("stake amount must be positive".into());
    }
    let pool = ensure_destination(asset, vali, Some(target))?;
    subnets::debit(asset, holder, amount)?;
    if !store_stake(asset, vali, holder, pool, amount, true)? {
        return Err("deposit too small at current share price".into());
    }
    Ok(())
}
fn withdraw(
    asset: &AssetId,
    vali: &Account,
    holder: &Account,
    requested: Option<u64>,
    height: u32,
) -> Result<u64> {
    let vali = &crate::epochs::operator_for(asset, vali);
    let key = (*vali, *holder);
    let mut member = Members::get(asset, key);
    let available = member.shares.checked_sub(deferred::reserved(asset, vali, holder))
        .ok_or("inconsistent reserved subnet shares")?;
    if available == 0 {
        return Err("no subnet stake position".into());
    }
    let mut pool = historical_validator(asset, vali).ok_or("unknown subnet validator")?;
    let claim = redeemable(&pool, available);
    let amount = requested.unwrap_or(claim);
    if requested == Some(0) || amount > claim {
        return Err("invalid subnet stake withdrawal".into());
    }
    // A full redemption retires even a fractional tail. The last holder receives the residual.
    let units = if amount == claim {
        available
    } else {
        share_units(&pool, amount, true)?
    };
    if amount < claim && units >= available {
        return Err("partial redemption would exhaust shares; withdraw all instead".into());
    }
    if crate::epochs::overdue(asset, height) || deferred::has_pending(asset) {
        deferred::advance(asset, vali, holder, height, units, amount, redeemable(&pool, units))?;
    } else {
        member.shares -= units;
        pool.shares -= units;
        pool.stake -= amount;
        Pools::insert(asset, vali, pool);
    }
    member.withdrawn = member
        .withdrawn
        .checked_add(u128::from(amount))
        .ok_or("stake withdrawal history overflow")?;
    TotalStaked::try_mutate(asset, |v| -> Result<()> {
        *v = v.checked_sub(amount).ok_or("inconsistent stake custody")?;
        Ok(())
    })?;
    save_member(asset, key, member)?;
    subnets::credit(asset, holder, amount)?;
    Ok(amount)
}
/// Called within the economic fee transaction. Redeem once so a fee slice and
/// the requested liquid payout cannot round the holder's shares down twice.
pub(crate) fn withdraw_with_staked_fee(
    actor: &Account,
    height: u32,
    call: &DelegationCall,
    fee_validator: &Account,
    limits: &market::BookFee,
    fee: u64,
) -> Result<market::FeeQuote> {
    let DelegationCall::Withdraw {
        asset,
        validator,
        amount,
    } = call
    else {
        return Err("staked book fees require a subnet stake withdrawal".into());
    };
    if fee_validator != validator || &limits.asset != asset {
        return Err("staked fee must use the withdrawal's asset and validator".into());
    }
    let quote = market::quote_book_fee(actor, asset, limits.min_price, fee)?;
    let requested = match amount {
        Some(0) => return Err("zero net withdrawal".into()),
        Some(net) => Some(
            (*net)
                .checked_add(quote.tokens_sold)
                .ok_or("fee and withdrawal exceed available stake")?,
        ),
        None => None,
    };
    let redeemed = withdraw(asset, validator, actor, requested, height)?;
    // A pre-existing liquid balance must never subsidize an underfunded position.
    if redeemed < quote.tokens_sold {
        return Err("withdrawn stake cannot cover book fee".into());
    }
    // Only the fee slice is sold. Charge rechecks all limits against this same book.
    market::charge_book_fee(actor, height, limits, fee)
}
pub fn dispatch(actor: &Account, height: u32, call: &DelegationCall) -> Result<()> {
    with_transaction_opaque_err(|| match apply(actor, height, call) {
        Ok(()) => TransactionOutcome::Commit(Ok(())),
        Err(e) => TransactionOutcome::Rollback(Err(e)),
    })
    .map_err(|_| "could not start subnet stake transaction")?
}
fn apply(actor: &Account, height: u32, call: &DelegationCall) -> Result<()> {
    let asset = call.asset();
    if !subnets::exists(asset) {
        return Err("unknown subnet asset".into());
    }
    if !matches!(call, DelegationCall::Withdraw { .. } | DelegationCall::WithdrawAndSell { .. }) {
        crate::epochs::ensure_current(asset, height)?;
    }
    match call {
        DelegationCall::SetCommission { take, .. } => {
            if crate::epochs::operator_for(asset, actor) != *actor {
                return Err("linked operator commission requires its coldkey".into());
            }
            set_commission(asset, actor, height, *take)
        }
        DelegationCall::Stake {
            validator, amount, ..
        } => debit_and_stake(asset, validator, actor, *amount),
        DelegationCall::Withdraw {
            validator, amount, ..
        } => withdraw(asset, validator, actor, *amount, height).map(|_| ()),
        DelegationCall::Switch {
            from, to, amount, ..
        } => {
            if crate::epochs::operator_for(asset, from) == crate::epochs::operator_for(asset, to) {
                return Err("source and destination validator are equal".into());
            }
            let moved = withdraw(asset, from, actor, *amount, height)?;
            debit_and_stake(asset, to, actor, moved)
        }
        DelegationCall::BuyAndStake {
            validator,
            amount,
            max_price,
            max_spend,
            ..
        } => {
            market::buy_exact(actor, asset, *amount, *max_price, *max_spend)?;
            debit_and_stake(asset, validator, actor, *amount)
        }
        DelegationCall::WithdrawAndSell {
            validator,
            amount,
            min_price,
            ..
        } => {
            withdraw(asset, validator, actor, Some(*amount), height)?;
            market::dispatch(
                actor,
                height,
                &market::MarketCall::Immediate {
                    asset: asset.clone(),
                    side: market::Side::Sell,
                    quantity: *amount,
                    price: *min_price,
                    min_fill: *amount,
                },
            )
        }
        DelegationCall::SetRewardDestination { validator, .. } => {
            match validator {
                Some(who) => {
                    let operator = crate::epochs::operator_for(asset, who);
                    ensure_destination(asset, &operator, None)?;
                    RewardDestinations::insert(asset, actor, operator);
                }
                None => RewardDestinations::remove(asset, actor),
            }
            Ok(())
        }
    }
}

pub(crate) fn set_commission(asset: &AssetId, operator: &Account, height: u32, take: u16) -> Result<()> {
    if !belongs(asset, operator) {
        return Err("validator is outside the subnet admission policy".into());
    }
    publish_terms(operator, height, take)?;
    let pool = historical_validator(asset, operator).unwrap_or_else(|| empty_pool(operator));
    Pools::insert(asset, operator, pool);
    Ok(())
}

// Subtensor's get_hotkey_take_float first converts the PerU16 ratio to U96F32.
// For an integer grain budget, the subsequent fixed multiplication has this exact form.
fn commission_grains(reward: u64, take: u16) -> u64 {
    let fixed_take = (u128::from(take) << 32) / u128::from(u16::MAX);
    ((u128::from(reward) * fixed_take) >> 32) as u64
}

/// Called by the epoch in its storage transaction. The budget is already accounted for by
/// the subnet issuer. Compound nominators first, then credit commission at the new price.
pub fn pay_dividend_at(
    asset: &AssetId,
    vali: &Account,
    reward: u64,
    opening_height: u32,
) -> Result<()> {
    if reward == 0 {
        return Ok(());
    }
    let mut pool = historical_validator(asset, vali).ok_or("dividend for unknown validator")?;
    if pool.shares == 0 {
        return Err("dividend assigned to an unstaked validator".into());
    }
    let commission = commission_grains(reward, take_at(vali, opening_height));
    // Keep any final rounding grain in the nominators' funded budget.
    let net = reward - commission;
    pool.stake = pool
        .stake
        .checked_add(net)
        .ok_or("subnet dividend overflow")?;
    pool.commission_earned = pool
        .commission_earned
        .checked_add(commission)
        .ok_or("validator commission history overflow")?;
    increase_custody(asset, net)?;
    Pools::insert(asset, vali, &pool);
    let cold = crate::epochs::operator_roles(asset, vali).0;
    if commission > 0 && !store_stake(asset, vali, &cold, pool, commission, false)? {
        // Credits below one redeemable share remain spendable instead of becoming dust.
        subnets::credit(asset, &cold, commission)?;
    }
    Ok(())
}

/// New epoch miners receive stake on their own account by default. A chosen destination
/// must still be admitted to accept fresh stake. Losing eligibility cannot block payment.
pub fn credit_miner_reward(asset: &AssetId, operator: &Account, reward: u64) -> Result<()> {
    if reward == 0 {
        return Ok(());
    }
    if !subnets::exists(asset) {
        return Err("unknown subnet asset".into());
    }
    let (holder, dest) = payout_route(asset, operator);
    let (vali, pool) = if let Ok(pool) = ensure_destination(asset, &dest, None) {
        (dest, pool)
    } else {
        (
            *operator,
            historical_validator(asset, operator).unwrap_or_else(|| empty_pool(operator)),
        )
    };
    if !store_stake(asset, &vali, &holder, pool, reward, true)? {
        subnets::credit(asset, &holder, reward)?;
    }
    Ok(())
}

/// Full replay diagnostic. User operations touch only the addressed position and validator.
pub fn audit(asset: &AssetId) -> Result<()> {
    let mut totals = BTreeMap::<Account, u128>::new();
    for ((vali, _), member) in Members::iter_prefix(asset) {
        let total = totals.entry(vali).or_default();
        *total = total
            .checked_add(member.shares)
            .ok_or("audited share sum overflow")?;
    }
    let mut stake = 0u64;
    for (vali, ledger) in Pools::iter_prefix(asset) {
        if ledger.take > MAX_TAKE
            || totals.remove(&vali).unwrap_or_default() != ledger.shares
            || (ledger.shares == 0) != (ledger.stake == 0)
        {
            return Err("subnet stake share reconciliation failed".into());
        }
        stake = stake
            .checked_add(ledger.stake)
            .ok_or("audited stake overflow")?;
    }
    let advances = deferred::audit(asset)?;
    if !totals.is_empty() || token_escrow(asset).checked_add(advances) != Some(stake) {
        return Err("subnet stake custody mismatch".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
