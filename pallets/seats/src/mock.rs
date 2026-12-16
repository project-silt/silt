#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]

use crate as pallet_silt_seats;
use frame_support::{
    derive_impl, parameter_types,
    traits::{ConstU64, Hooks},
    weights::constants::RocksDbWeight,
};
use sp_core::H256;
use sp_runtime::{
    BuildStorage, Digest,
    traits::{BlakeTwo256, IdentityLookup},
};
use sp_silt_consensus::{
    ConsensusKey, SeatId, SiltPreDigest, Signer, VoteMessage, CertPrecommit, FinalityCertificate,
    context, vote_payload,
};
use std::cell::RefCell;

pub type AccountId = u64;
pub type Balance = u64;
type Block = frame_system::mocking::MockBlock<Test>;
pub type Extrinsic = frame_system::mocking::MockUncheckedExtrinsic<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system = 0,
        Balances: pallet_balances = 1,
        SiltSeats: pallet_silt_seats = 2,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type DbWeight = RocksDbWeight;
    type Hash = H256;
    type Hashing = BlakeTwo256;
    type AccountId = AccountId;
    type Lookup = IdentityLookup<AccountId>;
    type BlockHashCount = ConstU64<10_000>;
    type AccountData = pallet_balances::AccountData<Balance>;
    type Block = Block;
}

pub const ED: Balance = 500;
pub const BOND: Balance = 10_000_000_000;
pub const SLOT_MS: u64 = 3_000;

parameter_types! {
    /// Automatic stall recovery in tests: off unless a test sets it.
    pub static AutoStall: Option<crate::StallRules> = None;
    pub static RecentSessions: Option<u32> = None;
    /// Session-driven mode in tests: off unless a test sets it.
    pub static SessionMode: bool = false;
    /// The certificate bound: the pallet's ceiling unless a test lowers it.
    pub static MaxSigners: u32 = crate::MAX_COMMITTEE;
}

parameter_types! {
    pub const ExistentialDeposit: Balance = ED;
    pub const SeatBond: Balance = BOND;
    pub const SlotDuration: u64 = SLOT_MS;
}

#[derive_impl(pallet_balances::config_preludes::TestDefaultConfig)]
impl pallet_balances::Config for Test {
    type Balance = Balance;
    type ExistentialDeposit = ExistentialDeposit;
    type AccountStore = System;
    type RuntimeHoldReason = RuntimeHoldReason;
}

thread_local! {
    pub static BURNED: RefCell<Balance> = const { RefCell::new(0) };
    pub static SUBMITTED: RefCell<Vec<Extrinsic>> = const { RefCell::new(Vec::new()) };
}

pub struct RecordBurn;
impl crate::OnSeatBurn<Balance> for RecordBurn {
    fn burned(amount: Balance) {
        BURNED.with(|b| *b.borrow_mut() += amount);
    }
}

impl<C> frame_system::offchain::CreateTransactionBase<C> for Test
where
    RuntimeCall: From<C>,
{
    type Extrinsic = Extrinsic;
    type RuntimeCall = RuntimeCall;
}

impl<C> frame_system::offchain::CreateBare<C> for Test
where
    RuntimeCall: From<C>,
{
    fn create_bare(call: RuntimeCall) -> Extrinsic {
        Extrinsic::new_bare(call)
    }
}

impl pallet_silt_seats::Config for Test {
    type Currency = Balances;
    type RuntimeHoldReason = RuntimeHoldReason;
    type SeatBond = SeatBond;
    type SlotDuration = SlotDuration;
    type OnBurn = RecordBurn;
    type SessionDriven = SessionMode;
    type OnOffence = ();
    type OnAuthor = ();
    type OnValidatorKey = ();
    type StallRecovery = AutoStall;
    type RecentProducerSessions = RecentSessions;
    type MaxFinalitySigners = MaxSigners;
    type WeightInfo = ();
}

/// Seed of test seat `i` (1-based owner `i`).
pub fn seat_seed(i: u64) -> [u8; 32] {
    sp_silt_consensus::dev_seed(&format!("//Test{i}"))
}

