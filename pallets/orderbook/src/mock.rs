#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::unwrap_used
)]

use crate as pallet_silt_orderbook;
use codec::Encode;
use frame_support::{
    derive_impl, parameter_types,
    storage::unhashed,
    traits::{ConstU32, ConstU64},
    weights::constants::RocksDbWeight,
};
use silt_market_interface::AlphaLedger;
use sp_core::H256;
use sp_runtime::{
    BuildStorage, DispatchError, DispatchResult,
    traits::{BlakeTwo256, IdentityLookup},
};
use subtensor_runtime_common::{AlphaBalance, NetUid, TaoBalance, Token};

type Block = frame_system::mocking::MockBlock<Test>;
pub type AccountId = u64;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system = 0,
        Balances: pallet_balances = 1,
        OrderBook: pallet_silt_orderbook = 2,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type BaseCallFilter = frame_support::traits::Everything;
    type DbWeight = RocksDbWeight;
    type Hash = H256;
    type Hashing = BlakeTwo256;
    type AccountId = AccountId;
    type Lookup = IdentityLookup<Self::AccountId>;
    type BlockHashCount = ConstU64<250>;
    type AccountData = pallet_balances::AccountData<TaoBalance>;
    type Nonce = u64;
    type Block = Block;
}

parameter_types! {
    pub const ExistentialDeposit: TaoBalance = TaoBalance::new(1);
}

#[derive_impl(pallet_balances::config_preludes::TestDefaultConfig)]
impl pallet_balances::Config for Test {
    type Balance = TaoBalance;
    type ExistentialDeposit = ExistentialDeposit;
    type AccountStore = System;
    type RuntimeHoldReason = RuntimeHoldReason;
}

/// Crossing limit used by the tests.
pub const MAX_CROSSINGS: u32 = 4;
/// Offer cap per account used by the tests.
pub const MAX_OFFERS: u32 = 5;
/// Minimum offer amount used by the tests.
pub const MIN_OFFER: u64 = 10;
/// Per-offer deposit used by the tests.
pub const DEPOSIT: u64 = 100;
/// Blocks between TWAP checkpoints in the tests.
pub const TWAP_INTERVAL: u64 = 10;
/// TWAP checkpoints kept in the tests (a 40-block window).
pub const TWAP_COUNT: u32 = 4;

parameter_types! {
    pub const OfferDeposit: TaoBalance = TaoBalance::new(DEPOSIT);
}

impl pallet_silt_orderbook::Config for Test {
    type RuntimeHoldReason = RuntimeHoldReason;
    type Currency = Balances;
    type AlphaLedger = MockLedger;
    type MaxCrossingsPerCall = ConstU32<MAX_CROSSINGS>;
    type MaxOffersPerAccount = ConstU32<MAX_OFFERS>;
    type MinOfferAmount = ConstU64<MIN_OFFER>;
    type OfferDeposit = OfferDeposit;
    type TwapCheckpointInterval = ConstU64<TWAP_INTERVAL>;
    type TwapCheckpointCount = ConstU32<TWAP_COUNT>;
    type WeightInfo = ();
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = MockLedger;
}

/// An in-storage alpha ledger (so it rolls back with failed calls like the real one).
pub struct MockLedger;

fn key(parts: impl Encode) -> Vec<u8> {
    (b"mock_ledger", parts).encode()
}

impl MockLedger {
    pub fn set_tradable(netuid: NetUid, tradable: bool) {
        unhashed::put(&key((b"tradable", netuid)), &tradable);
    }
    pub fn exists(netuid: NetUid) -> bool {
        unhashed::get_or_default::<bool>(&key((b"exists", netuid)))
    }
    pub fn set_exists(netuid: NetUid) {
        unhashed::put(&key((b"exists", netuid)), &true);
    }
    pub fn set_free(who: AccountId, netuid: NetUid, amount: u64) {
        unhashed::put(&key((b"free", who, netuid)), &amount);
    }
    pub fn free(who: AccountId, netuid: NetUid) -> u64 {
        unhashed::get_or_default(&key((b"free", who, netuid)))
    }
    pub fn stake(hotkey: AccountId, coldkey: AccountId, netuid: NetUid) -> u64 {
        unhashed::get_or_default(&key((b"stake", hotkey, coldkey, netuid)))
    }
    pub fn set_stake(hotkey: AccountId, coldkey: AccountId, netuid: NetUid, amount: u64) {
        unhashed::put(&key((b"stake", hotkey, coldkey, netuid)), &amount);
    }
    pub fn add_hotkey(hotkey: AccountId) {
        unhashed::put(&key((b"hotkey", hotkey)), &true);
    }
    pub fn is_hotkey(hotkey: AccountId) -> bool {
        unhashed::get_or_default::<bool>(&key((b"hotkey", hotkey)))
    }
    pub fn set_auto_stake(coldkey: AccountId, netuid: NetUid, hotkey: AccountId) {
        unhashed::put(&key((b"auto", coldkey, netuid)), &hotkey);
    }
    pub fn auto_stake(coldkey: AccountId, netuid: NetUid) -> Option<AccountId> {
        unhashed::get(&key((b"auto", coldkey, netuid)))
    }
}

