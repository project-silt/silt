//! Owner selection of the hotkey that receives the subnet owner's UID privileges.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct View {
    pub hotkey: Account,
    pub uid: Option<u16>,
    pub last_updated: Option<u32>,
    pub next_allowed: Option<u64>,
    pub rate_limit: u64,
}

#[cfg(feature = "serving-v36")]
mod active {
    use super::*;

    // Finney permits one update per 50,400 twelve-second blocks.
    const RATE_LIMIT: u64 = 7 * 24 * 60 * 60 / 3;

    #[frame_support::storage_alias]
    type ChosenOwnerHotkeys = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, Account>;
    #[frame_support::storage_alias]
    type OwnerHotkeyUpdates = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, u32>;

    pub(crate) fn set(actor: &Account, netuid: u64, hot: &Account, height: u32) -> Result<()> {
        let asset = subnets::Symbols::get(netuid).ok_or("unknown subnet netuid")?;
        let net = subnets::get(&asset).ok_or("unknown subnet")?;
        if actor != &net.owner {
            return Err("current subnet owner signature required".into());
        }
        if OwnerHotkeyUpdates::get(&asset)
            .is_some_and(|last| last != 0 && u64::from(height.saturating_sub(last)) < RATE_LIMIT)
        {
            return Err("owner hotkey changes are limited to once per week".into());
        }
        // Elections already due must use the designation in effect at their
        // boundary. Task subnets also retain a designation for future epoch use.
        ensure_current(&asset, height)?;
        ChosenOwnerHotkeys::insert(&asset, hot);
        OwnerHotkeyUpdates::insert(&asset, height);
        Ok(())
    }

    pub(crate) fn explicit(asset: &AssetId) -> Option<Account> {
        ChosenOwnerHotkeys::get(asset)
    }

    pub(crate) fn clear_explicit(asset: &AssetId) -> bool {
        ChosenOwnerHotkeys::take(asset).is_some()
    }

    pub(crate) fn on_rotation(asset: &AssetId, previous: &Account, hot: &Account) {
        if previous != hot && explicit(asset).as_ref() == Some(previous) {
            ChosenOwnerHotkeys::insert(asset, hot);
        }
    }

    pub fn read(netuid: u64) -> Option<View> {
        let asset = subnets::Symbols::get(netuid)?;
        let owner = subnets::get(&asset)?.owner;
        let hotkey = explicit(&asset).unwrap_or_else(|| {
            let operator = owner_operator(&asset, &owner);
            hotkeys::roles(&asset, &operator).1.unwrap_or(owner)
        });
        let uid = signing_operator(&asset, &hotkey).ok().and_then(|operator| {
            Epochs::get(&asset)?
                .members
                .iter()
                .position(|m| m.as_ref().is_some_and(|m| m.account == operator))
                .and_then(|i| u16::try_from(i).ok())
        });
        let last_updated = OwnerHotkeyUpdates::get(&asset);
        Some(View {
            hotkey,
            uid,
            last_updated,
            next_allowed: last_updated
                .filter(|last| *last != 0)
                .map(|last| u64::from(last) + RATE_LIMIT),
            rate_limit: RATE_LIMIT,
        })
    }
}

#[cfg(feature = "serving-v36")]
pub use active::read;
#[cfg(feature = "serving-v36")]
pub(crate) use active::{clear_explicit, explicit, on_rotation, set};

#[cfg(all(test, feature = "serving-v36"))]
mod tests {
    use super::*;
    use crate::{
        holder::{self, Answer, Query},
        subnets::SubnetCall,
    };

    const COLD: Account = [21; 32];
    const HOT: Account = [22; 32];
    const OTHER_COLD: Account = [23; 32];
    const OTHER_HOT: Account = [24; 32];

    fn create(hot: Account, height: u32) {
        subnets::dispatch(
            &COLD,
            &[0; 32],
            height,
            &SubnetCall::RegisterNetwork {
                hotkey: hot,
                max_burn: 8 * subnets::GRAIN_UNIT,
            },
        )
        .unwrap();
    }

