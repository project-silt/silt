//! Critical regressions involving significant losses or unavailable functionality.
//! Existing tests are protected by the explicit-human-approval rule in AGENTS.md.

use super::mock::*;
use crate::{
    ChainIdentityV2, CheckColdkeySwap, ColdkeySwapAnnouncements, ColdkeySwapDisputes,
    ColdkeySwapV2PolicySnapshots, Error, IdentitiesV2, IsNetworkMember, MechanismCountCurrent,
    SubnetAlphaOut, SubnetEpochIndex, WeightCommits, Weights,
};
use frame_support::{assert_noop, assert_ok, traits::ExtendedDispatchable};
use pallet_subtensor_proxy::{Announcements, Call as ProxyCall, Proxies};
use sp_core::U256;
use sp_runtime::traits::Hash;
use subtensor_runtime_common::{AlphaBalance, MechId, NetUid, ProxyType, TaoBalance, Token};

// Owners must be able to rotate an active lock while refusing locked payments.
// PROTECTED_REGRESSION: changes require explicit human approval.
#[test]
fn coldkey_swap_moves_active_lock_without_payment_consent() {
    for source_rejects_payments in [true, false] {
        new_test_ext(1).execute_with(|| {
            let source = U256::from(4_201);
            let destination = U256::from(4_202);
            let hotkey = U256::from(4_203);
            let netuid = add_dynamic_network(&hotkey, &source);
            let locked = AlphaBalance::from(2_000_000_u64);
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &source, netuid, locked,
            );
            assert_ok!(SubtensorModule::do_lock_stake(
                &source, netuid, &hotkey, locked
            ));
            assert_ok!(SubtensorModule::set_reject_locked_alpha(
                RuntimeOrigin::signed(source),
                source_rejects_payments,
            ));
            IdentitiesV2::<Test>::insert(destination, ChainIdentityV2::default());
            assert!(SubtensorModule::account_rejects_locked_alpha(&destination));

            assert_ok!(SubtensorModule::swap_coldkey(
                RuntimeOrigin::root(),
                source,
                destination,
                TaoBalance::ZERO,
            ));
            assert_eq!(
                SubtensorModule::get_current_locked(&source, netuid),
                AlphaBalance::ZERO
            );
            assert_eq!(
                SubtensorModule::get_current_locked(&destination, netuid),
                locked
            );
            assert!(SubtensorModule::account_rejects_locked_alpha(&destination));
        });
    }
}

// A paid, pre-upgrade V2 swap must remain executable with the active lock it accepted.
// PROTECTED_REGRESSION: changes require explicit human approval.
#[test]
fn paid_v491_v2_coldkey_swap_can_move_its_existing_lock() {
    new_test_ext(1).execute_with(|| {
        let source = U256::from(4_201);
        let destination = U256::from(4_202);
        let hotkey = U256::from(4_203);
        let netuid = add_dynamic_network(&hotkey, &source);
        let locked = AlphaBalance::from(2_000_000_u64);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &source, netuid, locked,
        );
        assert_ok!(SubtensorModule::do_lock_stake(
            &source, netuid, &hotkey, locked
        ));
        let ed = ExistentialDeposit::get();
        add_balance_to_coldkey_account(&source, ed);
        add_balance_to_coldkey_account(&destination, ed);
        assert!(SubtensorModule::account_rejects_locked_alpha(&destination));

        // Restore the commitment and reservation that v491 stored after charging the fee.
        let when = System::block_number();
        let hash = <Test as frame_system::Config>::Hashing::hash_of(&(
            b"coldkey-swap-v2-policy",
            &destination,
            false,
        ));
        ColdkeySwapAnnouncements::<Test>::insert(source, (when, hash));
        ColdkeySwapV2PolicySnapshots::<Test>::insert(source, false);
        assert_ok!(SubtensorModule::reserve_coldkey_swap_destination(
            &source,
            &destination,
        ));

        assert_ok!(SubtensorModule::swap_coldkey_announced(
            RuntimeOrigin::signed(source),
            destination,
        ));
        assert_eq!(
            SubtensorModule::get_current_locked(&destination, netuid),
            locked
        );
        assert!(!ColdkeySwapAnnouncements::<Test>::contains_key(source));
    });
}

