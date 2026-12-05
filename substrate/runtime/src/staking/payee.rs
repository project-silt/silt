//! One reward destination per staking account. Only funded positions can opt in.
use super::*;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Destination {
    #[default]
    Free,
    Staked,
}

#[cfg(feature = "staking-payee-v34")]
pub(crate) use active::*;
#[cfg(feature = "staking-payee-v34")]
mod active {
    use super::*;
    use crate::{accounting, sdk::transactions, Free};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode)]
    enum Roles {
        Validator,
        Nominator,
        Both,
    }

    // The payout decodes this directory once, including at maximum participation.
    // Adding or removing a role is a user transaction charged for the whole directory.
    type Limit = ConstU32<{ accounting::MAX_FUNDED_POSITIONS as u32 }>;
    type Directory = BoundedBTreeMap<Account, Roles, Limit>;
    #[frame_support::storage_alias(verbatim)]
    type Compounding = StorageValue<SiltStake, Directory, ValueQuery>;

    fn roles(owner: &Account) -> Option<Roles> {
        match (
            Bonds::<Runtime>::contains_key(owner),
            Nominees::<Runtime>::contains_key(owner),
        ) {
            (true, true) => Some(Roles::Both),
            (true, false) => Some(Roles::Validator),
            (false, true) => Some(Roles::Nominator),
            _ => None,
        }
    }

    pub(crate) fn get(owner: &Account) -> Destination {
        if Compounding::get().contains_key(owner) {
            Destination::Staked
        } else {
            Destination::Free
        }
    }

    pub(crate) fn set(owner: &Account, destination: Destination) -> Result<()> {
        Compounding::try_mutate(|directory| {
            match destination {
                Destination::Free => {
                    directory.remove(owner);
                }
                Destination::Staked => {
                    let funded = roles(owner).ok_or(
                        "fund a validator bond or nomination before enabling automatic restaking",
                    )?;
                    directory
                        .try_insert(*owner, funded)
                        .map_err(|_| "too many reward destinations")?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn refresh(owner: &Account) {
        let mut directory = Compounding::get();
        if let Some(entry) = directory.get_mut(owner) {
            if let Some(funded) = roles(owner) {
                *entry = funded;
            } else {
                directory.remove(owner);
            }
            Compounding::put(directory);
        }
    }

    /// Account credits and the three aggregate custody increments share the
    /// enclosing block overlay. A reward cannot open a funded position.
    pub(crate) struct Payout {
        directory: Directory,
        free: u64,
        bonded: u64,
        nominated: u64,
    }

    fn increase(value: &mut u64, amount: u64) -> Result<()> {
        *value = value.checked_add(amount).ok_or("staking payout overflow")?;
        Ok(())
    }

    impl Payout {
        pub(crate) fn new() -> Self {
            Self {
                directory: Compounding::get(),
                free: 0,
                bonded: 0,
                nominated: 0,
            }
        }

        pub(crate) fn credit(&mut self, owner: &Account, amount: u64) -> Result<()> {
            if amount == 0 {
                return Ok(());
            }
            let Some(role) = self.directory.get(owner) else {
                Free::<Runtime>::try_mutate(owner, |free| increase(free, amount))?;
                return increase(&mut self.free, amount);
            };
            let bond = if matches!(role, Roles::Validator | Roles::Both) {
                let bond = Bonds::<Runtime>::get(owner);
                if bond == 0 {
                    return Err("missing compounding validator bond".into());
                }
                bond
            } else {
                0
            };
            let nomination = if matches!(role, Roles::Nominator | Roles::Both) {
                Some(Nominees::<Runtime>::get(owner).ok_or("missing compounding nomination")?)
            } else {
                None
            };
            let nominated = nomination.as_ref().map_or(0, |position| position.0);
            // Use current staking proportions. The nomination gets the indivisible remainder.
            let total = u128::from(bond) + u128::from(nominated);
            let to_bond = (u128::from(amount) * u128::from(bond) / total) as u64;
            if to_bond != 0 {
                Bonds::<Runtime>::insert(owner, bond.checked_add(to_bond).ok_or("bond overflow")?);
                increase(&mut self.bonded, to_bond)?;
            }
            if let Some((before, targets)) = nomination {
                let remainder = amount - to_bond;
                if remainder != 0 {
                    let next = before.checked_add(remainder).ok_or("nomination overflow")?;
                    Nominees::<Runtime>::insert(owner, (next, targets));
                    increase(&mut self.nominated, remainder)?;
                }
            }
            Ok(())
        }

        pub(crate) fn finish(self) -> Result<()> {
            if transactions::Enabled::<Runtime>::get() {
                transactions::NativeTotals::<Runtime>::try_mutate(|totals| {
                    increase(&mut totals.free, self.free)?;
                    increase(&mut totals.bonds, self.bonded)?;
                    increase(&mut totals.nominations, self.nominated)
                })?;
            }
            Ok(())
        }
    }
}

#[cfg(all(test, feature = "staking-payee-v34"))]
mod tests {
    use super::*;
    use crate::{basic_action, holder, reward_buy::credit_staking_reward, Action, Free};

    #[test]
    fn nominations_compound_on_request_and_exit_without_resurrecting_snapshot_principal() {
        sp_io::TestExternalities::default().execute_with(|| {
            let validator = [1; 32];
            let backer = [2; 32];
            let spec = Genesis {
                min_self_bond: 1,
                ..Default::default()
            };
            crate::sdk::transactions::Enabled::<Runtime>::put(true);
            instant::initialize_genesis();
            crate::add_balance(&validator, 100).unwrap();
            crate::add_balance(&backer, 101).unwrap();
            basic_action(&spec, &validator, &Action::Bond { amount: 100 }).unwrap();
            let stake = |call| dispatch(&[9; 32], &spec, 5, &backer, &call);
            let target = vec![validator];
            let nominate = |amount, destination| StakeCall::NominateWithPayee {
                amount,
                targets: target.clone().try_into().unwrap(),
                destination,
            };
            let preference = || holder::execute(holder::Query::StakePayee { account: backer });
            assert_eq!(preference(), holder::Answer::StakePayee(Destination::Free));
            assert!(stake(StakeCall::SetPayee {
                destination: Destination::Staked
            })
            .is_err());
            assert!(stake(nominate(102, Destination::Staked)).is_err());
            assert_eq!(preference(), holder::Answer::StakePayee(Destination::Free));
            stake(nominate(100, Destination::Staked)).unwrap();
            let snapshot = crate::Elected::<Runtime>::get();
            credit_staking_reward(&backer, 10, 6).unwrap();
            assert_eq!(
                Nominees::<Runtime>::get(backer),
                Some((110, target.clone()))
            );
            stake(StakeCall::UnbondNomination { amount: 20 }).unwrap();
            assert_eq!(Nominees::<Runtime>::get(backer), Some((90, target.clone())));
            assert_eq!(Free::<Runtime>::get(backer), 21);
            assert_eq!(
                preference(),
                holder::Answer::StakePayee(Destination::Staked)
            );
            // Become a validator as well. One grain goes to the nomination; the
            // larger credit follows the current proportions while targets stay put.
            basic_action(&spec, &backer, &Action::Bond { amount: 10 }).unwrap();
            credit_staking_reward(&backer, 1, 7).unwrap();
            credit_staking_reward(&backer, 101, 8).unwrap();
            assert_eq!(Bonds::<Runtime>::get(backer), 20);
            assert_eq!(
                Nominees::<Runtime>::get(backer),
                Some((182, target.clone()))
            );
            stake(StakeCall::UnbondSelf { amount: 20 }).unwrap();
            credit_staking_reward(&backer, 1, 9).unwrap();
            stake(StakeCall::UnbondNomination { amount: 183 }).unwrap();
            assert_eq!(preference(), holder::Answer::StakePayee(Destination::Free));
            credit_staking_reward(&backer, 5, 10).unwrap();
            assert!(!Nominees::<Runtime>::contains_key(backer));
            assert_eq!(Free::<Runtime>::get(backer), 219);
            assert_eq!(crate::Elected::<Runtime>::get(), snapshot);
            assert_eq!(
                crate::sdk::transactions::NativeTotals::<Runtime>::get(),
                crate::accounting::NativeHoldings::from_records().unwrap()
            );
            stake(nominate(10, Destination::Staked)).unwrap();
            stake(StakeCall::SetPayee {
                destination: Destination::Free,
            })
            .unwrap();
            credit_staking_reward(&backer, 5, 11).unwrap();
            assert_eq!(Nominees::<Runtime>::get(backer), Some((10, target)));
            assert_eq!(Free::<Runtime>::get(backer), 214);
        });
    }

    #[test]
    fn wire_indices_are_stable_and_existing_positions_default_to_free() {
        let account = [4; 32];
        let call = StakeCall::SetPayee {
            destination: Destination::Staked,
        };
        assert_eq!(call.encode(), [8, 1]);
        assert_eq!(
            holder::Answer::StakePayee(Destination::Free).encode(),
            [101, 0]
        );
        assert_eq!(holder::Query::StakePayee { account }.encode()[0], 101);
        sp_io::TestExternalities::default().execute_with(|| {
            Bonds::<Runtime>::insert(account, 90);
            credit_staking_reward(&account, 10, 5).unwrap();
            assert_eq!(
                (
                    Free::<Runtime>::get(account),
                    Bonds::<Runtime>::get(account)
                ),
                (10, 90)
            );
            set(&account, Destination::Staked).unwrap();
            credit_staking_reward(&account, 10, 6).unwrap();
            assert_eq!(
                (
                    Free::<Runtime>::get(account),
                    Bonds::<Runtime>::get(account)
                ),
                (10, 100)
            );
        });
    }
}
