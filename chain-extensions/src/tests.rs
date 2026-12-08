#![allow(clippy::unwrap_used)]

use super::{SubtensorChainExtension, SubtensorExtensionEnv, mock};
use crate::types::{ColdkeyLock, FunctionId, Output, StakeAvailability, SubnetRegistrationState};
use codec::{Decode, Encode};
use frame_support::pallet_prelude::Zero;
use frame_support::{assert_ok, weights::Weight};
use pallet_contracts::chain_extension::RetVal;
use pallet_subtensor::DefaultMinStake;
use pallet_subtensor::weights::WeightInfo as SubtensorWeightInfo;
use sp_core::Get;
use sp_core::U256;
use sp_runtime::DispatchError;
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{AlphaBalance, NetUid, TaoBalance, Token};

type AccountId = <mock::Test as frame_system::Config>::AccountId;

/// The `StakingHotkeys` walk a stake exit by `coldkey` is charged right now, plus the
/// read that sizes it.
fn stake_exit_walk(coldkey: &AccountId) -> Weight {
    <mock::Test as frame_system::Config>::DbWeight::get()
        .reads(1)
        .saturating_add(
            pallet_subtensor::Pallet::<mock::Test>::staking_hotkeys_walk_immediate_bound(coldkey),
        )
}

/// `declared` `unstake_all*` weight with every slot's walk sized to `coldkey`'s current list,
/// plus the read that sizes it.
fn stake_availability_weight(coldkey: &AccountId) -> Weight {
    <mock::Test as frame_system::Config>::DbWeight::get()
        .reads(1)
        .saturating_add(
            pallet_subtensor::Pallet::<mock::Test>::staking_hotkeys_walk_actual(coldkey),
        )
        .saturating_add(
            <mock::Test as frame_system::Config>::DbWeight::get()
                .reads(pallet_subtensor::STAKING_HOTKEYS_WALK_READS_PER_ENTRY),
        )
}

#[derive(Clone)]
struct MockEnv {
    func_id: u16,
    caller: AccountId,
    input: Vec<u8>,
    output: Vec<u8>,
    charged_weight: Option<Weight>,
    expected_weight: Option<Weight>,
}

#[allow(dead_code)]
pub fn add_balance_to_coldkey_account(coldkey: &U256, tao: TaoBalance) {
    let credit = pallet_subtensor::Pallet::<mock::Test>::mint_tao(tao);
    let _ = pallet_subtensor::Pallet::<mock::Test>::spend_tao(coldkey, credit, tao).unwrap();
}

#[test]
fn set_coldkey_auto_stake_hotkey_success_sets_destination() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(4901);
        let owner_coldkey = U256::from(4902);
        let coldkey = U256::from(5901);
        let hotkey = U256::from(5902);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);

        pallet_subtensor::Owner::<mock::Test>::insert(hotkey, coldkey);
        pallet_subtensor::OwnedHotkeys::<mock::Test>::insert(coldkey, vec![hotkey]);
        pallet_subtensor::Uids::<mock::Test>::insert(netuid, hotkey, 0u16);

        assert_eq!(
            pallet_subtensor::AutoStakeDestination::<mock::Test>::get(coldkey, netuid),
            None
        );

        let expected_weight = <<mock::Test as pallet_subtensor::Config>::WeightInfo as SubtensorWeightInfo>::set_coldkey_auto_stake_hotkey();

        let mut env = MockEnv::new(
            FunctionId::SetColdkeyAutoStakeHotkeyV1,
            coldkey,
            (netuid, hotkey).encode(),
        )
        .with_expected_weight(expected_weight);

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert_eq!(env.charged_weight(), Some(expected_weight));

        assert_eq!(
            pallet_subtensor::AutoStakeDestination::<mock::Test>::get(coldkey, netuid),
            Some(hotkey)
        );
        let coldkeys =
            pallet_subtensor::AutoStakeDestinationColdkeys::<mock::Test>::get(hotkey, netuid);
        assert!(coldkeys.contains(&coldkey));
    });
}