// Already-paid v491 swaps must move their locks into destinations eligible under v491.
// PROTECTED_REGRESSION: changes require explicit human approval.
#[test]
fn paid_v491_v2_coldkey_swap_preserves_legacy_lock_admission_and_live_lock_terms() {
    for opts_into_locked_alpha in [false, true] {
        new_test_ext(1).execute_with(|| {
            let source = U256::from(4_201);
            let destination = U256::from(4_202);
            let hotkey = U256::from(4_203);
            let netuid = add_dynamic_network(&hotkey, &source);
            let locked = AlphaBalance::from(2_000_000_u64);
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &source, netuid, locked,
            );
            assert_ok!(SubtensorModule::set_perpetual_lock(
                RuntimeOrigin::signed(source),
                netuid,
                true,
            ));
            assert_ok!(SubtensorModule::do_lock_stake(
                &source, netuid, &hotkey, locked
            ));

            if opts_into_locked_alpha {
                assert_ok!(SubtensorModule::set_reject_locked_alpha(
                    RuntimeOrigin::signed(destination),
                    false,
                ));
            } else {
                IdentitiesV2::<Test>::insert(destination, ChainIdentityV2::default());
            }
            let when = System::block_number();
            let hash = <Test as frame_system::Config>::Hashing::hash_of(&(
                b"coldkey-swap-v2-policy",
                &destination,
                false,
            ));
            ColdkeySwapAnnouncements::<Test>::insert(source, (when, hash));
            ColdkeySwapV2PolicySnapshots::<Test>::insert(source, false);
            assert_ok!(SubtensorModule::reserve_coldkey_swap_destination(
                &source,
                &destination,
            ));
            let ed = ExistentialDeposit::get();
            add_balance_to_coldkey_account(&source, ed);
            add_balance_to_coldkey_account(&destination, ed);

            assert_ok!(SubtensorModule::swap_coldkey_announced(
                RuntimeOrigin::signed(source),
                destination,
            ));
            assert_eq!(
                SubtensorModule::get_current_locked(&destination, netuid),
                locked
            );
            assert_eq!(
                SubtensorModule::is_perpetual_lock(&destination, netuid),
                opts_into_locked_alpha
            );
            assert_eq!(
                SubtensorModule::account_rejects_locked_alpha(&destination),
                !opts_into_locked_alpha
            );
        });
    }
}

// A paid v491 V2 swap to a previously blank destination keeps v491 lock admission.
// PROTECTED_REGRESSION: changes require explicit human approval.
#[test]
fn paid_v491_v2_coldkey_swap_to_previously_blank_destination_moves_the_lock() {
    new_test_ext(1).execute_with(|| {
        let source = U256::from(4_201);
        let destination = U256::from(4_202);
        let hotkey = U256::from(4_203);
        let netuid = add_dynamic_network(&hotkey, &source);
        let locked = AlphaBalance::from(2_000_000_u64);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &source, netuid, locked,
        );
        assert_ok!(SubtensorModule::do_lock_stake(
            &source, netuid, &hotkey, locked
        ));
        add_balance_to_coldkey_account(&source, ExistentialDeposit::get());

        let when = System::block_number();
        let hash = <Test as frame_system::Config>::Hashing::hash_of(&(
            b"coldkey-swap-v2-policy",
            &destination,
            true,
        ));
        ColdkeySwapAnnouncements::<Test>::insert(source, (when, hash));
        ColdkeySwapV2PolicySnapshots::<Test>::insert(source, true);
        assert_ok!(SubtensorModule::reserve_coldkey_swap_destination(
            &source,
            &destination,
        ));
        let identity = ChainIdentityV2 {
            name: b"Destination".to_vec(),
            ..Default::default()
        };
        IdentitiesV2::<Test>::insert(destination, identity.clone());

        assert_ok!(SubtensorModule::swap_coldkey_announced(
            RuntimeOrigin::signed(source),
            destination,
        ));
        assert_eq!(
            SubtensorModule::get_current_locked(&destination, netuid),
            locked
        );
        assert_eq!(IdentitiesV2::<Test>::get(destination), Some(identity));
        assert!(!SubtensorModule::same_coldkey_lineage(
            &source,
            &destination
        ));
    });
}

