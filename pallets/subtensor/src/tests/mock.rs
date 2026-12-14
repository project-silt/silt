#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::unwrap_used
)]

use crate::utils::rate_limiting::TransactionType;
use crate::*;
pub use frame_support::traits::Imbalance;
use frame_support::traits::{Contains, Everything, InsideBoth, InstanceFilter};
use frame_support::weights::Weight;
use frame_support::weights::constants::RocksDbWeight;
use frame_support::{PalletId, derive_impl};

/// The bare `DispatchError` of a failed dispatch, with or without post-dispatch info.
pub trait BareDispatchError {
    fn bare(self) -> sp_runtime::DispatchError;
}

impl BareDispatchError for sp_runtime::DispatchError {
    fn bare(self) -> sp_runtime::DispatchError {
        self
    }
}

impl BareDispatchError for frame_support::dispatch::DispatchErrorWithPostInfo {
    fn bare(self) -> sp_runtime::DispatchError {
        self.error
    }
}

/// `assert_noop!` for dispatchables that report actual weight on failure (spec 469):
/// compares the error only, ignoring the post-dispatch info, and checks storage is
/// untouched.
#[macro_export]
macro_rules! assert_noop_ignore_postinfo {
    ($x:expr, $y:expr $(,)?) => {
        let h = sp_io::storage::root(sp_runtime::StateVersion::V1);
        match $x {
            Ok(_) => panic!("expected Err({:?}), got Ok", $y),
            Err(err) => assert_eq!(
                $crate::tests::mock::BareDispatchError::bare(err),
                sp_runtime::DispatchError::from($y)
            ),
        }
        assert_eq!(h, sp_io::storage::root(sp_runtime::StateVersion::V1));
    };
}
use frame_support::{
    assert_ok, parameter_types,
    traits::{Hooks, PrivilegeCmp},
};
use frame_system as system;
use frame_system::{EnsureRoot, RawOrigin, limits};
use pallet_commitments::pallet::Pallet as CommitmentsPallet;
use pallet_subtensor_proxy as pallet_proxy;
use pallet_subtensor_utility as pallet_utility;
use scale_info::TypeInfo;
use share_pool::SafeFloat;
use sp_core::{ConstU64, Get, H256, U256, offchain::KeyTypeId};
use sp_runtime::Perbill;
use sp_runtime::{
    BuildStorage, Percent,
    traits::{BlakeTwo256, IdentityLookup},
};
use sp_std::{cell::RefCell, cmp::Ordering, sync::OnceLock};
use sp_tracing::tracing_subscriber;
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{AuthorshipInfo, ConstTao, NetUid, TaoBalance};
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

#[derive(TypeInfo)]
pub struct TestMaxFields;
impl Get<u32> for TestMaxFields {
    fn get() -> u32 {
        16
    }
}

pub struct TestCanCommit;
impl pallet_commitments::CanCommit<U256> for TestCanCommit {
    type Error = crate::Error<Test>;

    fn validate(netuid: NetUid, who: &U256) -> Result<(), Self::Error> {
        if !SubtensorModule::if_subnet_exist(netuid) {
            return Err(crate::Error::<Test>::SubnetNotExists);
        }
        if !SubtensorModule::is_hotkey_registered_on_network(netuid, who) {
            return Err(crate::Error::<Test>::HotKeyNotRegisteredInSubNet);
        }
        Ok(())
    }

    fn validation_weight() -> Weight {
        <Test as frame_system::Config>::DbWeight::get().reads(2)
    }
}

pub struct MockTempoInterface;
impl pallet_commitments::GetTempoInterface for MockTempoInterface {
    fn get_epoch_index(netuid: NetUid, cur_block: u64) -> u64 {
        let tempo: u64 = 360; // Default tempo
        let tempo_plus_one: u64 = tempo.checked_add(1).unwrap();
        let netuid_plus_one: u64 = (u16::from(netuid) as u64).checked_add(1).unwrap();
        let block_with_offset: u64 = cur_block.checked_add(netuid_plus_one).unwrap();

        block_with_offset.checked_div(tempo_plus_one).unwrap_or(0)
    }
}

// // Implement OnMetadataCommitment for U256 by creating a local wrapper type
// pub struct TestOnMetadataCommitment;
// impl pallet_commitments::OnMetadataCommitment<U256> for TestOnMetadataCommitment {
//     fn on_metadata_commitment(_netuid: NetUid, _who: &U256) {}
// }

type Block = frame_system::mocking::MockBlock<Test>;

// Configure a mock runtime to test the pallet.
frame_support::construct_runtime!(
    pub enum Test
    {
        System: frame_system = 1,
        Balances: pallet_balances = 2,
        Shield: pallet_shield = 3,
        SubtensorModule: crate = 4,
        AlphaAssets: pallet_alpha_assets = 5,
        Utility: pallet_utility = 6,
        Scheduler: pallet_scheduler = 7,
        Preimage: pallet_preimage = 8,
        Drand: pallet_drand = 9,
        // Silt: phase-2 Swap (10) removed: there are no pools.
        Commitments: pallet_commitments = 12,
        Proxy: pallet_subtensor_proxy = 13,
    }
);

#[allow(dead_code)]
pub type SubtensorCall = crate::Call<Test>;

#[allow(dead_code)]
pub type SubtensorEvent = crate::Event<Test>;

#[allow(dead_code)]
pub type BalanceCall = pallet_balances::Call<Test>;

#[allow(dead_code)]
pub type TestRuntimeCall = frame_system::Call<Test>;

pub const KEY_TYPE: KeyTypeId = KeyTypeId(*b"test");

#[allow(dead_code)]
pub type AccountId = U256;

// The address format for describing accounts.
#[allow(dead_code)]
pub type Address = AccountId;

// Balance of an account.
#[allow(dead_code)]
pub type Balance = TaoBalance;

// An index to a block.
#[allow(dead_code)]
pub type BlockNumber = u64;

#[derive_impl(pallet_balances::config_preludes::TestDefaultConfig)]
impl pallet_balances::Config for Test {
    type Balance = Balance;
    type RuntimeEvent = RuntimeEvent;
    type DustRemoval = crate::SubtensorDustRemoval<Test>;
    type ExistentialDeposit = ExistentialDeposit;
    type AccountStore = System;
    type MaxLocks = ();
    type WeightInfo = ();
    type MaxReserves = ();
    type ReserveIdentifier = ();
    type RuntimeHoldReason = RuntimeHoldReason;
    type FreezeIdentifier = ();
    type MaxFreezes = ();
}

impl pallet_shield::Config for Test {
    type AuthorityId = sp_core::sr25519::Public;
    type FindAuthors = ();
    type RuntimeCall = RuntimeCall;
    type ExtrinsicDecryptor = ();
    type WeightInfo = ();
}

impl pallet_alpha_assets::Config for Test {}

pub struct NoNestingCallFilter;

impl Contains<RuntimeCall> for NoNestingCallFilter {
    fn contains(call: &RuntimeCall) -> bool {
        match call {
            RuntimeCall::Utility(inner) => {
                let calls = match inner {
                    pallet_utility::Call::force_batch { calls } => calls,
                    pallet_utility::Call::batch { calls } => calls,
                    pallet_utility::Call::batch_all { calls } => calls,
                    _ => &Vec::new(),
                };

                !calls.iter().any(|call| {
					matches!(call, RuntimeCall::Utility(inner) if matches!(inner, pallet_utility::Call::force_batch { .. } | pallet_utility::Call::batch_all { .. } | pallet_utility::Call::batch { .. }))
				})
            }
            _ => true,
        }
    }
}

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl system::Config for Test {
    type BaseCallFilter = InsideBoth<Everything, NoNestingCallFilter>;
    type BlockWeights = BlockWeights;
    type BlockLength = ();
    type DbWeight = RocksDbWeight;
    type RuntimeOrigin = RuntimeOrigin;
    type RuntimeCall = RuntimeCall;
    type Hash = H256;
    type Hashing = BlakeTwo256;
    type AccountId = U256;
    type Lookup = IdentityLookup<Self::AccountId>;
    type RuntimeEvent = RuntimeEvent;
    type BlockHashCount = BlockHashCount;
    type Version = ();
    type PalletInfo = PalletInfo;
    type AccountData = pallet_balances::AccountData<TaoBalance>;
    type OnNewAccount = ();
    type OnKilledAccount = ();
    type SystemWeightInfo = ();
    type SS58Prefix = SS58Prefix;
    type OnSetCode = ();
    type MaxConsumers = frame_support::traits::ConstU32<16>;
    type Nonce = u64;
    type Block = Block;
    type DispatchExtension = (
        crate::CheckColdkeySwap<Test>,
        crate::CheckWeights<Test>,
        crate::CheckRateLimits<Test>,
        crate::CheckDelegateTake<Test>,
        crate::CheckServingEndpoints<Test>,
    );
}

