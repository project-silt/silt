//! rc13 (FREE-1 5b): the pool refuses fee-free weight rows that dispatch would refuse.
//! Each test failed on rc12 (a420d3731) before its fix.
#![allow(clippy::indexing_slicing)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::arithmetic_side_effects)]
use super::mock::*;
use crate::*;
use sp_core::U256;
use subtensor_runtime_common::NetUid;

// FREE-1 5b: with commit-reveal off, the pool refuses a fee-free set_weights row that
// dispatch would refuse (duplicate or invalid uids, unequal lengths, too short), and still
// admits a valid one.
#[test]
fn free1_set_weights_bad_rows_are_refused_by_the_pool() {
    new_test_ext(1).execute_with(|| {
        let netuid = NetUid::from(1);
        add_network(netuid, 5, 0);
        let (a, b) = (U256::from(1), U256::from(2));
        register_ok_neuron(netuid, a, U256::from(11), 100_000);
        register_ok_neuron(netuid, b, U256::from(12), 200_000);
        SubtensorModule::set_commit_reveal_weights_enabled(netuid, false);
        SubtensorModule::set_weights_set_rate_limit(netuid, 0);
        SubtensorModule::set_stake_threshold(0);
        SubtensorModule::set_min_allowed_weights(netuid, 1);
        let uid_a = SubtensorModule::get_uid_for_net_and_hotkey(netuid, &a).unwrap();
        SubtensorModule::set_validator_permit_for_uid(netuid, uid_a, true);
        let version_key = SubtensorModule::get_weights_version_key(netuid);
        let check = |dests: Vec<u16>, weights: Vec<u16>| {
            let call = crate::Call::<Test>::set_weights {
                netuid,
                dests: dests.clone(),
                weights: weights.clone(),
                version_key,
            };
            let pool = crate::guards::CheckWeights::<Test>::check(&a, &call);
            if pool.is_err() {
                // Never refuse what dispatch would accept.
                let dispatched = SubtensorModule::set_weights(
                    RuntimeOrigin::signed(a),
                    netuid,
                    dests,
                    weights,
                    version_key,
                );
                assert!(dispatched.is_err(), "the pool refused a row dispatch accepts");
            }
            pool
        };
        assert_eq!(check(vec![0, 0], vec![1, 1]), Err(Error::<Test>::DuplicateUids));
        assert_eq!(check(vec![0, 99], vec![1, 1]), Err(Error::<Test>::UidVecContainInvalidOne));
        assert_eq!(check(vec![0, 1], vec![1]), Err(Error::<Test>::WeightVecNotEqualSize));
        SubtensorModule::set_min_allowed_weights(netuid, 2);
        assert_eq!(check(vec![1], vec![1]), Err(Error::<Test>::WeightVecLengthIsLow));
        SubtensorModule::set_min_allowed_weights(netuid, 1);
        // The max-weight rule is checked too, but its limit is fixed at u16::MAX on Silt
        // (`get_max_weight_limit`), so no row breaks it.
        assert_eq!(check(vec![0, 1], vec![1, 1]), Ok(()));
    });
}