// A paid v491 hash announcement must still move eligible locks after upgrade.
// PROTECTED_REGRESSION: changes require explicit human approval.
#[test]
#[allow(clippy::expect_used)]
fn paid_v491_hash_coldkey_swap_keeps_its_original_lock_admission() {
    for pre_upgrade in [true, false] {
        new_test_ext(1).execute_with(|| {
            let source = U256::from(4_201);
            let destination = U256::from(4_202);
            let hotkey = U256::from(4_203);
            let netuid = add_dynamic_network(&hotkey, &source);
            let locked = AlphaBalance::from(2_000_000_u64);
            SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &source, netuid, locked,
            );
            assert_ok!(SubtensorModule::do_lock_stake(
                &source, netuid, &hotkey, locked
            ));
            let identity = ChainIdentityV2 {
                name: b"Destination".to_vec(),
                ..Default::default()
            };
            IdentitiesV2::<Test>::insert(destination, identity.clone());

            let hash = <Test as frame_system::Config>::Hashing::hash_of(&destination);
            let ed = ExistentialDeposit::get();
            if pre_upgrade {
                add_balance_to_coldkey_account(&source, ed);
                ColdkeySwapAnnouncements::<Test>::insert(source, (System::block_number(), hash));
            } else {
                add_balance_to_coldkey_account(&source, ed + SubtensorModule::get_key_swap_cost());
                assert_ok!(SubtensorModule::announce_coldkey_swap(
                    RuntimeOrigin::signed(source),
                    hash,
                ));
            }
            let (when, _) = ColdkeySwapAnnouncements::<Test>::get(source).expect("announced");
            System::set_block_number(when);
            let locked_at_execution = SubtensorModule::get_current_locked(&source, netuid);
            assert!(locked_at_execution > AlphaBalance::ZERO);
            assert_ok!(SubtensorModule::swap_coldkey_announced(
                RuntimeOrigin::signed(source),
                destination,
            ));
            assert_eq!(
                SubtensorModule::get_current_locked(&destination, netuid),
                locked_at_execution
            );
            assert_eq!(
                SubtensorModule::get_current_locked(&source, netuid),
                AlphaBalance::ZERO
            );
            assert!(SubtensorModule::account_rejects_locked_alpha(&destination));
            assert_eq!(IdentitiesV2::<Test>::get(destination), Some(identity));
        });
    }
}

// PROTECTED_REGRESSION: a full hotkey swap must not block the destination hotkey from registering on unrelated subnets; changes require explicit human approval.
#[test]
fn full_hotkey_swap_preserves_registration_on_unrelated_subnets() {
    new_test_ext(1).execute_with(|| {
        let old_hotkey = U256::from(4_201);
        let new_hotkey = U256::from(4_202);
        let coldkey = U256::from(4_203);
        let member_netuid = NetUid::from(21);
        let unrelated_netuid = NetUid::from(22);

        add_network(member_netuid, 1, 0);
        add_network(unrelated_netuid, 1, 0);
        register_ok_neuron(member_netuid, old_hotkey, coldkey, 0);

        assert_ok!(SubtensorModule::perform_hotkey_swap_on_all_subnets(
            &old_hotkey,
            &new_hotkey,
            &coldkey,
            &mut frame_support::weights::Weight::zero(),
            false,
        ));

        assert!(IsNetworkMember::<Test>::get(new_hotkey, member_netuid));
        assert!(!IsNetworkMember::<Test>::contains_key(
            new_hotkey,
            unrelated_netuid
        ));

        register_ok_neuron(unrelated_netuid, new_hotkey, coldkey, 0);
        assert!(IsNetworkMember::<Test>::get(new_hotkey, unrelated_netuid));
    });
}

