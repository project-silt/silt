//! rc14 (Lee, Dec 15): at most ONE hotkey swap in each block, network-wide.
//!
//! A hotkey swap can do about 2.2 s of real work (W26, x86) against 1.07 s declared, so two
//! in one block would overrun it. Until its weight is bounded (January), the fee wrapper
//! (`transaction_payment_wrapper`) applies this limit to every signed extrinsic that
//! carries `swap_hotkey` or `swap_hotkey_v2`, at any depth ([`npos::count_at`]):
//! - a transaction that carries two or more swaps is never valid
//!   (`Invalid(Custom(`[`TWO_SWAPS_CODE`]`))`);
//! - in a block (`prepare`), a second swap is refused with `ExhaustsResources`: the author
//!   skips it and keeps it in the pool for the next block, and nothing is charged.
//! The fee is unchanged: the one read and one write here (about 0.1 ms) are not declared,
//! against the 1.07 s the swap declares.

use crate::{RuntimeCall, npos};
use frame_support::pallet_prelude::OptionQuery;
use frame_support::storage_alias;
use sp_runtime::SaturatedConversion;
use sp_runtime::transaction_validity::{InvalidTransaction, TransactionValidityError};

/// `InvalidTransaction::Custom` code: a transaction with more than one hotkey swap.
pub const TWO_SWAPS_CODE: u8 = 214;

/// The block that last included a hotkey swap.
#[storage_alias]
pub type LastHotkeySwapBlock = StorageValue<SiltSwapLimit, u32, OptionQuery>;

fn is_swap(call: &RuntimeCall) -> bool {
    matches!(
        call,
        RuntimeCall::SubtensorModule(
            pallet_subtensor::Call::swap_hotkey { .. } | pallet_subtensor::Call::swap_hotkey_v2 { .. }
        )
    )
}

/// How many hotkey swaps `call` carries.
pub fn swaps(call: &RuntimeCall) -> u32 {
    npos::count_at(call, 0, &is_swap)
}

/// Pool and block validation: a transaction with two or more swaps can never be included.
pub fn validate(call: &RuntimeCall) -> Result<(), TransactionValidityError> {
    if swaps(call) > 1 {
        return Err(InvalidTransaction::Custom(TWO_SWAPS_CODE).into());
    }
    Ok(())
}

/// Block building and import: the first swap of a block is recorded, a second is refused.
pub fn prepare(call: &RuntimeCall) -> Result<(), TransactionValidityError> {
    match swaps(call) {
        0 => Ok(()),
        1 => {
            let now = frame_system::Pallet::<crate::Runtime>::block_number().saturated_into::<u32>();
            if LastHotkeySwapBlock::get() == Some(now) {
                return Err(InvalidTransaction::ExhaustsResources.into());
            }
            LastHotkeySwapBlock::put(now);
            Ok(())
        }
        _ => Err(InvalidTransaction::Custom(TWO_SWAPS_CODE).into()),
    }
}

impl crate::transaction_payment_wrapper::BlockCallLimits<RuntimeCall> for crate::Runtime {
    fn validate_call_limits(call: &RuntimeCall) -> Result<(), TransactionValidityError> {
        validate(call)
    }
    fn prepare_call_limits(call: &RuntimeCall) -> Result<(), TransactionValidityError> {
        prepare(call)
    }
}