#[test]
fn transfer_stake_success_moves_between_coldkeys() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(4301);
        let owner_coldkey = U256::from(4302);
        let origin_coldkey = U256::from(5301);
        let destination_coldkey = U256::from(5302);
        let hotkey = U256::from(5303);

        let min_stake = DefaultMinStake::<mock::Test>::get();
        let stake_amount_raw = min_stake.to_u64().saturating_mul(250);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);

        mock::register_ok_neuron(netuid, hotkey, origin_coldkey, 0);

        add_balance_to_coldkey_account(&origin_coldkey, (stake_amount_raw + 1_000_000_000).into());

        mock::setup_stake(netuid, &origin_coldkey, &hotkey, AlphaBalance::from(stake_amount_raw));

        let alpha_before =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &origin_coldkey,
                netuid,
            );
        let alpha_to_transfer: AlphaBalance = (alpha_before.to_u64() / 3).into();

        let expected_weight = <<mock::Test as pallet_subtensor::Config>::WeightInfo as SubtensorWeightInfo>::transfer_stake()
            .saturating_add(stake_exit_walk(&origin_coldkey));

        let mut env = MockEnv::new(
            FunctionId::TransferStakeV1,
            origin_coldkey,
            (
                destination_coldkey,
                hotkey,
                netuid,
                netuid,
                alpha_to_transfer,
            )
                .encode(),
        )
        .with_expected_weight(expected_weight);

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert_eq!(env.charged_weight(), Some(expected_weight));

        let origin_alpha_after =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &origin_coldkey,
                netuid,
            );
        let destination_alpha_after =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey,
                &destination_coldkey,
                netuid,
            );

        assert_eq!(origin_alpha_after, alpha_before - alpha_to_transfer);
        assert_eq!(destination_alpha_after, alpha_to_transfer);
    });
}

#[test]
fn move_stake_success_moves_alpha_between_hotkeys() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(4201);
        let owner_coldkey = U256::from(4202);
        let coldkey = U256::from(5201);
        let origin_hotkey = U256::from(5202);
        let destination_hotkey = U256::from(5203);

        let min_stake = DefaultMinStake::<mock::Test>::get();
        let stake_amount_raw = min_stake.to_u64().saturating_mul(240);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);

        mock::register_ok_neuron(netuid, origin_hotkey, coldkey, 0);
        mock::register_ok_neuron(netuid, destination_hotkey, coldkey, 1);

        add_balance_to_coldkey_account(&coldkey, (stake_amount_raw + 1_000_000_000).into());

        mock::setup_stake(netuid, &coldkey, &origin_hotkey, AlphaBalance::from(stake_amount_raw));

        let alpha_before =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &origin_hotkey,
                &coldkey,
                netuid,
            );
        let alpha_to_move: AlphaBalance = (alpha_before.to_u64() / 2).into();

        let expected_weight = <<mock::Test as pallet_subtensor::Config>::WeightInfo as SubtensorWeightInfo>::move_stake()
            .saturating_add(stake_exit_walk(&coldkey));

        let mut env = MockEnv::new(
            FunctionId::MoveStakeV1,
            coldkey,
            (
                origin_hotkey,
                destination_hotkey,
                netuid,
                netuid,
                alpha_to_move,
            )
                .encode(),
        )
        .with_expected_weight(expected_weight);

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert_eq!(env.charged_weight(), Some(expected_weight));

        let origin_alpha_after =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &origin_hotkey,
                &coldkey,
                netuid,
            );
        let destination_alpha_after =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &destination_hotkey,
                &coldkey,
                netuid,
            );

        assert_eq!(origin_alpha_after, alpha_before - alpha_to_move);
        assert_eq!(destination_alpha_after, alpha_to_move);
    });
}

#[test]
fn add_proxy_success_creates_proxy_relationship() {
    mock::new_test_ext(1).execute_with(|| {
        let delegator = U256::from(6001);
        let delegate = U256::from(6002);

        add_balance_to_coldkey_account(&delegator, 1_000_000_000.into());

        assert_eq!(
            pallet_subtensor_proxy::Proxies::<mock::Test>::get(delegator)
                .0
                .len(),
            0
        );

        let mut env = MockEnv::new(FunctionId::AddProxyV1, delegator, delegate.encode());

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);

        let proxies = pallet_subtensor_proxy::Proxies::<mock::Test>::get(delegator).0;
        assert_eq!(proxies.len(), 1);
        if let Some(proxy) = proxies.first() {
            assert_eq!(proxy.delegate, delegate);
            assert_eq!(
                proxy.proxy_type,
                subtensor_runtime_common::ProxyType::Staking
            );
            assert_eq!(proxy.delay, 0u64);
        } else {
            panic!("proxies should contain one element");
        }
    });
}