// PROTECTED_REGRESSION: a historical false membership row must not block a subnet-scoped
// hotkey swap; changes require explicit human approval.
#[test]
fn false_membership_row_does_not_block_subnet_hotkey_swap() {
    new_test_ext(1).execute_with(|| {
        let old_hotkey = U256::from(4_211);
        let new_hotkey = U256::from(4_212);
        let coldkey = U256::from(4_213);
        let netuid = NetUid::from(23);

        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, old_hotkey, coldkey, 0);
        add_balance_to_coldkey_account(&coldkey, 1_000_000_000_000_u64.into());
        IsNetworkMember::<Test>::insert(new_hotkey, netuid, false);

        assert!(!SubtensorModule::is_hotkey_registered_on_specific_network(
            &new_hotkey,
            netuid
        ));
        assert_ok!(SubtensorModule::do_swap_hotkey(
            RuntimeOrigin::signed(coldkey),
            &old_hotkey,
            &new_hotkey,
            Some(netuid),
            false,
        ));
        assert!(IsNetworkMember::<Test>::get(new_hotkey, netuid));
    });
}

// PROTECTED_REGRESSION: a coldkey swap must not prevent a delayed proxy controller from cancelling a takeover announcement; changes require explicit human approval.
#[test]
#[allow(clippy::unwrap_used)]
fn proxy_controller_can_cancel_only_its_own_announcements_during_coldkey_swap() {
    new_test_ext(1).execute_with(|| {
        let pure = U256::from(4_901);
        let controller = U256::from(4_902);
        let other_controller = U256::from(4_903);
        let attacker = U256::from(4_904);
        for account in [pure, controller, other_controller] {
            add_balance_to_coldkey_account(&account, TaoBalance::new(1_000_000_000));
        }
        assert_ok!(Proxy::add_proxy(
            RuntimeOrigin::signed(pure),
            controller,
            ProxyType::Any,
            3,
        ));
        assert_ok!(Proxy::add_proxy(
            RuntimeOrigin::signed(pure),
            other_controller,
            ProxyType::Any,
            3,
        ));

        let takeover_call = RuntimeCall::Proxy(ProxyCall::add_proxy {
            delegate: attacker,
            proxy_type: ProxyType::Any,
            delay: 0,
        });
        let first_hash = <Test as frame_system::Config>::Hashing::hash_of(&takeover_call);
        let second_hash = <Test as frame_system::Config>::Hashing::hash_of(&RuntimeCall::System(
            frame_system::Call::remark { remark: vec![2] },
        ));
        for hash in [first_hash, second_hash] {
            assert_ok!(Proxy::announce(
                RuntimeOrigin::signed(controller),
                pure,
                hash,
            ));
        }
        assert_ok!(Proxy::announce(
            RuntimeOrigin::signed(other_controller),
            pure,
            first_hash,
        ));

        ColdkeySwapAnnouncements::<Test>::insert(
            controller,
            (
                System::block_number(),
                <Test as frame_system::Config>::Hashing::hash_of(&U256::from(4_905)),
            ),
        );
        let remove = |call_hash| {
            RuntimeCall::Proxy(ProxyCall::remove_announcement {
                real: pure,
                call_hash,
            })
        };
        assert_ok!(<CheckColdkeySwap<Test> as ExtendedDispatchable<
            RuntimeCall,
        >>::dispatch_with_extension(
            RuntimeOrigin::signed(controller),
            remove(first_hash),
        ));
        assert_eq!(Announcements::<Test>::get(controller).0.len(), 1);
        assert_eq!(Announcements::<Test>::get(other_controller).0.len(), 1);

        System::set_block_number(System::block_number() + 3);
        let execute_takeover = RuntimeCall::Proxy(ProxyCall::proxy_announced {
            delegate: controller,
            real: pure,
            force_proxy_type: Some(ProxyType::Any),
            call: Box::new(takeover_call),
        });
        assert!(
            <CheckColdkeySwap<Test> as ExtendedDispatchable<RuntimeCall>>::dispatch_with_extension(
                RuntimeOrigin::signed(attacker),
                execute_takeover,
            )
            .is_err()
        );
        assert!(
            !Proxies::<Test>::get(pure)
                .0
                .iter()
                .any(|definition| definition.delegate == attacker)
        );

        // A dispute keeps every other controller action frozen, but must not freeze cancellation.
        ColdkeySwapDisputes::<Test>::insert(controller, System::block_number());
        let announce = RuntimeCall::Proxy(ProxyCall::announce {
            real: pure,
            call_hash: first_hash,
        });
        assert_eq!(
            <CheckColdkeySwap<Test> as ExtendedDispatchable<RuntimeCall>>::dispatch_with_extension(
                RuntimeOrigin::signed(controller),
                announce,
            )
            .unwrap_err()
            .error,
            Error::<Test>::ColdkeySwapDisputed.into(),
        );
        assert_ok!(<CheckColdkeySwap<Test> as ExtendedDispatchable<
            RuntimeCall,
        >>::dispatch_with_extension(
            RuntimeOrigin::signed(controller),
            remove(second_hash),
        ));
        assert!(Announcements::<Test>::get(controller).0.is_empty());

        // remove_announcement has no delegate argument: entering the pallet as `controller`
        // cannot touch an announcement stored under a different delegate.
        assert!(
            <CheckColdkeySwap<Test> as ExtendedDispatchable<RuntimeCall>>::dispatch_with_extension(
                RuntimeOrigin::signed(controller),
                remove(first_hash),
            )
            .is_err()
        );
        assert_eq!(Announcements::<Test>::get(other_controller).0.len(), 1);
    });
}

