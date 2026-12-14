//! Silt FREE-1 (rc13): limits on fee-free (`Pays::No`) signed extrinsics.
//!
//! Fee-free calls (weights, commitments, serving) that fail at dispatch still cost a block
//! slot and nothing else, and paid and free transactions shared one priority. The fee
//! wrapper (`transaction_payment_wrapper`) applies these limits to every SIGNED extrinsic
//! whose fee is `Pays::No`. Unsigned extrinsics (drand pulses, seat reports) and inherents
//! never reach it, and paid extrinsics are untouched.
//!
//! 1. Per block: fee-free extrinsics together use at most [`FREE_WEIGHT_SHARE`] of the
//!    NORMAL class weight limit (ref time) and [`FREE_LENGTH_SHARE`] of the NORMAL class
//!    length limit. Both are shares of `BlockWeights`/`BlockLength`, so they follow any
//!    change to the block limits.
//! 2. Per signer: at most [`SIGNER_LIMIT`] fee-free extrinsics per [`WINDOW`] blocks.
//! 3. Size: a fee-free extrinsic is at most [`MAX_FREE_LEN`] bytes, signature included.
//!
//! Counts are taken in `prepare`, so a call that then fails at dispatch still counts.
//!
//! Refusals never ban an honest transaction. In block building (`prepare`) both limits
//! return `ExhaustsResources`: the author skips the transaction and keeps it in the pool.
//! At submission and revalidation (`validate`) the per-signer limit returns
//! `UnknownTransaction::Custom(`[`SIGNER_LIMIT_CODE`]`)`, which the pool does not ban, so the
//! transaction can be sent again at once and lands in a later window.

use codec::{Decode, Encode};
use frame_support::dispatch::DispatchInfo;
use frame_support::pallet_prelude::ValueQuery;
use frame_support::storage_alias;
use frame_support::traits::Get;
use frame_support::weights::Weight;
use frame_support::{BoundedVec, Blake2_128Concat, Twox64Concat};
use sp_runtime::Perbill;
use sp_runtime::SaturatedConversion;
use sp_runtime::transaction_validity::{
    InvalidTransaction, TransactionValidityError, UnknownTransaction,
};
use frame_support::traits::ConstU32;

/// Share of the NORMAL class weight limit fee-free extrinsics may use together (W7 option
/// B). `set_weights` declares about 115 ms whatever its row size, so at today's 1.875 s
/// normal limit this admits about 8 per block. Correcting that declared weight (option C)
/// is needed before subnets grow.
pub const FREE_WEIGHT_SHARE: Perbill = Perbill::from_percent(50);
/// Share of the NORMAL class length limit fee-free extrinsics may use together.
pub const FREE_LENGTH_SHARE: Perbill = Perbill::from_percent(20);
/// Fee-free extrinsics one signer may have included per window.
pub const SIGNER_LIMIT: u8 = 8;
/// Window length in blocks.
pub const WINDOW: u32 = 20;
/// Largest fee-free extrinsic, in encoded bytes (signature and key included).
pub const MAX_FREE_LEN: usize = 32 * 1024;
/// Stale windows' signer counts removed per fee-free extrinsic.
pub const CLEAR_PER_TX: u32 = 4;
/// `UnknownTransaction::Custom` code: the signer used its fee-free allowance for this window.
pub const SIGNER_LIMIT_CODE: u8 = 211;
/// `InvalidTransaction::Custom` code: a fee-free extrinsic over [`MAX_FREE_LEN`].
pub const TOO_LARGE_CODE: u8 = 212;

/// Usage of the current block by fee-free extrinsics.
#[derive(Encode, Decode, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct BlockUsage {
    pub block: u32,
    pub ref_time: u64,
    pub len: u64,
}

#[storage_alias]
pub type FreeBlockUsage = StorageValue<SiltFreeTx, BlockUsage, ValueQuery>;

/// Fee-free extrinsics included per (window, signer).
#[storage_alias]
pub type FreeSignerCount<T: frame_system::Config> = StorageDoubleMap<
    SiltFreeTx,
    Twox64Concat,
    u32,
    Blake2_128Concat,
    <T as frame_system::Config>::AccountId,
    u8,
    ValueQuery,
>;

/// Earlier windows that may still hold signer counts, oldest first.
#[storage_alias]
pub type FreeStaleWindows = StorageValue<SiltFreeTx, BoundedVec<u32, ConstU32<64>>, ValueQuery>;

/// The window counts are being written to now.
#[storage_alias]
pub type FreeCurrentWindow = StorageValue<SiltFreeTx, u32, ValueQuery>;

/// Extra weight of these limits, charged only to fee-free signed extrinsics.
pub fn weight<T: frame_system::Config>() -> Weight {
    // Usage, signer count, current window, stale list, plus one stale-prefix clear.
    T::DbWeight::get().reads_writes(7 + u64::from(CLEAR_PER_TX), 4 + u64::from(CLEAR_PER_TX))
}

