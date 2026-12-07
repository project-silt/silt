//! SDK genesis starts with zero native units. Every mutation of liquid, bonded,
//! nominated or maturing SILT updates its matching total in the same overlay.
use super::*;

// The testnet runs one election and the signers' SILT payout synchronously.
// A bond and a nomination from the same wallet are separate election inputs.
#[cfg(feature = "sdk")]
pub const MAX_FUNDED_POSITIONS: u64 = 1_024;
#[derive(Clone, Copy)]
pub(super) enum Bucket {
    Free,
    Bonds,
    Nominations,
    Immature,
}

#[derive(Clone, Default, Debug, Encode, Decode, MaxEncodedLen, TypeInfo, PartialEq, Eq)]
pub struct NativeHoldings {
    pub candidates: u64,
    pub nominators: u64,
    pub free: u64,
    pub bonds: u64,
    pub nominations: u64,
    pub immature: u64,
}

pub(super) fn replace(bucket: Bucket, before: u64, after: u64) -> Result<(), String> {
    #[cfg(feature = "sdk")]
    if before != after && sdk::transactions::Enabled::<Runtime>::get() {
        return sdk::transactions::NativeTotals::<Runtime>::try_mutate(|totals| {
            if before == 0 && matches!(bucket, Bucket::Bonds | Bucket::Nominations) {
                // Mining does not yet permit unbonding. Preserve space for the
                // rest of the founding committee as nominators back early miners.
                let seats = if matches!(bucket, Bucket::Nominations) {
                    u64::from(Params::<Runtime>::get().seats)
                } else {
                    0
                };
                if totals
                    .candidates
                    .max(seats)
                    .saturating_add(totals.nominators)
                    >= MAX_FUNDED_POSITIONS
                {
                    return Err(
                        "all testnet chain staking positions for this role are occupied".into(),
                    );
                }
            }
            let count = match bucket {
                Bucket::Bonds => Some(&mut totals.candidates),
                Bucket::Nominations => Some(&mut totals.nominators),
                _ => None,
            };
            if let Some(count) = count {
                if before == 0 {
                    *count = count.checked_add(1).ok_or("position count overflow")?;
                }
                if after == 0 {
                    *count = count.checked_sub(1).ok_or("position count underflow")?;
                }
            }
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
        fn scan(positions: impl Iterator<Item = u64>) -> Result<(u64, u64), String> {
            let (mut grains, mut count) = (0u64, 0u64);
            for amount in positions {
                grains = grains
                    .checked_add(amount)
                    .ok_or("native custody total overflow")?;
                if amount > 0 {
                    count += 1;
                }
            }
            Ok((grains, count))
        }
        let (bonds, candidates) = scan(Bonds::<Runtime>::iter_values())?;
        let (nominations, nominators) = scan(Nominees::<Runtime>::iter_values().map(|row| row.0))?;
        Ok(Self {
            candidates,
            nominators,
            bonds,
            nominations,
            free: scan(Free::<Runtime>::iter_values())?.0,
            immature: scan(Immature::<Runtime>::iter_values().map(|row| row.1))?.0,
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
