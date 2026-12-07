//! Disposable localnet protocol. Slot numbers count three-second intervals since Unix epoch.
pub const ENGINE: [u8; 4] = *b"SLTS";
pub const SLOT_MS: u64 = 3_000;
pub const fn slot_at(unix_ms: u64) -> u64 {
    unix_ms / SLOT_MS
}

pub fn check_child(parent: u64, child: u64) -> Result<(), &'static str> {
    if child <= parent {
        return Err("staking slot must advance past its parent");
    }
    Ok(())
}

pub fn live_slot(parent: u64, unix_ms: u64) -> Result<u64, &'static str> {
    let current = slot_at(unix_ms);
    check_child(parent, current)?;
    Ok(current)
}

// A new proposal uses the current slot. A certified lock may preserve an older
// header across view changes. Historical certified imports never read a clock.
pub fn check_prepare(proposed: u64, unix_ms: u64, locked: bool) -> Result<(), &'static str> {
    let current = slot_at(unix_ms);
    if proposed > current || (!locked && proposed != current) {
        return Err("proposal is outside its authorized staking slot");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_clocks_use_the_same_epoch_and_boundaries() {
        assert_eq!(slot_at(2_999), 0);
        assert_eq!(slot_at(3_000), 1);
        assert_eq!(slot_at(5_999), 1);
        assert_eq!(slot_at(6_000), 2);
    }

    #[test]
    fn missed_slots_never_create_catchup_blocks() {
        assert_eq!(live_slot(10, 42_000), Ok(14));
        assert!(live_slot(14, 44_999).is_err());
        assert_eq!(live_slot(14, 45_000), Ok(15));
    }

    #[test]
    fn fresh_slots_and_recovery_are_distinct() {
        assert!(check_prepare(12, 36_050, false).is_ok());
        assert!(check_prepare(11, 36_050, false).is_err());
        assert!(check_prepare(11, 36_050, true).is_ok());
        assert!(check_prepare(13, 36_050, true).is_err());
    }

    #[test]
    fn rollback_and_overflow_do_not_reopen_a_slot() {
        assert!(live_slot(10, 29_999).is_err());
        assert!(check_child(u64::MAX, 0).is_err());
        assert!(check_child(u64::MAX, u64::MAX).is_err());
        assert!(check_child(slot_at(u64::MAX) - 1, slot_at(u64::MAX)).is_ok());
    }
}
