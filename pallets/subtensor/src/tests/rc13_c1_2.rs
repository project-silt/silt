//! rc13 (C1-2): the daily swap-record clean-up reads a bounded number of rows per block.
//! Each test failed on rc12 (a420d3731) before its fix.
#![allow(clippy::indexing_slicing)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::arithmetic_side_effects)]
use super::mock::*;
use crate::*;
use sp_core::U256;
use subtensor_runtime_common::NetUid;
use sp_core::Get;

// C1-2: the daily swap-record clean-up removes at most 512 rows per block and finishes
// the subnet in the following blocks. rc12 deleted every expired row in one block.
#[test]
fn c1_2_swap_record_cleanup_is_bounded_per_block() {
    new_test_ext(0).execute_with(|| {
        let netuid = add_dynamic_network(&U256::from(1002), &U256::from(1001));
        assert_eq!(netuid, NetUid::from(1));
        let interval: u64 = <Test as Config>::HotkeySwapOnSubnetInterval::get();
        let block = interval * 3 + 1; // the netuid-1 slot
        System::set_block_number(block);
        for i in 0..2_000u64 {
            LastHotkeySwapOnNetuid::<Test>::insert(netuid, U256::from(10_000 + i), 1u64);
            StakeMoveCooldownUntil::<Test>::insert(netuid, U256::from(20_000 + i), 1u64);
        }
        LastHotkeySwapOnNetuid::<Test>::insert(netuid, U256::from(9), block);
        let rows = || {
            LastHotkeySwapOnNetuid::<Test>::iter_prefix(netuid).count()
                + StakeMoveCooldownUntil::<Test>::iter_prefix(netuid).count()
        };

        SubtensorModule::clean_up_hotkey_swap_records(block.into());
        assert!(rows() >= 4_001 - 512, "one block removed {} rows", 4_001 - rows());

        for b in 1..=10u64 {
            System::set_block_number(block + b);
            SubtensorModule::clean_up_hotkey_swap_records((block + b).into());
        }
        assert_eq!(rows(), 1, "every expired row is removed, the live one kept");
        assert!(LastHotkeySwapOnNetuid::<Test>::contains_key(netuid, U256::from(9)));
    });
}

// C1-2: 100,000 expired swap records on one subnet; the slowest block of the clean-up.
#[test]
#[ignore = "load timing, run by hand"]
fn rc13_load_c1_2_100k_swap_records() {
    new_test_ext(0).execute_with(|| {
        let netuid = add_dynamic_network(&U256::from(1002), &U256::from(1001));
        let interval: u64 = <Test as Config>::HotkeySwapOnSubnetInterval::get();
        let block = interval * 3 + 1;
        for i in 0..100_000u64 {
            LastHotkeySwapOnNetuid::<Test>::insert(netuid, U256::from(1_000_000 + i), 1u64);
        }
        let mut slowest = std::time::Duration::ZERO;
        for b in 0..400u64 {
            System::set_block_number(block + b);
            let t = std::time::Instant::now();
            SubtensorModule::clean_up_hotkey_swap_records((block + b).into());
            slowest = slowest.max(t.elapsed());
        }
        println!(
            "C1-2 100k records: slowest block {:?}, rows left {}",
            slowest,
            LastHotkeySwapOnNetuid::<Test>::iter_prefix(netuid).count()
        );
    });
}