// rc13 (C2-2): off and 10 as inherited; the rc13 tests set the Silt v2 values.
parameter_types! {
    pub static MockTimelockedCommitsNeedPermit: bool = false;
    pub static MockInitialMaxTimelockedCommits: u8 = 10;
}

parameter_types! {
    pub const BlockHashCount: u64 = 250;
    pub const SS58Prefix: u8 = 42;
}

pub const MOCK_BLOCK_BUILDER: u64 = 12345u64;

pub struct MockAuthorshipProvider;

impl AuthorshipInfo<U256> for MockAuthorshipProvider {
    fn author() -> Option<U256> {
        Some(U256::from(MOCK_BLOCK_BUILDER))
    }
}

parameter_types! {
    pub const InitialMinAllowedWeights: u16 = 0;
    pub const InitialEmissionValue: u16 = 0;
    // Same block budget as the runtime (`MAXIMUM_BLOCK_WEIGHT`, 4 s of ref time), so
    // tests that compare declared extrinsic weights against `max_extrinsic` see the
    // real limit.
    pub BlockWeights: limits::BlockWeights = limits::BlockWeights::with_sensible_defaults(
        Weight::from_parts(4_000_000_000_000, u64::MAX),
        Perbill::from_percent(75),
    );
    pub const ExistentialDeposit: Balance = TaoBalance::new(1);
    pub const TransactionByteFee: Balance = TaoBalance::new(100);
    pub const SDebug:u64 = 1;
    pub const InitialRho: u16 = 30;
    pub const InitialAlphaSigmoidSteepness: i16 = 1000;
    pub const InitialKappa: u16 = 32_767;
    pub const InitialTempo: u16 = 360;
    pub const SelfOwnership: u64 = 2;
    pub const InitialImmunityPeriod: u16 = 2;
    pub const InitialMinAllowedUids: u16 = 2;
    pub const InitialMaxAllowedUids: u16 = 256;
    pub const InitialBondsMovingAverage: u64 = 900_000;
    pub const InitialBondsPenalty:u16 = u16::MAX;
    pub const InitialBondsResetOn: bool = false;
    pub const InitialStakePruningMin: u16 = 0;
    pub const InitialFoundationDistribution: u64 = 0;
    pub const InitialDefaultDelegateTake: u16 = 11_796; // 18%, same as in production
    pub const InitialMinDelegateTake: u16 = 5_898; // 9%;
    pub const InitialDefaultChildKeyTake: u16 = 0 ;// 0 %
    pub const InitialMinChildKeyTake: u16 = 0; // 0 %;
    pub const InitialMaxChildKeyTake: u16 = 11_796; // 18 %;
    pub const InitialWeightsVersionKey: u16 = 0;
    pub const InitialServingRateLimit: u64 = 0; // No limit.
    pub const InitialTxRateLimit: u64 = 0; // Disable rate limit for testing
    pub const InitialTxDelegateTakeRateLimit: u64 = 1; // 1 block take rate limit for testing
    pub const InitialTxChildKeyTakeRateLimit: u64 = 1; // 1 block take rate limit for testing
    pub const InitialBurn: u64 = 0;
    pub const InitialMinBurn: u64 = 500_000;
    pub const InitialMinStake: u64 = 2_000_000;
    pub const InitialMinTransfer: u64 = 2_000_000;
    pub const InitialMaxBurn: u64 = 1_000_000_000;
    pub const MinBurnUpperBound: TaoBalance = TaoBalance::new(1_000_000_000); // 1 TAO
    pub const MaxBurnLowerBound: TaoBalance = TaoBalance::new(100_000_000); // 0.1 TAO
    pub const MinTempo: u16 = crate::MIN_TEMPO;
    pub const MaxTempo: u16 = crate::MAX_TEMPO;
    pub const MinActivityCutoffFactorMilli: u32 = crate::MIN_ACTIVITY_CUTOFF_FACTOR_MILLI;
    pub const MaxActivityCutoffFactorMilli: u32 = crate::MAX_ACTIVITY_CUTOFF_FACTOR_MILLI;
    pub const InitialValidatorPruneLen: u64 = 0;
    pub const InitialScalingLawPower: u16 = 50;
    pub const InitialMaxAllowedValidators: u16 = 100;
    pub const InitialIssuance: u64 = 0;
    pub const InitialDifficulty: u64 = 10000;
    pub const InitialActivityCutoff: u16 = 5000;
    pub const InitialAdjustmentInterval: u16 = 100;
    pub const InitialAdjustmentAlpha: u64 = 0; // no weight to previous value.
    pub const InitialMaxRegistrationsPerBlock: u16 = 3;
    pub const InitialTargetRegistrationsPerInterval: u16 = 2;
    pub const InitialPruningScore : u16 = u16::MAX;
    pub const InitialRegistrationRequirement: u16 = u16::MAX; // Top 100%
    pub const InitialMinDifficulty: u64 = 1;
    pub const InitialMaxDifficulty: u64 = u64::MAX;
    pub const InitialRAORecycledForRegistration: u64 = 0;
    // 0%: 100% of rewards go to validators + miners. `static` so emission-weight
    // tests can raise it to the mainnet 18%.
    pub static InitialSubnetOwnerCut: u16 = 0;
    pub const InitialKeySwapCost: u64 = 1_000_000_000;
    pub const InitialAlphaHigh: u16 = 58982; // Represents 0.9 as per the production default
    pub const InitialAlphaLow: u16 = 45875; // Represents 0.7 as per the production default
    pub const InitialLiquidAlphaOn: bool = false; // Default value for LiquidAlphaOn
    pub const InitialYuma3On: bool = false; // Default value for Yuma3On
    pub const InitialColdkeySwapAnnouncementDelay: u64 = 50;
    pub const InitialColdkeySwapReannouncementDelay: u64 = 10;
    pub const InitialStartCallDelay: u64 =  0; // 0 days
    pub const InitialKeySwapOnSubnetCost: u64 = 10_000_000;
    pub const HotkeySwapOnSubnetInterval: u64 = 15; // 15 block, should be bigger than subnet number, then trigger clean up for all subnets
    pub const MaxImmuneUidsPercentage: Percent = Percent::from_percent(80);
    pub const SubtensorPalletId: PalletId = PalletId(*b"subtensr");
    pub const BurnAccountId: PalletId = PalletId(*b"burntnsr");
    pub const MaxEpochsPerBlock: u8 = 32;
}

parameter_types! {
    pub static ProtectedOwnerAccounts: Vec<U256> = Vec::new();
}

pub struct MockHotkeyOwnerPolicy;
impl crate::HotkeyOwnerPolicy<U256> for MockHotkeyOwnerPolicy {
    fn allows_owner(coldkey: &U256, hotkey: &U256) -> bool {
        let protected = ProtectedOwnerAccounts::get();
        !protected.contains(hotkey) || protected.contains(coldkey)
    }
    fn allows_coldkey_swap(old: &U256, new: &U256) -> bool {
        let protected = ProtectedOwnerAccounts::get();
        !protected.contains(old) || protected.contains(new)
    }
    fn weight() -> Weight {
        Weight::zero()
    }
}