#[test]
fn remove_proxy_success_removes_proxy_relationship() {
    mock::new_test_ext(1).execute_with(|| {
        let delegator = U256::from(7001);
        let delegate = U256::from(7002);

        add_balance_to_coldkey_account(&delegator, 1_000_000_000.into());

        let mut add_env = MockEnv::new(FunctionId::AddProxyV1, delegator, delegate.encode());
        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut add_env).unwrap();
        assert_success(ret);

        let proxies_before = pallet_subtensor_proxy::Proxies::<mock::Test>::get(delegator).0;
        assert_eq!(proxies_before.len(), 1);

        let mut remove_env = MockEnv::new(FunctionId::RemoveProxyV1, delegator, delegate.encode());
        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut remove_env).unwrap();
        assert_success(ret);

        let proxies_after = pallet_subtensor_proxy::Proxies::<mock::Test>::get(delegator).0;
        assert_eq!(proxies_after.len(), 0);
    });
}

#[test]
fn recycle_alpha_success_reduces_stake_and_returns_actual_amount() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(9001);
        let owner_coldkey = U256::from(9002);
        let coldkey = U256::from(9101);
        let hotkey = U256::from(9102);
        let min_stake = DefaultMinStake::<mock::Test>::get();
        let stake_amount_raw = min_stake.to_u64().saturating_mul(200);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);

        mock::register_ok_neuron(netuid, hotkey, coldkey, 0);

        add_balance_to_coldkey_account(
            &coldkey,
            TaoBalance::from(stake_amount_raw.saturating_add(1_000_000_000)),
        );

        mock::setup_stake(netuid, &coldkey, &hotkey, AlphaBalance::from(stake_amount_raw));

        let alpha_before =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid,
            );
        assert!(alpha_before > AlphaBalance::ZERO);

        let alpha_out_before = pallet_subtensor::SubnetAlphaOut::<mock::Test>::get(netuid);

        let recycle_amount: AlphaBalance = (alpha_before.to_u64() / 2).into();

        let expected_weight =
            <<mock::Test as pallet_subtensor::Config>::WeightInfo as SubtensorWeightInfo>::recycle_alpha();

        let mut env = MockEnv::new(
            FunctionId::RecycleAlphaV1,
            coldkey,
            (hotkey, netuid, recycle_amount).encode(),
        )
        .with_expected_weight(expected_weight);

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert_eq!(env.charged_weight(), Some(expected_weight));

        let returned_amount = AlphaBalance::decode(&mut env.output()).unwrap();
        assert_eq!(returned_amount, recycle_amount);

        let alpha_after =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid,
            );
        assert!(alpha_after < alpha_before);

        let alpha_out_after = pallet_subtensor::SubnetAlphaOut::<mock::Test>::get(netuid);
        assert!(alpha_out_after < alpha_out_before);
    });
}

#[test]
fn recycle_alpha_on_root_subnet_returns_error() {
    mock::new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(9201);
        let hotkey = U256::from(9202);

        pallet_subtensor::Owner::<mock::Test>::insert(hotkey, coldkey);

        let expected_weight =
            <<mock::Test as pallet_subtensor::Config>::WeightInfo as SubtensorWeightInfo>::recycle_alpha();

        let mut env = MockEnv::new(
            FunctionId::RecycleAlphaV1,
            coldkey,
            (hotkey, NetUid::ROOT, AlphaBalance::from(1_000u64)).encode(),
        )
        .with_expected_weight(expected_weight);

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        match ret {
            RetVal::Converging(code) => {
                assert_ne!(
                    code,
                    Output::Success as u32,
                    "should not succeed on root subnet"
                )
            }
            _ => panic!("unexpected return value"),
        }
    });
}

#[test]
fn burn_alpha_success_reduces_stake_and_returns_actual_amount() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(9301);
        let owner_coldkey = U256::from(9302);
        let coldkey = U256::from(9401);
        let hotkey = U256::from(9402);
        let min_stake = DefaultMinStake::<mock::Test>::get();
        let stake_amount_raw = min_stake.to_u64().saturating_mul(200);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);

        mock::register_ok_neuron(netuid, hotkey, coldkey, 0);

        add_balance_to_coldkey_account(
            &coldkey,
            TaoBalance::from(stake_amount_raw.saturating_add(1_000_000_000)),
        );

        mock::setup_stake(netuid, &coldkey, &hotkey, AlphaBalance::from(stake_amount_raw));

        let alpha_before =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid,
            );
        assert!(alpha_before > AlphaBalance::ZERO);

        let alpha_out_before = pallet_subtensor::SubnetAlphaOut::<mock::Test>::get(netuid);

        let burn_amount: AlphaBalance = (alpha_before.to_u64() / 2).into();

        let expected_weight =
            <<mock::Test as pallet_subtensor::Config>::WeightInfo as SubtensorWeightInfo>::burn_alpha();

        let mut env = MockEnv::new(
            FunctionId::BurnAlphaV1,
            coldkey,
            (hotkey, netuid, burn_amount).encode(),
        )
        .with_expected_weight(expected_weight);

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert_eq!(env.charged_weight(), Some(expected_weight));

        let returned_amount = AlphaBalance::decode(&mut env.output()).unwrap();
        assert_eq!(returned_amount, burn_amount);

        let alpha_after =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid,
            );
        assert!(alpha_after < alpha_before);

        // Burn should NOT decrease SubnetAlphaOut (unlike recycle)
        let alpha_out_after = pallet_subtensor::SubnetAlphaOut::<mock::Test>::get(netuid);
        assert_eq!(alpha_out_after, alpha_out_before);
    });
}

