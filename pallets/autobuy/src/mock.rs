//! Test runtime: balances, a fake alpha ledger and a fake order book of asks.

use super::*;
use crate as pallet_silt_autobuy;
use core::cell::RefCell;
use frame_support::{derive_impl, parameter_types, traits::ConstU32};
use sp_runtime::BuildStorage;
use std::collections::BTreeMap;

pub type AccountId = u64;
type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Balances: pallet_balances,
        AutoBuy: pallet_silt_autobuy,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
    type AccountData = pallet_balances::AccountData<TaoBalance>;
}

parameter_types! {
    pub const ExistentialDeposit: TaoBalance = TaoBalance::new(500);
}

#[derive_impl(pallet_balances::config_preludes::TestDefaultConfig)]
impl pallet_balances::Config for Test {
    type Balance = TaoBalance;
    type ExistentialDeposit = ExistentialDeposit;
    type AccountStore = System;
}

/// The seller who owns every ask.
pub const SELLER: AccountId = 999;

thread_local! {
    /// Free alpha by (account, netuid).
    pub static FREE: RefCell<BTreeMap<(AccountId, u16), u64>> = RefCell::new(BTreeMap::new());
    /// Staked alpha by (account, netuid): every contributor has an auto-stake hotkey 77.
    pub static STAKED: RefCell<BTreeMap<(AccountId, u16), u64>> = RefCell::new(BTreeMap::new());
    /// Asks by netuid: (price SILT per alpha, alpha), best first.
    pub static ASKS: RefCell<BTreeMap<u16, Vec<(U64F64, u64)>>> = RefCell::new(BTreeMap::new());
    pub static TWAP: RefCell<BTreeMap<u16, U64F64>> = RefCell::new(BTreeMap::new());
    pub static BUY_CALLS: RefCell<u32> = RefCell::new(0);
}

fn n(netuid: NetUid) -> u16 {
    u16::from(netuid)
}

pub struct Ledger;
impl AlphaLedger<AccountId> for Ledger {
    fn free_alpha(who: &AccountId, netuid: NetUid) -> AlphaBalance {
        FREE.with(|f| *f.borrow().get(&(*who, n(netuid))).unwrap_or(&0)).into()
    }
    fn withdraw_free(who: &AccountId, netuid: NetUid, amount: AlphaBalance) -> DispatchResult {
        FREE.with(|f| {
            let mut f = f.borrow_mut();
            let e = f.entry((*who, n(netuid))).or_default();
            let a = u64::from(amount);
            ensure!(*e >= a, DispatchError::Other("low alpha"));
            *e -= a;
            Ok(())
        })
    }
    fn deposit_free(who: &AccountId, netuid: NetUid, amount: AlphaBalance) -> DispatchResult {
        FREE.with(|f| *f.borrow_mut().entry((*who, n(netuid))).or_default() += u64::from(amount));
        Ok(())
    }
    fn unstake_to_free(_: &AccountId, _: &AccountId, _: NetUid, _: AlphaBalance) -> DispatchResult {
        Ok(())
    }
    fn credit_bought(
        who: &AccountId,
        _stake_to: Option<&AccountId>,
        netuid: NetUid,
        amount: AlphaBalance,
    ) -> Result<Option<AccountId>, DispatchError> {
        STAKED.with(|s| *s.borrow_mut().entry((*who, n(netuid))).or_default() += u64::from(amount));
        Ok(Some(77))
    }
    fn subnet_tradable(_: NetUid) -> bool {
        true
    }
}

