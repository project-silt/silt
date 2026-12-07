//! Private v39 stage and native accounting. The SDK importer authenticates the
//! current header's externalizations. The child separately checks attendance
//! for its already hashed parent before distributing that parent's escrow.
use super::*;
#[cfg(feature = "private-scp-v42")]
pub mod pages;
#[cfg(feature="private-scp-v43")]
pub mod bonded;

pub const TERMINAL: u32 = 400_000;
pub const ENGINE: [u8; 4] = *b"SSCP";
pub const ATTENDANCE_INHERENT: [u8; 8] = *b"scpattnd";
#[cfg(feature = "private-scp-v40")]
#[frame_support::storage_alias(verbatim)]
type ScpLastSlot = StorageValue<ScpLastSlot, u64>;

#[cfg(feature = "private-scp-v41")]
#[frame_support::storage_alias(verbatim)]
type ScpPaid = StorageValue<ScpPaid, (u32, BoundedVec<(Account,u64), ConstU32<64>>) >;

#[cfg(feature = "private-scp-v41")]
pub(super) fn credit(owner: &Account) -> u64 {
    #[cfg(feature="private-scp-v43")]
    if active() {return bonded::credit(owner)}
    ScpPaid::get().filter(|(h,_)| *h == System::block_number())
        .and_then(|(_,v)|v.iter().find(|(a,_)|a==owner).map(|(_,n)|*n)).unwrap_or(0)
}

#[cfg(feature = "private-scp-v41")]
pub(super) fn wallet_state(owner: &Account) -> (bool,bool,Option<u32>,bool) {
    (active(), migrated(), ScpBondedAt::get(owner), reward_buy::uses_attendance(owner))
}

pub const BOND: u64 = 10_000_000_000;

#[frame_support::storage_alias(verbatim)]
type PrivateScpEnabled = StorageValue<PrivateScpEnabled, bool, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type ScpBondedAt = StorageMap<ScpBondedAt, Blake2_128Concat, Account, u32>;
#[frame_support::storage_alias(verbatim)]
type ScpBondCustody = StorageValue<ScpBondCustody, u64, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type ScpRewardEscrow = StorageValue<ScpRewardEscrow, (u32, u64)>;
/// Subsidies and fees for parents with zero verified receipts. A later
/// registrant has no claim on these funds. The private runtime has no spending call for them.
#[frame_support::storage_alias(verbatim)]
type ScpUnassigned = StorageValue<ScpUnassigned, u64, ValueQuery>;

#[frame_support::storage_alias(verbatim)]
type ScpRosterCommitment = StorageValue<ScpRosterCommitment, [u8; 32]>;

pub fn roster_storage_key() -> [u8; 32] {
    ScpRosterCommitment::hashed_key()
}

#[cfg(feature = "private-scp-v40")]
pub(crate) fn migrated() -> bool {
    sp_io::storage::exists(super::pow_bridge::MIGRATION)
}

pub fn active() -> bool {
    #[cfg(feature = "private-scp-v40")]
    if migrated() {
        return true;
    }
    PrivateScpEnabled::get()
}

pub fn enable_private_genesis(commitment: [u8; 32]) -> Result<(), String> {
    if commitment == [0; 32]
        || PrivateScpEnabled::get()
        || System::block_number() != 0
        || Params::<Runtime>::get().pow_blocks != TERMINAL
    {
        return Err("private SCP requires genesis with 400000 mined blocks".into());
    }
    ScpRosterCommitment::put(commitment);
    PrivateScpEnabled::put(true);
    Ok(())
}

/// The experimental genesis has no legacy electorate. Keep native NPoS
/// positions out of it, including future-nonce transactions queued before inclusion.
pub(crate) fn accepts_action(action: &Action) -> bool {
    #[cfg(feature = "private-scp-v40")]
    if migrated()
        && matches!(
            action,
            Action::Paid {
                call: EconomicCall::Stake(
                    staking::StakeCall::UnbondSelf { .. }
                        | staking::StakeCall::UnbondNomination { .. }
                        | staking::StakeCall::Withdraw
                ),
                ..
            }
        )
    {
        return true;
    }
    !active()
        || !matches!(
            action,
            Action::Bond { .. }
                | Action::Nominate { .. }
                | Action::Paid {
                    call: EconomicCall::Stake(_),
                    ..
                }
        )
}