impl crate::Config for Test {
    type HotkeyOwnerPolicy = MockHotkeyOwnerPolicy;
    type RuntimeCall = RuntimeCall;
    type Currency = Balances;
    type InitialIssuance = InitialIssuance;
    type SudoRuntimeCall = TestRuntimeCall;
    type Scheduler = Scheduler;
    type InitialMinAllowedWeights = InitialMinAllowedWeights;
    type InitialEmissionValue = InitialEmissionValue;
    type InitialTempo = InitialTempo;
    type InitialDifficulty = InitialDifficulty;
    type InitialAdjustmentInterval = InitialAdjustmentInterval;
    type InitialAdjustmentAlpha = InitialAdjustmentAlpha;
    type InitialTargetRegistrationsPerInterval = InitialTargetRegistrationsPerInterval;
    type InitialRho = InitialRho;
    type InitialAlphaSigmoidSteepness = InitialAlphaSigmoidSteepness;
    type InitialKappa = InitialKappa;
    type InitialMinAllowedUids = InitialMinAllowedUids;
    type InitialMaxAllowedUids = InitialMaxAllowedUids;
    type InitialValidatorPruneLen = InitialValidatorPruneLen;
    type InitialScalingLawPower = InitialScalingLawPower;
    type InitialImmunityPeriod = InitialImmunityPeriod;
    type InitialActivityCutoff = InitialActivityCutoff;
    type InitialMaxRegistrationsPerBlock = InitialMaxRegistrationsPerBlock;
    type InitialPruningScore = InitialPruningScore;
    type InitialBondsMovingAverage = InitialBondsMovingAverage;
    type InitialBondsPenalty = InitialBondsPenalty;
    type InitialBondsResetOn = InitialBondsResetOn;
    type InitialMaxAllowedValidators = InitialMaxAllowedValidators;
    type InitialDefaultDelegateTake = InitialDefaultDelegateTake;
    type InitialMinDelegateTake = InitialMinDelegateTake;
    type InitialDefaultChildKeyTake = InitialDefaultChildKeyTake;
    type InitialMinChildKeyTake = InitialMinChildKeyTake;
    type InitialMaxChildKeyTake = InitialMaxChildKeyTake;
    type InitialTxChildKeyTakeRateLimit = InitialTxChildKeyTakeRateLimit;
    type InitialWeightsVersionKey = InitialWeightsVersionKey;
    type InitialMaxDifficulty = InitialMaxDifficulty;
    type InitialMinDifficulty = InitialMinDifficulty;
    type InitialServingRateLimit = InitialServingRateLimit;
    type InitialTxRateLimit = InitialTxRateLimit;
    type InitialTxDelegateTakeRateLimit = InitialTxDelegateTakeRateLimit;
    type InitialBurn = InitialBurn;
    type InitialMaxBurn = InitialMaxBurn;
    type InitialMinBurn = InitialMinBurn;
    type InitialMinStake = InitialMinStake;
    type InitialMinTransfer = InitialMinTransfer;
    type MinBurnUpperBound = MinBurnUpperBound;
    type MaxBurnLowerBound = MaxBurnLowerBound;
    type MinTempo = MinTempo;
    type MaxTempo = MaxTempo;
    type MinActivityCutoffFactorMilli = MinActivityCutoffFactorMilli;
    type MaxActivityCutoffFactorMilli = MaxActivityCutoffFactorMilli;
    type InitialRAORecycledForRegistration = InitialRAORecycledForRegistration;
    type InitialSubnetOwnerCut = InitialSubnetOwnerCut;
    type NetworkBurnDecayInterval = TestNetworkBurnDecayInterval;
    type NetworkRegistrationCooldown = TestNetworkRegistrationCooldown;
    type KeySwapCost = InitialKeySwapCost;
    type AlphaHigh = InitialAlphaHigh;
    type AlphaLow = InitialAlphaLow;
    type LiquidAlphaOn = InitialLiquidAlphaOn;
    type Yuma3On = InitialYuma3On;
    type Preimages = Preimage;
    type InitialColdkeySwapAnnouncementDelay = InitialColdkeySwapAnnouncementDelay;
    type InitialColdkeySwapReannouncementDelay = InitialColdkeySwapReannouncementDelay;
    type InitialStartCallDelay = InitialStartCallDelay;
    type SiltEmissionSink = MockSiltSink;
    type KeySwapOnSubnetCost = InitialKeySwapOnSubnetCost;
    type HotkeySwapOnSubnetInterval = HotkeySwapOnSubnetInterval;
    type ProxyInterface = FakeProxier;
    type GetCommitments = ();
    type MaxImmuneUidsPercentage = MaxImmuneUidsPercentage;
    type CommitmentsInterface = CommitmentsI;
    type AlphaAssets = AlphaAssets;
    type AuthorshipProvider = MockAuthorshipProvider;
    type SubtensorPalletId = SubtensorPalletId;
    type BurnAccountId = BurnAccountId;
    type InitialMaxEpochsPerBlock = MaxEpochsPerBlock;
    type IdentityEligible = TestIdentityEligible;
    type WeightInfo = ();
    type LegacyAlphaCompatibility = frame_support::traits::ConstBool<true>;
    type ConvictionOwnershipChange = frame_support::traits::ConstBool<true>;
    type TimelockedCommitsNeedPermit = MockTimelockedCommitsNeedPermit;
    type InitialMaxTimelockedCommitsPerHotkey = MockInitialMaxTimelockedCommits;
}

// Implement pallet_commitments::Config for Test
impl pallet_commitments::Config for Test {
    type Currency = Balances;
    type WeightInfo = ();
    type CanCommit = TestCanCommit;
    type OnMetadataCommitment = ();
    type MaxFields = TestMaxFields;
    type InitialDeposit = ConstTao<0>;
    type FieldDeposit = ConstTao<0>;
    type TempoInterface = MockTempoInterface;
    type CommitBurn = SubtensorModule;
}

pub struct OriginPrivilegeCmp;

impl PrivilegeCmp<OriginCaller> for OriginPrivilegeCmp {
    fn cmp_privilege(_left: &OriginCaller, _right: &OriginCaller) -> Option<Ordering> {
        Some(Ordering::Less)
    }
}

pub struct CommitmentsI;
impl CommitmentsInterface<AccountId> for CommitmentsI {
    fn purge_neuron(netuid: NetUid, account: &AccountId) {
        CommitmentsPallet::<Test>::purge_neuron(netuid, account);
        CommitmentsPallet::<Test>::purge_channel_neuron(netuid, account);
    }

    fn swap_neuron(netuid: NetUid, old_hotkey: &AccountId, new_hotkey: &AccountId) {
        CommitmentsPallet::<Test>::swap_neuron(netuid, old_hotkey, new_hotkey);
    }
}

parameter_types! {
    pub MaximumSchedulerWeight: Weight = Perbill::from_percent(80) *
        BlockWeights::get().max_block;
    pub const MaxScheduledPerBlock: u32 = 50;
    pub const NoPreimagePostponement: Option<u32> = Some(10);
}

impl pallet_scheduler::Config for Test {
    type RuntimeOrigin = RuntimeOrigin;
    type RuntimeEvent = RuntimeEvent;
    type PalletsOrigin = OriginCaller;
    type RuntimeCall = RuntimeCall;
    type MaximumWeight = MaximumSchedulerWeight;
    type ScheduleOrigin = EnsureRoot<AccountId>;
    type MaxScheduledPerBlock = MaxScheduledPerBlock;
    type WeightInfo = pallet_scheduler::weights::SubstrateWeight<Test>;
    type OriginPrivilegeCmp = OriginPrivilegeCmp;
    type Preimages = Preimage;
    type BlockNumberProvider = System;
}