pub fn signer_of_owner(owner: AccountId) -> Signer {
    Signer::from_seed(seat_seed(owner))
}

thread_local! {
    /// Seeds by seat id and key generation (filled at genesis and by helpers).
    pub static SEEDS: RefCell<std::collections::BTreeMap<(SeatId, u16), [u8; 32]>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
}

pub fn remember_seed(seat: SeatId, kg: u16, seed: [u8; 32]) {
    SEEDS.with(|s| s.borrow_mut().insert((seat, kg), seed));
}

pub fn signer(seat: SeatId, kg: u16) -> Signer {
    Signer::from_seed(SEEDS.with(|s| *s.borrow().get(&(seat, kg)).expect("seed known")))
}

pub struct ExtBuilder {
    pub seats: u64,
    pub committee: u32,
    pub epoch: u64,
    pub window: u64,
    pub probation: u8,
    pub cert_interval: u32,
    pub stall: u64,
    pub recent: u64,
    pub extra_accounts: u64,
    pub emergency: bool,
    /// Founding seats: (owner, has a key). The key seed is `seat_seed(owner)`.
    pub founding: Vec<(AccountId, bool)>,
}

impl Default for ExtBuilder {
    fn default() -> Self {
        Self {
            seats: 4,
            committee: 4,
            epoch: 20,
            window: 5,
            probation: 4,
            cert_interval: 5,
            stall: 50,
            recent: 20,
            extra_accounts: 200,
            emergency: true,
            founding: Vec::new(),
        }
    }
}

pub fn emergency_signer() -> Signer {
    Signer::from_seed(sp_silt_consensus::dev_seed("//Emergency"))
}

impl ExtBuilder {
    pub fn build(self) -> sp_io::TestExternalities {
        let mut t = frame_system::GenesisConfig::<Test>::default().build_storage().unwrap();
        let total = self.seats + self.extra_accounts;
        pallet_balances::GenesisConfig::<Test> {
            balances: (1..=total).map(|i| (i, 100 * BOND)).collect(),
            ..Default::default()
        }
        .assimilate_storage(&mut t)
        .unwrap();
        let initial_seats = (1..=self.seats)
            .map(|i| pallet_silt_seats::GenesisSeat {
                owner: i,
                key: signer_of_owner(i).public().public.into_inner(),
            })
            .collect();
        pallet_silt_seats::GenesisConfig::<Test> {
            epoch_length: self.epoch,
            check_in_window: self.window,
            probation_windows: self.probation,
            committee_size: self.committee,
            cert_note_interval: self.cert_interval,
            round_period_ms: 6_000,
            emergency_stall_slots: self.stall,
            recent_producer_window: self.recent,
            emergency_key: if self.emergency {
                emergency_signer().public().public.into_inner()
            } else {
                Vec::new()
            },
            initial_seats,
            founding_seats: self
                .founding
                .iter()
                .map(|(owner, keyed)| pallet_silt_seats::FoundingSeat {
                    owner: *owner,
                    key: if *keyed { signer_of_owner(*owner).public().public.into_inner() } else { Vec::new() },
                })
                .collect(),
            guaranteed_validator: None,
        }
        .assimilate_storage(&mut t)
        .unwrap();
        let mut ext = sp_io::TestExternalities::new(t);
        let seats = self.seats;
        let founding = self.founding.clone();
        ext.execute_with(|| {
            BURNED.with(|b| *b.borrow_mut() = 0);
            PARENT.with(|p| *p.borrow_mut() = H256::zero());
            LAST_SLOT.with(|p| *p.borrow_mut() = 999);
            SEEDS.with(|s| s.borrow_mut().clear());
            for i in 1..=seats {
                remember_seed((i - 1) as u32, 0, seat_seed(i));
            }
            for (j, (owner, keyed)) in founding.iter().enumerate() {
                if *keyed {
                    remember_seed((seats as usize + j) as u32, 0, seat_seed(*owner));
                }
            }
            System::set_block_number(0);
        });
        ext
    }
}