#[test]
fn burn_alpha_on_nonexistent_subnet_returns_error() {
    mock::new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(9501);
        let hotkey = U256::from(9502);

        let expected_weight =
            <<mock::Test as pallet_subtensor::Config>::WeightInfo as SubtensorWeightInfo>::burn_alpha();

        let mut env = MockEnv::new(
            FunctionId::BurnAlphaV1,
            coldkey,
            (hotkey, NetUid::from(999u16), AlphaBalance::from(1_000u64)).encode(),
        )
        .with_expected_weight(expected_weight);

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        match ret {
            RetVal::Converging(code) => {
                assert_eq!(
                    code,
                    Output::SubnetNotExists as u32,
                    "expected subnet not exists error"
                )
            }
            _ => panic!("unexpected return value"),
        }
    });
}

#[test]
fn recycle_alpha_clamps_to_available_when_amount_exceeds_stake() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(11001);
        let owner_coldkey = U256::from(11002);
        let coldkey = U256::from(11101);
        let hotkey = U256::from(11102);
        let min_stake = DefaultMinStake::<mock::Test>::get();
        let stake_amount_raw = min_stake.to_u64().saturating_mul(200);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);

        mock::register_ok_neuron(netuid, hotkey, coldkey, 0);

        add_balance_to_coldkey_account(
            &coldkey,
            TaoBalance::from(stake_amount_raw.saturating_add(1_000_000_000)),
        );

        mock::setup_stake(netuid, &coldkey, &hotkey, AlphaBalance::from(stake_amount_raw));

        let alpha_before =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid,
            );
        assert!(alpha_before > AlphaBalance::ZERO);

        // Request way more than available — should clamp to alpha_before
        let huge_amount = AlphaBalance::from(u64::MAX);

        let expected_weight =
            <<mock::Test as pallet_subtensor::Config>::WeightInfo as SubtensorWeightInfo>::recycle_alpha();

        let mut env = MockEnv::new(
            FunctionId::RecycleAlphaV1,
            coldkey,
            (hotkey, netuid, huge_amount).encode(),
        )
        .with_expected_weight(expected_weight);

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);

        let returned_amount = AlphaBalance::decode(&mut env.output()).unwrap();
        assert_eq!(
            returned_amount, alpha_before,
            "should return actual clamped amount, not requested amount"
        );

        let alpha_after =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid,
            );
        assert!(alpha_after.is_zero(), "all alpha should be recycled");
    });
}

#[test]
fn burn_alpha_on_root_subnet_returns_error() {
    mock::new_test_ext(1).execute_with(|| {
        let coldkey = U256::from(11201);
        let hotkey = U256::from(11202);

        pallet_subtensor::Owner::<mock::Test>::insert(hotkey, coldkey);

        let expected_weight =
            <<mock::Test as pallet_subtensor::Config>::WeightInfo as SubtensorWeightInfo>::burn_alpha();

        let mut env = MockEnv::new(
            FunctionId::BurnAlphaV1,
            coldkey,
            (hotkey, NetUid::ROOT, AlphaBalance::from(1_000u64)).encode(),
        )
        .with_expected_weight(expected_weight);

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        match ret {
            RetVal::Converging(code) => {
                assert_ne!(
                    code,
                    Output::Success as u32,
                    "should not succeed on root subnet"
                )
            }
            _ => panic!("unexpected return value"),
        }
    });
}

