use super::*;
use crate::epochs::roster::{Policy as RosterPolicy, Replacement};

fn set(
    asset: &AssetId,
    owner: u8,
    height: u32,
    version: u32,
    capacity: u16,
    rule: Option<Replacement>,
) -> Result<()> {
    dispatch(
        &account(owner),
        height,
        &EpochCall::SetRosterPolicy {
            asset: asset.clone(),
            version,
            policy: RosterPolicy {
                capacity: Some(capacity),
                replacement: rule,
            },
        },
    )
}
fn claim(asset: &AssetId, tag: u8, height: u32) -> Result<()> {
    dispatch(
        &account(tag),
        height,
        &EpochCall::Enroll {
            asset: asset.clone(),
        },
    )
}
fn rule(immunity: u32) -> Replacement {
    Replacement {
        immunity_blocks: immunity,
        min_nonimmune: None,
        owner_protected: 1,
    }
}

#[test]
fn strict_immunity_last_settled_emission_and_protected_owner_choose_only_the_eligible_uid() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = create(b"VECTOR", Mode::Null, 10);
        assert!(set(&a, 88, 11, 1, 3, Some(rule(4))).is_err());
        set(&a, 99, 11, 1, 3, Some(rule(4))).unwrap();
        enroll(&a, 99, 11);
        enroll(&a, 1, 11);
        enroll(&a, 2, 12);
        assert!(claim(&a, 3, 13).unwrap_err().contains("immunity"));
        run(&a, 14).unwrap();
        // Both UID 1 and 2 are mature at 16. The older, better-earning miner keeps its slot.
        let mut metrics = discovery::LastMetrics::get(&a).unwrap();
        metrics[1].emission = 20;
        metrics[2].emission = 1;
        discovery::LastMetrics::insert(&a, metrics);
        claim(&a, 3, 16).unwrap();
        let s = state(&a).unwrap();
        assert_eq!(
            s.members
                .iter()
                .flatten()
                .map(|m| m.account)
                .collect::<Vec<_>>(),
            vec![account(99), account(1), account(3)]
        );
        assert_eq!(s.members[2].as_ref().unwrap().registered, 16);
        assert!(set(&a, 99, 16, 2, 2, None).is_err());
        assert!(set(&a, 99, 16, 1, 4, None).is_err());
        subnets::dispatch(
            &account(99),
            &[7; 32],
            16,
            &SubnetCall::Freeze {
                id: a.clone(),
                version: 2,
            },
        )
        .unwrap();
        assert!(set(&a, 99, 17, 3, 5, None).is_err());
    });
}

#[test]
fn bittensor_fallback_protects_the_mature_floor_and_breaks_ties_by_age_then_uid() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = create(b"VECTOR", Mode::Null, 10);
        let mut p = rule(4);
        p.min_nonimmune = Some(1);
        set(&a, 99, 11, 1, 4, Some(p)).unwrap();
        enroll(&a, 99, 11);
        enroll(&a, 1, 11);
        run(&a, 14).unwrap();
        enroll(&a, 2, 15);
        enroll(&a, 3, 15);
        claim(&a, 4, 16).unwrap(); // one mature nonowner; immune (UID 2) goes first
        let s = state(&a).unwrap();
        assert_eq!(s.members[1].as_ref().unwrap().account, account(1));
        assert_eq!(s.members[2].as_ref().unwrap().account, account(4));
        set(&a, 99, 16, 2, 4, None).unwrap();
        assert_eq!(claim(&a, 5, 16).unwrap_err(), "epoch roster is full");
    });
}

