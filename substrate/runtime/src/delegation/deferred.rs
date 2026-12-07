//! Advance the redeemable principal while keeping the exited shares in the
//! historical ledger until every round closed by the exit has been scored.
use super::*;

pub(crate) const RELEASES_PER_BLOCK: usize = 4;

#[derive(Clone, Encode, Decode, TypeInfo)]
struct Exit {
    height: u32,
    validator: Account,
    holder: Account,
    shares: u128,
    advanced: u64,
    value_at_exit: u64,
}

// FIFO indices are local to an asset. A height-H withdrawal is ordered after
// the H boundary and before the next boundary strictly greater than H.
#[frame_support::storage_alias(verbatim)]
type ExitBounds = StorageMap<SiltDelegation, Blake2_128Concat, AssetId, (u64, u64)>;
#[frame_support::storage_alias(verbatim)]
type Exits = StorageDoubleMap<SiltDelegation, Blake2_128Concat, AssetId, Twox64Concat, u64, Exit>;
#[frame_support::storage_alias(verbatim)]
type ExitShares = StorageDoubleMap<
    SiltDelegation,
    Blake2_128Concat,
    AssetId,
    Blake2_128Concat,
    (Account, Account),
    u128,
    ValueQuery,
>;
#[frame_support::storage_alias(verbatim)]
type ValidatorExitShares = StorageDoubleMap<
    SiltDelegation,
    Blake2_128Concat,
    AssetId,
    Blake2_128Concat,
    Account,
    u128,
    ValueQuery,
>;
#[frame_support::storage_alias(verbatim)]
type ExitAdvances = StorageMap<SiltDelegation, Blake2_128Concat, AssetId, u64, ValueQuery>;

// One round-robin slot per asset with mature records. Repeated withdrawals
// cannot create duplicate work slots or force a block to scan every holder.
#[frame_support::storage_alias(verbatim)]
type ReadyBefore = StorageMap<SiltDelegation, Blake2_128Concat, AssetId, u64>;
#[frame_support::storage_alias(verbatim)]
type ReadyBounds = StorageValue<SiltDelegation, (u64, u64)>;
#[frame_support::storage_alias(verbatim)]
type ReadyAssets = StorageMap<SiltDelegation, Twox64Concat, u64, AssetId>;

pub(crate) fn has_pending(asset: &AssetId) -> bool {
    ExitBounds::contains_key(asset)
}
pub(crate) fn ready(asset: &AssetId) -> bool {
    ReadyBefore::contains_key(asset)
}
pub(crate) fn has_ready() -> bool {
    ReadyBounds::exists()
}

pub(super) fn reserved(asset: &AssetId, vali: &Account, holder: &Account) -> u128 {
    ExitShares::get(asset, (*vali, *holder))
}

pub(super) fn active_pool(asset: &AssetId, vali: &Account, mut pool: Validator) -> Validator {
    let exited = ValidatorExitShares::get(asset, vali);
    if exited > 0 {
        let active = pool.shares - exited;
        pool.stake = redeemable(&pool, active);
        pool.shares = active;
    }
    pool
}

pub(super) fn advance(
    asset: &AssetId,
    vali: &Account,
    holder: &Account,
    height: u32,
    shares: u128,
    advanced: u64,
    value_at_exit: u64,
) -> Result<()> {
    let (head, tail) = ExitBounds::get(asset).unwrap_or_default();
    let next = tail
        .checked_add(1)
        .ok_or("subnet withdrawal index overflow")?;
    let key = (*vali, *holder);
    let owned = ExitShares::get(asset, key)
        .checked_add(shares)
        .ok_or("reserved share overflow")?;
    let total = ValidatorExitShares::get(asset, vali)
        .checked_add(shares)
        .ok_or("reserved validator share overflow")?;
    let prepaid = ExitAdvances::get(asset)
        .checked_add(advanced)
        .ok_or("withdrawal advance overflow")?;
    Exits::insert(
        asset,
        tail,
        Exit {
            height,
            validator: *vali,
            holder: *holder,
            shares,
            advanced,
            value_at_exit,
        },
    );
    ExitBounds::insert(asset, (head, next));
    ExitShares::insert(asset, key, owned);
    ValidatorExitShares::insert(asset, vali, total);
    ExitAdvances::insert(asset, prepaid);
    Ok(())
}

fn mature(asset: &AssetId, before: u64) -> Result<Option<(u64, u64, Exit)>> {
    let Some((head, tail)) = ExitBounds::get(asset) else {
        return Ok(None);
    };
    let exit = Exits::get(asset, head).ok_or("missing subnet withdrawal record")?;
    Ok((u64::from(exit.height) < before).then_some((head, tail, exit)))
}