#[test]
fn burn_alpha_clamps_to_available_when_amount_exceeds_stake() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(11301);
        let owner_coldkey = U256::from(11302);
        let coldkey = U256::from(11401);
        let hotkey = U256::from(11402);
        let min_stake = DefaultMinStake::<mock::Test>::get();
        let stake_amount_raw = min_stake.to_u64().saturating_mul(200);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);

        mock::register_ok_neuron(netuid, hotkey, coldkey, 0);

        add_balance_to_coldkey_account(
            &coldkey,
            TaoBalance::from(stake_amount_raw.saturating_add(1_000_000_000)),
        );

        mock::setup_stake(netuid, &coldkey, &hotkey, AlphaBalance::from(stake_amount_raw));

        let alpha_before =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid,
            );
        assert!(alpha_before > AlphaBalance::ZERO);

        // Request way more than available — should clamp to alpha_before
        let huge_amount = AlphaBalance::from(u64::MAX);

        let expected_weight =
            <<mock::Test as pallet_subtensor::Config>::WeightInfo as SubtensorWeightInfo>::burn_alpha();

        let mut env = MockEnv::new(
            FunctionId::BurnAlphaV1,
            coldkey,
            (hotkey, netuid, huge_amount).encode(),
        )
        .with_expected_weight(expected_weight);

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);

        let returned_amount = AlphaBalance::decode(&mut env.output()).unwrap();
        assert_eq!(
            returned_amount, alpha_before,
            "should return actual clamped amount, not requested amount"
        );

        let alpha_after =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, &coldkey, netuid,
            );
        assert!(alpha_after.is_zero(), "all alpha should be burned");
    });
}

impl MockEnv {
    fn new(func_id: FunctionId, caller: AccountId, input: Vec<u8>) -> Self {
        Self {
            func_id: func_id as u16,
            caller,
            input,
            output: Vec::new(),
            charged_weight: None,
            expected_weight: None,
        }
    }

    fn with_expected_weight(mut self, weight: Weight) -> Self {
        self.expected_weight = Some(weight);
        self
    }

    fn charged_weight(&self) -> Option<Weight> {
        self.charged_weight
    }

    fn output(&self) -> &[u8] {
        &self.output
    }
}

impl SubtensorExtensionEnv<mock::Test> for MockEnv {
    fn func_id(&self) -> u16 {
        self.func_id
    }

    fn charge_weight(&mut self, weight: Weight) -> Result<(), DispatchError> {
        let prev = self.charged_weight.unwrap_or_default();
        let cumulative = Weight::from_parts(
            prev.ref_time().checked_add(weight.ref_time()).unwrap(),
            prev.proof_size().checked_add(weight.proof_size()).unwrap(),
        );
        if let Some(expected) = self.expected_weight
            && (cumulative.ref_time() > expected.ref_time()
                || cumulative.proof_size() > expected.proof_size())
        {
            return Err(DispatchError::Other(
                "unexpected weight charged by mock env",
            ));
        }
        self.charged_weight = Some(cumulative);
        Ok(())
    }

    fn read_as<U: codec::Decode + codec::MaxEncodedLen>(&mut self) -> Result<U, DispatchError> {
        U::decode(&mut &self.input[..]).map_err(|_| DispatchError::Other("mock env decode failure"))
    }

    fn write_output(&mut self, data: &[u8]) -> Result<(), DispatchError> {
        self.output.clear();
        self.output.extend_from_slice(data);
        Ok(())
    }

    fn caller(&mut self) -> AccountId {
        self.caller
    }
}

fn assert_success(ret: RetVal) {
    match ret {
        RetVal::Converging(code) => {
            assert_eq!(code, Output::Success as u32, "expected success code")
        }
        _ => panic!("unexpected return value"),
    }
}

#[test]
fn get_stake_info_returns_encoded_runtime_value() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(1);
        let owner_coldkey = U256::from(2);
        let hotkey = U256::from(11);
        let coldkey = U256::from(22);
        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);
        mock::register_ok_neuron(netuid, hotkey, coldkey, 0);

        let expected =
            pallet_subtensor::Pallet::<mock::Test>::get_stake_info_for_hotkey_coldkey_netuid(
                hotkey, coldkey, netuid,
            )
            .encode();

        let mut env = MockEnv::new(
            FunctionId::GetStakeInfoForHotkeyColdkeyNetuidV1,
            coldkey,
            (hotkey, coldkey, netuid).encode(),
        );

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();

        assert_success(ret);
        assert_eq!(env.output(), expected.as_slice());
        assert!(env.charged_weight().is_none());
    });
}