/// Mainnet launch: only the founding validator may bond or vote until a later
/// runtime upgrade sets this flag. A silent newcomer could otherwise freeze
/// finality (every block needs >2/3 of the roster) and 128 seats could be
/// bought outright. Consensus v2 replaces this gate.
#[frame_support::storage_alias(verbatim)]
type ScpAdmissionOpen = StorageValue<ScpAdmissionOpen, bool, ValueQuery>;

/// Account of the founding validator's ML-DSA voting key
/// (5HHbhj9wvioCS1w9FXFziS7rtbZY2pxrbuTjQuQJRWxEfNGP).
pub const FOUNDING_VALIDATOR: Account = [
    231, 2, 164, 10, 50, 141, 28, 115, 252, 139, 217, 116, 151, 9, 85, 219,
    198, 168, 229, 162, 202, 59, 200, 55, 35, 159, 240, 137, 98, 187, 166, 123,
];

pub(crate) fn admitted(owner: &Account) -> bool {
    !cfg!(feature = "mainnet-scp-v45") || ScpAdmissionOpen::get() || *owner == FOUNDING_VALIDATOR
}

pub(crate) fn bond(actor: &Account, height: u32) -> Result<(), String> {
    if !active() || ScpBondedAt::contains_key(actor) {
        return Err("private SCP participation unavailable or account already bonded".into());
    }
    if !admitted(actor) {
        return Err("SCP bonding is closed until joining opens in a later upgrade".into());
    }
    #[cfg(feature = "private-scp-v45")]
    if bonded::rotation::owner(actor) != *actor {
        return Err("this voting key already belongs to a bonded account".into());
    }
    let next = ScpBondCustody::get()
        .checked_add(BOND)
        .ok_or("SCP bond overflow")?;
    debit_free(actor, BOND)?;
    ScpBondedAt::insert(actor, height);
    ScpBondCustody::put(next);
    Ok(())
}

pub fn custody() -> u128 {
    #[cfg(feature = "private-scp-v42")]
    let outstanding = pages::outstanding();
    #[cfg(not(feature = "private-scp-v42"))]
    let outstanding = 0;
    #[cfg(feature = "private-scp-v44")]
    let outstanding = outstanding + bonded::cutoff::outstanding();
    outstanding + u128::from(ScpUnassigned::get())
        + u128::from(ScpBondCustody::get())
        + u128::from(ScpRewardEscrow::get().map_or(0, |(_, n)| n))
}

pub fn extrinsic(attendance: CommitVotes) -> Extrinsic {
    Extrinsic::new_bare(RuntimeCall::SiltTransactions(
        transactions::Call::begin_scp { attendance },
    ))
}

pub(super) fn legacy_begin(attendance: CommitVotes) -> Result<(), &'static str> {
    if cfg!(any(feature = "private-scp-v42",feature="private-scp-v43")) { return Err("certified attendance manifest required"); }
    begin(attendance)
}

pub(super) fn begin(attendance: CommitVotes) -> Result<(), &'static str> {
    let height = System::block_number();
    if !active()
        || height <= TERMINAL
        || transactions::Current::<Runtime>::exists()
        || System::extrinsic_index() != Some(0)
    {
        return Err("unexpected SCP stage");
    }
    let digest = System::digest();
    let [DigestItem::PreRuntime(ENGINE, data)] = digest.logs.as_slice() else {
        return Err("invalid SCP header digest");
    };
    let parent = height - 1;
    #[cfg(feature = "private-scp-v40")]
    let clock_slot = {
        let slot = u64::decode_all(&mut &data[..]).map_err(|_| "invalid SCP slot")?;
        let previous = if parent == TERMINAL {
            slots::slot_at(
                transactions::MiningTimestamps::<Runtime>::get(parent)
                    .ok_or("missing terminal timestamp")?,
            )
        } else {
            ScpLastSlot::get().ok_or("missing parent SCP slot")?
        };
        slots::check_child(previous, slot)?;
        slot
    };
    #[cfg(not(feature = "private-scp-v40"))]
    if !data.is_empty() {
        return Err("invalid SCP header digest");
    }
    let mut signed = participation::Signers::default();
    if parent == TERMINAL {
        if TerminalPow::<Runtime>::exists() || ScpRewardEscrow::exists() || !attendance.is_empty() {
            return Err("unexpected SCP attendance at PoW handoff");
        }
    } else {
        if !TerminalPow::<Runtime>::exists()
            || ScpRewardEscrow::get().map(|(h, _)| h) != Some(parent)
            || (!cfg!(feature = "private-scp-v40")
                && attendance.is_empty()
                && ScpBondCustody::get() != 0)
        {
            return Err("missing parent SCP participation");
        }
        for receipt in attendance {
            let who = silt_consensus::verify_scp_attendance(
                &System::block_hash(0).0,
                parent,
                &System::parent_hash().0,
                &receipt.into(),
            )?;
            if !ScpBondedAt::get(who).is_some_and(|at| at <= parent) {
                return Err("SCP attendance signer has no parent-state bond");
            }
            if signed.last().is_some_and(|last| *last >= who) {
                return Err("duplicate or unsorted SCP attendance");
            }
            signed.try_push(who).map_err(|_| "too many SCP receipts")?;
        }
    }
    #[cfg(feature = "private-scp-v40")]
    ScpLastSlot::put(clock_slot);
    epochs::on_height(height).map_err(|_| "invalid subnet epoch settlement")?;
    delegation::member_layout::step()?;
    transactions::Current::<Runtime>::put(Pending {
        stage: Stage::Pos,
        signed,
        fees: 0,
        transactions: 0,
        bytes: 0,
        changed_stake: false,
        upgraded: false,
    });
    Ok(())
}