// PROTECTED_REGRESSION: a coldkey swap after the owner hotkey changes must not count a lock to that hotkey twice and hand the subnet to its coldkey (finney SN24, block 9503363); changes require explicit human approval.
#[test]
fn coldkey_swap_after_owner_hotkey_change_keeps_the_subnet() {
    use crate::{
        DecayingLock, HotkeyLock, Lock, NetworkRegisteredAt, SubnetOwner, SubnetOwnerHotkey,
        SubnetProtocolAlpha,
    };
    new_test_ext(1).execute_with(|| {
        let owner = U256::from(5_001);
        let new_owner = U256::from(5_002);
        let hotkey_coldkey = U256::from(5_003);
        let hotkey = U256::from(5_004);
        let netuid = add_dynamic_network(&U256::from(5_005), &owner);
        let locked = AlphaBalance::from(1_000_000_000u64);

        // The owner locks to a hotkey of another coldkey, then makes it the owner hotkey.
        assert_ok!(SubtensorModule::create_account_if_non_existent(
            &hotkey_coldkey,
            &hotkey
        ));
        register_ok_neuron(netuid, hotkey, hotkey_coldkey, 0);
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &owner, netuid, locked,
        );
        DecayingLock::<Test>::insert(owner, netuid, false);
        assert_ok!(SubtensorModule::do_lock_stake(
            &owner, netuid, &hotkey, locked
        ));
        assert_ok!(SubtensorModule::do_set_sn_owner_hotkey(
            RuntimeOrigin::signed(owner),
            netuid,
            &hotkey,
        ));

        // The lock is 12.5% of the eligible alpha, below the 18% takeover threshold.
        System::set_block_number(crate::staking::lock::ONE_YEAR + 1);
        NetworkRegisteredAt::<Test>::insert(netuid, 0);
        SubnetAlphaOut::<Test>::insert(netuid, AlphaBalance::from(8_000_000_000u64));
        SubnetProtocolAlpha::<Test>::insert(netuid, AlphaBalance::ZERO);
        let conviction = SubtensorModule::hotkey_conviction(&hotkey, netuid);

        assert_ok!(SubtensorModule::set_reject_locked_alpha(
            RuntimeOrigin::signed(new_owner),
            false,
        ));
        assert_ok!(SubtensorModule::do_swap_coldkey(&owner, &new_owner));

        assert_eq!(
            Lock::<Test>::get((new_owner, netuid, hotkey)).map(|lock| lock.locked_mass),
            Some(locked)
        );
        assert_eq!(
            HotkeyLock::<Test>::get(netuid, hotkey).map(|lock| lock.locked_mass),
            Some(locked)
        );
        assert_eq!(
            SubtensorModule::hotkey_conviction(&hotkey, netuid),
            conviction
        );

        SubtensorModule::change_subnet_owner_if_needed(netuid);
        assert_eq!(SubnetOwner::<Test>::get(netuid), new_owner);
        assert_eq!(SubnetOwnerHotkey::<Test>::get(netuid), hotkey);
    });
}