#[test]
fn get_alpha_price_returns_encoded_price() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(8001);
        let owner_coldkey = U256::from(8002);
        let caller = U256::from(8003);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);

        // Silt: the price comes from the order book (the mock oracle).
        let expected_price = U64F64::from_num(1.5);
        mock::set_mock_alpha_price(netuid, expected_price);
        let expected_price_scaled = expected_price.saturating_mul(U64F64::from_num(1_000_000_000));
        let expected_price_u64: u64 = expected_price_scaled.saturating_to_num();

        let mut env = MockEnv::new(FunctionId::GetAlphaPriceV1, caller, netuid.encode());

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert!(env.charged_weight().is_none());

        // Decode the output
        let output_price: u64 = Decode::decode(&mut &env.output()[..]).unwrap();

        assert_eq!(
            output_price, expected_price_u64,
            "Price should match expected value"
        );
    });
}

#[test]
fn get_subnet_registration_state_returns_existing_subnet_counter() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(8101);
        let owner_coldkey = U256::from(8102);
        let caller = U256::from(8103);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);
        let expected_counter =
            pallet_subtensor::Pallet::<mock::Test>::get_registered_subnet_counter(netuid);

        let mut env = MockEnv::new(
            FunctionId::GetSubnetRegistrationStateV1,
            caller,
            netuid.encode(),
        );

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert!(env.charged_weight().is_none());

        let state = SubnetRegistrationState::decode(&mut &env.output()[..]).unwrap();
        assert_eq!(
            state,
            SubnetRegistrationState {
                netuid,
                exists: true,
                registered_subnet_counter: expected_counter,
            }
        );
    });
}

#[test]
fn get_coldkey_lock_returns_none_without_lock() {
    mock::new_test_ext(1).execute_with(|| {
        let caller = U256::from(8401);
        let coldkey = U256::from(8402);
        let netuid = NetUid::from(1);

        let mut env = MockEnv::new(
            FunctionId::GetColdkeyLockV1,
            caller,
            (coldkey, netuid).encode(),
        );

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert!(env.charged_weight().is_none());

        let lock = Option::<ColdkeyLock>::decode(&mut &env.output()[..]).unwrap();
        assert_eq!(lock, None);
    });
}

#[test]
fn get_coldkey_lock_returns_rolled_lock() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(8501);
        let owner_coldkey = U256::from(8502);
        let coldkey = U256::from(8503);
        let hotkey = U256::from(8504);
        let stake = AlphaBalance::from(10_000u64);
        let lock_amount = AlphaBalance::from(5_000u64);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);
        mock::register_ok_neuron(netuid, hotkey, coldkey, 0);
        pallet_subtensor::Pallet::<mock::Test>::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &coldkey, netuid, stake,
        );

        assert_ok!(pallet_subtensor::Pallet::<mock::Test>::do_lock_stake(
            &coldkey,
            netuid,
            &hotkey,
            lock_amount,
        ));

        frame_system::Pallet::<mock::Test>::set_block_number(1_001);
        let expected =
            pallet_subtensor::Pallet::<mock::Test>::get_coldkey_lock(&coldkey, netuid).unwrap();

        let mut env = MockEnv::new(
            FunctionId::GetColdkeyLockV1,
            coldkey,
            (coldkey, netuid).encode(),
        );

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert!(env.charged_weight().is_none());

        let lock = Option::<ColdkeyLock>::decode(&mut &env.output()[..])
            .unwrap()
            .unwrap();
        assert_eq!(lock.locked_mass, expected.locked_mass);
        assert_eq!(lock.conviction_bits, expected.conviction.to_bits());
        assert!(lock.conviction_bits > 0);
        assert_eq!(
            lock.last_update,
            pallet_subtensor::Pallet::<mock::Test>::get_current_block_as_u64()
        );
    });
}

#[test]
fn get_stake_availability_returns_zeroes_without_stake_or_lock() {
    mock::new_test_ext(1).execute_with(|| {
        let caller = U256::from(8601);
        let coldkey = U256::from(8602);
        let netuid = NetUid::from(1);

        let mut env = MockEnv::new(
            FunctionId::GetStakeAvailabilityV1,
            caller,
            (coldkey, netuid).encode(),
        );

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert_eq!(
            env.charged_weight(),
            Some(stake_availability_weight(&coldkey))
        );

        let availability = StakeAvailability::decode(&mut &env.output()[..]).unwrap();
        assert_eq!(
            availability,
            StakeAvailability {
                netuid,
                total: AlphaBalance::ZERO,
                locked: AlphaBalance::ZERO,
                available: AlphaBalance::ZERO,
            }
        );
    });
}