pub(super) fn settle(
    height: u32,
    fees: u64,
    signed: &participation::Signers,
) -> Result<(), String> {
    if height == TERMINAL + 1 {
        TerminalPow::<Runtime>::put(System::parent_hash().0);
    } else if cfg!(feature="private-scp-v43") {
        #[cfg(feature="private-scp-v43")]
        bonded::pay(height)?;
    } else if cfg!(feature = "private-scp-v42") {
        #[cfg(feature = "private-scp-v42")]
        pages::pay(height)?;
    } else {
        let (previous, amount) = ScpRewardEscrow::take().ok_or("missing SCP parent escrow")?;
        let n = signed.len() as u64;
        if previous != height - 1 {
            return Err("invalid SCP settlement".into());
        }
        if n == 0 {
            // Keep this parent's payment in custody. Future attendees cannot claim it.
            ScpUnassigned::try_mutate(|total| -> Result<(), String> {
                *total = total.checked_add(amount).ok_or("SCP unassigned overflow")?;
                Ok(())
            })?;
        } else {
            let offset = u64::from(previous - 1) % n;
            #[cfg(feature = "private-scp-v41")]
            let mut credits = BoundedVec::<(Account,u64), ConstU32<64>>::default();
            for (i, who) in signed.iter().enumerate() {
                let extra = u64::from((i as u64 + n - offset) % n < amount % n);
                let gross = amount / n + extra;
                #[cfg(feature = "private-scp-v41")]
                let liquid = {
                    credits.try_push((*who,gross)).map_err(|_| "too many SCP credits")?;
                    if reward_buy::uses_attendance(who) { reward_buy::reserve_purchase(who,gross,height)? } else { gross }
                };
                #[cfg(not(feature = "private-scp-v41"))]
                let liquid = gross;
                add_balance(who, liquid)?;
            }
            #[cfg(feature = "private-scp-v41")]
            ScpPaid::put((height,credits));
        }
    }
    let reward = subsidy(height);
    ScpRewardEscrow::put((
        height,
        reward.checked_add(fees).ok_or("SCP reward overflow")?,
    ));
    PosIssued::<Runtime>::try_mutate(|issued| -> Result<(), String> {
        *issued = issued.checked_add(reward).ok_or("SCP issuance overflow")?;
        Ok(())
    })?;
    reward_buy::on_block(height)
}

#[cfg(all(test, not(any(feature = "private-scp-v42",feature="private-scp-v43"))))]
mod tests {
    use super::*;
    use silt_consensus::Signer;
    use sp_core::H256;
    use sp_runtime::generic::Digest;

    fn draft(number: u32, parent: H256, log: DigestItem) -> Header {
        Header::new(
            number,
            H256::zero(),
            H256::zero(),
            parent,
            Digest { logs: vec![log] },
        )
    }

    fn clock_tag(h: u32) -> DigestItem {
        let payload = if cfg!(feature = "private-scp-v40") {
            u64::from(h).encode()
        } else {
            Vec::new()
        };
        DigestItem::PreRuntime(ENGINE, payload)
    }