#[test]
fn fee_gate_replacement_rolls_back_failed_payment_and_preserves_retired_linked_custody() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = create(b"VECTOR", Mode::Null, 10);
        let mut rules = subnets::get(&a).unwrap().rules;
        rules.admission = Admission::Fee {
            asset: subnets::FeeAsset::Silt,
            amount: 70,
            capacity: Some(1),
        };
        subnets::dispatch(
            &account(99),
            &[7; 32],
            10,
            &SubnetCall::Edit {
                id: a.clone(),
                version: 1,
                rules,
            },
        )
        .unwrap();
        set(
            &a,
            99,
            11,
            2,
            1,
            Some(Replacement {
                owner_protected: 0,
                ..rule(0)
            }),
        )
        .unwrap();
        let claim_gate = |tag, cold, h, max| {
            subnets::dispatch(
                &account(tag),
                &[7; 32],
                h,
                &SubnetCall::RegisterUid {
                    id: a.clone(),
                    version: 3,
                    proof_nonce: None,
                    coldkey: cold,
                    max_admission: max,
                },
            )
        };
        dispatch(
            &account(1),
            11,
            &EpochCall::PrepareHotkey {
                asset: a.clone(),
                hotkey: account(2),
                operator: None,
            },
        )
        .unwrap();
        crate::add_balance(&account(2), 100).unwrap();
        claim_gate(2, Some(account(1)), 11, 70).unwrap();
        let retired = operator_for(&a, &account(2));
        run(&a, 14).unwrap();
        let backer = account(77);
        let backing = delegation::position(&a, &account(1), &retired).stake / 10;
        let withdraw = |who: &Account, amount, height| {
            delegation::dispatch(
                who,
                height,
                &delegation::DelegationCall::Withdraw {
                    asset: a.clone(),
                    validator: retired,
                    amount,
                },
            )
        };
        withdraw(&account(1), Some(backing), 15).unwrap();
        subnets::debit(&a, &account(1), backing).unwrap();
        subnets::credit(&a, &backer, backing).unwrap();
        delegation::dispatch(
            &backer,
            15,
            &delegation::DelegationCall::Stake {
                asset: a.clone(),
                validator: retired,
                amount: backing,
            },
        )
        .unwrap();
        let before = delegation::position(&a, &account(1), &retired).stake;
        assert!(before > 0);
        let old = state(&a).unwrap();
        assert!(claim_gate(3, None, 15, 69).unwrap_err().contains("maximum"));
        assert!(claim_gate(3, None, 15, 70).is_err()); // not funded
        assert_eq!(state(&a).unwrap(), old);
        assert!(subnets::admitted(&a, &account(2)));
        assert_eq!(hotkeys::roles(&a, &retired).1, Some(account(2)));
        crate::add_balance(&account(3), 100).unwrap();
        claim_gate(3, None, 16, 70).unwrap();
        assert!(subnets::admitted(&a, &account(3)) && !subnets::admitted(&a, &account(2)));
        assert_eq!(subnets::get(&a).unwrap().occupied, 1);
        assert_eq!(
            state(&a).unwrap().members[0].as_ref().unwrap().account,
            account(3)
        );
        assert!(signing_operator(&a, &account(2)).is_err());
        assert_eq!(
            delegation::position(&a, &account(1), &retired).stake,
            before
        );
        assert_eq!(delegation::position(&a, &account(3), &retired).stake, 0);
        assert_eq!(delegation::position(&a, &backer, &retired).stake, backing);
        withdraw(&backer, None, 16).unwrap();
        assert_eq!(subnets::balance(&a, &backer), backing);
        // The same keypair can register again and reclaim its historical operator.
        crate::add_balance(&account(2), 100).unwrap();
        dispatch(
            &account(1),
            17,
            &EpochCall::PrepareHotkey {
                asset: a.clone(),
                hotkey: account(2),
                operator: None,
            },
        )
        .unwrap();
        claim_gate(2, Some(account(1)), 17, 70).unwrap();
        assert_eq!(
            state(&a).unwrap().members[0].as_ref().unwrap().account,
            retired
        );
        assert_eq!(
            delegation::position(&a, &account(1), &retired).stake,
            before
        );
    });
}

#[test]
fn a_failed_pow_claim_neither_evicts_nor_releases_a_gate_slot() {
    sp_io::TestExternalities::default().execute_with(|| {
        let a = create(b"VECTOR", Mode::Yuma, 10);
        let mut rules = subnets::get(&a).unwrap().rules;
        rules.admission = Admission::Pow {
            bits: 4,
            capacity: Some(1),
        };
        subnets::dispatch(
            &account(99),
            &[7; 32],
            10,
            &SubnetCall::Edit {
                id: a.clone(),
                version: 1,
                rules,
            },
        )
        .unwrap();
        set(
            &a,
            99,
            11,
            2,
            1,
            Some(Replacement {
                owner_protected: 0,
                ..rule(0)
            }),
        )
        .unwrap();
        let nonce = |tag, valid| {
            (0..10000)
                .find(|&i| {
                    (subnets::admission_hash(&[7; 32], &a, &account(tag), 3, 0, i)[0] >> 4 == 0)
                        == valid
                })
                .unwrap()
        };
        let pow = |tag, valid| {
            subnets::dispatch(
                &account(tag),
                &[7; 32],
                12,
                &SubnetCall::RegisterUid {
                    id: a.clone(),
                    version: 3,
                    proof_nonce: Some(nonce(tag, valid)),
                    coldkey: None,
                    max_admission: 0,
                },
            )
        };
        pow(1, true).unwrap();
        assert!(pow(2, false)
            .unwrap_err()
            .contains("insufficient admission work"));
        assert!(subnets::admitted(&a, &account(1)));
        assert_eq!(
            state(&a).unwrap().members[0].as_ref().unwrap().account,
            account(1)
        );
        pow(2, true).unwrap();
        assert!(!subnets::admitted(&a, &account(1)));
        assert!(subnets::admitted(&a, &account(2)));
        assert_eq!(subnets::get(&a).unwrap().occupied, 1);
    });
}