impl pallet_utility::Config for Test {
    type SafeDerivationWeight = ();
    type DerivedAccountPolicy = ();
    type RuntimeCall = RuntimeCall;
    type PalletsOrigin = OriginCaller;
    type WeightInfo = pallet_utility::weights::SubstrateWeight<Test>;
}

parameter_types! {
    pub const PreimageMaxSize: u32 = 4096 * 1024;
    pub const PreimageBaseDeposit: Balance = TaoBalance::new(1);
    pub const PreimageByteDeposit: Balance = TaoBalance::new(1);
}

impl pallet_preimage::Config for Test {
    type WeightInfo = pallet_preimage::weights::SubstrateWeight<Test>;
    type RuntimeEvent = RuntimeEvent;
    type Currency = Balances;
    type ManagerOrigin = EnsureRoot<AccountId>;
    type Consideration = ();
}

thread_local! {
    pub static PROXIES: RefCell<FakeProxier> = const { RefCell::new(FakeProxier(vec![])) };
}

pub struct FakeProxier(pub Vec<(U256, U256)>);

impl ProxyInterface<U256> for FakeProxier {
    fn has_delegator_proxies(_delegator: &AccountId) -> bool {
        false
    }
}

// Proxy Pallet config
parameter_types! {
    // Set as 1 for testing purposes
    pub const ProxyDepositBase: Balance = TaoBalance::new(1);
    // Set as 1 for testing purposes
    pub const ProxyDepositFactor: Balance = TaoBalance::new(1);
    // Set as 20 for testing purposes
    pub const MaxProxies: u32 = 20; // max num proxies per acct
    // Set as 15 for testing purposes
    pub const MaxPending: u32 = 15; // max blocks pending ~15min
    // Set as 1 for testing purposes
    pub const AnnouncementDepositBase: Balance =  TaoBalance::new(1);
    // Set as 1 for testing purposes
    pub const AnnouncementDepositFactor: Balance = TaoBalance::new(1);
}

impl pallet_proxy::Config for Test {
    type SafeDerivationWeight = ();
    type AccountPolicy = frame_support::traits::Everything;
    type RuntimeCall = RuntimeCall;
    type Currency = Balances;
    type ProxyType = subtensor_runtime_common::ProxyType;
    type ProxyDepositBase = ProxyDepositBase;
    type ProxyDepositFactor = ProxyDepositFactor;
    type MaxProxies = MaxProxies;
    type WeightInfo = pallet_proxy::weights::SubstrateWeight<Test>;
    type MaxPending = MaxPending;
    type CallHasher = BlakeTwo256;
    type AnnouncementDepositBase = AnnouncementDepositBase;
    type AnnouncementDepositFactor = AnnouncementDepositFactor;
    type BlockNumberProvider = System;
}

impl InstanceFilter<RuntimeCall> for subtensor_runtime_common::ProxyType {
    fn filter(&self, c: &RuntimeCall) -> bool {
        // Most pallet tests are not proxy-policy tests. Keep their permissive
        // behavior, but model the production Lock grant exactly so lock
        // lifecycle tests exercise the pallet-proxy dispatch boundary.
        match self {
            subtensor_runtime_common::ProxyType::Lock => matches!(
                c,
                RuntimeCall::SubtensorModule(crate::Call::lock_stake { .. })
                    | RuntimeCall::SubtensorModule(crate::Call::move_lock { .. })
                    | RuntimeCall::SubtensorModule(crate::Call::set_perpetual_lock { .. })
            ),
            _ => true,
        }
    }
    fn is_superset(&self, o: &Self) -> bool {
        match (self, o) {
            (x, y) if x == y => true,
            (subtensor_runtime_common::ProxyType::Any, _) => true,
            _ => false,
        }
    }
}

mod test_crypto {
    use super::KEY_TYPE;
    use sp_core::{
        U256,
        sr25519::{Public as Sr25519Public, Signature as Sr25519Signature},
    };
    use sp_runtime::{
        app_crypto::{app_crypto, sr25519},
        traits::IdentifyAccount,
    };

    app_crypto!(sr25519, KEY_TYPE);

    pub struct TestAuthId;

    impl frame_system::offchain::AppCrypto<Public, Signature> for TestAuthId {
        type RuntimeAppPublic = Public;
        type GenericSignature = Sr25519Signature;
        type GenericPublic = Sr25519Public;
    }

    impl IdentifyAccount for Public {
        type AccountId = U256;

        fn into_account(self) -> U256 {
            let mut bytes = [0u8; 32];
            bytes.copy_from_slice(self.as_ref());
            U256::from_big_endian(&bytes)
        }
    }
}

pub type TestAuthId = test_crypto::TestAuthId;

impl pallet_drand::Config for Test {
    type AuthorityId = TestAuthId;
    type Verifier = pallet_drand::verifier::QuicknetVerifier;
    type UnsignedPriority = ConstU64<{ 1 << 20 }>;
    type HttpFetchTimeout = ConstU64<1_000>;
    type WeightInfo = ();
}

impl frame_system::offchain::SigningTypes for Test {
    type Public = test_crypto::Public;
    type Signature = test_crypto::Signature;
}

pub type UncheckedExtrinsic = sp_runtime::testing::TestXt<RuntimeCall, ()>;

impl<LocalCall> frame_system::offchain::CreateTransactionBase<LocalCall> for Test
where
    RuntimeCall: From<LocalCall>,
{
    type Extrinsic = UncheckedExtrinsic;
    type RuntimeCall = RuntimeCall;
}

impl<LocalCall> frame_system::offchain::CreateBare<LocalCall> for Test
where
    RuntimeCall: From<LocalCall>,
{
    fn create_bare(call: Self::RuntimeCall) -> Self::Extrinsic {
        UncheckedExtrinsic::new_bare(call)
    }
}

pub const RAO_PER_TAO: u64 = 1_000_000_000;

static TEST_LOGS_INIT: OnceLock<()> = OnceLock::new();

pub fn init_logs_for_tests() {
    if TEST_LOGS_INIT.get().is_some() {
        return;
    }

    // RUST_LOG (full syntax) or "off" if unset
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("off"));

    // Bridge log -> tracing (ok if already set)
    let _ = tracing_log::LogTracer::init();

    // Simple formatter
    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_target(true)
        .with_level(true)
        .without_time();

    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(fmt_layer)
        .try_init();

    let _ = TEST_LOGS_INIT.set(());
}

#[allow(dead_code)]
// Build genesis storage according to the mock runtime.
pub fn new_test_ext(block_number: BlockNumber) -> sp_io::TestExternalities {
    MOCK_ALPHA_PRICES.with(|p| p.borrow_mut().clear());
    MOCK_SILT_SINK_BURNS.with(|b| *b.borrow_mut() = false);
    ProtectedOwnerAccounts::set(Vec::new());
    init_logs_for_tests();
    let t = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap();
    let mut ext = sp_io::TestExternalities::new(t);
    ext.execute_with(|| {
        System::set_block_number(block_number);
    });
    ext
}

#[allow(dead_code)]
pub fn test_ext_with_balances(balances: Vec<(U256, u128)>) -> sp_io::TestExternalities {
    init_logs_for_tests();
    let mut t = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap();

    pallet_balances::GenesisConfig::<Test> {
        balances: balances
            .iter()
            .map(|(a, b)| (*a, TaoBalance::from(*b as u64)))
            .collect::<Vec<(U256, TaoBalance)>>(),
        dev_accounts: None,
    }
    .assimilate_storage(&mut t)
    .unwrap();

    t.into()
}

#[allow(dead_code)]
pub(crate) fn step_block(n: u16) {
    for _ in 0..n {
        Scheduler::on_finalize(System::block_number());
        Proxy::on_finalize(System::block_number());
        SubtensorModule::on_finalize(System::block_number());
        System::on_finalize(System::block_number());
        System::set_block_number(System::block_number() + 1);
        System::on_initialize(System::block_number());
        SubtensorModule::on_initialize(System::block_number());
        Scheduler::on_initialize(System::block_number());
    }
}