    fn votes(receipts: Vec<Vote>) -> CommitVotes {
        receipts
            .into_iter()
            .map(|r| r.try_into().unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    }

    #[test]
    fn empty_registry_can_enroll_after_handoff_without_collecting_a_past_subsidy() {
        let mut spec = crate::sdk::tests::config();
        spec.pow_blocks = TERMINAL;
        let mut ext = sp_io::TestExternalities::new(genesis_storage(&spec, vec![1, 2, 3]).unwrap());
        let signer = Signer::from_seed(&[69; 32]);
        let genesis = [1; 32];
        ext.execute_with(|| {
            enable_private_genesis([7; 32]).unwrap();
            frame_system::BlockHash::<Runtime>::insert(0, H256(genesis));
            System::set_block_number(TERMINAL);
            PowIssued::<Runtime>::put(issued_through(TERMINAL));
            add_balance(&signer.account(), issued_through(TERMINAL)).unwrap();
            transactions::MiningTimestamps::<Runtime>::insert(TERMINAL, 4000);
            let mut parent = H256::repeat_byte(2);
            let last = TERMINAL
                + if cfg!(feature = "private-scp-v40") {
                    4
                } else {
                    3
                };
            for h in TERMINAL + 1..=last {
                initialize(&draft(h, parent, clock_tag(h)));
                let receipts = if h == last {
                    votes(vec![signer.sign_scp_attendance(&genesis, h - 1, &parent.0)])
                } else {
                    Default::default()
                };
                assert_eq!(apply(extrinsic(receipts)), Ok(Ok(())));
                if h == TERMINAL + 2 {
                    let action = Action::Paid {
                        fee: FeePayment::Native,
                        call: EconomicCall::BondScpParticipation,
                    };
                    let auth = signer.sign_action(&genesis, &(0u64, &action).encode());
                    assert_eq!(
                        apply(transaction_extrinsic(SignedTx {
                            nonce: 0,
                            action,
                            auth
                        })),
                        Ok(Ok(()))
                    );
                }
                parent = finalize().hash();
            }
            let unpaid = if cfg!(feature = "private-scp-v40") {
                subsidy(TERMINAL + 2) + economy::BASE_FEE
            } else {
                0
            };
            assert_eq!(ScpUnassigned::get(), subsidy(TERMINAL + 1) + unpaid);
            assert_eq!(
                Free::<Runtime>::get(signer.account()),
                issued_through(TERMINAL) - BOND + subsidy(TERMINAL + 2)
                    - if unpaid > 0 { economy::BASE_FEE } else { 0 }
            );
            assert_eq!(
                PosIssued::<Runtime>::get(),
                issued_through(last) - issued_through(TERMINAL)
            );
        });
    }

    #[test]
    fn fixed_boundary_pays_only_authenticated_parent_attendance_and_preserves_issuance() {
        let mut spec = crate::sdk::tests::config();
        spec.pow_blocks = TERMINAL;
        let mut ext = sp_io::TestExternalities::new(genesis_storage(&spec, vec![1, 2, 3]).unwrap());
        let signer = Signer::from_seed(&[61; 32]);
        let other = Signer::from_seed(&[62; 32]);
        let genesis = [1; 32];
        ext.execute_with(|| {
            enable_private_genesis([7; 32]).unwrap();
            let parent = H256::repeat_byte(2);
            frame_system::BlockHash::<Runtime>::insert(0, H256(genesis));
            System::set_block_number(TERMINAL - 1);
            // Accelerate the historical prefix. Build every block at and after the handoff.
            let initial = issued_through(TERMINAL - 1);
            PowIssued::<Runtime>::put(initial);
            add_balance(&signer.account(), initial).unwrap();
            transactions::MiningTimestamps::<Runtime>::insert(TERMINAL - 1, 1_000);
            let header = draft(
                TERMINAL,
                parent,
                DigestItem::PreRuntime(super::super::ENGINE, (4_000u64, 1u32).encode()),
            );
            initialize(&header);
            assert!(apply(extrinsic(Default::default())).is_err());
            assert_eq!(
                apply(stage_extrinsic(Stage::Pow(signer.account()))),
                Ok(Ok(()))
            );
            for action in [
                Action::Bond { amount: BOND },
                Action::Nominate {
                    amount: BOND,
                    targets: vec![signer.account()],
                },
                Action::Paid {
                    fee: FeePayment::Native,
                    call: EconomicCall::Stake(staking::StakeCall::Withdraw),
                },
            ] {
                let auth = signer.sign_action(&genesis, &(0u64, &action).encode());
                assert!(apply(transaction_extrinsic(SignedTx {
                    nonce: 0,
                    action,
                    auth
                }))
                .is_err());
                assert_eq!(NextNonce::<Runtime>::get(signer.account()), 0);
                assert_eq!(Free::<Runtime>::get(signer.account()), initial);
            }
            let action = Action::Paid {
                fee: FeePayment::Native,
                call: EconomicCall::BondScpParticipation,
            };
            let auth = signer.sign_action(&genesis, &(0u64, &action).encode());
            assert_eq!(
                apply(transaction_extrinsic(SignedTx {
                    nonce: 0,
                    action,
                    auth
                })),
                Ok(Ok(()))
            );
            assert_eq!(ScpBondedAt::get(signer.account()), Some(TERMINAL));
            assert_eq!(ScpBondCustody::get(), BOND);
            assert!(bond(&signer.account(), TERMINAL).is_err());
            assert!(bond(&other.account(), TERMINAL).is_err());
            let mined = finalize();
            assert!(!FirstElection::<Runtime>::exists());
            assert_eq!(terminal_height(&spec), Some(TERMINAL));
            let height = TERMINAL + 1;
            initialize(&draft(height, mined.hash(), clock_tag(height)));
            assert!(apply(stage_extrinsic(Stage::Pow(signer.account()))).is_err());
            assert!(apply(participation::commit_extrinsic(0, Default::default())).is_err());
            let early = signer.sign_scp_attendance(&genesis, TERMINAL, &mined.hash().0);
            assert!(apply(extrinsic(votes(vec![early]))).is_err());
            assert_eq!(apply(extrinsic(Default::default())), Ok(Ok(())));
            let first = finalize();
            assert_eq!(TerminalPow::<Runtime>::get(), Some(mined.hash().0));
            assert_eq!(ScpRewardEscrow::get(), Some((height, subsidy(height))));
            let before = Free::<Runtime>::get(signer.account());
            #[cfg(feature = "private-scp-v40")]
            {
                // Run each invalid header against a disposable overlay of the same parent.
                for bad in [
                    clock_tag(height),
                    clock_tag(height - 1),
                    DigestItem::PreRuntime(ENGINE, vec![]),
                ] {
                    sp_io::storage::start_transaction();
                    initialize(&draft(height + 1, first.hash(), bad));
                    assert!(apply(extrinsic(Default::default())).is_err());
                    sp_io::storage::rollback_transaction();
                }
            }
            initialize(&draft(height + 1, first.hash(), clock_tag(height + 1)));
            let good = signer.sign_scp_attendance(&genesis, height, &first.hash().0);
            let unknown = other.sign_scp_attendance(&genesis, height, &first.hash().0);
            #[cfg(not(feature = "private-scp-v40"))]
            assert!(apply(extrinsic(Default::default())).is_err());
            for invalid in [
                vec![unknown],
                vec![good.clone(), good.clone()],
                vec![signer.sign_scp_attendance(&[3; 32], height, &first.hash().0)],
                vec![signer.sign_scp_attendance(&genesis, height - 1, &first.hash().0)],
                vec![signer.sign_scp_attendance(&genesis, height, &[4; 32])],
            ] {
                assert!(apply(extrinsic(votes(invalid))).is_err());
                assert_eq!(Free::<Runtime>::get(signer.account()), before);
                assert!(!transactions::Current::<Runtime>::exists());
            }
            assert_eq!(apply(extrinsic(votes(vec![good.clone()]))), Ok(Ok(())));
            assert!(apply(extrinsic(votes(vec![good.clone()]))).is_err());
            let second = finalize();
            assert_eq!(
                Free::<Runtime>::get(signer.account()) - before,
                subsidy(height)
            );
            assert_eq!(
                ScpRewardEscrow::get(),
                Some((height + 1, subsidy(height + 1)))
            );
            assert_eq!(
                PowIssued::<Runtime>::get() + PosIssued::<Runtime>::get(),
                issued_through(height + 1)
            );
            initialize(&draft(height + 2, second.hash(), clock_tag(height + 2)));
            assert!(apply(extrinsic(votes(vec![good]))).is_err());
        });
    }
}

#[cfg(all(test, feature = "mainnet-scp-v45"))]
mod admission_tests {
    use super::*;

    #[test]
    fn only_the_founding_validator_is_admitted_until_joining_opens() {
        sp_io::TestExternalities::default().execute_with(|| {
            assert!(admitted(&FOUNDING_VALIDATOR));
            assert!(!admitted(&[7; 32]));
            ScpAdmissionOpen::put(true);
            assert!(admitted(&[7; 32]));
        });
    }
}