#[test]
fn get_stake_availability_returns_partial_lock_breakdown() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(8701);
        let owner_coldkey = U256::from(8702);
        let coldkey = U256::from(8703);
        let hotkey = U256::from(8704);
        let stake = AlphaBalance::from(10_000u64);
        let lock_amount = AlphaBalance::from(4_000u64);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);
        mock::register_ok_neuron(netuid, hotkey, coldkey, 0);
        pallet_subtensor::Pallet::<mock::Test>::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &coldkey, netuid, stake,
        );
        assert_ok!(pallet_subtensor::Pallet::<mock::Test>::do_lock_stake(
            &coldkey,
            netuid,
            &hotkey,
            lock_amount,
        ));

        let mut env = MockEnv::new(
            FunctionId::GetStakeAvailabilityV1,
            coldkey,
            (coldkey, netuid).encode(),
        );

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert_eq!(
            env.charged_weight(),
            Some(stake_availability_weight(&coldkey))
        );

        let availability = StakeAvailability::decode(&mut &env.output()[..]).unwrap();
        assert_eq!(
            availability,
            StakeAvailability {
                netuid,
                total: stake,
                locked: lock_amount,
                available: stake.saturating_sub(lock_amount),
            }
        );
    });
}

#[test]
fn get_stake_availability_uses_rolled_forward_lock() {
    mock::new_test_ext(1).execute_with(|| {
        let owner_hotkey = U256::from(8801);
        let owner_coldkey = U256::from(8802);
        let coldkey = U256::from(8803);
        let hotkey = U256::from(8804);
        let stake = AlphaBalance::from(10_000u64);
        let lock_amount = AlphaBalance::from(5_000u64);

        let netuid = mock::add_dynamic_network(&owner_hotkey, &owner_coldkey);
        mock::register_ok_neuron(netuid, hotkey, coldkey, 0);
        pallet_subtensor::Pallet::<mock::Test>::increase_stake_for_hotkey_and_coldkey_on_subnet(
            &hotkey, &coldkey, netuid, stake,
        );
        assert_ok!(pallet_subtensor::Pallet::<mock::Test>::do_lock_stake(
            &coldkey,
            netuid,
            &hotkey,
            lock_amount,
        ));

        frame_system::Pallet::<mock::Test>::set_block_number(1_001);
        let expected_locked =
            pallet_subtensor::Pallet::<mock::Test>::get_current_locked(&coldkey, netuid);
        assert!(expected_locked < lock_amount);

        let mut env = MockEnv::new(
            FunctionId::GetStakeAvailabilityV1,
            coldkey,
            (coldkey, netuid).encode(),
        );

        let ret = SubtensorChainExtension::<mock::Test>::dispatch(&mut env).unwrap();
        assert_success(ret);
        assert_eq!(
            env.charged_weight(),
            Some(stake_availability_weight(&coldkey))
        );

        let availability = StakeAvailability::decode(&mut &env.output()[..]).unwrap();
        assert_eq!(availability.netuid, netuid);
        assert_eq!(availability.total, stake);
        assert_eq!(availability.locked, expected_locked);
        assert_eq!(
            availability.available,
            stake.saturating_sub(expected_locked)
        );
    });
}

#[test]
fn caller_endpoints_reject_before_input_decoding() {
    mock::new_test_ext(1).execute_with(|| {
        for func_id in [
            FunctionId::CallerAddStakeV1,
            FunctionId::CallerRemoveStakeV1,
            FunctionId::CallerUnstakeAllV1,
            FunctionId::CallerUnstakeAllAlphaV1,
            FunctionId::CallerMoveStakeV1,
            FunctionId::CallerMoveStakeLimitV1,
            FunctionId::CallerTransferStakeV1,
            FunctionId::CallerSwapStakeV1,
            FunctionId::CallerAddStakeLimitV1,
            FunctionId::CallerRemoveStakeLimitV1,
            FunctionId::CallerSwapStakeLimitV1,
            FunctionId::CallerRemoveStakeFullLimitV1,
            FunctionId::CallerSetColdkeyAutoStakeHotkeyV1,
            FunctionId::CallerAddProxyV1,
            FunctionId::CallerRemoveProxyV1,
        ] {
            // Rejection must precede decoding the missing input.
            let mut env = MockEnv::new(func_id, U256::from(1), Vec::new());
            assert_eq!(
                SubtensorChainExtension::<mock::Test>::dispatch(&mut env).map(|_| ()),
                Err(DispatchError::BadOrigin),
                "function ID {} must remain disabled",
                env.func_id,
            );
        }
    });
}