pub struct Book;
impl AutoBuyMarket<AccountId> for Book {
    fn twap(netuid: NetUid) -> U64F64 {
        TWAP.with(|t| *t.borrow().get(&n(netuid)).unwrap_or(&U64F64::from_num(0)))
    }
    fn tradable(_: NetUid) -> bool {
        true
    }
    fn min_amount() -> u64 {
        1_000
    }
    fn buy(who: &AccountId, netuid: NetUid, silt: u64, limit: Price) -> DispatchResult {
        BUY_CALLS.with(|c| *c.borrow_mut() += 1);
        let limit = limit.to_fixed();
        let mut left = silt;
        let mut got = 0u64;
        ASKS.with(|a| {
            let mut a = a.borrow_mut();
            let asks = a.entry(n(netuid)).or_default();
            for (price, alpha) in asks.iter_mut() {
                if left == 0 || *price > limit || *alpha == 0 {
                    continue;
                }
                let cost_all = (U64F64::from_num(*alpha) * *price).ceil().to_num::<u64>();
                let (take, cost) = if cost_all <= left {
                    (*alpha, cost_all)
                } else {
                    ((U64F64::from_num(left) / *price).to_num::<u64>(), left)
                };
                if take == 0 {
                    continue;
                }
                *alpha -= take;
                left -= cost;
                got += take;
            }
        });
        let spent = silt - left;
        if spent > 0 {
            <Balances as Mutate<AccountId>>::transfer(who, &SELLER, spent.into(), Preservation::Preserve)?;
        }
        Ledger::deposit_free(who, netuid, got.into())
    }
}

parameter_types! {
    pub const RoundPeriod: u32 = 100;
    pub const BuyWindow: u32 = 20;
    pub const MaxPremium: Perbill = Perbill::from_percent(5);
    pub SliceWeight: Weight = Weight::from_parts(1_000_000, 0);
}

impl Config for Test {
    type Currency = Balances;
    type AlphaLedger = Ledger;
    type Market = Book;
    type RoundPeriod = RoundPeriod;
    type BuyWindow = BuyWindow;
    type MaxPremium = MaxPremium;
    type MaxSubnetsPerBlock = ConstU32<4>;
    type MaxSettlementsPerBlock = ConstU32<2>;
    type SliceWeight = SliceWeight;
    type WeightInfo = ();
}

pub fn new_test_ext() -> sp_io::TestExternalities {
    FREE.with(|f| f.borrow_mut().clear());
    STAKED.with(|f| f.borrow_mut().clear());
    ASKS.with(|f| f.borrow_mut().clear());
    TWAP.with(|f| f.borrow_mut().clear());
    BUY_CALLS.with(|c| *c.borrow_mut() = 0);
    let mut t = frame_system::GenesisConfig::<Test>::default().build_storage().unwrap();
    pallet_balances::GenesisConfig::<Test> {
        balances: vec![(SELLER, 1_000.into())],
        ..Default::default()
    }
    .assimilate_storage(&mut t)
    .unwrap();
    pallet_silt_autobuy::GenesisConfig::<Test> { endow_pot: true, ..Default::default() }.assimilate_storage(&mut t).unwrap();
    let mut ext = sp_io::TestExternalities::new(t);
    ext.execute_with(|| System::set_block_number(1));
    ext
}

/// Run `on_initialize` for blocks up to and including `to`.
pub fn run_to(to: u64) -> Weight {
    let mut max = Weight::zero();
    while System::block_number() < to {
        let next = System::block_number() + 1;
        System::set_block_number(next);
        let w = <AutoBuy as frame_support::traits::Hooks<u64>>::on_initialize(next);
        max = max.max(w);
    }
    max
}

/// What a staking payout of `amount` to `who` does: divert, then mint the share to the pot.
pub fn payout(who: AccountId, amount: u64) -> u64 {
    match AutoBuy::divert(&who, amount.into()) {
        Some((pot, share)) => {
            <Balances as Mutate<AccountId>>::mint_into(&pot, share).unwrap();
            u64::from(share)
        }
        None => 0,
    }
}

pub fn staked(who: AccountId, netuid: u16) -> u64 {
    STAKED.with(|s| *s.borrow().get(&(who, netuid)).unwrap_or(&0))
}

pub fn set_book(netuid: u16, twap: f64, asks: Vec<(f64, u64)>) {
    TWAP.with(|t| t.borrow_mut().insert(netuid, U64F64::from_num(twap)));
    ASKS.with(|a| {
        a.borrow_mut().insert(netuid, asks.into_iter().map(|(p, q)| (U64F64::from_num(p), q)).collect())
    });
}