fn release(asset: &AssetId, head: u64, tail: u64, exit: Exit) -> Result<()> {
    let vali = exit.validator;
    let key = (vali, exit.holder);
    let mut pool = Pools::get(asset, vali).ok_or("missing historical stake")?;
    let mut member = Members::get(asset, key);
    let value = redeemable(&pool, exit.shares);
    // A partial debit rounded the shares up. Keep that original rounding in
    // the surviving pool; a final redemption always receives the residual.
    let basis = if exit.shares == pool.shares {
        exit.advanced
    } else {
        exit.value_at_exit
    };
    let dividend = value
        .checked_sub(basis)
        .ok_or("historical share value decreased")?;
    let debit = exit
        .advanced
        .checked_add(dividend)
        .ok_or("deferred withdrawal overflow")?;
    pool.stake = pool
        .stake
        .checked_sub(debit)
        .ok_or("historical stake underflow")?;
    pool.shares = pool
        .shares
        .checked_sub(exit.shares)
        .ok_or("historical shares underflow")?;
    member.shares = member
        .shares
        .checked_sub(exit.shares)
        .ok_or("member shares underflow")?;
    member.withdrawn = member
        .withdrawn
        .checked_add(u128::from(dividend))
        .ok_or("withdrawal history overflow")?;
    let remain = ExitShares::get(asset, key)
        .checked_sub(exit.shares)
        .ok_or("reserved shares underflow")?;
    let total = ValidatorExitShares::get(asset, vali)
        .checked_sub(exit.shares)
        .ok_or("validator reservations underflow")?;
    let prepaid = ExitAdvances::get(asset)
        .checked_sub(exit.advanced)
        .ok_or("advance custody underflow")?;
    if remain == 0 {
        ExitShares::remove(asset, key);
    } else {
        ExitShares::insert(asset, key, remain);
    }
    if total == 0 {
        ValidatorExitShares::remove(asset, vali);
    } else {
        ValidatorExitShares::insert(asset, vali, total);
    }
    if prepaid == 0 {
        ExitAdvances::remove(asset);
    } else {
        ExitAdvances::insert(asset, prepaid);
    }
    Pools::insert(asset, vali, pool);
    save_member(asset, key, member)?;
    if dividend > 0 {
        TotalStaked::try_mutate(asset, |v| -> Result<()> {
            *v = v
                .checked_sub(dividend)
                .ok_or("subnet dividend custody underflow")?;
            Ok(())
        })?;
        subnets::credit(asset, &exit.holder, dividend)?;
    }
    Exits::remove(asset, head);
    if head + 1 == tail {
        ExitBounds::remove(asset);
    } else {
        ExitBounds::insert(asset, (head + 1, tail));
    }
    Ok(())
}

fn enqueue(asset: &AssetId, before: u64) -> Result<()> {
    let (head, tail) = ReadyBounds::get().unwrap_or_default();
    let next = tail.checked_add(1).ok_or("subnet release queue overflow")?;
    ReadyAssets::insert(tail, asset);
    ReadyBounds::put((head, next));
    ReadyBefore::insert(asset, before);
    Ok(())
}

fn release_one(asset: &AssetId, before: u64) -> Result<()> {
    if let Some((head, tail, exit)) = mature(asset, before)? {
        release(asset, head, tail, exit)?;
        if mature(asset, before)?.is_some() {
            enqueue(asset, before)?;
        }
    }
    Ok(())
}

pub(crate) fn after_window(asset: &AssetId, next: Option<u32>) -> Result<()> {
    release_one(asset, next.map(u64::from).unwrap_or(u64::MAX))
}

pub(crate) fn drain_ready() -> Result<()> {
    for _ in 0..RELEASES_PER_BLOCK {
        let Some((head, tail)) = ReadyBounds::get() else {
            break;
        };
        let asset = ReadyAssets::take(head).ok_or("missing ready subnet")?;
        let before = ReadyBefore::take(&asset).ok_or("missing withdrawal cutoff")?;
        if head + 1 == tail {
            ReadyBounds::kill();
        } else {
            ReadyBounds::put((head + 1, tail));
        }
        release_one(&asset, before)?;
    }
    Ok(())
}

/// Full diagnostic outside the block execution path.
pub(super) fn audit(asset: &AssetId) -> Result<u64> {
    let mut members = BTreeMap::<(Account, Account), u128>::new();
    let mut pools = BTreeMap::<Account, u128>::new();
    let mut advanced = 0u64;
    let (head, tail) = ExitBounds::get(asset).unwrap_or_default();
    let mut count = 0u64;
    for (idx, exit) in Exits::iter_prefix(asset) {
        if idx < head || idx >= tail || exit.shares == 0 || exit.advanced > exit.value_at_exit {
            return Err("invalid subnet withdrawal record".into());
        }
        count += 1;
        advanced = advanced
            .checked_add(exit.advanced)
            .ok_or("audited advance overflow")?;
        *members.entry((exit.validator, exit.holder)).or_default() += exit.shares;
        *pools.entry(exit.validator).or_default() += exit.shares;
    }
    if tail.checked_sub(head) != Some(count)
        || advanced != ExitAdvances::get(asset)
        || ExitShares::iter_prefix(asset)
            .any(|(k, v)| members.remove(&k) != Some(v) || Members::get(asset, k).shares < v)
        || ValidatorExitShares::iter_prefix(asset).any(|(k, v)| {
            pools.remove(&k) != Some(v) || Pools::get(asset, k).is_none_or(|pool| pool.shares < v)
        })
        || !members.is_empty()
        || !pools.is_empty()
    {
        return Err("subnet advance reconciliation failed".into());
    }
    Ok(advanced)
}