fn block_number<T: frame_system::Config>() -> u32 {
    frame_system::Pallet::<T>::block_number().saturated_into::<u32>()
}

/// The fee-free ceiling: shares of the NORMAL class limits (never of `max_block`).
pub fn ceiling<T: frame_system::Config>() -> (u64, u64) {
    let weights = T::BlockWeights::get();
    let normal = weights
        .get(frame_support::dispatch::DispatchClass::Normal)
        .max_total
        .unwrap_or(weights.max_block);
    let length = *T::BlockLength::get().max.get(frame_support::dispatch::DispatchClass::Normal);
    (
        FREE_WEIGHT_SHARE.mul_floor(normal.ref_time()),
        FREE_LENGTH_SHARE.mul_floor(u64::from(length)),
    )
}

fn exhausted() -> TransactionValidityError {
    TransactionValidityError::Invalid(InvalidTransaction::ExhaustsResources)
}

/// Check a fee-free signed extrinsic against the limits. `in_block` is true in block
/// building and import, false in the pool.
fn check<T: frame_system::Config>(
    who: &T::AccountId,
    info: &DispatchInfo,
    len: usize,
    in_block: bool,
) -> Result<BlockUsage, TransactionValidityError> {
    if len > MAX_FREE_LEN {
        return Err(InvalidTransaction::Custom(TOO_LARGE_CODE).into());
    }
    let now = block_number::<T>();
    let window = now / WINDOW;
    if FreeSignerCount::<T>::get(window, who) >= SIGNER_LIMIT {
        return Err(if in_block {
            exhausted()
        } else {
            UnknownTransaction::Custom(SIGNER_LIMIT_CODE).into()
        });
    }
    let mut usage = FreeBlockUsage::get();
    if usage.block != now {
        usage = BlockUsage { block: now, ..Default::default() };
    }
    usage.ref_time = usage.ref_time.saturating_add(info.total_weight().ref_time());
    usage.len = usage.len.saturating_add(len as u64);
    let (max_ref_time, max_len) = ceiling::<T>();
    if usage.ref_time > max_ref_time || usage.len > max_len {
        // In the pool this only happens to a single extrinsic over the whole share, which
        // the size limit already refuses; keep it non-banning anyway.
        return Err(if in_block {
            exhausted()
        } else {
            UnknownTransaction::Custom(SIGNER_LIMIT_CODE).into()
        });
    }
    Ok(usage)
}

/// `validate`: read-only. `in_block` is true when validating for block building or import
/// (`TransactionSource::InBlock`), where refusals are `ExhaustsResources`.
pub fn validate<T: frame_system::Config>(
    who: &T::AccountId,
    info: &DispatchInfo,
    len: usize,
    in_block: bool,
) -> Result<(), TransactionValidityError> {
    check::<T>(who, info, len, in_block).map(|_| ())
}

/// Block check (`prepare`): refuse with `ExhaustsResources`, else count this extrinsic.
pub fn prepare<T: frame_system::Config>(
    who: &T::AccountId,
    info: &DispatchInfo,
    len: usize,
) -> Result<(), TransactionValidityError> {
    let usage = check::<T>(who, info, len, true)?;
    FreeBlockUsage::put(usage);
    let window = usage.block / WINDOW;
    FreeSignerCount::<T>::mutate(window, who, |n| *n = n.saturating_add(1));
    clear_stale::<T>(window);
    Ok(())
}

/// Keep the signer counts bounded: when the window changes, the previous one joins the
/// stale list, and each fee-free extrinsic removes up to `CLEAR_PER_TX` stale entries.
/// A window gains at most one entry per extrinsic and loses up to four, so stale entries
/// never outnumber about a quarter of the extrinsics still to come plus one window.
fn clear_stale<T: frame_system::Config>(window: u32) {
    let current = FreeCurrentWindow::get();
    let mut stale = FreeStaleWindows::get();
    if current != window {
        if FreeSignerCount::<T>::iter_key_prefix(current).next().is_some() {
            // A full list is never expected (each fee-free extrinsic clears four entries and
            // adds at most one). If it happens, the oldest window's leftover entries stay in
            // storage; nothing reads them again.
            if stale.try_push(current).is_err() {
                stale.remove(0);
                let _ = stale.try_push(current);
            }
        }
        FreeCurrentWindow::put(window);
    }
    if let Some(&oldest) = stale.first() {
        // Remove keys one by one through the overlay (a limited `clear_prefix` called twice in
        // one block would count the same backend keys again).
        let keys: sp_std::vec::Vec<T::AccountId> = FreeSignerCount::<T>::iter_key_prefix(oldest)
            .take(CLEAR_PER_TX as usize)
            .collect();
        for key in keys {
            FreeSignerCount::<T>::remove(oldest, key);
        }
        if FreeSignerCount::<T>::iter_key_prefix(oldest).next().is_none() {
            stale.remove(0);
        }
    }
    FreeStaleWindows::put(stale);
}