// PROTECTED_REGRESSION: legacy wasm cannot spend caller assets or grant proxy authority; changes require explicit human approval.
#[test]
fn legacy_wasm_cannot_spend_caller_assets_or_grant_proxy_authority() {
    use pallet_contracts::{Code, CollectEvents, DebugInfo, Determinism};

    mock::new_test_ext(1).execute_with(|| {
        let victim = U256::from(90001);
        let hotkey = U256::from(90002);
        let attacker = U256::from(90003);
        let amount = DefaultMinStake::<mock::Test>::get().saturating_mul(100.into());
        let netuid = mock::add_dynamic_network(&hotkey, &victim);
        for account in [victim, attacker] {
            mock::add_balance_to_coldkey_account(
                &account,
                amount
                    .saturating_mul(100.into())
                    .saturating_add(1_000_000_000.into()),
            );
        }
        // Silt: stake is alpha bought on the order book (no pool `add_stake`).
        mock::setup_stake(
            netuid,
            &victim,
            &hotkey,
            AlphaBalance::from(amount.to_u64()),
        );

        // Legacy fixture; selectors are from ts-tests/ink/bittensor.json.
        let gas = Weight::from_parts(100_000_000_000, 10_000_000);
        let instance = mock::Contracts::bare_instantiate(
            attacker,
            TaoBalance::ZERO,
            gas,
            None,
            Code::Upload(include_bytes!("../../ts-tests/ink/bittensor.wasm").to_vec()),
            vec![0x9b, 0xae, 0x9d, 0x5e], // new
            Vec::new(),
            DebugInfo::Skip,
            CollectEvents::Skip,
        )
        .result
        .unwrap();
        assert!(!instance.result.did_revert());
        let contract = instance.account_id;
        mock::add_balance_to_coldkey_account(&contract, amount.saturating_mul(2.into()));
        assert_ne!(contract, victim);
        let stake_of = |coldkey: &U256| {
            pallet_subtensor::Pallet::<mock::Test>::get_stake_for_hotkey_and_coldkey_on_subnet(
                &hotkey, coldkey, netuid,
            )
        };
        let victim_stake = stake_of(&victim);
        let victim_balance = pallet_subtensor::Pallet::<mock::Test>::get_coldkey_balance(&victim);
        let victim_proxies = pallet_subtensor_proxy::Proxies::<mock::Test>::get(victim);

        for (selector, input) in [
            ([0xa5, 0xb8, 0xd0, 0x94], (hotkey, netuid, amount).encode()), // caller_add_stake
            (
                [0x7e, 0xf3, 0xa2, 0x8d], // caller_transfer_stake
                (attacker, hotkey, netuid, netuid, victim_stake).encode(),
            ),
            ([0xe6, 0xa2, 0x02, 0x39], attacker.encode()), // caller_add_proxy
        ] {
            let mut data = selector.to_vec();
            data.extend(input);
            let result = mock::Contracts::bare_call(
                victim,
                contract,
                TaoBalance::ZERO,
                gas,
                None,
                data,
                DebugInfo::Skip,
                CollectEvents::Skip,
                Determinism::Enforced,
            );
            assert_eq!(result.result.map(|_| ()), Err(DispatchError::BadOrigin));
            assert_eq!(stake_of(&victim), victim_stake);
            assert_eq!(stake_of(&attacker), AlphaBalance::ZERO);
            assert_eq!(
                pallet_subtensor::Pallet::<mock::Test>::get_coldkey_balance(&victim),
                victim_balance,
            );
            assert_eq!(
                pallet_subtensor_proxy::Proxies::<mock::Test>::get(victim),
                victim_proxies
            );
        }

        // Ordinary calls must still spend only the contract's funds. (Silt: `add_stake`,
        // function 1, was removed with the pools; `add_proxy` reserves a deposit instead.)
        let mut data = vec![0x52, 0x8b, 0x67, 0x57]; // add_proxy
        data.extend(attacker.encode());
        let result = mock::Contracts::bare_call(
            victim,
            contract,
            TaoBalance::ZERO,
            gas,
            None,
            data,
            DebugInfo::Skip,
            CollectEvents::Skip,
            Determinism::Enforced,
        );
        assert!(!result.result.unwrap().did_revert());
        assert!(
            pallet_subtensor_proxy::Proxies::<mock::Test>::get(contract)
                .0
                .iter()
                .any(|proxy| proxy.delegate == attacker)
        );
        assert_eq!(
            pallet_subtensor_proxy::Proxies::<mock::Test>::get(victim),
            victim_proxies
        );
        assert_eq!(stake_of(&victim), victim_stake);
        assert_eq!(
            pallet_subtensor::Pallet::<mock::Test>::get_coldkey_balance(&victim),
            victim_balance,
        );
    });
}