// Rotating a hotkey with a full or subnet swap must take its gamma deposit with it, so the old,
// possibly compromised, hotkey cannot spend what is left and the new hotkey can.
// PROTECTED_REGRESSION: changes require explicit human approval.
#[test]
fn hotkey_swap_takes_gamma_spending_from_the_old_hotkey() {
    use super::gamma::{
        GAMMA, OWNER_COLDKEY, OWNER_HOTKEY, TAO, deposit, gamma_subnet, mint, spend,
    };
    for subnet_swap in [false, true] {
        new_test_ext(1).execute_with(|| {
            let netuid = gamma_subnet();
            let new_hotkey = 99;
            mint(netuid, OWNER_COLDKEY, OWNER_HOTKEY, TAO);
            assert_ok!(spend(netuid, OWNER_HOTKEY, GAMMA));
            let left = deposit(netuid, OWNER_HOTKEY).balance.to_u64();
            add_balance_to_coldkey_account(&U256::from(OWNER_COLDKEY), (10 * TAO).into());
            System::set_block_number(System::block_number() + 1_000);
            assert_ok!(SubtensorModule::swap_hotkey_v2(
                RuntimeOrigin::signed(U256::from(OWNER_COLDKEY)),
                U256::from(OWNER_HOTKEY),
                U256::from(new_hotkey),
                subnet_swap.then_some(netuid),
                false
            ));
            assert_eq!(
                spend(netuid, OWNER_HOTKEY, crate::MIN_GAMMA_AMOUNT),
                Err(Error::<Test>::GammaDepositDoesNotExist.into())
            );
            assert_ok!(spend(netuid, new_hotkey, left));
            assert_eq!(deposit(netuid, new_hotkey).balance.to_u64(), 0);
        });
    }
}

// Childkey dividends must remain backed by recorded alpha issuance. This scenario
// deliberately uses different coldkey owners: CKBurn only applies to dividends
// delegated between those owners, so same-owner fixtures cannot expose the issue.
// get_parent_child_dividends_distribution recycles the configured burn amount,
// reducing SubnetAlphaOut and TotalAlphaIssuance. The following dividend allocation
// then normalizes the remaining recipient weights against the ORIGINAL pending
// budget, and distribute_dividends_and_incentives still credits that full budget.
// Consequently a nonzero childkey burn can reduce issuance without reducing the
// alpha actually paid to stakers, leaving outstanding stake without backing.
// The issue is dormant with the current default CKBurn. Do not set CKBurn here:
// this test must exercise the configured policy and fail on actual conservation,
// rather than merely asserting a configuration value. Before enabling childkey
// burn, fix the payout budget and recycle accounting together, including rounding;
// do not update this expectation to permit unbacked alpha or suppress the test.
// PROTECTED_REGRESSION: childkey payouts must conserve issued alpha; changes require explicit human approval.
#[test]
fn childkey_dividend_payouts_remain_backed_by_alpha_issuance() {
    new_test_ext(1).execute_with(|| {
        let parent = U256::from(4_101);
        let child = U256::from(4_102);
        let parent_owner = U256::from(4_103);
        let child_owner = U256::from(4_104);
        let netuid = NetUid::from(20);
        add_network(netuid, 1, 0);
        register_ok_neuron(netuid, parent, parent_owner, 0);
        register_ok_neuron(netuid, child, child_owner, 0);
        for (hotkey, coldkey) in [(parent, parent_owner), (child, child_owner)] {
            mock_increase_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid, 1_000_000_000u64.into(),
            );
        }
        mock_set_children_no_epochs(netuid, &parent, &[(u64::MAX, child)]);
        crate::ChildkeyTake::<Test>::insert(child, netuid, sp_runtime::PerU16::zero());
        let stake_before = SubtensorModule::get_stake_for_hotkey_on_subnet(&parent, netuid)
            .to_u64() + SubtensorModule::get_stake_for_hotkey_on_subnet(&child, netuid).to_u64();
        let issuance_before = pallet_alpha_assets::TotalAlphaIssuance::<Test>::get(netuid).to_u64();
        let outstanding_before = SubnetAlphaOut::<Test>::get(netuid).to_u64();
        let budget = AlphaBalance::from(1_000_000_000u64);
        SubtensorModule::resolve_to_alpha_out(SubtensorModule::mint_alpha(netuid, budget));
        let (incentives, dividends) =
            SubtensorModule::calculate_dividend_and_incentive_distribution(
                netuid, budget,
                vec![(child, AlphaBalance::ZERO, budget)],
            );
        SubtensorModule::distribute_dividends_and_incentives(
            netuid, AlphaBalance::ZERO, incentives, dividends,
        );
        let paid = SubtensorModule::get_stake_for_hotkey_on_subnet(&parent, netuid).to_u64()
            + SubtensorModule::get_stake_for_hotkey_on_subnet(&child, netuid).to_u64()
            - stake_before;
        let issued = pallet_alpha_assets::TotalAlphaIssuance::<Test>::get(netuid).to_u64()
            - issuance_before;
        let outstanding = SubnetAlphaOut::<Test>::get(netuid).to_u64() - outstanding_before;
        assert!(paid > 0, "the conservation check must cover actual stake payouts");
        assert!(paid.abs_diff(issued) <= 2,
            "childkey stake payouts ({paid}) must match net issued alpha ({issued}); CKBurn must not recycle alpha that is still paid");
        assert!(paid.abs_diff(outstanding) <= 2,
            "childkey stake payouts ({paid}) must match newly outstanding alpha ({outstanding})");
    });
}

