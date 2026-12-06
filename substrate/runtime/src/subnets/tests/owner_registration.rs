#[path = "miner_registration.rs"]
mod miners;

use super::*;
use crate::{
    epochs,
    holder::{self, Answer, Query},
};

const REGISTERED_AT: u32 = 100;

fn register_network(cold: Account, hot: Account, height: u32, max_burn: u64) -> Result<(), String> {
    dispatch(
        &cold,
        &GENESIS,
        height,
        &SubnetCall::RegisterNetwork {
            hotkey: hot,
            max_burn,
        },
    )
}

fn start(cold: Account, height: u32, netuid: u64) -> Result<(), String> {
    dispatch(&cold, &GENESIS, height, &SubnetCall::StartCall { netuid })
}

fn schedule(netuid: u64, height: u32) -> Option<lifecycle::StartSchedule> {
    crate::System::set_block_number(height);
    match holder::execute(Query::SubnetStartSchedule { netuid }) {
        Answer::SubnetStartSchedule(detail) => detail,
        _ => panic!("wrong holder answer for start schedule"),
    }
}

fn rejected_without_writes(operation: impl FnOnce() -> Result<(), String>) {
    let root = || sp_io::storage::root(sp_runtime::StateVersion::V1);
    let before = root();
    assert!(operation().is_err(), "operation unexpectedly succeeded");
    assert_eq!(root(), before, "rejected operation wrote consensus storage");
}

#[test]
fn registration_assigns_uid_zero_and_reports_the_coldkeys_exact_registration() {
    setup(|| {
        let r = REGISTERED_AT;
        let price = registration_price(r).unwrap();
        assert!(schedule(1, r).is_none());
        assert!(matches!(
            holder::execute(Query::LastSubnetRegistration { owner: OWNER }),
            Answer::LastSubnetRegistration(None)
        ));
        rejected_without_writes(|| register_network(OWNER, WORKER, r, price - 1));
        rejected_without_writes(|| register_network(BUYER, WORKER, r, price));
        register_network(OWNER, WORKER, r, price).unwrap();
        let asset = id("SN-1");
        let detail = schedule(1, r).unwrap();
        assert_eq!(
            (
                detail.netuid,
                detail.asset,
                detail.owner,
                detail.registered_at
            ),
            (1, asset.clone(), OWNER, r)
        );
        assert_eq!(detail.earliest_start_block, r + detail.start_call_delay);
        assert!(!detail.legacy);
        assert_eq!(
            (detail.first_emission_block, detail.pending_emission),
            (None, 0)
        );
        let Answer::LastSubnetRegistration(Some(receipt)) =
            holder::execute(Query::LastSubnetRegistration { owner: OWNER })
        else {
            panic!("missing registration receipt")
        };
        assert_eq!(
            (
                receipt.netuid,
                receipt.asset,
                receipt.registered_at,
                receipt.hotkey
            ),
            (1, asset.clone(), r, WORKER)
        );
        assert!(matches!(
            holder::execute(Query::LastSubnetRegistration { owner: WORKER }),
            Answer::LastSubnetRegistration(None)
        ));
        assert_eq!(get(&asset).unwrap().registration_burn, price);
        assert_eq!(NativeBurned::<Runtime>::get(), price);
        assert_eq!(Free::<Runtime>::get(OWNER), 100 * GRAIN_UNIT - price);
        let neurons = epochs::discovery::neurons(&asset).unwrap();
        assert_eq!(neurons.len(), 1);
        assert_eq!(
            (neurons[0].uid, neurons[0].coldkey, neurons[0].hotkey),
            (0, OWNER, WORKER)
        );
    });
}

#[test]
fn same_block_registrations_compete_on_price_and_share_no_work_key_across_coldkeys() {
    setup(|| {
        let r = REGISTERED_AT;
        Free::<Runtime>::insert(BUYER, 100 * GRAIN_UNIT);
        register_network(OWNER, WORKER, r, GRAIN_UNIT).unwrap();
        rejected_without_writes(|| register_network(BUYER, WORKER, r, 2 * GRAIN_UNIT));
        rejected_without_writes(|| register_network(BUYER, A, r, 2 * GRAIN_UNIT - 1));
        register_network(BUYER, A, r, 2 * GRAIN_UNIT).unwrap();
        crate::NextNonce::<Runtime>::insert(OWNER, 1);
        register_network(OWNER, WORKER, r, 4 * GRAIN_UNIT).unwrap();
        assert_eq!(NativeBurned::<Runtime>::get(), 7 * GRAIN_UNIT);
        for (netuid, cold, hot) in [(1, OWNER, WORKER), (2, BUYER, A), (3, OWNER, WORKER)] {
            let detail = schedule(netuid, r).unwrap();
            let neurons = epochs::discovery::neurons(&detail.asset).unwrap();
            assert_eq!(neurons.len(), 1);
            assert_eq!(
                (neurons[0].uid, neurons[0].coldkey, neurons[0].hotkey),
                (0, cold, hot)
            );
        }
        for (owner, netuid) in [(OWNER, 3), (BUYER, 2)] {
            let Answer::LastSubnetRegistration(Some(receipt)) =
                holder::execute(Query::LastSubnetRegistration { owner })
            else {
                panic!("missing registration receipt")
            };
            assert_eq!(receipt.netuid, netuid);
        }
    });
}

