//! Shared staking slots. Wall clocks govern live proposals only; block execution uses parent state.
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use scale_info::TypeInfo;

pub const ENGINE: [u8; 4] = *b"SLTS";
pub const SLOT_MS: u64 = 3_000;
// With clocks up to 350 ms either side of UTC, a fresh proposal at 800 ms
// is already in the same slot at the slowest voter. Stop starting proposals
// late in the slot, leaving time to build, transmit and prepare the block.
const OPEN_MS: u64 = 800;
const CLOSE_MS: u64 = 1_550;

#[derive(Clone, Copy, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo)]
pub enum Phase {
    WaitingForHandoff,
    Active(u64),
}

pub const fn slot_at(ms: u64) -> u64 {
    ms / SLOT_MS
}

pub fn check_child(parent: u64, child: u64) -> Result<(), &'static str> {
    if child <= parent {
        return Err("staking slot must advance past its parent");
    }
    Ok(())
}

pub fn author_slot(parent: u64, now: u64) -> Result<u64, &'static str> {
    let slot = slot_at(now);
    check_child(parent, slot)?;
    if !(OPEN_MS..CLOSE_MS).contains(&(now % SLOT_MS)) {
        return Err("waiting for the shared staking proposal window");
    }
    Ok(slot)
}

// A prepared quorum can recover its exact older block across a view change.
pub fn check_prepare(slot: u64, now: u64, locked: bool) -> Result<(), &'static str> {
    let current = slot_at(now);
    if slot > current || (!locked && slot != current) {
        return Err("proposal is outside its authorized staking slot");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn author_window_is_bounded_and_parent_never_reused() {
        let start = 10 * SLOT_MS;
        assert!(author_slot(9, start + OPEN_MS - 1).is_err());
        assert_eq!(author_slot(9, start + OPEN_MS), Ok(10));
        assert_eq!(author_slot(9, start + CLOSE_MS - 1), Ok(10));
        assert!(author_slot(9, start + CLOSE_MS).is_err());
        assert!(author_slot(10, start + OPEN_MS).is_err());
        assert!(author_slot(11, start + OPEN_MS).is_err());
        assert!(check_child(u64::MAX, 0).is_err());
    }

    #[test]
    fn opposite_clock_offsets_allow_a_fresh_prepare_at_both_window_edges() {
        for elapsed in [OPEN_MS, CLOSE_MS - 1] {
            let local = 10 * SLOT_MS + elapsed;
            let slot = author_slot(6, local).unwrap();
            for peer in [local - 700, local + 700 + 200] {
                assert!(check_prepare(slot, peer, false).is_ok());
            }
        }
    }

    #[test]
    fn recovery_preserves_an_authenticated_past_slot_and_rejects_future_slots() {
        assert!(check_prepare(9, 10 * SLOT_MS, true).is_ok());
        assert!(check_prepare(9, 10 * SLOT_MS, false).is_err());
        assert!(check_prepare(11, 10 * SLOT_MS, true).is_err());
        assert!(check_prepare(11, 10 * SLOT_MS, false).is_err());
    }
}