pub fn new_test_ext() -> sp_io::TestExternalities {
    ExtBuilder::default().build()
}

thread_local! {
    static PARENT: RefCell<H256> = const { RefCell::new(H256::zero()) };
    static LAST_SLOT: RefCell<u64> = const { RefCell::new(999) };
}

/// The hash of the last finished block (the parent of the next one).
pub fn parent_hash() -> H256 {
    PARENT.with(|p| *p.borrow())
}

/// Produce the next block at `slot`, authored by the leader of that slot. Returns the
/// author seat.
pub fn produce_at(slot: u64) -> SeatId {
    let (seat, kg, _) = SiltSeats::slot_leader(slot).expect("a leader exists");
    produce_by(slot, seat, kg);
    seat
}

/// Produce the next block at `slot` claimed by `seat` (panics in the runtime if it is not
/// the leader).
pub fn produce_by(slot: u64, seat: SeatId, key_gen: u16) {
    let n = System::block_number() + 1;
    let mut digest = Digest::default();
    digest.push(SiltPreDigest { slot, seat, key_gen }.to_digest_item());
    System::reset_events();
    System::initialize(&n, &parent_hash(), &digest);
    SiltSeats::on_initialize(n);
    let header = System::finalize();
    PARENT.with(|p| *p.borrow_mut() = header.hash());
    LAST_SLOT.with(|s| *s.borrow_mut() = slot);
}

/// Open block `n + 1` at `slot` and leave it open (to dispatch calls), then call
/// [`finish_block`].
pub fn open_block(slot: u64) -> SeatId {
    let (seat, kg, _) = SiltSeats::slot_leader(slot).expect("a leader exists");
    let n = System::block_number() + 1;
    let mut digest = Digest::default();
    digest.push(SiltPreDigest { slot, seat, key_gen: kg }.to_digest_item());
    System::reset_events();
    System::initialize(&n, &parent_hash(), &digest);
    SiltSeats::on_initialize(n);
    LAST_SLOT.with(|s| *s.borrow_mut() = slot);
    seat
}

pub fn finish_block() {
    let header = System::finalize();
    PARENT.with(|p| *p.borrow_mut() = header.hash());
}

/// Produce blocks at consecutive slots `from..to` (every slot filled).
pub fn produce_range(from: u64, to: u64) {
    for s in from..to {
        produce_at(s);
    }
}

pub fn last_slot() -> u64 {
    LAST_SLOT.with(|s| *s.borrow())
}

/// A signed precommit for a certificate.
pub fn precommit(seat: SeatId, kg: u16, set: u64, round: u64, hash: H256, number: u32) -> CertPrecommit {
    let msg = VoteMessage::Precommit(hash, number);
    let payload = vote_payload(&crate::GenesisHash::<Test>::get(), set, round, &msg);
    CertPrecommit {
        seat,
        target_hash: hash,
        target_number: number,
        signature: signer(seat, kg).sign(context::FINALITY_VOTE, &payload),
    }
}

/// A certificate for block `number` on this chain by the given committee members.
pub fn cert_for(set: u64, number: u32, signers: &[SeatId]) -> FinalityCertificate {
    let hash = if number as u64 == System::block_number() {
        parent_hash()
    } else {
        System::block_hash(number as u64)
    };
    let members = crate::Committee::<Test>::get(set).expect("set exists");
    let precommits = signers
        .iter()
        .map(|s| {
            let kg = members.iter().find(|(m, _)| m == s).map(|(_, g)| *g).unwrap_or(0);
            precommit(*s, kg, set, 1, hash, number)
        })
        .collect();
    FinalityCertificate { set_id: set, round: 1, target_hash: hash, target_number: number, precommits }
}

pub fn key_of(seed: [u8; 32]) -> ConsensusKey {
    Signer::from_seed(seed).public()
}

pub fn events() -> Vec<crate::Event<Test>> {
    System::events()
        .into_iter()
        .filter_map(|r| match r.event {
            RuntimeEvent::SiltSeats(e) => Some(e),
            _ => None,
        })
        .collect()
}