#[test]
fn delayed_start_excludes_old_epochs_and_begins_at_exactly_the_next_block() {
    setup(|| {
        let r = REGISTERED_AT;
        register_network(OWNER, WORKER, r, u64::MAX).unwrap();
        let asset = id("SN-1");
        let tempo = epochs::state(&asset).unwrap().config.tempo;
        let earliest = schedule(1, r).unwrap().earliest_start_block;
        let activate = earliest + 3 * tempo + 7;
        let settle = epochs::EpochCall::Settle {
            asset: asset.clone(),
        };
        rejected_without_writes(|| start(WORKER, activate, 1));
        rejected_without_writes(|| start(OWNER, activate, 999));
        rejected_without_writes(|| start(OWNER, earliest - 1, 1));
        for height in [r, r + tempo, activate - 1] {
            epochs::on_height(height).unwrap();
            rejected_without_writes(|| epochs::dispatch(&BUYER, height, &settle));
            assert_eq!(schedule(1, height).unwrap().pending_emission, 0);
            assert_eq!(get(&asset).unwrap().issued, 0);
        }
        let epoch_rules = get(&asset).unwrap().rules;
        rejected_without_writes(|| {
            dispatch(
                &OWNER,
                &GENESIS,
                r,
                &register("ALT", epoch_rules.clone(), false, None, u64::MAX),
            )
        });
        dispatch(
            &OWNER,
            &GENESIS,
            r,
            &register("TASK", objective(), false, None, u64::MAX),
        )
        .unwrap();
        rejected_without_writes(|| {
            dispatch(
                &OWNER,
                &GENESIS,
                r,
                &SubnetCall::Edit {
                    id: id("TASK"),
                    version: 1,
                    rules: epoch_rules,
                },
            )
        });
        rejected_without_writes(|| {
            dispatch(
                &OWNER,
                &GENESIS,
                activate - 1,
                &SubnetCall::Edit {
                    id: asset.clone(),
                    version: 1,
                    rules: objective(),
                },
            )
        });
        rejected_without_writes(|| {
            dispatch(
                &OWNER,
                &GENESIS,
                activate - 1,
                &objective_job(&asset, 1, activate),
            )
        });
        start(OWNER, activate, 1).unwrap();
        assert_eq!(
            schedule(1, activate).unwrap().first_emission_block,
            Some(activate + 1)
        );
        assert_eq!(schedule(1, activate).unwrap().pending_emission, 0);
        assert_eq!(
            schedule(1, activate + 1).unwrap().pending_emission,
            INITIAL_SUBSIDY
        );
        for height in [activate, activate + 1] {
            rejected_without_writes(|| start(OWNER, height, 1));
        }
        // Subtensor seeds LastEpochBlock one block behind this subnet's registration
        // (netuid 1). Its first settlement after activation is on that tempo grid.
        let origin = r - 1;
        let boundary = origin + ((activate - origin) / tempo + 1) * tempo;
        let earned_blocks = u64::from(boundary - activate);
        assert_eq!(
            schedule(1, boundary - 1).unwrap().pending_emission,
            (earned_blocks - 1) * INITIAL_SUBSIDY
        );
        epochs::on_height(boundary).unwrap();
        let receipt = epochs::state(&asset)
            .unwrap()
            .last
            .expect("first settled epoch");
        assert_eq!(
            (receipt.through, receipt.scheduled),
            (boundary, earned_blocks * INITIAL_SUBSIDY)
        );
        assert_eq!(schedule(1, boundary).unwrap().pending_emission, 0);
        assert_eq!(
            schedule(1, boundary + 1).unwrap().pending_emission,
            INITIAL_SUBSIDY
        );
        assert_eq!(get(&asset).unwrap().issued, receipt.issued);
    });
}

