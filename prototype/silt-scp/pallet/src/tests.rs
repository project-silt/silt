use crate::{self as scp, *};
use frame_support::{assert_noop, assert_ok, derive_impl, pallet_prelude::*};
use sp_runtime::{BuildStorage, DispatchError, TokenError};

type Block = frame_system::mocking::MockBlock<Test>;
frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Scp: scp,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
}

#[frame_support::storage_alias(verbatim)]
type Free = StorageMap<TestCurrency, Blake2_128Concat, u64, u64, ValueQuery>;

pub struct TestFunds;
impl NativeBondFunds<u64> for TestFunds {
    fn debit_for_bond(owner: &u64, grains: u64) -> DispatchResult {
        let remaining = Free::get(owner)
            .checked_sub(grains)
            .ok_or(TokenError::FundsUnavailable)?;
        Free::insert(owner, remaining);
        // Exercise rollback when a second native accounting operation fails after the debit.
        if *owner == 4 {
            return Err(DispatchError::Other("fixture accounting failure"));
        }
        Ok(())
    }
}

impl WeightInfo for TestFunds {
    fn bond() -> Weight {
        Weight::zero()
    }
}

impl Config for Test {
    type Funds = TestFunds;
    type WeightInfo = TestFunds;
}

fn ext() -> sp_io::TestExternalities {
    let mut env: sp_io::TestExternalities = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap()
        .into();
    env.execute_with(|| {
        System::set_block_number(1);
        Free::insert(1, PERMANENT_BOND_GRAINS);
        Free::insert(2, PERMANENT_BOND_GRAINS * 3);
        Free::insert(3, PERMANENT_BOND_GRAINS - 1);
        Free::insert(4, PERMANENT_BOND_GRAINS);
    });
    env
}

#[test]
fn each_signer_locks_exactly_ten_once() {
    ext().execute_with(|| {
        for (account, expected_free) in [(1, 0), (2, 2 * PERMANENT_BOND_GRAINS)] {
            assert_ok!(Scp::bond(RuntimeOrigin::signed(account)));
            assert_eq!(Scp::bonded_grains(account), Some(PERMANENT_BOND_GRAINS));
            assert_eq!(Free::get(account), expected_free);
            System::assert_last_event(
                Event::<Test>::Bonded {
                    account,
                    grains: PERMANENT_BOND_GRAINS,
                }
                .into(),
            );
            assert_noop!(
                Scp::bond(RuntimeOrigin::signed(account)),
                Error::<Test>::AlreadyBonded
            );
        }
        System::set_block_number(1_000);
        assert_eq!(Scp::bonded_grains(1), Some(PERMANENT_BOND_GRAINS));
        assert_eq!(Scp::bonded_grains(2), Some(PERMANENT_BOND_GRAINS));
    });
}

#[test]
fn unfunded_and_unsigned_requests_have_no_effect() {
    ext().execute_with(|| {
        assert_noop!(
            Scp::bond(RuntimeOrigin::signed(3)),
            TokenError::FundsUnavailable
        );
        assert_noop!(Scp::bond(RuntimeOrigin::root()), DispatchError::BadOrigin);
        assert_noop!(Scp::bond(RuntimeOrigin::none()), DispatchError::BadOrigin);
        assert_eq!(Scp::bonded_grains(3), None);
    });
}

#[test]
fn failed_native_accounting_rolls_back_the_debit_and_registration() {
    ext().execute_with(|| {
        assert_noop!(
            Scp::bond(RuntimeOrigin::signed(4)),
            DispatchError::Other("fixture accounting failure")
        );
        assert_eq!(Free::get(4), PERMANENT_BOND_GRAINS);
        assert_eq!(Scp::bonded_grains(4), None);
    });
}