#[allow(dead_code)]
pub(crate) fn run_to_block(n: u64) {
    run_to_block_ext(n, false)
}

#[allow(dead_code)]
pub(crate) fn run_to_block_ext(n: u64, enable_events: bool) {
    while System::block_number() < n {
        Scheduler::on_finalize(System::block_number());
        SubtensorModule::on_finalize(System::block_number());
        System::on_finalize(System::block_number());
        System::set_block_number(System::block_number() + 1);
        System::on_initialize(System::block_number());
        if !enable_events {
            System::events().iter().for_each(|event| {
                log::info!("Event: {:?}", event.event);
            });
            System::reset_events();
        }
        SubtensorModule::on_initialize(System::block_number());
        Scheduler::on_initialize(System::block_number());
    }
}

#[allow(dead_code)]
pub(crate) fn run_block_idle() {
    SubtensorModule::on_idle(
        System::block_number(),
        Weight::from_parts(u64::MAX, u64::MAX),
    );
}

#[allow(dead_code)]
pub(crate) fn run_network_registration_queue() {
    run_block_idle();
}

#[allow(dead_code)]
pub(crate) fn next_block_no_epoch(netuid: NetUid) -> u64 {
    // high tempo to skip automatic epochs in on_initialize
    let high_tempo: u16 = u16::MAX - 1;
    let old_tempo: u16 = SubtensorModule::get_tempo(netuid);

    SubtensorModule::set_tempo_unchecked(netuid, high_tempo);
    let new_block = next_block();
    SubtensorModule::set_tempo_unchecked(netuid, old_tempo);

    new_block
}

#[allow(dead_code)]
pub(crate) fn run_to_block_no_epoch(netuid: NetUid, n: u64) {
    // high tempo to skip automatic epochs in on_initialize
    let high_tempo: u16 = u16::MAX - 1;
    let old_tempo: u16 = SubtensorModule::get_tempo(netuid);

    SubtensorModule::set_tempo_unchecked(netuid, high_tempo);
    run_to_block(n);
    SubtensorModule::set_tempo_unchecked(netuid, old_tempo);
}

#[allow(dead_code)]
pub(crate) fn step_epochs(count: u16, netuid: NetUid) {
    const STEP_EPOCHS_MAX_BLOCKS: u32 = 50_000;

    // Advance block-by-block until exactly `count` more epoch slots have been
    // consumed for `netuid`, observed via the `SubnetEpochIndex` counter. Robust
    // to any tempo (including `tempo == 1`) and to the per-block epoch cap.
    let target = crate::SubnetEpochIndex::<Test>::get(netuid) + count as u64;
    let mut blocks_advanced: u32 = 0;
    while crate::SubnetEpochIndex::<Test>::get(netuid) < target {
        step_block(1);
        blocks_advanced += 1;
        assert!(
            blocks_advanced < STEP_EPOCHS_MAX_BLOCKS,
            "step_epochs: epoch counter never advanced (tempo == 0?)"
        );
    }
}

/// Increments current block by 1, running all hooks associated with doing so, and asserts
/// that the block number was in fact incremented.
///
/// Returns the new block number.
#[allow(dead_code)]
#[cfg(test)]
pub(crate) fn next_block() -> u64 {
    let mut block = System::block_number();
    block += 1;
    run_to_block(block);
    assert_eq!(System::block_number(), block);
    block
}

pub fn register_ok_neuron(
    netuid: NetUid,
    hotkey_account_id: U256,
    coldkey_account_id: U256,
    _start_nonce: u64,
) {
    SubtensorModule::set_burn(netuid, TaoBalance::from(0));
    // Ensure coldkey has enough to pay the current burn AND is not fully drained to zero.
    // This avoids ZeroBalanceAfterWithdrawn in burned_register.
    let top_up_for_burn = |netuid: NetUid, cold: U256| {
        let burn: TaoBalance = SubtensorModule::get_burn(netuid);
        let burn_u64: TaoBalance = burn;

        // Make sure something remains after withdrawal even if ED is 0 in tests.
        let ed: TaoBalance = ExistentialDeposit::get();
        let min_remaining: TaoBalance = ed.max(1.into());

        // Small buffer for safety (fees / rounding / future changes).
        let buffer: TaoBalance = 10.into();

        let min_balance_needed: TaoBalance = burn_u64 + min_remaining + buffer;

        let bal: TaoBalance = SubtensorModule::get_coldkey_balance(&cold);
        if bal < min_balance_needed {
            add_balance_to_coldkey_account(&cold, min_balance_needed - bal);
        }
    };

    top_up_for_burn(netuid, coldkey_account_id);

    let origin = <<Test as frame_system::Config>::RuntimeOrigin>::signed(coldkey_account_id);
    let result = SubtensorModule::burned_register(origin.clone(), netuid, hotkey_account_id);

    match result {
        Ok(_) => {
            // success
        }
        Err(e)
            if e.error == Error::<Test>::TooManyRegistrationsThisInterval.into()
                || e.error == Error::<Test>::NotEnoughBalanceToStake.into()
                || e.error == Error::<Test>::ZeroBalanceAfterWithdrawn.into() =>
        {
            // Re-top-up and retry once (burn can be state-dependent).
            top_up_for_burn(netuid, coldkey_account_id);

            assert_ok!(SubtensorModule::burned_register(
                origin,
                netuid,
                hotkey_account_id
            ));
        }
        Err(e) => {
            panic!("Expected Ok(_). Got Err({e:?})");
        }
    }
    SubtensorModule::set_burn(netuid, TaoBalance::from(0));
    log::info!(
        "Register ok neuron: netuid: {netuid:?}, coldkey: {coldkey_account_id:?}, hotkey: {hotkey_account_id:?}"
    );
}

#[allow(dead_code)]
pub fn add_network(netuid: NetUid, tempo: u16, _modality: u16) {
    SubtensorModule::init_new_network(netuid, tempo);
    SubtensorModule::set_network_registration_allowed(netuid, true);
    FirstEmissionBlockNumber::<Test>::insert(netuid, 1);
    SubtokenEnabled::<Test>::insert(netuid, true);

    // make interval 1 block so tests can register by stepping 1 block.
    BurnHalfLife::<Test>::insert(netuid, 1);
    BurnIncreaseMult::<Test>::insert(netuid, U64F64::from_num(1));
}

/// Set the subnet's owner emission share from a legacy `u16 / u16::MAX` cut,
/// splitting the remainder evenly between validators and miners. Bypasses the
/// extrinsic rules so tests can exercise extreme cuts (0% and 100%).
#[allow(dead_code)]
pub fn set_subnet_owner_cut_for_test(netuid: NetUid, cut: u16) {
    SubtensorModule::set_subnet_emission_weights_unchecked(
        netuid,
        SubtensorModule::emission_weights_with_owner(
            SubtensorModule::scale_u16_fraction_to_emission_weight(cut),
        ),
    );
}

#[allow(dead_code)]
pub fn add_network_without_emission_block(netuid: NetUid, tempo: u16, _modality: u16) {
    SubtensorModule::init_new_network(netuid, tempo);
    SubtensorModule::set_network_registration_allowed(netuid, true);

    BurnHalfLife::<Test>::insert(netuid, 1);
    BurnIncreaseMult::<Test>::insert(netuid, U64F64::from_num(1));
}

#[allow(dead_code)]
pub fn add_network_disable_subtoken(netuid: NetUid, tempo: u16, _modality: u16) {
    SubtensorModule::init_new_network(netuid, tempo);
    SubtensorModule::set_network_registration_allowed(netuid, true);

    SubtokenEnabled::<Test>::insert(netuid, false);

    BurnHalfLife::<Test>::insert(netuid, 1);
    BurnIncreaseMult::<Test>::insert(netuid, U64F64::from_num(1));
}