    fn choose(actor: Account, netuid: u64, hotkey: Account, height: u32) -> Result<()> {
        subnets::dispatch(
            &actor,
            &[0; 32],
            height,
            &SubnetCall::SetSubnetOwnerHotkey { netuid, hotkey },
        )
    }

    #[test]
    fn owner_can_designate_an_unregistered_foreign_hotkey_and_only_its_uid_gets_the_next_permit() {
        sp_io::TestExternalities::default().execute_with(|| {
            crate::add_balance(&COLD, 8 * subnets::GRAIN_UNIT).unwrap();
            create(HOT, 10);
            let asset = subnets::Symbols::get(1).unwrap();
            assert_eq!(read(1).unwrap().uid, Some(0));
            assert!(choose(OTHER_COLD, 1, OTHER_HOT, 11).is_err());
            assert_eq!(read(1).unwrap().last_updated, None);
            choose(COLD, 1, OTHER_HOT, 11).unwrap();
            assert_eq!(
                read(1).unwrap(),
                View {
                    hotkey: OTHER_HOT,
                    uid: None,
                    last_updated: Some(11),
                    next_allowed: Some(201611),
                    rate_limit: 201600,
                }
            );
            assert_eq!(
                holder::execute(Query::SubnetOwnerHotkey { netuid: 1 }),
                Answer::SubnetOwnerHotkey(read(1))
            );
            assert_eq!(subnets::get(&asset).unwrap().owner, COLD);
            subnets::dispatch(&COLD, &[0; 32], 12, &SubnetCall::StartCall { netuid: 1 }).unwrap();
            enroll_for_coldkey(&asset, &OTHER_COLD, &OTHER_HOT, 13).unwrap();
            let permitted = || {
                Epochs::get(&asset)
                    .unwrap()
                    .members
                    .iter()
                    .flatten()
                    .map(|m| m.permitted)
                    .collect::<Vec<_>>()
            };
            assert_eq!(read(1).unwrap().uid, Some(1));
            assert_eq!(permitted(), [false, false]);
            let due = NextClose::get(&asset).unwrap();
            dispatch(
                &HOT,
                due,
                &EpochCall::Settle {
                    asset: asset.clone(),
                },
            )
            .unwrap();
            assert_eq!(permitted(), [false, true]);
            let rotated = [25; 32];
            let operator = operator_for(&asset, &OTHER_HOT);
            dispatch(
                &OTHER_COLD,
                due + 1,
                &EpochCall::PrepareHotkey {
                    asset: asset.clone(),
                    hotkey: rotated,
                    operator: Some(operator),
                },
            )
            .unwrap();
            dispatch(
                &rotated,
                due + 1,
                &EpochCall::AcceptHotkey {
                    asset: asset.clone(),
                    coldkey: OTHER_COLD,
                },
            )
            .unwrap();
            assert_eq!(read(1).unwrap().hotkey, rotated);
            assert_eq!(read(1).unwrap().last_updated, Some(11));
            assert_eq!(read(1).unwrap().uid, Some(1));
            subnets::change_owner(&asset, &OTHER_COLD).unwrap();
            assert_eq!(subnets::get(&asset).unwrap().owner, OTHER_COLD);
            assert!(choose(OTHER_COLD, 1, HOT, due + 2).is_err());
            assert!(choose(COLD, 1, HOT, due + 2).is_err());
        });
    }

    #[test]
    fn repeated_selection_consumes_a_permanent_subnets_own_weekly_interval() {
        sp_io::TestExternalities::default().execute_with(|| {
            crate::add_balance(&COLD, 8 * subnets::GRAIN_UNIT).unwrap();
            create(HOT, 100);
            create(HOT, 100);
            assert!(choose(COLD, 3, HOT, 101).is_err());
            choose(COLD, 1, HOT, 101).unwrap();
            choose(COLD, 2, OTHER_HOT, 101).unwrap();
            assert!(choose(COLD, 1, OTHER_HOT, 201700).is_err());
            assert_eq!(read(1).unwrap().uid, Some(0));
            choose(COLD, 1, HOT, 201701).unwrap();
            assert_eq!(read(1).unwrap().next_allowed, Some(403301));
            assert!(choose(COLD, 1, OTHER_HOT, 201702).is_err());
            assert_eq!(read(2).unwrap().last_updated, Some(101));
            assert_eq!(read(3), None);
        });
    }