#[test]
fn immediate_start_and_handover_use_current_owner_and_roll_back_impossible_epoch_deadline() {
    setup(|| {
        let r = REGISTERED_AT;
        register_network(OWNER, WORKER, r, u64::MAX).unwrap();
        let detail = schedule(1, r).unwrap();
        assert_eq!(detail.start_call_delay, 0);
        assert_eq!(detail.earliest_start_block, r);
        change_owner(&detail.asset, &BUYER).unwrap();
        assert_eq!(schedule(1, r).unwrap().owner, BUYER);
        rejected_without_writes(|| start(OWNER, r, 1));
        rejected_without_writes(|| start(BUYER, u32::MAX, 1));
        start(BUYER, r, 1).unwrap();
        assert_eq!(schedule(1, r).unwrap().first_emission_block, Some(r + 1));
    });
}

#[test]
fn historical_supply_and_open_work_survive_upgrade() {
    // A v34 runtime registered V34 at 100 and opened an objective task at 101.
    // This is SCALE(Vec<(raw trie key, raw value)>) from that runtime's externalities.
    sp_io::TestExternalities::default().execute_with(|| {
        let r = REGISTERED_AT;
        let asset = id("V34");
        let mut snapshot = &include_bytes!("v34-open-objective.scale")[..];
        for (key, value) in Vec::<(Vec<u8>, Vec<u8>)>::decode(&mut snapshot).unwrap() {
            sp_io::storage::set(&key, &value);
        }
        assert!(snapshot.is_empty());
        assert_eq!(Free::<Runtime>::get(OWNER), 99 * GRAIN_UNIT);
        assert_eq!(NativeBurned::<Runtime>::get(), GRAIN_UNIT);
        let before = get(&asset).unwrap();
        let legacy = schedule(1, r + 1).unwrap();
        assert!(legacy.legacy);
        assert_eq!(
            (legacy.asset, legacy.owner, legacy.registered_at),
            (asset.clone(), OWNER, r)
        );
        rejected_without_writes(|| start(OWNER, r + 1, 1));
        assert_eq!(before, get(&asset).unwrap());
        dispatch(&WORKER, &GENESIS, r + 2, &integer(&asset, 1, 1)).unwrap();
        assert_eq!(balance(&asset, &WORKER), INITIAL_SUBSIDY);
        register_network(OWNER, A, r + 2, u64::MAX).unwrap();
        assert_eq!(schedule(2, r + 2).unwrap().first_emission_block, None);
        assert_eq!(get(&asset).unwrap().issued, INITIAL_SUBSIDY);
    });
}

#[test]
fn subnet_age_halving_is_relative_to_registration_even_after_a_late_start() {
    for wait in [0, ERA - 1, ERA, ERA + 17] {
        setup(|| {
            let r = REGISTERED_AT;
            let s = r + wait;
            register_network(OWNER, WORKER, r, u64::MAX).unwrap();
            assert_eq!(schedule(1, s).unwrap().pending_emission, 0);
            start(OWNER, s, 1).unwrap();
            assert_eq!(schedule(1, s).unwrap().first_emission_block, Some(s + 1));
            assert_eq!(schedule(1, s).unwrap().pending_emission, 0);
            for age in [wait + 1, wait + 2, 2 * ERA + 1] {
                let expected = crate::issued_through(age) - crate::issued_through(wait);
                assert_eq!(schedule(1, r + age).unwrap().pending_emission, expected);
            }
            assert_eq!(
                schedule(1, s + 1).unwrap().pending_emission,
                if wait >= ERA {
                    INITIAL_SUBSIDY / 2
                } else {
                    INITIAL_SUBSIDY
                }
            );
        });
    }
}

#[test]
fn network_identifiers_remain_permanent_across_the_subtensor_u16_limit() {
    setup(|| {
        let r = REGISTERED_AT;
        register_network(OWNER, WORKER, r, GRAIN_UNIT).unwrap();
        let original = get(&id("SN-1")).unwrap();
        LastNetuid::put(u64::from(u16::MAX));
        register_network(BUYER, A, r, 2 * GRAIN_UNIT).unwrap_err();
        Free::<Runtime>::insert(BUYER, 10 * GRAIN_UNIT);
        register_network(BUYER, A, r, 2 * GRAIN_UNIT).unwrap();
        let large = schedule(65_536, r).unwrap();
        assert_eq!((large.asset, large.owner), (id("SN-65536"), BUYER));
        assert_eq!(get(&id("SN-1")).unwrap(), original);
        rejected_without_writes(|| start(OWNER, r, 65_536));
        start(BUYER, r, 65_536).unwrap();
        assert_eq!(schedule(1, r).unwrap().first_emission_block, None);
    });
}