#[allow(dead_code)]
pub fn add_dynamic_network(hotkey: &U256, coldkey: &U256) -> NetUid {
    let netuid = SubtensorModule::get_next_netuid();
    let lock_cost = SubtensorModule::get_network_burn_cost();
    // Registration now requires the full price in addition to keep-alive ED.
    add_balance_to_coldkey_account(coldkey, lock_cost.saturating_add(ExistentialDeposit::get()));
    TotalIssuance::<Test>::mutate(|total_issuance| {
        *total_issuance = total_issuance.saturating_add(lock_cost);
    });

    assert_ok!(SubtensorModule::register_network(
        RawOrigin::Signed(*coldkey).into(),
        *hotkey
    ));
    NetworkRegistrationAllowed::<Test>::insert(netuid, true);
    FirstEmissionBlockNumber::<Test>::insert(netuid, 0);
    SubtokenEnabled::<Test>::insert(netuid, true);

    // make interval 1 block so tests can register by stepping 1 block.
    BurnHalfLife::<Test>::insert(netuid, 1);
    BurnIncreaseMult::<Test>::insert(netuid, U64F64::from_num(1));

    netuid
}

#[allow(dead_code)]
pub fn add_dynamic_network_without_emission_block(hotkey: &U256, coldkey: &U256) -> NetUid {
    let netuid = SubtensorModule::get_next_netuid();
    let lock_cost = SubtensorModule::get_network_burn_cost();
    add_balance_to_coldkey_account(coldkey, lock_cost.saturating_add(ExistentialDeposit::get()));
    TotalIssuance::<Test>::mutate(|total_issuance| {
        *total_issuance = total_issuance.saturating_add(lock_cost);
    });

    assert_ok!(SubtensorModule::register_network(
        RawOrigin::Signed(*coldkey).into(),
        *hotkey
    ));

    NetworkRegistrationAllowed::<Test>::insert(netuid, true);
    BurnHalfLife::<Test>::insert(netuid, 1);
    BurnIncreaseMult::<Test>::insert(netuid, U64F64::from_num(1));

    netuid
}

#[allow(dead_code)]
pub fn add_dynamic_network_disable_commit_reveal(hotkey: &U256, coldkey: &U256) -> NetUid {
    let netuid = add_dynamic_network(hotkey, coldkey);
    SubtensorModule::set_commit_reveal_weights_enabled(netuid, false);
    netuid
}

#[allow(dead_code)]
pub fn add_network_disable_commit_reveal(netuid: NetUid, tempo: u16, _modality: u16) {
    add_network(netuid, tempo, _modality);
    SubtensorModule::set_commit_reveal_weights_enabled(netuid, false);
    SubtensorModule::set_yuma3_enabled(netuid, false);
}

// Helper function to set up a neuron with stake
#[allow(dead_code)]
pub fn setup_neuron_with_stake(netuid: NetUid, hotkey: U256, coldkey: U256, stake: TaoBalance) {
    register_ok_neuron(netuid, hotkey, coldkey, stake.into());
    increase_stake_on_coldkey_hotkey_account(&coldkey, &hotkey, stake, netuid);
}

#[allow(dead_code)]
pub fn wait_set_pending_children_cooldown(netuid: NetUid) {
    let cooldown = DefaultPendingCooldown::<Test>::get();
    step_block(cooldown as u16); // Wait for cooldown to pass
    step_epochs(1, netuid); // Run next epoch
}

#[allow(dead_code)]
pub fn wait_and_set_pending_children(netuid: NetUid) {
    let original_block = System::block_number();
    wait_set_pending_children_cooldown(netuid);
    SubtensorModule::do_set_pending_children(netuid);
    System::set_block_number(original_block);
}

#[allow(dead_code)]
pub fn mock_schedule_children(
    coldkey: &U256,
    parent: &U256,
    netuid: NetUid,
    child_vec: &[(u64, U256)],
) {
    // Set minimum stake for setting children
    StakeThreshold::<Test>::put(0);

    // Set initial parent-child relationship
    assert_ok!(SubtensorModule::do_schedule_children(
        RuntimeOrigin::signed(*coldkey),
        *parent,
        netuid,
        child_vec.to_vec()
    ));
}

#[allow(dead_code)]
pub fn mock_set_children(coldkey: &U256, parent: &U256, netuid: NetUid, child_vec: &[(u64, U256)]) {
    mock_schedule_children(coldkey, parent, netuid, child_vec);
    wait_and_set_pending_children(netuid);
}

#[allow(dead_code)]
pub fn mock_set_children_no_epochs(netuid: NetUid, parent: &U256, child_vec: &[(u64, U256)]) {
    let backup_block = SubtensorModule::get_current_block_as_u64();
    PendingChildKeys::<Test>::insert(netuid, parent, (child_vec, 0));
    FirstEmissionBlockNumber::<Test>::insert(netuid, 0);
    let cooldown = PendingChildKeyCooldown::<Test>::get();
    System::set_block_number(cooldown + 1);
    SubtensorModule::do_set_pending_children(netuid);
    System::set_block_number(backup_block);
}

// Helper function to wait for the rate limit
#[allow(dead_code)]
pub fn step_rate_limit(transaction_type: &TransactionType, netuid: NetUid) {
    // Check rate limit
    let limit = transaction_type.rate_limit_on_subnet::<Test>(netuid);

    // Step that many blocks
    step_block(limit as u16);
}

/// Silt: stakes `amount` alpha for `coldkey` on `hotkey`, as if bought on the order book
/// and staked. There are no pools, so the amount is alpha rao (it used to be TAO swapped
/// through the pool). Alpha issuance (`SubnetAlphaOut`) grows by the same amount.
#[allow(dead_code)]
pub fn increase_stake_on_coldkey_hotkey_account(
    coldkey: &U256,
    hotkey: &U256,
    amount: TaoBalance,
    netuid: NetUid,
) {
    let alpha = AlphaBalance::from(amount.to_u64());
    SubnetAlphaOut::<Test>::mutate(netuid, |out| *out = out.saturating_add(alpha));
    SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
        hotkey, coldkey, netuid, alpha,
    );
    StakingHotkeys::<Test>::mutate(coldkey, |hotkeys| {
        if !hotkeys.contains(hotkey) {
            hotkeys.push(*hotkey);
        }
    });
}

/// Increases the stake on the hotkey account under its owning coldkey.
///
/// # Arguments
/// * `hotkey` - The hotkey account ID.
/// * `increment` - The amount to be incremented.
#[allow(dead_code)]
pub fn increase_stake_on_hotkey_account(hotkey: &U256, increment: TaoBalance, netuid: NetUid) {
    increase_stake_on_coldkey_hotkey_account(
        &SubtensorModule::get_owning_coldkey_for_hotkey(hotkey),
        hotkey,
        increment,
        netuid,
    );
}

thread_local! {
    /// Silt: alpha prices reported by the mock order book, per subnet.
    static MOCK_ALPHA_PRICES: RefCell<sp_std::collections::btree_map::BTreeMap<NetUid, U64F64>> =
        RefCell::new(Default::default());
}

/// Silt: a test-only price table that tests drive with [`set_mock_alpha_price`]. Unset
/// subnets read 1 SILT per alpha (what the old test pools defaulted to). Since Dec 10 the
/// pallet has no price oracle and reads no alpha price; tests use this only to convert
/// amounts in their own arithmetic (the mock order book fills at 1 SILT per alpha).
fn mock_alpha_price(netuid: NetUid) -> U64F64 {
    MOCK_ALPHA_PRICES.with(|p| {
        p.borrow()
            .get(&netuid)
            .copied()
            .unwrap_or(U64F64::from_num(1))
    })
}

thread_local! {
    /// Silt: when true, [`MockSiltSink`] drops (burns) the SILT emission credit.
    static MOCK_SILT_SINK_BURNS: RefCell<bool> = const { RefCell::new(false) };
}

/// Silt: the account [`MockSiltSink`] pays the SILT block emission into.
pub fn mock_silt_sink_account() -> U256 {
    U256::from(u64::MAX - 2)
}