    fn start_epoch_network(mode: Mode) -> AssetId {
        let asset: AssetId = b"OWNERGRADE".to_vec().try_into().unwrap();
        crate::add_balance(&COLD, 3 * subnets::GRAIN_UNIT).unwrap();
        subnets::dispatch(
            &COLD,
            &[0; 32],
            10,
            &SubnetCall::RegisterNamedNetwork {
                hotkey: HOT,
                id: asset.clone(),
                rules: subnets::Rules {
                    policy: subnets::Policy::Epoch {
                        config: super::super::tests::config(mode),
                    },
                    admission: subnets::Admission::Open,
                    split: subnets::Split {
                        miner: 5000,
                        reviewers: 5000,
                        owner: 0,
                    },
                },
                fixed: false,
                lot_size: 1,
                max_burn: subnets::GRAIN_UNIT,
            },
        )
        .unwrap();
        subnets::dispatch(&COLD, &[0; 32], 11, &SubnetCall::StartCall { netuid: 1 }).unwrap();
        asset
    }

    #[test]
    fn only_the_active_designated_yuma_hotkey_can_grade_before_its_permit_election() {
        for mode in [
            Mode::Null,
            Mode::Yuma,
            Mode::YumaLiquid {
                low: 45875,
                high: 58982,
                steepness: 4,
                consensus: Consensus::Previous,
            },
        ] {
            sp_io::TestExternalities::default().execute_with(|| {
                let asset = start_epoch_network(mode);
                enroll_for_coldkey(&asset, &OTHER_COLD, &OTHER_HOT, 11).unwrap();
                let set = |actor, row: &[(u16, u16)]| {
                    dispatch(
                        &actor,
                        12,
                        &EpochCall::SetWeightsVersioned {
                            asset: asset.clone(),
                            weights: row.to_vec().try_into().unwrap(),
                            version_key: 1,
                        },
                    )
                };
                let first = Epochs::get(&asset).unwrap();
                assert!(first.members.iter().flatten().all(|m| !m.permitted));
                assert!(backing(&asset, &first).iter().all(|stake| *stake == 0));
                for row in [
                    &[(0, 0)][..],
                    &[(0, 7)][..],
                    &[(1, 23)][..],
                    &[(0, 5), (1, 2)][..],
                ] {
                    assert_eq!(set(HOT, row).is_ok(), mode != Mode::Null);
                }
                for actor in [COLD, OTHER_COLD, OTHER_HOT] {
                    assert!(set(actor, &[(1, 1)]).is_err());
                    assert!(set(actor, &[(0, 5), (1, 2)]).is_err());
                }
                assert!(set(HOT, &[(1, 1), (1, 1)]).is_err());
                assert!(set(HOT, &[(12, 1)]).is_err());
                let rotated = [25; 32];
                dispatch(
                    &COLD,
                    12,
                    &EpochCall::PrepareHotkey {
                        asset: asset.clone(),
                        hotkey: rotated,
                        operator: Some(operator_for(&asset, &HOT)),
                    },
                )
                .unwrap();
                dispatch(
                    &rotated,
                    12,
                    &EpochCall::AcceptHotkey {
                        asset: asset.clone(),
                        coldkey: COLD,
                    },
                )
                .unwrap();
                assert!(set(HOT, &[(1, 7)]).is_err());
                assert_eq!(set(rotated, &[(1, 7)]).is_ok(), mode != Mode::Null);
                assert!(Epochs::get(&asset)
                    .unwrap()
                    .members
                    .iter()
                    .flatten()
                    .all(|m| !m.permitted));
            });
        }
    }