#[test]
fn settling_an_empty_window_does_not_leave_expired_emissions_pending() {
    setup(|| {
        let r = REGISTERED_AT;
        register_network(OWNER, WORKER, r, u64::MAX).unwrap();
        let asset = id("SN-1");
        let operator = epochs::discovery::neurons(&asset).unwrap()[0].account;
        let retire = epochs::EpochCall::RetireHotkey {
            asset: asset.clone(),
            operator,
        };
        epochs::dispatch(&OWNER, r, &retire).unwrap();
        start(OWNER, r, 1).unwrap();
        let boundary = r - 1 + epochs::state(&asset).unwrap().config.tempo;
        epochs::on_height(boundary).unwrap();
        let receipt = epochs::state(&asset).unwrap().last.unwrap();
        assert_eq!(receipt.issued, 0);
        let closed = schedule(1, boundary).unwrap();
        assert_eq!(
            closed.lapsed_emission,
            u64::from(boundary - r) * INITIAL_SUBSIDY
        );
        assert_eq!(
            closed.gross_emission,
            closed.lapsed_emission + closed.settled_emission + closed.pending_emission
        );
        assert_eq!(closed.pending_emission, 0);
        assert_eq!(
            schedule(1, boundary + 1).unwrap().pending_emission,
            INITIAL_SUBSIDY
        );
    });
}

#[test]
fn signed_registration_receipts_persist_across_later_registrations_and_failed_calls() {
    use crate::{Action, EconomicCall, FeePayment, NextNonce, SignedTx};
    use silt_consensus::Signer;
    setup(|| {
        let signer = Signer::from_seed(&[91; 32]);
        let owner = signer.account();
        let r = REGISTERED_AT;
        let funding = 50 * GRAIN_UNIT;
        crate::EconomyEnabled::<Runtime>::put(true);
        crate::sdk::transactions::Enabled::<Runtime>::put(true);
        crate::add_balance(&owner, funding).unwrap();
        crate::TerminalPow::<Runtime>::put(GENESIS);
        let submit = |nonce, hotkey, max_burn| {
            let action = Action::Paid {
                fee: FeePayment::Native,
                call: EconomicCall::Subnet(SubnetCall::RegisterNetwork { hotkey, max_burn }),
            };
            let auth = signer.sign_action(&GENESIS, &(nonce, &action).encode());
            let tx = SignedTx {
                nonce,
                action,
                auth,
            };
            crate::apply_tx_with_outcome(&GENESIS, &crate::Genesis::default(), r, &tx)
        };
        assert!(submit(0, WORKER, GRAIN_UNIT).unwrap().1);
        // Business errors charge one network fee and consume their nonce. The quote,
        // subnet storage and original successful receipt must stay intact.
        assert!(!submit(1, A, GRAIN_UNIT).unwrap().1);
        assert!(submit(2, B, 2 * GRAIN_UNIT).unwrap().1);
        assert_eq!(NextNonce::<Runtime>::get(owner), 3);
        assert!(submit(0, C, u64::MAX).is_err());
        assert_eq!(
            Free::<Runtime>::get(owner),
            funding - 3 * GRAIN_UNIT - 3 * crate::BASE_FEE
        );
        for (nonce, expected) in [(0, Some((1, WORKER))), (1, None), (2, Some((2, B)))] {
            let Answer::SubnetRegistrationReceipt(receipt) =
                holder::execute(Query::SubnetRegistrationReceipt { owner, nonce })
            else {
                panic!("wrong receipt answer")
            };
            assert_eq!(receipt.map(|data| (data.netuid, data.hotkey)), expected);
        }
    });
}

#[test]
fn named_epoch_subnets_preserve_the_selected_ticker_rules_and_freeze_setting() {
    setup(|| {
        let r = REGISTERED_AT;
        register_network(OWNER, WORKER, r, GRAIN_UNIT).unwrap();
        let mut rules = get(&id("SN-1")).unwrap().rules;
        if let Policy::Epoch { config } = &mut rules.policy {
            config.tempo = 8;
        }
        let named = |symbol: &str| SubnetCall::RegisterNamedNetwork {
            id: id(symbol),
            hotkey: A,
            rules: rules.clone(),
            max_burn: u64::MAX,
            lot_size: 10,
            fixed: true,
        };
        rejected_without_writes(|| dispatch(&OWNER, &GENESIS, r, &named("SN-12")));
        crate::NextNonce::<Runtime>::insert(OWNER, 1);
        dispatch(&OWNER, &GENESIS, r, &named("ARENA")).unwrap();
        rejected_without_writes(|| dispatch(&OWNER, &GENESIS, r, &named("ARENA")));
        let detail = schedule(2, r).unwrap();
        assert_eq!(detail.asset, id("ARENA"));
        let net = get(&detail.asset).unwrap();
        assert_eq!((net.rules, net.lot_size, net.fixed), (rules, 10, true));
        assert_eq!(detail.first_emission_block, None);
        start(OWNER, r, 2).unwrap();
        assert_eq!(
            schedule(2, r + 1).unwrap().pending_emission,
            INITIAL_SUBSIDY
        );
    });
}