impl AlphaLedger<AccountId> for MockLedger {
    fn free_alpha(coldkey: &AccountId, netuid: NetUid) -> AlphaBalance {
        AlphaBalance::from(Self::free(*coldkey, netuid))
    }

    fn withdraw_free(coldkey: &AccountId, netuid: NetUid, amount: AlphaBalance) -> DispatchResult {
        let have = Self::free(*coldkey, netuid);
        let amount = amount.to_u64();
        if have < amount {
            return Err(DispatchError::Other("NotEnoughFreeAlpha"));
        }
        Self::set_free(*coldkey, netuid, have - amount);
        Ok(())
    }

    fn deposit_free(coldkey: &AccountId, netuid: NetUid, amount: AlphaBalance) -> DispatchResult {
        if !Self::exists(netuid) {
            return Err(DispatchError::Other("SubnetNotExists"));
        }
        Self::set_free(
            *coldkey,
            netuid,
            Self::free(*coldkey, netuid) + amount.to_u64(),
        );
        Ok(())
    }

    fn unstake_to_free(
        coldkey: &AccountId,
        hotkey: &AccountId,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> DispatchResult {
        let staked = Self::stake(*hotkey, *coldkey, netuid);
        let amount = amount.to_u64();
        if staked < amount {
            return Err(DispatchError::Other("NotEnoughStakeToWithdraw"));
        }
        Self::set_stake(*hotkey, *coldkey, netuid, staked - amount);
        Self::set_free(*coldkey, netuid, Self::free(*coldkey, netuid) + amount);
        Ok(())
    }

    fn credit_bought(
        coldkey: &AccountId,
        stake_to: Option<&AccountId>,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> Result<Option<AccountId>, DispatchError> {
        if !Self::exists(netuid) {
            return Err(DispatchError::Other("SubnetNotExists"));
        }
        let amount = amount.to_u64();
        let destination = stake_to
            .copied()
            .filter(|hotkey| Self::is_hotkey(*hotkey))
            .or_else(|| Self::auto_stake(*coldkey, netuid).filter(|h| Self::is_hotkey(*h)));
        match destination {
            Some(hotkey) => {
                Self::set_stake(
                    hotkey,
                    *coldkey,
                    netuid,
                    Self::stake(hotkey, *coldkey, netuid) + amount,
                );
                Ok(Some(hotkey))
            }
            None => {
                Self::set_free(*coldkey, netuid, Self::free(*coldkey, netuid) + amount);
                Ok(None)
            }
        }
    }

    fn subnet_tradable(netuid: NetUid) -> bool {
        Self::exists(netuid) && unhashed::get_or_default::<bool>(&key((b"tradable", netuid)))
    }
}

#[cfg(feature = "runtime-benchmarks")]
impl crate::BenchmarkHelper<AccountId> for MockLedger {
    fn setup_market(netuid: NetUid) {
        Self::set_exists(netuid);
        Self::set_tradable(netuid, true);
    }
    fn fund_alpha(who: &AccountId, netuid: NetUid, amount: AlphaBalance) {
        Self::set_free(*who, netuid, Self::free(*who, netuid) + amount.to_u64());
    }
    fn register_hotkey(hotkey: &AccountId, _coldkey: &AccountId) {
        Self::add_hotkey(*hotkey);
    }
}

/// The market the tests trade on.
pub fn netuid() -> NetUid {
    NetUid::from(1)
}

pub fn new_test_ext() -> sp_io::TestExternalities {
    let storage = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .expect("frame_system storage builds");
    let mut ext = sp_io::TestExternalities::new(storage);
    ext.execute_with(|| {
        System::set_block_number(1);
        MockLedger::set_exists(netuid());
        MockLedger::set_tradable(netuid(), true);
    });
    ext
}
