//! SDK genesis starts with zero native units. Every mutation of liquid, bonded,
//! nominated or maturing SILT updates its matching total in the same overlay.
use super::*;
#[derive(Clone, Copy)]
pub(super) enum Bucket {
    Free,
    Bonds,
    Nominations,
    Immature,
}

#[derive(Clone, Default, Debug, Encode, Decode, MaxEncodedLen, TypeInfo, PartialEq, Eq)]
pub struct NativeHoldings {
    pub free: u64,
    pub bonds: u64,
    pub nominations: u64,
    pub immature: u64,
}

pub(super) fn replace(bucket: Bucket, before: u64, after: u64) -> Result<(), String> {
    #[cfg(feature = "sdk")]
    if before != after && sdk::transactions::Enabled::<Runtime>::get() {
        return sdk::transactions::NativeTotals::<Runtime>::try_mutate(|totals| {
            let amount = match bucket {
                Bucket::Free => &mut totals.free,
                Bucket::Bonds => &mut totals.bonds,
                Bucket::Nominations => &mut totals.nominations,
                Bucket::Immature => &mut totals.immature,
            };
            // Use the actual per-record balances on both sides of the write.
            *amount = amount
                .checked_sub(before)
                .and_then(|n| n.checked_add(after))
                .ok_or("native custody total overflow or underflow")?;
            Ok(())
        });
    }
    let _ = (bucket, before, after);
    Ok(())
}

impl NativeHoldings {
    pub fn sum(&self) -> u128 {
        u128::from(self.free)
            + u128::from(self.bonds)
            + u128::from(self.nominations)
            + u128::from(self.immature)
    }

    // Replay tools can enumerate custody while offline. Historic profiles also
    // use the original per-block scan to produce their exact state roots.
    pub fn from_records() -> Result<Self, String> {
        fn sum(mut positions: impl Iterator<Item = u64>) -> Result<u64, String> {
            positions.try_fold(0u64, |total, quantity| {
                total
                    .checked_add(quantity)
                    .ok_or_else(|| "native custody total overflow".into())
            })
        }
        Ok(Self {
            free: sum(Free::<Runtime>::iter_values())?,
            bonds: sum(Bonds::<Runtime>::iter_values())?,
            nominations: sum(Nominees::<Runtime>::iter_values().map(|row| row.0))?,
            immature: sum(Immature::<Runtime>::iter_values().map(|row| row.1))?,
        })
    }
}

pub(super) fn block_holdings() -> Result<u128, String> {
    #[cfg(feature = "sdk")]
    if sdk::transactions::Enabled::<Runtime>::get() {
        return Ok(sdk::transactions::NativeTotals::<Runtime>::get().sum());
    }
    Ok(NativeHoldings::from_records()?.sum())
}
