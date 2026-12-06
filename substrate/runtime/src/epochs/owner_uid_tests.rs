use super::*;
use crate::subnets::{Admission, Policy, Rules, Split, SubnetCall};

#[test]
fn linked_owner_uid_alone_gets_yuma_privileges_and_handover_moves_them() {
    sp_io::TestExternalities::default().execute_with(|| {
        let cold = [31; 32];
        let first_hot = [32; 32];
        let extra_hot = [33; 32];
        let successor = [34; 32];
        let successor_hot = [35; 32];
        let asset: AssetId = b"OWNERUID".to_vec().try_into().unwrap();
        crate::add_balance(&cold, 5 * subnets::GRAIN_UNIT).unwrap();
        subnets::dispatch(
            &cold,
            &[0; 32],
            20,
            &SubnetCall::RegisterNamedNetwork {
                hotkey: first_hot,
                id: asset.clone(),
                rules: Rules {
                    policy: Policy::Epoch {
                        config: tests::config(Mode::Yuma),
                    },
                    admission: Admission::Open,
                    split: Split {
                        miner: 4100,
                        reviewers: 4100,
                        owner: 1800,
                    },
                },
                fixed: false,
                lot_size: 1,
                max_burn: subnets::GRAIN_UNIT,
            },
        )
        .unwrap();
        let first = operator_for(&asset, &first_hot);
        for (holder, hot) in [(cold, extra_hot), (successor, successor_hot)] {
            enroll_for_coldkey(&asset, &holder, &hot, 21).unwrap();
        }
        subnets::dispatch(&cold, &[0; 32], 21, &SubnetCall::StartCall { netuid: 1 }).unwrap();
        dispatch(
            &cold,
            23,
            &EpochCall::Settle {
                asset: asset.clone(),
            },
        )
        .unwrap();
        let permits = || {
            state(&asset)
                .unwrap()
                .members
                .iter()
                .flatten()
                .map(|m| m.permitted)
                .collect::<Vec<_>>()
        };
        assert_eq!(permits(), [true, false, false]);
        let rotated = [36; 32];
        dispatch(
            &cold,
            24,
            &EpochCall::PrepareHotkey {
                asset: asset.clone(),
                hotkey: rotated,
                operator: Some(first),
            },
        )
        .unwrap();
        dispatch(
            &rotated,
            24,
            &EpochCall::AcceptHotkey {
                asset: asset.clone(),
                coldkey: cold,
            },
        )
        .unwrap();
        assert_eq!(
            owner_operator(&asset, &cold),
            operator_for(&asset, &rotated)
        );
        let grade = EpochCall::SetWeights {
            asset: asset.clone(),
            weights: vec![(0, 10)].try_into().unwrap(),
        };
        assert!(dispatch(&first_hot, 24, &grade).is_err());
        dispatch(&rotated, 24, &grade).unwrap();
        let s = state(&asset).unwrap();
        let voter = s.members[0].as_ref().unwrap();
        assert_eq!(
            valid_weights(&s, designated_operator(&asset, &cold), 0, voter, None).count(),
            1
        );
        assert_eq!(valid_weights(&s, Some(cold), 0, voter, None).count(), 0);
        subnets::change_owner(&asset, &successor).unwrap();
        assert_eq!(permits(), [false, false, true]);
        assert!(dispatch(&rotated, 25, &grade).is_err());
        dispatch(&successor_hot, 25, &grade).unwrap();
        let transferred = operator_for(&asset, &successor_hot);
        // A transferred worker role can never keep the subnet owner's special permit.
        change_linked_cold(&asset, &transferred, &successor, &cold).unwrap();
        assert_eq!(permits(), [false, false, false]);
        assert_eq!(owner_operator(&asset, &successor), successor);
    });
}