    #[test]
    fn both_mechanisms_check_designation_again_at_timed_and_manual_reveal() {
        use lane_grade::{Grade, Preimage};
        sp_io::TestExternalities::default().execute_with(|| {
            let asset = start_epoch_network(Mode::Yuma);
            dispatch(
                &COLD,
                11,
                &EpochCall::ScheduleMechanisms {
                    asset: asset.clone(),
                    version: 1,
                    split: vec![32768, 32767].try_into().unwrap(),
                },
            )
            .unwrap();
            let first = NextClose::get(&asset).unwrap();
            super::super::tests::run(&asset, first).unwrap();
            dispatch(
                &COLD,
                first,
                &EpochCall::ScheduleCommitReveal {
                    asset: asset.clone(),
                    version: 2,
                    period: 1,
                },
            )
            .unwrap();
            let second = NextClose::get(&asset).unwrap();
            super::super::tests::run(&asset, second).unwrap();
            enroll_for_coldkey(&asset, &OTHER_COLD, &OTHER_HOT, second).unwrap();
            let foreign = [36; 32];
            enroll_for_coldkey(&asset, &OTHER_COLD, &foreign, second).unwrap();
            choose(COLD, 1, OTHER_HOT, second).unwrap();
            assert!(
                !Epochs::get(&asset).unwrap().members[1]
                    .as_ref()
                    .unwrap()
                    .permitted
            );
            let submit = |actor, lane, h, grade: Grade| {
                let call = if lane == 0 {
                    grade.expand(&asset)
                } else {
                    EpochCall::MechanismGrade {
                        asset: asset.clone(),
                        mechanism: lane,
                        grade,
                    }
                };
                super::super::tests::with_historical_envelope(&actor, h, &call)
            };
            let preimage = |actor, salt: u16| Preimage {
                hotkey: actor,
                uids: vec![0].try_into().unwrap(),
                values: vec![13].try_into().unwrap(),
                salt: vec![salt].try_into().unwrap(),
                version_key: 1,
            };
            let round = 567_u64;
            let envelope = [b"ciphertextAES_GCM_".as_slice(), &round.to_le_bytes()].concat();
            for lane in [0, 1] {
                for actor in [OTHER_HOT, foreign] {
                    let manual = preimage(actor, 100);
                    let timed = preimage(actor, 101);
                    let hash = |p: &Preimage| {
                        lane_grade::hash(&actor, 1, lane, &p.uids, &p.values, &p.salt, 1)
                    };
                    let accepted = submit(
                        actor,
                        lane,
                        second + 1,
                        Grade::Commit {
                            commit_hash: hash(&manual),
                        },
                    )
                    .is_ok();
                    assert_eq!(accepted, actor == OTHER_HOT);
                    if actor == foreign {
                        let key = lane_grade::queue_id(&operator_for(&asset, &actor), lane);
                        assert!(commit_reveal::commits(&asset, &key).is_empty());
                        // Simulate a still-pending hash accepted under an earlier
                        // runtime. Its reveal must check the current permit again.
                        commit_reveal::commit(&asset, &key, hash(&manual), second + 1).unwrap();
                    }
                    let encrypted = Grade::Timed {
                        commit_hash: hash(&timed),
                        round,
                        ciphertext: envelope.clone().try_into().unwrap(),
                    };
                    assert_eq!(
                        submit(actor, lane, second + 1, encrypted).is_ok(),
                        actor == OTHER_HOT
                    );
                }
            }
            let third = NextClose::get(&asset).unwrap();
            super::super::tests::run(&asset, third).unwrap();
            // Remove the new owner hotkey's cached permit to exercise the owner
            // exception at reveal itself, independently of the preceding election.
            for lane in [0, 1] {
                let operator = operator_for(&asset, &OTHER_HOT);
                Epochs::mutate(&asset, |s| {
                    s.as_mut().unwrap().members[1].as_mut().unwrap().permitted = false
                });
                assert!(submit(
                    foreign,
                    lane,
                    third + 1,
                    Grade::Reveal(preimage(foreign, 100))
                )
                .is_err());
                submit(
                    OTHER_HOT,
                    lane,
                    third + 1,
                    Grade::Reveal(preimage(OTHER_HOT, 100)),
                )
                .unwrap();
                submit(
                    COLD,
                    lane,
                    third + 1,
                    Grade::Relay {
                        operator,
                        data: preimage(OTHER_HOT, 101),
                    },
                )
                .unwrap();
            }
        });
    }
}