// PROTECTED_REGRESSION: reject on-chain CKBurn overrides in try-runtime while payouts can exceed issued alpha; changes require explicit human approval.
#[cfg(feature = "try-runtime")]
#[test]
fn try_state_rejects_enabled_childkey_burn() {
    use frame_support::traits::Hooks;

    new_test_ext(1).execute_with(|| {
        assert_ok!(SubtensorModule::try_state(1));
        SubtensorModule::set_ck_burn(1);
        assert_eq!(
            SubtensorModule::try_state(1),
            Err("CKBurn is nonzero: childkey dividend payouts must conserve alpha before enabling burn"
                .into())
        );
        SubtensorModule::set_ck_burn(0);
        assert_ok!(SubtensorModule::try_state(1));
    });
}

// Issue #3368: hotkey swaps must discard pending hash weight commits tied to the old hotkey so
// a full unrevealable queue cannot block the replacement hotkey from committing and revealing weights.
// PROTECTED_REGRESSION: changes require explicit human approval.
#[test]
#[allow(deprecated)]
fn test_swap_weight_commits_allows_fresh_commit_and_reveal() {
    let subnet = NetUid::from(1);
    let other_subnet = NetUid::from(2);
    for (legacy, scope, keep_stake) in [
        (true, None, false),
        (true, Some(subnet), false),
        (false, None, false),
        (false, Some(subnet), false),
        (false, Some(subnet), true),
    ] {
        new_test_ext(1).execute_with(|| {
            let old_hotkey = U256::from(1);
            let new_hotkey = U256::from(2);
            let coldkey = U256::from(3);
            let dest_hotkey = U256::from(4);
            let dest_coldkey = U256::from(5);
            let uids = vec![1];
            let values = vec![u16::MAX];
            let salt = vec![11, 22, 33];
            let version_key = 0;
            System::set_block_number(HotkeySwapOnSubnetInterval::get() + 1);
            SubtensorModule::set_stake_threshold(0);
            add_balance_to_coldkey_account(&coldkey, 1_000_000_000_000_u64.into());

            for netuid in [subnet, other_subnet] {
                add_network(netuid, 100, 0);
                register_ok_neuron(netuid, old_hotkey, coldkey, 0);
                register_ok_neuron(netuid, dest_hotkey, dest_coldkey, 0);
                MechanismCountCurrent::<Test>::insert(netuid, MechId::from(2));
                SubtensorModule::set_weights_set_rate_limit(netuid, 0);
                SubtensorModule::set_validator_permit_for_uid(netuid, 0, true);
                SubtensorModule::set_commit_reveal_weights_enabled(netuid, true);
                assert_ok!(SubtensorModule::set_reveal_period(netuid, 1));
                for mecid in [MechId::MAIN, MechId::from(1)] {
                    let index = SubtensorModule::get_mechanism_storage_index(netuid, mecid);
                    let hash = SubtensorModule::get_commit_hash(
                        &old_hotkey,
                        index,
                        &uids,
                        &values,
                        &salt,
                        version_key,
                    );
                    // A full queue must not block the new signer until the old commits expire.
                    for _ in 0..10 {
                        assert_ok!(SubtensorModule::commit_mechanism_weights(
                            RuntimeOrigin::signed(old_hotkey),
                            netuid,
                            mecid,
                            hash,
                        ));
                    }
                }
            }
            let untouched: Vec<_> = [MechId::MAIN, MechId::from(1)]
                .into_iter()
                .map(|mecid| {
                    let index = SubtensorModule::get_mechanism_storage_index(other_subnet, mecid);
                    WeightCommits::<Test>::get(index, old_hotkey)
                })
                .collect();

            if legacy {
                assert_ok!(SubtensorModule::swap_hotkey(
                    RuntimeOrigin::signed(coldkey),
                    old_hotkey,
                    new_hotkey,
                    scope,
                ));
            } else {
                assert_ok!(SubtensorModule::swap_hotkey_v2(
                    RuntimeOrigin::signed(coldkey),
                    old_hotkey,
                    new_hotkey,
                    scope,
                    keep_stake,
                ));
            }

            for netuid in [subnet, other_subnet] {
                for (mecid, before) in [MechId::MAIN, MechId::from(1)].into_iter().zip(&untouched) {
                    let index = SubtensorModule::get_mechanism_storage_index(netuid, mecid);
                    assert!(!WeightCommits::<Test>::contains_key(index, new_hotkey));
                    if scope.is_some_and(|selected| selected != netuid) {
                        assert_eq!(&WeightCommits::<Test>::get(index, old_hotkey), before);
                    } else {
                        assert!(!WeightCommits::<Test>::contains_key(index, old_hotkey));
                        assert_noop!(
                            SubtensorModule::reveal_mechanism_weights(
                                RuntimeOrigin::signed(new_hotkey),
                                netuid,
                                mecid,
                                uids.clone(),
                                values.clone(),
                                salt.clone(),
                                version_key,
                            ),
                            Error::<Test>::NoWeightsCommitFound
                        );
                        let hash = SubtensorModule::get_commit_hash(
                            &new_hotkey,
                            index,
                            &uids,
                            &values,
                            &salt,
                            version_key,
                        );
                        assert_ok!(SubtensorModule::commit_mechanism_weights(
                            RuntimeOrigin::signed(new_hotkey),
                            netuid,
                            mecid,
                            hash,
                        ));
                    }
                }
            }

            for netuid in [subnet, other_subnet] {
                // Move the epoch counter to the reveal window without changing validator permits.
                SubnetEpochIndex::<Test>::mutate(netuid, |epoch| *epoch += 1);
                let signer = if scope.is_some_and(|selected| selected != netuid) {
                    old_hotkey
                } else {
                    new_hotkey
                };
                for mecid in [MechId::MAIN, MechId::from(1)] {
                    let index = SubtensorModule::get_mechanism_storage_index(netuid, mecid);
                    assert_ok!(SubtensorModule::reveal_mechanism_weights(
                        RuntimeOrigin::signed(signer),
                        netuid,
                        mecid,
                        uids.clone(),
                        values.clone(),
                        salt.clone(),
                        version_key,
                    ));
                    assert_eq!(Weights::<Test>::get(index, 0), vec![(1, u16::MAX)]);
                    if signer == new_hotkey {
                        assert!(!WeightCommits::<Test>::contains_key(index, new_hotkey));
                    }
                }
            }
        });
    }
}