/// Silt: makes [`MockSiltSink`] burn (`true`) or keep (`false`) the SILT emission.
#[allow(dead_code)]
pub fn set_mock_silt_sink_burns(burns: bool) {
    MOCK_SILT_SINK_BURNS.with(|b| *b.borrow_mut() = burns);
}

/// Silt: the SILT emission sink of the tests. Pays the credit into
/// [`mock_silt_sink_account`], or drops it when [`set_mock_silt_sink_burns`] is set.
pub struct MockSiltSink;
impl frame_support::traits::OnUnbalanced<crate::coinbase::tao::CreditOf<Test>> for MockSiltSink {
    fn on_nonzero_unbalanced(credit: crate::coinbase::tao::CreditOf<Test>) {
        if MOCK_SILT_SINK_BURNS.with(|b| *b.borrow()) {
            drop(credit);
        } else {
            let _ = <Balances as frame_support::traits::fungible::Balanced<U256>>::resolve(
                &mock_silt_sink_account(),
                credit,
            );
        }
    }
}

/// Silt: sets the mock order-book price of `netuid` (SILT per alpha).
#[allow(dead_code)]
pub fn set_mock_alpha_price(netuid: NetUid, price: U64F64) {
    MOCK_ALPHA_PRICES.with(|p| {
        p.borrow_mut().insert(netuid, price);
    });
}

// ---- Silt: order-book emulation ------------------------------------------------------
//
// There are no pools. Tests that used to stake SILT through a pool now "buy" alpha on a
// mock order book at a price of 1 SILT per alpha and stake it. The SILT goes to
// `mock_market_account()`; selling mints SILT back. These helpers keep the old test
// flows (add_stake / remove_stake) meaningful without a market pallet.

/// The account that receives the SILT paid for alpha on the mock order book.
pub fn mock_market_account() -> U256 {
    U256::from(u64::MAX - 1)
}

/// Buys `tao` worth of free alpha for `coldkey` on `netuid` at price 1.
#[allow(dead_code)]
pub fn mock_buy_alpha(
    coldkey: &U256,
    netuid: NetUid,
    tao: TaoBalance,
) -> Result<AlphaBalance, DispatchError> {
    frame_support::ensure!(!tao.is_zero(), Error::<Test>::AmountTooLow);
    frame_support::ensure!(
        SubtensorModule::get_coldkey_balance(coldkey) >= tao,
        Error::<Test>::NotEnoughBalanceToStake
    );
    SubtensorModule::transfer_tao(coldkey, &mock_market_account(), tao)?;
    let alpha = AlphaBalance::from(tao.to_u64());
    SubtensorModule::increase_free_alpha(coldkey, netuid, alpha);
    SubnetAlphaOut::<Test>::mutate(netuid, |out| *out = out.saturating_add(alpha));
    Ok(alpha)
}

/// Sells `alpha` of `coldkey`'s free alpha on `netuid` at price 1 (the SILT is minted).
#[allow(dead_code)]
pub fn mock_sell_alpha(
    coldkey: &U256,
    netuid: NetUid,
    alpha: AlphaBalance,
) -> Result<TaoBalance, DispatchError> {
    SubtensorModule::decrease_free_alpha(coldkey, netuid, alpha)?;
    SubnetAlphaOut::<Test>::mutate(netuid, |out| *out = out.saturating_sub(alpha));
    let tao = TaoBalance::from(alpha.to_u64());
    add_balance_to_coldkey_account(coldkey, tao);
    Ok(tao)
}

/// Replaces the removed `add_stake`: buy `tao` worth of alpha at price 1, then
/// `stake_alpha` it to `hotkey`. Atomic.
#[allow(dead_code)]
pub fn buy_and_stake(
    origin: RuntimeOrigin,
    hotkey: U256,
    netuid: NetUid,
    tao: TaoBalance,
) -> DispatchResult {
    let coldkey = frame_system::ensure_signed(origin)?;
    frame_support::storage::with_storage_layer(|| {
        frame_support::ensure!(
            SubtensorModule::if_subnet_exist(netuid),
            Error::<Test>::SubnetNotExists
        );
        SubtensorModule::ensure_subtoken_enabled(netuid)?;
        let alpha = mock_buy_alpha(&coldkey, netuid, tao)?;
        SubtensorModule::stake_alpha(RuntimeOrigin::signed(coldkey), hotkey, netuid, alpha)
    })
}

/// Replaces the removed `remove_stake`: `unstake_alpha`, then sell the alpha at price 1.
/// Atomic.
#[allow(dead_code)]
pub fn unstake_and_sell(
    origin: RuntimeOrigin,
    hotkey: U256,
    netuid: NetUid,
    alpha: AlphaBalance,
) -> DispatchResult {
    let coldkey = frame_system::ensure_signed(origin)?;
    frame_support::storage::with_storage_layer(|| {
        SubtensorModule::do_unstake_alpha(&coldkey, &hotkey, netuid, alpha)?;
        mock_sell_alpha(&coldkey, netuid, alpha).map(|_| ())
    })
}

/// Replaces the removed `unstake_all`: unstake every position of the signer on `hotkey` and
/// sell it at price 1. Positions that cannot be unstaked (locks) stay.
#[allow(dead_code)]
pub fn unstake_all_for_test(origin: RuntimeOrigin, hotkey: U256) -> DispatchResult {
    let coldkey = frame_system::ensure_signed(origin)?;
    let netuids: Vec<NetUid> = NetworksAdded::<Test>::iter_keys().collect();
    for netuid in netuids {
        let alpha =
            SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(&hotkey, &coldkey, netuid);
        if alpha.is_zero() {
            continue;
        }
        let _ = unstake_and_sell(RuntimeOrigin::signed(coldkey), hotkey, netuid, alpha);
    }
    Ok(())
}

/// Replaces the removed internal `stake_into_subnet`: buy at price 1 and credit the stake
/// without the extrinsic's checks. Returns the alpha staked.
#[allow(dead_code)]
pub fn stake_into_subnet_for_test(
    hotkey: &U256,
    coldkey: &U256,
    netuid: NetUid,
    tao: TaoBalance,
) -> Result<AlphaBalance, DispatchError> {
    frame_support::storage::with_storage_layer(|| {
        let alpha = mock_buy_alpha(coldkey, netuid, tao)?;
        SubtensorModule::decrease_free_alpha(coldkey, netuid, alpha)?;
        SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
            hotkey, coldkey, netuid, alpha,
        );
        StakingHotkeys::<Test>::mutate(coldkey, |hotkeys| {
            if !hotkeys.contains(hotkey) {
                hotkeys.push(*hotkey);
            }
        });
        Ok(alpha)
    })
}

/// Replaces the removed internal `unstake_from_subnet`: unstake (with the lock
/// checks) and sell at price 1. Returns the SILT received.
#[allow(dead_code)]
pub fn unstake_from_subnet_for_test(
    hotkey: &U256,
    coldkey: &U256,
    netuid: NetUid,
    alpha: AlphaBalance,
) -> Result<TaoBalance, DispatchError> {
    frame_support::storage::with_storage_layer(|| {
        SubtensorModule::do_unstake_alpha(coldkey, hotkey, netuid, alpha)?;
        mock_sell_alpha(coldkey, netuid, alpha)
    })
}

/// The mock order book's price for `netuid` (1 when unset).
#[allow(dead_code)]
pub fn current_alpha_price(netuid: NetUid) -> U64F64 {
    mock_alpha_price(netuid)
}

/// The result of a mock order-book fill, shaped like the old swap result.
#[allow(dead_code)]
pub struct MockSwapResult {
    pub amount_paid_out: AlphaBalance,
}

/// Wraps `amount` as an infallible fill result.
#[allow(dead_code)]
pub fn mock_swap_result(amount: AlphaBalance) -> Result<MockSwapResult, DispatchError> {
    Ok(MockSwapResult {
        amount_paid_out: amount,
    })
}

/// SILT -> alpha on the mock order book (price 1, no fee). Returns `(alpha, fee)`.
#[allow(dead_code)]
pub(crate) fn swap_tao_to_alpha(_netuid: NetUid, tao: TaoBalance) -> (AlphaBalance, u64) {
    (tao.to_u64().into(), 0)
}

/// Alpha -> SILT on the mock order book (price 1, no fee). Returns `(tao, fee)`.
#[allow(dead_code)]
pub(crate) fn swap_alpha_to_tao(_netuid: NetUid, alpha: AlphaBalance) -> (TaoBalance, u64) {
    (alpha.to_u64().into(), 0)
}

#[allow(dead_code)]
pub(crate) fn last_event() -> RuntimeEvent {
    System::events().pop().expect("RuntimeEvent expected").event
}

pub fn assert_last_event<T: frame_system::pallet::Config>(
    generic_event: <T as frame_system::pallet::Config>::RuntimeEvent,
) {
    frame_system::Pallet::<T>::assert_last_event(generic_event.into());
}

#[allow(dead_code)]
pub fn commit_dummy(who: U256, netuid: NetUid) {
    SubtensorModule::set_weights_set_rate_limit(netuid, 0);

    // any 32‑byte value is fine; hash is never opened
    let hash = sp_core::H256::from_low_u64_be(0xDEAD_BEEF);
    assert_ok!(SubtensorModule::do_commit_weights(
        RuntimeOrigin::signed(who),
        netuid,
        hash
    ));
}

#[allow(dead_code)]
pub fn sf_to_u128(sf: &SafeFloat) -> u128 {
    let alpha_f64: f64 = sf.into();
    alpha_f64 as u128
}

#[allow(dead_code)]
pub fn sf_from_u64(val: u64) -> SafeFloat {
    SafeFloat::from(val)
}

#[allow(dead_code)]
pub fn add_balance_to_coldkey_account(coldkey: &U256, tao: TaoBalance) {
    let ed = ExistentialDeposit::get();
    if tao >= ed {
        let credit = SubtensorModule::mint_tao(tao);
        let _ = SubtensorModule::spend_tao(coldkey, credit, tao).unwrap();
    }
}

/// Drives a coldkey's stored share `S` above the pool denominator `D` (S/D = `factor`).
/// This is the divergent state that accumulated rounding drift can produce. It lets tests
/// prove that the value cap and the real-debit accounting hold even when the raw quote
/// `V * S / D` would exceed the whole pool value `V`.
#[allow(dead_code)]
pub fn inflate_alpha_share(hotkey: &U256, coldkey: &U256, netuid: NetUid, factor: u32) {
    let denominator = TotalHotkeySharesV2::<Test>::get(hotkey, netuid);
    assert!(!denominator.is_zero(), "share pool must be initialized");
    let mut share = denominator.clone();
    for _ in 1..factor {
        share = share.add(&denominator).expect("share fits in SafeFloat");
    }
    AlphaV2::<Test>::insert((hotkey, coldkey, netuid), share);
}

#[allow(dead_code)]
pub fn remove_balance_from_coldkey_account(coldkey: &U256, tao: TaoBalance) {
    let _ = SubtensorModule::burn_tao(coldkey, tao);
}

#[allow(dead_code)]
pub fn mock_increase_stake_for_hotkey_and_coldkey_on_subnet(
    hotkey: &U256,
    coldkey: &U256,
    netuid: NetUid,
    alpha: AlphaBalance,
) {
    // Record stake in alpha pool
    SubtensorModule::increase_stake_for_hotkey_and_coldkey_on_subnet(
        hotkey, coldkey, netuid, alpha,
    );

    // Make sure subnet exists, so does it's account
    NetworksAdded::<Test>::insert(netuid, true);

    // Add TAO balance to subnet account
    // For simplicity make it equal to alpha * 100, which is more than needed
    let subnet_account = SubtensorModule::get_subnet_account_id(netuid).unwrap();
    let tao_bal = u64::from(alpha) * 100;
    add_balance_to_coldkey_account(&subnet_account, tao_bal.into());
}

pub fn remove_owner_registration_stake(netuid: NetUid) {
    let owner_hotkey = SubnetOwnerHotkey::<Test>::get(netuid);
    let owner_coldkey = SubnetOwner::<Test>::get(netuid);

    let owner_stake = SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
        &owner_hotkey,
        &owner_coldkey,
        netuid,
    );

    if owner_stake.is_zero() {
        return;
    }

    let alpha_out_before = SubnetAlphaOut::<Test>::get(netuid);

    SubtensorModule::decrease_stake_for_hotkey_and_coldkey_on_subnet(
        &owner_hotkey,
        &owner_coldkey,
        netuid,
        owner_stake,
    );

    SubnetAlphaOut::<Test>::insert(netuid, alpha_out_before.saturating_sub(owner_stake));

    assert_eq!(
        SubtensorModule::get_stake_for_hotkey_and_coldkey_on_subnet(
            &owner_hotkey,
            &owner_coldkey,
            netuid,
        ),
        AlphaBalance::ZERO
    );
    assert_eq!(
        TotalHotkeyAlpha::<Test>::get(owner_hotkey, netuid),
        AlphaBalance::ZERO
    );
}

/// Assert the canonical per-subnet alpha-stake accounting invariant.
pub fn assert_total_alpha_staked_invariant(netuid: NetUid) {
    let summed = TotalHotkeyAlpha::<Test>::iter()
        .filter(|(_, this_netuid, _)| *this_netuid == netuid)
        .fold(AlphaBalance::ZERO, |total, (_, _, alpha)| {
            total.saturating_add(alpha)
        });

    assert_eq!(
        TotalAlphaStaked::<Test>::get(netuid),
        summed,
        "TotalAlphaStaked must equal the sum of TotalHotkeyAlpha for netuid {netuid}"
    );
}

/// R-L3: `clear_small_nominations` only starts a sweep; this runs it to the end, as
/// `on_idle` would over a few blocks.
#[allow(dead_code)]
pub(crate) fn run_small_nomination_sweep() {
    use frame_support::weights::Weight;
    while crate::SmallNominationSweep::<Test>::exists() {
        SubtensorModule::continue_small_nomination_sweep(Weight::from_parts(u64::MAX / 4, u64::MAX / 4));
    }
}

thread_local! {
    /// Coldkeys the test runtime treats as NPoS validators for `set_identity`.
    pub static IDENTITY_ELIGIBLE: core::cell::RefCell<Vec<U256>> = const { core::cell::RefCell::new(Vec::new()) };
}

/// Test stand-in for the runtime's `pallet_staking::Validators` check.
pub struct TestIdentityEligible;
impl frame_support::traits::Contains<U256> for TestIdentityEligible {
    fn contains(who: &U256) -> bool {
        IDENTITY_ELIGIBLE.with(|v| v.borrow().contains(who))
    }
}

thread_local! {
    /// The registration burn decay interval the test runtime reports (default 2 blocks).
    pub static NETWORK_BURN_DECAY_INTERVAL: core::cell::Cell<u64> = const { core::cell::Cell::new(2) };
    /// The network-wide subnet registration cooldown the test runtime reports. 0 (off) by
    /// default so helpers can register several subnets per block; cooldown tests set it.
    pub static NETWORK_REGISTRATION_COOLDOWN: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
}

/// Test stand-in for the runtime's fixed `NETWORK_BURN_DECAY_BLOCKS`.
pub struct TestNetworkBurnDecayInterval;
impl Get<u64> for TestNetworkBurnDecayInterval {
    fn get() -> u64 {
        NETWORK_BURN_DECAY_INTERVAL.with(|v| v.get())
    }
}

/// Test stand-in for the runtime's fixed `NETWORK_REGISTRATION_COOLDOWN`.
pub struct TestNetworkRegistrationCooldown;
impl Get<u64> for TestNetworkRegistrationCooldown {
    fn get() -> u64 {
        NETWORK_REGISTRATION_COOLDOWN.with(|v| v.get())
    }
}
