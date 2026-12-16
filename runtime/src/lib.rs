#![cfg_attr(not(feature = "std"), no_std)]
// `construct_runtime!` does a lot of recursion and requires us to increase the limit to 256.
#![recursion_limit = "256"]
// Some arithmetic operations can't use the saturating equivalent, such as the PerThing types
#![allow(clippy::arithmetic_side_effects)]

// Make the WASM binary available.
#[cfg(feature = "std")]
include!(concat!(env!("OUT_DIR"), "/wasm_binary.rs"));

pub mod check_mortality;
pub mod check_nonce;
pub mod check_nonzero_sender;
mod fee_filters;
pub mod free_limits;
pub mod hashed_auth;
pub mod hashed_extrinsic;
pub mod npos;
pub mod populate_voter_list;
pub mod remove_gamma_storage;
pub mod remove_registration_settings;
pub mod upgrade_gate;
pub mod voter_bags;
mod hashed_owner;
#[cfg(test)]
mod hashed_tests;
#[cfg(test)]
mod mldsa_test_weights;
mod proxy_filters;
pub mod small_order;
pub mod staking_fee;
pub mod sudo_wrapper;
pub mod swap_limit;
pub mod transaction_payment_wrapper;

extern crate alloc;

use alloc::collections::BTreeMap;
use codec::{Compact, Decode, Encode};
use frame_support::{
    PalletId,
    genesis_builder_helper::{build_state, get_preset},
    pallet_prelude::Get,
    traits::{Contains, InsideBoth, LinearStoragePrice, fungible::HoldConsideration},
};
use frame_system::{EnsureRoot, EnsureRootWithSuccess};
use pallet_commitments::{CanCommit, OnMetadataCommitment};
pub use pallet_shield;
use pallet_subtensor::rpc_info::{
    delegate_info::DelegateInfo,
    dynamic_info::DynamicInfo,
    metagraph::{Metagraph, SelectiveMetagraph},
    neuron_info::{NeuronInfo, NeuronInfoLite},
    show_subnet::SubnetState,
    stake_info::{StakeAvailability, StakeInfo},
    subnet_info::{
        SubnetEmissionWeightsInfo, SubnetEmissionWeightsInfoV2, SubnetHyperparams,
        SubnetHyperparamsV2, SubnetHyperparamsV3, SubnetInfo, SubnetInfov2,
    },
};
use pallet_subtensor::{CommitmentsInterface, ProxyInterface};
use pallet_subtensor_proxy as pallet_proxy;
use pallet_subtensor_utility as pallet_utility;
use runtime_common::prod_or_fast;
use sp_api::impl_runtime_apis;
use sp_core::{
    OpaqueMetadata,
    crypto::KeyTypeId,
};
use sp_runtime::{
    AccountId32, ApplyExtrinsicResult, Cow, Percent, generic,
    traits::{AccountIdLookup, BlakeTwo256, Block as BlockT, ExtrinsicCall, One, Verify},
    transaction_validity::{TransactionPriority, TransactionSource, TransactionValidity},
};
use sp_std::cmp::Ordering;
use sp_std::prelude::*;
#[cfg(feature = "std")]
use sp_version::NativeVersion;
use sp_version::RuntimeVersion;
use stp_shield::ShieldedTransaction;
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{AlphaBalance, AuthorshipInfo, TaoBalance, time::*, *};

// A few exports that help ease life for downstream crates.
pub use frame_support::{
    StorageValue, construct_runtime, parameter_types,
    traits::{
        ConstBool, ConstU8, ConstU32, ConstU64, ConstU128, FindAuthor, GetCallIndex, GetCallName,
        InstanceFilter, KeyOwnerProofSystem, OnFinalize, OnTimestampSet, PalletInfoAccess,
        PrivilegeCmp, Randomness, StorageInfo,
    },
    weights::{
        Weight, WeightToFeeCoefficient, WeightToFeeCoefficients, WeightToFeePolynomial,
        constants::{
            BlockExecutionWeight, ExtrinsicBaseWeight, RocksDbWeight, WEIGHT_REF_TIME_PER_SECOND,
        },
    },
};
pub use frame_system::Call as SystemCall;
pub use pallet_balances::Call as BalancesCall;
use pallet_commitments::GetCommitments;
pub use pallet_timestamp::Call as TimestampCall;
use pallet_transaction_payment::{ConstFeeMultiplier, Multiplier};
#[cfg(any(feature = "std", test))]
pub use sp_runtime::BuildStorage;
pub use sp_runtime::{Perbill, Permill};
use subtensor_transaction_fee::{SubtensorTxFeeHandler, TransactionFeeHandler};

use scale_info::TypeInfo;

// Drand
impl pallet_drand::Config for Runtime {
    type AuthorityId = pallet_drand::crypto::TestAuthId;
    type Verifier = pallet_drand::verifier::QuicknetVerifier;
    type UnsignedPriority = ConstU64<{ 1 << 20 }>;
    type HttpFetchTimeout = ConstU64<1_000>;
    type WeightInfo = pallet_drand::weights::SubstrateWeight<Runtime>;
}

impl frame_system::offchain::SigningTypes for Runtime {
    type Public = <Signature as Verify>::Signer;
    type Signature = Signature;
}

/// Silt slots authors for MEV shield key rotation: the current author is the seat in this
/// block's Silt pre-digest; the next-next author is the leader of slot `CurrentSlot + 2`.
pub struct FindSeatAuthors;
impl pallet_shield::FindAuthors<Runtime> for FindSeatAuthors {
    fn find_current_author() -> Option<sp_silt_consensus::SeatId> {
        pallet_silt_seats::CurrentAuthor::<Runtime>::get().or_else(|| {
            sp_silt_consensus::find_pre_digest(System::digest().logs()).map(|pre| pre.seat)
        })
    }

    fn find_next_next_author() -> Option<sp_silt_consensus::SeatId> {
        let slot = pallet_silt_seats::CurrentSlot::<Runtime>::get().checked_add(2)?;
        Seats::slot_leader(slot).map(|(seat, _, _)| seat)
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn setup_benchmark_authors() -> Option<(sp_silt_consensus::SeatId, sp_silt_consensus::SeatId)> {
        // The benchmark genesis has one active seat (seat 0), which leads every slot.
        let (seat, key_gen, _) = Seats::slot_leader(pallet_silt_seats::CurrentSlot::<Runtime>::get().saturating_add(1))?;
        let pre = sp_silt_consensus::SiltPreDigest { slot: pallet_silt_seats::CurrentSlot::<Runtime>::get(), seat, key_gen };
        let digest = sp_runtime::Digest { logs: vec![pre.to_digest_item()] };
        System::initialize(&System::block_number().saturating_add(1), &Default::default(), &digest);
        let next_next = Self::find_next_next_author()?;
        Some((Self::find_current_author()?, next_next))
    }
}

impl pallet_shield::Config for Runtime {
    type AuthorityId = sp_silt_consensus::SeatId;
    type FindAuthors = FindSeatAuthors;
    type RuntimeCall = RuntimeCall;
    type ExtrinsicDecryptor = ();
    #[cfg(not(test))]
    type WeightInfo = pallet_shield::weights::SubstrateWeight<Runtime>;
    #[cfg(test)]
    type WeightInfo = mldsa_test_weights::Shield;
}

parameter_types! {
    /// Stable metadata default for descriptor-based and protected derived accounts.
    /// HashedAccounts owns the live reserve; AdminUtils provides its root setter.
    /// Silt: 0.1 SILT (was Bittensor's 0.2 TAO). It is a permanent reserve for a record that
    /// is never reaped (about 0.3 KB per account), priced in SILT units because the SILT price
    /// is near zero at launch: a million spam registrations would lock 100,000 SILT, the whole
    /// supply at block 400,000. Fixed accounts (the wallet default) pay none (PR3397-COMPARE.md).
    pub const AccountRegistrationDeposit: Balance = TaoBalance::new(100_000_000);
    pub WalletRegistrationDeposit: Balance =
        pallet_hashed_accounts::HashedAccountRegistrationDeposit::<Runtime>::get();
}

// Preserve the existing runtime names and stable pallet metadata defaults.
pub type HashedRegistrationDeposit = AccountRegistrationDeposit;
pub type MlDsaRegistrationDeposit = AccountRegistrationDeposit;
pub type DerivedRegistrationDeposit = AccountRegistrationDeposit;

impl pallet_hashed_accounts::Config for Runtime {
    // A constant, not storage (A-H1): with classical signers refused, switching this off would
    // leave no signer that can ever be included again, bricking the chain. The admin-utils
    // `HashedAccountsEnabled` item is inert (genesis writes `true`; nothing reads it) and its
    // setter is always closed (`npos::always_closed`).
    type Enabled = frame_support::traits::ConstBool<true>;
    type Currency = Balances;
    type RegistrationDeposit = HashedRegistrationDeposit;
    type MlDsaRegistrationDeposit = MlDsaRegistrationDeposit;
    type DerivedRegistrationDeposit = DerivedRegistrationDeposit;
    #[cfg(not(test))]
    type WeightInfo = pallet_hashed_accounts::weights::SubstrateWeight<Runtime>;
    #[cfg(test)]
    type WeightInfo = hashed_auth::TestWeights;
    type OnRegister = hashed_auth::OnHashedRegistered;
}

parameter_types! {
    /// Milliseconds per slot; use the chain’s configured slot duration.
    pub const ShieldSlotMs: u64 = SLOT_DURATION;
    /// Emit the *next* ephemeral public key event 7/12 into the slot (7 s of a 12 s slot).
    pub const ShieldAnnounceAtMs: u64 = SLOT_DURATION * 7 / 12;
    /// Old key remains accepted for another 2/12 of the slot (grace).
    pub const ShieldGraceMs: u64 = SLOT_DURATION * 2 / 12;
    /// The last 3/12 of the slot reserved for decrypt+execute.
    pub const ShieldDecryptWindowMs: u64 = SLOT_DURATION * 3 / 12;
}

impl<C> frame_system::offchain::CreateTransactionBase<C> for Runtime
where
    RuntimeCall: From<C>,
{
    type Extrinsic = UncheckedExtrinsic;
    type RuntimeCall = RuntimeCall;
}

impl frame_system::offchain::CreateBare<pallet_drand::Call<Runtime>> for Runtime {
    fn create_bare(call: Self::RuntimeCall) -> Self::Extrinsic {
        UncheckedExtrinsic::new_bare(call)
    }
}

impl frame_system::offchain::CreateBare<pallet_silt_seats::Call<Runtime>> for Runtime {
    fn create_bare(call: Self::RuntimeCall) -> Self::Extrinsic {
        UncheckedExtrinsic::new_bare(call)
    }
}

// Subtensor module
pub use pallet_scheduler;
pub use pallet_subtensor;

// Method used to calculate the fee of an extrinsic
pub const fn deposit(items: u32, bytes: u32) -> Balance {
    pub const ITEMS_FEE: u64 = 2_000 * 10_000;
    pub const BYTES_FEE: u64 = 100 * 10_000;
    TaoBalance::new(
        (items as u64)
            .saturating_mul(ITEMS_FEE)
            .saturating_add((bytes as u64).saturating_mul(BYTES_FEE)),
    )
}

// Opaque types. These are used by the CLI to instantiate machinery that don't need to know
// the specifics of the runtime. They can then be made to be agnostic over specific formats
// of data like extrinsics, allowing for them to continue syncing the network through upgrades
// to even the core data structures.
pub mod opaque {
    use super::*;

    pub use sp_runtime::OpaqueExtrinsic as UncheckedExtrinsic;

    // Opaque block header type.
    pub type Header = generic::Header<BlockNumber, BlakeTwo256>;
    // Opaque block type.
    pub type Block = generic::Block<Header, UncheckedExtrinsic>;
    // Opaque block identifier type.
    pub type BlockId = generic::BlockId<Block>;

    // Silt: no session keys. Aura and GRANDPA keys are gone; seat keys (ML-DSA-65) are
    // made with `seat-key generate` and registered on chain with `Seats::bond_seat`.
}

// To learn more about runtime versioning, see:
// https://docs.substrate.io/main-docs/build/upgrade#runtime-versioning
// R11-L1: the test-only build also has its own spec_name, so `set_code` refuses it on a
// release chain (`InvalidSpecName`); impl_name alone is not checked. Two whole constants,
// because `runtime_version` does not accept `#[cfg]` on single fields.
#[cfg(not(feature = "test-fast-limits"))]
#[sp_version::runtime_version]
pub const VERSION: RuntimeVersion = RuntimeVersion {
    spec_name: Cow::Borrowed("node-subtensor"),
    impl_name: Cow::Borrowed("node-subtensor"),
    authoring_version: 1,
    // The version of the runtime specification. A full node will not attempt to use its native
    //   runtime in substitute for the on-chain Wasm runtime unless all of `spec_name`,
    //   `spec_version`, and `authoring_version` are the same between Wasm and native.
    // This value is set to 100 to notify Polkadot-JS App (https://polkadot.js.org/apps) to use
    //   the compatible custom types.
    spec_version: 508,
    impl_version: 1,
    apis: RUNTIME_API_VERSIONS,
    transaction_version: 3,
    system_version: 1,
};

// The test-only fast cutoff build names itself, so its :code can't pass for a release.
#[cfg(feature = "test-fast-limits")]
#[sp_version::runtime_version]
pub const VERSION: RuntimeVersion = RuntimeVersion {
    spec_name: Cow::Borrowed("silt-test-fast-limits"),
    impl_name: Cow::Borrowed("silt-test-fast-limits"),
    authoring_version: 1,
    // The version of the runtime specification. A full node will not attempt to use its native
    //   runtime in substitute for the on-chain Wasm runtime unless all of `spec_name`,
    //   `spec_version`, and `authoring_version` are the same between Wasm and native.
    // This value is set to 100 to notify Polkadot-JS App (https://polkadot.js.org/apps) to use
    //   the compatible custom types.
    spec_version: 508,
    impl_version: 1,
    apis: RUNTIME_API_VERSIONS,
    transaction_version: 3,
    system_version: 1,
};

/// Silt: the compute limit of the Silt runtime (`BLOCK_LIMIT`): 2.5 s in a 3 s block, 75% of
/// it for normal transactions.
///
/// The proof-size dimension stays unlimited (as upstream), not Silt's 16 MiB: this is a solo
/// chain with no proof-of-validity, and pallet-subtensor's measured `block_step` hook envelope
/// alone declares about 37.7 MB of proof, so a 16 MiB limit would leave no room for any
/// transaction (see PHASE2.md, deviations).
pub const MAXIMUM_BLOCK_WEIGHT: Weight = Weight::from_parts(
    2_500 * frame_support::weights::constants::WEIGHT_REF_TIME_PER_MILLIS,
    u64::MAX,
);

// The version information used to identify this runtime when compiled natively.
#[cfg(feature = "std")]
pub fn native_version() -> NativeVersion {
    NativeVersion {
        runtime_version: VERSION,
        can_author_with: Default::default(),
    }
}

const NORMAL_DISPATCH_RATIO: Perbill = Perbill::from_percent(75);

parameter_types! {
    // Silt: 8 hours of block hashes (2_400 blocks at 12 s).
    pub const BlockHashCount: BlockNumber = 8 * HOURS;
    pub const Version: RuntimeVersion = VERSION;
    pub BlockWeights: frame_system::limits::BlockWeights =
        frame_system::limits::BlockWeights::with_sensible_defaults(
            MAXIMUM_BLOCK_WEIGHT,
            NORMAL_DISPATCH_RATIO,
        );
    // rc14 (Lee, Dec 15): 4 MiB, from 10 MiB, so a block can never be larger than a node
    // imports in time. Normal transactions get 3 MiB, which still fits the steward upgrade
    // (as_multi_safe(sudo(set_code)), Normal class, 2,309,238 bytes for rc13).
    pub BlockLength: frame_system::limits::BlockLength = frame_system::limits::BlockLength
        ::max_with_normal_ratio(4 * 1024 * 1024, NORMAL_DISPATCH_RATIO);
    pub const SS58Prefix: u8 = 42;
}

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

// Configure FRAME pallets to include in runtime.

impl frame_system::Config for Runtime {
    // The basic call filter to use in dispatchable.
    type BaseCallFilter = InsideBoth<SafeMode, InsideBoth<NoNestingCallFilter, npos::NposCallFilter>>;
    // Block & extrinsics weights: base values and limits.
    type BlockWeights = BlockWeights;
    // The maximum length of a block (in bytes).
    type BlockLength = BlockLength;
    // The identifier used to distinguish between accounts.
    type AccountId = AccountId;
    // The aggregated dispatch type that is available for extrinsics.
    type RuntimeCall = RuntimeCall;
    // The aggregated runtime tasks.
    type RuntimeTask = RuntimeTask;
    // The lookup mechanism to get account ID from whatever is passed in dispatchers.
    type Lookup = AccountIdLookup<AccountId, ()>;
    // The type for hashing blocks and tries.
    type Hash = Hash;
    // The hashing algorithm used.
    type Hashing = BlakeTwo256;
    // The ubiquitous event type.
    type RuntimeEvent = RuntimeEvent;
    // The ubiquitous origin type.
    type RuntimeOrigin = RuntimeOrigin;
    // Maximum number of block number to block hash mappings to keep (oldest pruned first).
    type BlockHashCount = BlockHashCount;
    // The weight of database operations that the runtime can invoke.
    type DbWeight = RocksDbWeight;
    // Version of the runtime.
    type Version = Version;
    // Converts a module to the index of the module in `construct_runtime!`.
    //
    // This type is being generated by `construct_runtime!`.
    type PalletInfo = PalletInfo;
    // What to do if a new account is created.
    type OnNewAccount = ();
    // What to do if an account is fully reaped from the system.
    // Silt: limit orders removed; nothing to clean up on reaping.
    type OnKilledAccount = ();
    // The data to be stored in an account.
    type AccountData = pallet_balances::AccountData<Balance>;
    // Weight information for the extrinsics of this pallet.
    type SystemWeightInfo = frame_system::weights::SubstrateWeight<Runtime>;
    // This is used as an identifier of the chain. 42 is the generic substrate prefix.
    type SS58Prefix = SS58Prefix;
    // The set code logic, just the default since we're not a parachain.
    type OnSetCode = ();
    type MaxConsumers = frame_support::traits::ConstU32<16>;
    type Nonce = Nonce;
    type Block = Block;
    type SingleBlockMigrations = ();
    type MultiBlockMigrator = ();
    // Silt v2: the stewards' powers end at v2 block 2,592,000 (silt/NPOS.md 5.5).
    type PreInherents = npos::StewardCutoff;
    type PostInherents = ();
    type PostTransactions = ();
    type ExtensionsWeightInfo = frame_system::SubstrateExtensionsWeight<Runtime>;
    type DispatchExtension = (
        pallet_subtensor::CheckColdkeySwap<Runtime>,
        pallet_subtensor::CheckWeights<Runtime>,
        pallet_subtensor::CheckRateLimits<Runtime>,
        pallet_subtensor::CheckDelegateTake<Runtime>,
        pallet_subtensor::CheckServingEndpoints<Runtime>,
    );
}

impl pallet_insecure_randomness_collective_flip::Config for Runtime {}

// Silt: `pallet_aura` and `pallet_grandpa` replaced by `pallet_silt_seats` (Silt slots,
// after Aura; Silt finality, after GRANDPA). The BABE staging constants are gone too.

parameter_types! {
    /// The permanent bond of one seat: 10 SILT.
    pub const SeatBond: Balance = TaoBalance::new(10_000_000_000);
}

/// A burned seat bond also leaves pallet-subtensor's SILT issuance counter.
pub struct SeatBurnLowersIssuance;
impl pallet_silt_seats::OnSeatBurn<Balance> for SeatBurnLowersIssuance {
    fn burned(amount: Balance) {
        pallet_subtensor::TotalIssuance::<Runtime>::mutate(|total| {
            *total = total.saturating_sub(amount);
        });
    }
}

impl pallet_silt_seats::Config for Runtime {
    type Currency = Balances;
    type RuntimeHoldReason = RuntimeHoldReason;
    type SeatBond = SeatBond;
    type SlotDuration = ConstU64<SLOT_DURATION>;
    type OnBurn = SeatBurnLowersIssuance;
    // Silt v2: membership from pallet-session and pallet-staking (silt/NPOS.md 5).
    type SessionDriven = ConstBool<true>;
    type OnOffence = npos::ReportEquivocation;
    type OnAuthor = npos::EraPoints;
    type OnValidatorKey = npos::SetSessionKeys;
    type StallRecovery = StallRecovery;
    type RecentProducerSessions = RecentProducerSessions;
    type MaxFinalitySigners = MaxFinalitySigners;
    type WeightInfo = pallet_silt_seats::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
    /// The most precommits a finality certificate may carry. Each session's committee is
    /// drawn from the seats of the session's validators (pallet-seats `session.rs`), which
    /// are staking's elected set, at most `MaxValidatorSet`; the guaranteed validator wins
    /// one of those seats, it is not added. Genesis refuses more initial seats.
    pub const MaxFinalitySigners: u32 = npos::MaxValidatorSet::get();
}
const _: () = assert!(MaxFinalitySigners::get() <= pallet_silt_seats::MAX_COMMITTEE);

parameter_types! {
    /// W7 SR-4: each session's committee comes only from validators that produced a block in
    /// the last 2 sessions (9,600 slots on mainnet). Always on, so it runs every session.
    pub const RecentProducerSessions: Option<u32> = Some(2);
}
#[cfg(not(feature = "test-fast-limits"))]
parameter_types! {
    /// Automatic stall recovery (silt/NPOS.md deviation 14, W7 SR-1 to SR-3), 3 s slots:
    /// 48 h (57,600 slots) and 14,400 blocks with no noted checkpoint; 1,600 blocks in the
    /// last 4 h (4,800 slots); the producers of those 4 h more than half of the session's
    /// validators and of the stalled committee (after 14 days, 403,200 slots, of the session's
    /// validators only); at most one force per 48 h.
    pub const StallRecovery: Option<pallet_silt_seats::StallRules> = Some(pallet_silt_seats::StallRules {
        stall_slots: 57_600,
        long_stall_slots: 403_200,
        window_slots: 4_800,
        min_blocks_since_noted: 14_400,
        min_blocks_in_window: 1_600,
        repeat_gap_slots: 57_600,
    });
}
/// TEST ONLY (test-fast-limits), for the multi-validator localnet tests: 200 slots (10 min)
/// and 60 blocks with no checkpoint; 13 blocks in the last 40 slots; 800 slots (40 min) for
/// the committee rule; one force per 200 slots.
#[cfg(feature = "test-fast-limits")]
parameter_types! {
    pub const StallRecovery: Option<pallet_silt_seats::StallRules> = Some(pallet_silt_seats::StallRules {
        stall_slots: 200,
        long_stall_slots: 800,
        window_slots: 40,
        min_blocks_since_noted: 60,
        min_blocks_in_window: 13,
        repeat_gap_slots: 200,
    });
}

impl pallet_timestamp::Config for Runtime {
    // A timestamp: milliseconds since the unix epoch.
    type Moment = u64;
    type OnTimestampSet = Seats;
    type MinimumPeriod = ConstU64<{ SLOT_DURATION / 2 }>;
    type WeightInfo = pallet_timestamp::weights::SubstrateWeight<Runtime>;
}

impl pallet_utility::Config for Runtime {
    type RuntimeCall = RuntimeCall;
    type DerivedAccountPolicy = hashed_auth::HashedDerivedPolicy;
    type SafeDerivationWeight = SafeDerivationWeight;
    type PalletsOrigin = OriginCaller;
    #[cfg(not(test))]
    type WeightInfo = pallet_utility::weights::SubstrateWeight<Runtime>;
    #[cfg(test)]
    type WeightInfo = mldsa_test_weights::Utility;
}

parameter_types! {
    pub const DisallowPermissionlessEnterDuration: BlockNumber = 0;
    pub const DisallowPermissionlessExtendDuration: BlockNumber = 0;

    pub const RootEnterDuration: BlockNumber = DAYS; // 24 hours

    pub const RootExtendDuration: BlockNumber = 12 * HOURS; // 12 hours

    pub const DisallowPermissionlessEntering: Option<Balance> = None;
    pub const DisallowPermissionlessExtending: Option<Balance> = None;
    pub const DisallowPermissionlessRelease: Option<BlockNumber> = None;
}

pub struct SafeModeWhitelistedCalls;
impl Contains<RuntimeCall> for SafeModeWhitelistedCalls {
    fn contains(call: &RuntimeCall) -> bool {
        matches!(
            call,
            RuntimeCall::Sudo(_)
                | RuntimeCall::Multisig(_)
                | RuntimeCall::System(_)
                | RuntimeCall::SafeMode(_)
                | RuntimeCall::Timestamp(_)
                | RuntimeCall::SubtensorModule(
                    pallet_subtensor::Call::set_weights { .. }
                        | pallet_subtensor::Call::serve_axon { .. }
                )
                | RuntimeCall::Commitments(pallet_commitments::Call::set_commitment { .. })
                // SM-1: every Seats call (block production and finality: the mandatory
                // note_finality inherent, check-ins, equivocation reports; and P-1, the genesis
                // validator giving up its guaranteed seat), the shield-key inherent and drand
                // pulses. A filtered mandatory inherent would stop the chain.
                | RuntimeCall::Seats(_)
                | RuntimeCall::MevShield(pallet_shield::Call::announce_next_key { .. })
                | RuntimeCall::Drand(pallet_drand::Call::write_pulse { .. })
        )
    }
}

impl pallet_safe_mode::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type Currency = Balances;
    type RuntimeHoldReason = RuntimeHoldReason;
    type WhitelistedCalls = SafeModeWhitelistedCalls;
    type EnterDuration = DisallowPermissionlessEnterDuration;
    type ExtendDuration = DisallowPermissionlessExtendDuration;
    type EnterDepositAmount = DisallowPermissionlessEntering;
    type ExtendDepositAmount = DisallowPermissionlessExtending;
    type ForceEnterOrigin = EnsureRootWithSuccess<AccountId, RootEnterDuration>;
    type ForceExtendOrigin = EnsureRootWithSuccess<AccountId, RootExtendDuration>;
    type ForceExitOrigin = EnsureRoot<AccountId>;
    type ForceDepositOrigin = EnsureRoot<AccountId>;
    type Notify = ();
    type ReleaseDelay = DisallowPermissionlessRelease;
    type WeightInfo = pallet_safe_mode::weights::SubstrateWeight<Runtime>;
}

// Existential deposit.
pub const EXISTENTIAL_DEPOSIT: u64 = 500;
parameter_types! {
    pub const ExistentialDeposit: TaoBalance = TaoBalance::new(500);
}

impl pallet_balances::Config for Runtime {
    type MaxLocks = ConstU32<50>;
    type MaxReserves = ConstU32<50>;
    type ReserveIdentifier = [u8; 8];
    // The type for recording an account's balance.
    type Balance = Balance;
    // The ubiquitous event type.
    type RuntimeEvent = RuntimeEvent;
    type DustRemoval = pallet_subtensor::SubtensorDustRemoval<Runtime>;
    type ExistentialDeposit = ExistentialDeposit;
    type AccountStore = System;
    type WeightInfo = pallet_balances::weights::SubstrateWeight<Runtime>;

    type RuntimeHoldReason = RuntimeHoldReason;
    type RuntimeFreezeReason = RuntimeFreezeReason;
    type FreezeIdentifier = RuntimeFreezeReason;
    type MaxFreezes = ConstU32<50>;
    type DoneSlashHandler = ();
}

impl pallet_alpha_assets::Config for Runtime {}

/// The block author is the owner of the seat in this block's Silt pre-digest.
pub struct SeatAuthor;
impl AuthorshipInfo<AccountId32> for SeatAuthor {
    fn author() -> Option<AccountId32> {
        Seats::author_account()
    }
}

impl AuthorshipInfo<AccountId32> for Runtime {
    fn author() -> Option<AccountId32> {
        SeatAuthor::author()
    }
}

parameter_types! {
    pub const OperationalFeeMultiplier: u8 = 5;
    pub FeeMultiplier: Multiplier = Multiplier::one();
}

impl pallet_transaction_payment::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    // Silt: fees are SILT only (DESIGN.md, Dec 8); a payer short of SILT cannot pay.
    type OnChargeTransaction = SubtensorTxFeeHandler<
        Balances,
        TransactionFeeHandler<Runtime, pallet_silt_seats::RewardSink<Runtime>>,
    >;
    // Convert dispatch weight to a chargeable fee.
    type WeightToFee = subtensor_transaction_fee::LinearWeightToFee;
    type OperationalFeeMultiplier = OperationalFeeMultiplier;
    // rc13: half a rao per byte up to 16,384 bytes, 25 rao per byte above.
    type LengthToFee = subtensor_transaction_fee::TieredLengthToFee;
    type FeeMultiplierUpdate = ConstFeeMultiplier<FeeMultiplier>;
    type WeightInfo = pallet_transaction_payment::weights::SubstrateWeight<Runtime>;
}

impl pallet_sudo::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type RuntimeCall = RuntimeCall;

    type WeightInfo = pallet_sudo::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
    // According to multisig pallet, key and value size be computed as follows:
    // value size is `4 + sizeof((BlockNumber, Balance, AccountId))` bytes
    // key size is `32 + sizeof(AccountId)` bytes.
    // For our case, One storage item; key size is 32+32=64 bytes; value is size 4+4+8+32 bytes = 48 bytes.
    pub const DepositBase: Balance = deposit(1, 112);
    // Additional storage item size of 32 bytes.
    pub const DepositFactor: Balance = deposit(0, 32);
    pub const MaxSignatories: u32 = subtensor_hashed::safe::MAX_MULTISIG_SIGNATORIES;
}

impl pallet_multisig::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type RuntimeCall = RuntimeCall;
    type Currency = Balances;
    type DepositBase = DepositBase;
    type DepositFactor = DepositFactor;
    type MaxSignatories = MaxSignatories;
    type WeightInfo = pallet_multisig::weights::SubstrateWeight<Runtime>;
    type BlockNumberProvider = System;
    type SafeDerivationWeight = SafeDerivationWeight;
}

/// Weight for bounded off-curve composite account derivation.
pub struct SafeDerivationWeight;
impl Get<Weight> for SafeDerivationWeight {
    fn get() -> Weight {
        #[cfg(test)]
        {
            hashed_auth::TestVerificationWeight::get()
        }
        #[cfg(not(test))]
        {
            Weight::from_parts(298_264_000, 0)
        }
    }
}

// Proxy Pallet config
parameter_types! {
    // One storage item; key size sizeof(AccountId) = 32, value sizeof(Balance) = 8; 40 total
    pub const ProxyDepositBase: Balance = deposit(1, 40);
    // Adding 32 bytes + sizeof(ProxyType) = 32 + 1
    pub const ProxyDepositFactor: Balance = deposit(0, 33);
    pub const MaxProxies: u32 = 20; // max num proxies per acct
    pub const MaxPending: u32 = 15 * 5; // max blocks pending ~15min
    // 16 bytes
    pub const AnnouncementDepositBase: Balance =  deposit(1, 16);
    // 68 bytes per announcement
    pub const AnnouncementDepositFactor: Balance = deposit(0, 68);
}

impl pallet_proxy::Config for Runtime {
    type RuntimeCall = RuntimeCall;
    type Currency = Balances;
    type AccountPolicy = hashed_auth::HashedProxyPolicy;
    type SafeDerivationWeight = SafeDerivationWeight;
    type ProxyType = ProxyType;
    type ProxyDepositBase = ProxyDepositBase;
    type ProxyDepositFactor = ProxyDepositFactor;
    type MaxProxies = MaxProxies;
    #[cfg(not(test))]
    type WeightInfo = pallet_proxy::weights::SubstrateWeight<Runtime>;
    #[cfg(test)]
    type WeightInfo = mldsa_test_weights::Proxy;
    type MaxPending = MaxPending;
    type CallHasher = BlakeTwo256;
    type AnnouncementDepositBase = AnnouncementDepositBase;
    type AnnouncementDepositFactor = AnnouncementDepositFactor;
    type BlockNumberProvider = System;
}

pub struct Proxier;
impl ProxyInterface<AccountId> for Proxier {
    fn has_delegator_proxies(delegator: &AccountId) -> bool {
        !pallet_proxy::Proxies::<Runtime>::get(delegator)
            .0
            .is_empty()
    }
}

pub struct CommitmentsI;

impl CommitmentsInterface<AccountId> for CommitmentsI {
    fn purge_neuron(netuid: NetUid, account: &AccountId) {
        pallet_commitments::Pallet::<Runtime>::purge_neuron(netuid, account);
        pallet_commitments::Pallet::<Runtime>::purge_channel_neuron(netuid, account);
    }

    fn swap_neuron(netuid: NetUid, old_hotkey: &AccountId, new_hotkey: &AccountId) {
        pallet_commitments::Pallet::<Runtime>::swap_neuron(netuid, old_hotkey, new_hotkey);
    }
}

parameter_types! {
    pub MaximumSchedulerWeight: Weight = Perbill::from_percent(80) *
        BlockWeights::get().max_block;
    pub const MaxScheduledPerBlock: u32 = 50;
    pub const NoPreimagePostponement: Option<u32> = Some(10);
}

/// Used the compare the privilege of an origin inside the scheduler.
pub struct OriginPrivilegeCmp;

impl PrivilegeCmp<OriginCaller> for OriginPrivilegeCmp {
    fn cmp_privilege(left: &OriginCaller, right: &OriginCaller) -> Option<Ordering> {
        if left == right {
            return Some(Ordering::Equal);
        }

        match (left, right) {
            // Root is greater than anything.
            (OriginCaller::system(frame_system::RawOrigin::Root), _) => Some(Ordering::Greater),
            // For every other origin we don't care, as they are not used for `ScheduleOrigin`.
            _ => None,
        }
    }
}

impl pallet_scheduler::Config for Runtime {
    type RuntimeOrigin = RuntimeOrigin;
    type RuntimeEvent = RuntimeEvent;
    type PalletsOrigin = OriginCaller;
    type RuntimeCall = RuntimeCall;
    type MaximumWeight = MaximumSchedulerWeight;
    type ScheduleOrigin = EnsureRoot<AccountId>;
    type MaxScheduledPerBlock = MaxScheduledPerBlock;
    type WeightInfo = pallet_scheduler::weights::SubstrateWeight<Runtime>;
    type OriginPrivilegeCmp = OriginPrivilegeCmp;
    type Preimages = Preimage;
    type BlockNumberProvider = System;
}

parameter_types! {
    pub const PreimageMaxSize: u32 = 4096 * 1024;
    pub const PreimageBaseDeposit: Balance = deposit(2, 64);
    pub const PreimageByteDeposit: Balance = deposit(0, 1);
    pub const PreimageHoldReason: RuntimeHoldReason =
        RuntimeHoldReason::Preimage(pallet_preimage::HoldReason::Preimage);
}

impl pallet_preimage::Config for Runtime {
    type WeightInfo = pallet_preimage::weights::SubstrateWeight<Runtime>;
    type RuntimeEvent = RuntimeEvent;
    type Currency = Balances;
    type ManagerOrigin = EnsureRoot<AccountId>;
    type Consideration = HoldConsideration<
        AccountId,
        Balances,
        PreimageHoldReason,
        LinearStoragePrice<PreimageBaseDeposit, PreimageByteDeposit, Balance>,
    >;
}

parameter_types! {
    pub const MaxCommitFieldsInner: u32 = 3;
    pub const CommitmentInitialDeposit: Balance = TaoBalance::ZERO; // Free
    pub const CommitmentFieldDeposit: Balance = TaoBalance::ZERO; // Free
}

#[subtensor_macros::freeze_struct("7c76bd954afbb54e")]
#[derive(Clone, Eq, PartialEq, Encode, Decode, TypeInfo)]
pub struct MaxCommitFields;
impl Get<u32> for MaxCommitFields {
    fn get() -> u32 {
        MaxCommitFieldsInner::get()
    }
}

#[subtensor_macros::freeze_struct("c39297f5eb97ee82")]
pub struct AllowCommitments;
impl CanCommit<AccountId> for AllowCommitments {
    type Error = pallet_subtensor::Error<Runtime>;

    #[cfg(not(feature = "runtime-benchmarks"))]
    fn validate(netuid: NetUid, address: &AccountId) -> Result<(), Self::Error> {
        if !SubtensorModule::if_subnet_exist(netuid) {
            return Err(pallet_subtensor::Error::<Runtime>::SubnetNotExists);
        }
        if !SubtensorModule::is_hotkey_registered_on_network(netuid, address) {
            return Err(pallet_subtensor::Error::<Runtime>::HotKeyNotRegisteredInSubNet);
        }
        Ok(())
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn validate(_: NetUid, _: &AccountId) -> Result<(), Self::Error> {
        Ok(())
    }

    fn validation_weight() -> frame_support::weights::Weight {
        #[cfg(not(feature = "runtime-benchmarks"))]
        {
            <Runtime as frame_system::Config>::DbWeight::get().reads(2)
        }

        #[cfg(feature = "runtime-benchmarks")]
        {
            frame_support::weights::Weight::zero()
        }
    }
}

/// Sealed transactions are not part of Silt (rc13 M1, SH-1; `npos::sealed`): the proposer is
/// never handed a shielded transaction, so nothing is ever unshielded.
pub fn decode_shielded_tx(uxt: UncheckedExtrinsic) -> Option<ShieldedTransaction> {
    let _ = uxt;
    None
}

/// L2-1: a shielded transaction's content, only if it is a signed extrinsic
/// ([`hashed_extrinsic::is_signed`]).
pub fn unshield_signed_tx(
    dec_key_bytes: Vec<u8>,
    shielded_tx: ShieldedTransaction,
) -> Option<UncheckedExtrinsic> {
    MevShield::try_unshield_tx::<Block>(dec_key_bytes, shielded_tx)
        .filter(hashed_extrinsic::is_signed)
}

pub struct ResetBondsOnCommit;
impl OnMetadataCommitment<AccountId> for ResetBondsOnCommit {
    #[cfg(not(feature = "runtime-benchmarks"))]
    fn on_metadata_commitment(netuid: NetUid, address: &AccountId) {
        // Reset bonds for each mechanism of this subnet
        let mechanism_count = SubtensorModule::get_current_mechanism_count(netuid);
        for mecid in 0..<u8 as From<MechId>>::from(mechanism_count) {
            let netuid_index = SubtensorModule::get_mechanism_storage_index(netuid, mecid.into());
            let _ = SubtensorModule::do_reset_bonds(netuid_index, address);
        }
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn on_metadata_commitment(_: NetUid, _: &AccountId) {}
}

pub struct GetCommitmentsStruct;
impl GetCommitments<AccountId> for GetCommitmentsStruct {
    fn get_commitments(netuid: NetUid) -> Vec<(AccountId, Vec<u8>)> {
        pallet_commitments::Pallet::<Runtime>::get_commitments(netuid)
    }
}

impl pallet_commitments::Config for Runtime {
    type Currency = Balances;
    type WeightInfo = pallet_commitments::weights::SubstrateWeight<Runtime>;

    type CanCommit = AllowCommitments;
    // L2-3: no bonds reset on commit. A free set_commitment with ResetBondsFlag would
    // rewrite every bonds row of the subnet outside its declared weight.
    type OnMetadataCommitment = ();

    type MaxFields = MaxCommitFields;
    type InitialDeposit = CommitmentInitialDeposit;
    type FieldDeposit = CommitmentFieldDeposit;
    type TempoInterface = TempoInterface;
    type CommitBurn = SubtensorModule;
}

pub struct TempoInterface;
impl pallet_commitments::GetTempoInterface for TempoInterface {
    fn get_epoch_index(netuid: NetUid, cur_block: u64) -> u64 {
        SubtensorModule::get_epoch_index(netuid, cur_block)
    }
}

impl pallet_commitments::GetTempoInterface for Runtime {
    fn get_epoch_index(netuid: NetUid, cur_block: u64) -> u64 {
        SubtensorModule::get_epoch_index(netuid, cur_block)
    }
}

/// Silt: 72 minutes (360 blocks at 12 s, 1_440 at 3 s).
pub const INITIAL_SUBNET_TEMPO: u16 = prod_or_fast!(72 * MINUTES as u16, 10);

/// 30 days.
pub const INITIAL_CHILDKEY_TAKE_RATELIMIT: u64 = prod_or_fast!(30 * DAYS as u64, 5);

// Silt (rc11, Lee Dec 11): subnet registration limits. Fixed runtime constants, not storage;
// no sudo or admin call changes them. Only the TEST-ONLY `test-fast-limits` build (throwaway
// local stress chains, spec_name "silt-test-fast-limits") lowers them.
#[cfg(not(feature = "test-fast-limits"))]
parameter_types! {
    /// One subnet registration per 28,800 blocks, network-wide.
    pub const SubtensorNetworkRegistrationCooldown: u64 = pallet_subtensor::NETWORK_REGISTRATION_COOLDOWN;
    /// The registration burn starts at twice the last burn and falls linearly by the last
    /// burn every 201,600 blocks: back to the last price paid after 201,600 blocks (7 days),
    /// and to the 1 SILT floor after at most 403,200 (14 days).
    pub const SubtensorNetworkBurnDecayInterval: u64 = pallet_subtensor::NETWORK_BURN_DECAY_BLOCKS;
}
#[cfg(feature = "test-fast-limits")]
parameter_types! {
    pub const SubtensorNetworkRegistrationCooldown: u64 = 20;
    pub const SubtensorNetworkBurnDecayInterval: u64 = 100;
}

// Configure the pallet subtensor.
parameter_types! {
    pub const SubtensorInitialRho: u16 = 10;
    pub const SubtensorInitialAlphaSigmoidSteepness: i16 = 1000;
    pub const SubtensorInitialKappa: u16 = 32_767; // 0.5 = 65535/2
    // At the hard limit (npos::MAX_UIDS_PER_SUBNET).
    pub const SubtensorInitialMaxAllowedUids: u16 = 256;
    pub const SubtensorInitialIssuance: TaoBalance = TaoBalance::ZERO;
    pub const SubtensorInitialMinAllowedWeights: u16 = 1024;
    pub const SubtensorInitialEmissionValue: u16 = 0;
    pub const SubtensorInitialValidatorPruneLen: u64 = 1;
    pub const SubtensorInitialScalingLawPower: u16 = 50; // 0.5
    pub const SubtensorInitialMaxAllowedValidators: u16 = 128;
    pub const SubtensorInitialTempo: u16 = INITIAL_SUBNET_TEMPO;
    pub const SubtensorInitialDifficulty: u64 = 10_000_000;
    pub const SubtensorInitialAdjustmentInterval: u16 = 20 * MINUTES as u16; // 20 minutes
    pub const SubtensorInitialAdjustmentAlpha: u64 = 0; // no weight to previous value.
    pub const SubtensorInitialTargetRegistrationsPerInterval: u16 = 2;
    pub const SubtensorInitialImmunityPeriod: u16 = 4 * 4096; // ~13.65 hours (4_096 blocks at 12 s)
    pub const SubtensorInitialActivityCutoff: u16 = 4 * 5000; // ~16.7 hours (5_000 blocks at 12 s)
    pub const SubtensorInitialMaxRegistrationsPerBlock: u16 = 1;
    pub const SubtensorInitialPruningScore : u16 = u16::MAX;
    pub const SubtensorInitialBondsMovingAverage: u64 = 900_000;
    pub const SubtensorInitialBondsPenalty: u16 = u16::MAX;
    pub const SubtensorInitialBondsResetOn: bool = false;
    pub const SubtensorInitialDefaultTake: u16 = 11_796; // 18% honest number.
    pub const SubtensorInitialMinDelegateTake: u16 = 0; // Allow 0% delegate take
    pub const SubtensorInitialDefaultChildKeyTake: u16 = 0; // Allow 0% childkey take
    pub const SubtensorInitialMinChildKeyTake: u16 = 0; // 0 %
    pub const SubtensorInitialMaxChildKeyTake: u16 = 11_796; // 18 %
    pub const SubtensorInitialWeightsVersionKey: u64 = 0;
    pub const SubtensorInitialMinDifficulty: u64 = 10_000_000;
    pub const SubtensorInitialMaxDifficulty: u64 = u64::MAX / 4;
    pub const SubtensorInitialServingRateLimit: u64 = 10 * MINUTES as u64; // 10 minutes
    pub const SubtensorInitialBurn: TaoBalance = TaoBalance::new(100_000_000); // 0.1 tao
    pub const SubtensorInitialMinBurn: TaoBalance = TaoBalance::new(500_000); // 500k RAO
    pub const SubtensorInitialMinStake: TaoBalance = TaoBalance::new(2_000_000); // 0.002 tao
    pub const SubtensorInitialMinTransfer: TaoBalance = TaoBalance::new(100_000); // 0.0001 tao
    pub const SubtensorInitialMaxBurn: TaoBalance = TaoBalance::new(100_000_000_000); // 100 tao
    pub const MinBurnUpperBound: TaoBalance = TaoBalance::new(1_000_000_000); // 1 TAO
    pub const MaxBurnLowerBound: TaoBalance = TaoBalance::new(100_000_000); // 0.1 TAO
    pub const SubtensorMinTempo: u16 = pallet_subtensor::MIN_TEMPO;
    pub const SubtensorMaxTempo: u16 = pallet_subtensor::MAX_TEMPO;
    pub const SubtensorMinActivityCutoffFactorMilli: u32 =
        pallet_subtensor::MIN_ACTIVITY_CUTOFF_FACTOR_MILLI;
    pub const SubtensorMaxActivityCutoffFactorMilli: u32 =
        pallet_subtensor::MAX_ACTIVITY_CUTOFF_FACTOR_MILLI;
    pub const SubtensorInitialTxRateLimit: u64 = 4 * 1000; // ~3.3 hours (1_000 blocks at 12 s)
    pub const SubtensorInitialTxDelegateTakeRateLimit: u64 = 30 * DAYS as u64; // 30 days
    pub const SubtensorInitialTxChildKeyTakeRateLimit: u64 = INITIAL_CHILDKEY_TAKE_RATELIMIT;
    pub const SubtensorInitialRAORecycledForRegistration: TaoBalance = TaoBalance::ZERO; // 0 rao
    pub const SubtensorInitialRequiredStakePercentage: u64 = 1; // 1 percent of total stake
    pub const SubtensorInitialMinAllowedUids: u16 = 64;
    pub const SubtensorInitialSubnetOwnerCut: u16 = 11_796; // 18 percent
    pub const SubtensorInitialKeySwapCost: TaoBalance = TaoBalance::new(100_000_000); // 0.1 TAO
    pub const InitialAlphaHigh: u16 = 58982; // Represents 0.9 as per the production default
    pub const InitialAlphaLow: u16 = 45875; // Represents 0.7 as per the production default
    pub const InitialLiquidAlphaOn: bool = false; // Default value for LiquidAlphaOn
    pub const InitialYuma3On: bool = false; // Default value for Yuma3On
    pub const InitialColdkeySwapAnnouncementDelay: BlockNumber = prod_or_fast!(5 * DAYS, 50); // 5 days
    pub const InitialColdkeySwapReannouncementDelay: BlockNumber = prod_or_fast!(DAYS, 10); // 1 day
    // 0 days
    pub const InitialStartCallDelay: u64 = 0;
    pub const SubtensorInitialKeySwapOnSubnetCost: TaoBalance = TaoBalance::new(1_000_000); // 0.001 TAO
    pub const HotkeySwapOnSubnetInterval : BlockNumber = prod_or_fast!(DAYS, 1); // 1 day
    pub const MaxImmuneUidsPercentage: Percent = Percent::from_percent(80);
    pub const SubtensorPalletId: PalletId = PalletId(*b"subtensr");
    pub const BurnAccountId: PalletId = PalletId(*b"burntnsr");
    // rc14: 1, the hard limit (npos::MAX_EPOCHS_PER_BLOCK); fast test chains keep 32.
    pub const SubtensorMaxEpochsPerBlock: u8 = prod_or_fast!(1, 32);
}

/// NPoS validators (Lee, Dec 11): may set a chain identity without a registered hotkey. Being
/// in `pallet_staking::Validators` needs the validator self-bond; nominators are not in it.
pub struct NposValidators;
impl frame_support::traits::Contains<AccountId> for NposValidators {
    fn contains(who: &AccountId) -> bool {
        pallet_staking::Validators::<Runtime>::contains_key(who)
    }
}

impl pallet_subtensor::Config for Runtime {
    type HotkeyOwnerPolicy = hashed_owner::HashedHotkeyOwnerPolicy;
    type RuntimeCall = RuntimeCall;
    type SudoRuntimeCall = RuntimeCall;
    type Currency = Balances;
    type Scheduler = Scheduler;
    type InitialRho = SubtensorInitialRho;
    type InitialAlphaSigmoidSteepness = SubtensorInitialAlphaSigmoidSteepness;
    type InitialKappa = SubtensorInitialKappa;
    type InitialMinAllowedUids = SubtensorInitialMinAllowedUids;
    type InitialMaxAllowedUids = SubtensorInitialMaxAllowedUids;
    type InitialBondsMovingAverage = SubtensorInitialBondsMovingAverage;
    type InitialBondsPenalty = SubtensorInitialBondsPenalty;
    type InitialBondsResetOn = SubtensorInitialBondsResetOn;
    type InitialIssuance = SubtensorInitialIssuance;
    type InitialMinAllowedWeights = SubtensorInitialMinAllowedWeights;
    type InitialEmissionValue = SubtensorInitialEmissionValue;
    type InitialValidatorPruneLen = SubtensorInitialValidatorPruneLen;
    type InitialScalingLawPower = SubtensorInitialScalingLawPower;
    type InitialTempo = SubtensorInitialTempo;
    type InitialDifficulty = SubtensorInitialDifficulty;
    type InitialAdjustmentInterval = SubtensorInitialAdjustmentInterval;
    type InitialAdjustmentAlpha = SubtensorInitialAdjustmentAlpha;
    type InitialTargetRegistrationsPerInterval = SubtensorInitialTargetRegistrationsPerInterval;
    type InitialImmunityPeriod = SubtensorInitialImmunityPeriod;
    type InitialActivityCutoff = SubtensorInitialActivityCutoff;
    type InitialMaxRegistrationsPerBlock = SubtensorInitialMaxRegistrationsPerBlock;
    type InitialPruningScore = SubtensorInitialPruningScore;
    type InitialMaxAllowedValidators = SubtensorInitialMaxAllowedValidators;
    type InitialDefaultDelegateTake = SubtensorInitialDefaultTake;
    type InitialDefaultChildKeyTake = SubtensorInitialDefaultChildKeyTake;
    type InitialMinDelegateTake = SubtensorInitialMinDelegateTake;
    type InitialMinChildKeyTake = SubtensorInitialMinChildKeyTake;
    type InitialWeightsVersionKey = SubtensorInitialWeightsVersionKey;
    type InitialMaxDifficulty = SubtensorInitialMaxDifficulty;
    type InitialMinDifficulty = SubtensorInitialMinDifficulty;
    type InitialServingRateLimit = SubtensorInitialServingRateLimit;
    type InitialBurn = SubtensorInitialBurn;
    type InitialMaxBurn = SubtensorInitialMaxBurn;
    type InitialMinBurn = SubtensorInitialMinBurn;
    type InitialMinStake = SubtensorInitialMinStake;
    type InitialMinTransfer = SubtensorInitialMinTransfer;
    type MinBurnUpperBound = MinBurnUpperBound;
    type MaxBurnLowerBound = MaxBurnLowerBound;
    type MinTempo = SubtensorMinTempo;
    type MaxTempo = SubtensorMaxTempo;
    type MinActivityCutoffFactorMilli = SubtensorMinActivityCutoffFactorMilli;
    type MaxActivityCutoffFactorMilli = SubtensorMaxActivityCutoffFactorMilli;
    type InitialTxRateLimit = SubtensorInitialTxRateLimit;
    type InitialTxDelegateTakeRateLimit = SubtensorInitialTxDelegateTakeRateLimit;
    type InitialTxChildKeyTakeRateLimit = SubtensorInitialTxChildKeyTakeRateLimit;
    type InitialMaxChildKeyTake = SubtensorInitialMaxChildKeyTake;
    type InitialRAORecycledForRegistration = SubtensorInitialRAORecycledForRegistration;
    type NetworkBurnDecayInterval = SubtensorNetworkBurnDecayInterval;
    type NetworkRegistrationCooldown = SubtensorNetworkRegistrationCooldown;
    type InitialSubnetOwnerCut = SubtensorInitialSubnetOwnerCut;
    type KeySwapCost = SubtensorInitialKeySwapCost;
    type AlphaHigh = InitialAlphaHigh;
    type AlphaLow = InitialAlphaLow;
    type LiquidAlphaOn = InitialLiquidAlphaOn;
    type Yuma3On = InitialYuma3On;
    type Preimages = Preimage;
    type InitialColdkeySwapAnnouncementDelay = InitialColdkeySwapAnnouncementDelay;
    type InitialColdkeySwapReannouncementDelay = InitialColdkeySwapReannouncementDelay;
    type InitialStartCallDelay = InitialStartCallDelay;
    // Silt (Dec 10): no `PriceOracle`. Nothing in the protocol reads the alpha price; the
    // order book's last trade price is display-only (silt/DESIGN.md, silt/AUTOBUY-REMOVAL.md).
    // Silt: SILT emission never goes to subnets. Each block's subsidy goes to the seat
    // reward pot, split equally among the seats seen in the epoch (PHASE3.md section 8).
    type SiltEmissionSink = pallet_silt_seats::RewardSink<Runtime>;
    type KeySwapOnSubnetCost = SubtensorInitialKeySwapOnSubnetCost;
    type HotkeySwapOnSubnetInterval = HotkeySwapOnSubnetInterval;
    type ProxyInterface = Proxier;
    type GetCommitments = GetCommitmentsStruct;
    type MaxImmuneUidsPercentage = MaxImmuneUidsPercentage;
    type CommitmentsInterface = CommitmentsI;
    type AlphaAssets = AlphaAssets;
    type AuthorshipProvider = SeatAuthor;
    type SubtensorPalletId = SubtensorPalletId;
    type BurnAccountId = BurnAccountId;
    type InitialMaxEpochsPerBlock = SubtensorMaxEpochsPerBlock;
    type IdentityEligible = NposValidators;
    type WeightInfo = pallet_subtensor::weights::SubstrateWeight<Runtime>;
    type LegacyAlphaCompatibility = ConstBool<false>;
    // rc13 (C1-3): automatic ownership change by conviction is not part of Silt.
    type ConvictionOwnershipChange = ConstBool<false>;
    // rc13 (C2-2): Yuma timelocked commits need a validator permit; 2 unrevealed per hotkey.
    type TimelockedCommitsNeedPermit = ConstBool<true>;
    type InitialMaxTimelockedCommitsPerHotkey = ConstU8<2>;
}

// Silt: phase-2 `pallet_subtensor_swap` (Swap, index 28) removed with the pools.

// Silt: phase-2 native order book (one alpha/SILT market per subnet, after Stellar's SDEX).
parameter_types! {
    /// The most resting offers one order-book call may cross; the fills stand and the
    /// remainder rests or is refunded.
    pub const OrderBookMaxCrossingsPerCall: u32 = 32;
    /// The most open offers per account.
    pub const OrderBookMaxOffersPerAccount: u32 = 64;
    /// The smallest offer: 0.001 SILT (buy) or 0.001 alpha (sell).
    pub const OrderBookMinOfferAmount: u64 = 1_000_000;
    /// Refundable deposit per open offer: 0.01 SILT.
    pub const OrderBookOfferDeposit: Balance = TaoBalance::new(10_000_000);
    // Silt (Dec 10): the TWAP checkpoint parameters are removed with the TWAP.
}

impl pallet_silt_orderbook::Config for Runtime {
    type RuntimeHoldReason = RuntimeHoldReason;
    type Currency = Balances;
    type AlphaLedger = SubtensorModule;
    type MaxCrossingsPerCall = OrderBookMaxCrossingsPerCall;
    type MaxOffersPerAccount = OrderBookMaxOffersPerAccount;
    type MinOfferAmount = OrderBookMinOfferAmount;
    type OfferDeposit = OrderBookOfferDeposit;
    type WeightInfo = pallet_silt_orderbook::weights::SubstrateWeight<Runtime>;
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = OrderBookBenchmarkHelper;
}

#[cfg(feature = "runtime-benchmarks")]
pub struct OrderBookBenchmarkHelper;

#[cfg(feature = "runtime-benchmarks")]
impl pallet_silt_orderbook::BenchmarkHelper<AccountId> for OrderBookBenchmarkHelper {
    fn setup_market(netuid: NetUid) {
        pallet_subtensor::NetworksAdded::<Runtime>::insert(netuid, true);
        pallet_subtensor::SubtokenEnabled::<Runtime>::insert(netuid, true);
    }
    fn fund_alpha(who: &AccountId, netuid: NetUid, amount: AlphaBalance) {
        SubtensorModule::increase_free_alpha(who, netuid, amount);
    }
    fn register_hotkey(hotkey: &AccountId, coldkey: &AccountId) {
        pallet_subtensor::Owner::<Runtime>::insert(hotkey, coldkey);
    }
}

use crate::sudo_wrapper::SudoTransactionExtension;
use crate::transaction_payment_wrapper::ChargeTransactionPaymentWrapper;

impl pallet_admin_utils::RegistrationDepositInterface for WalletRegistrationDeposit {
    fn set(value: TaoBalance) {
        pallet_hashed_accounts::HashedAccountRegistrationDeposit::<Runtime>::put(value);
    }
}

impl pallet_admin_utils::Config for Runtime {
    type Balance = Balance;
    type WeightInfo = pallet_admin_utils::weights::SubstrateWeight<Runtime>;
    type RegistrationDeposit = WalletRegistrationDeposit;
}

pub const NORMAL_DISPATCH_BASE_PRIORITY: TransactionPriority = 1;
pub const OPERATIONAL_DISPATCH_PRIORITY: TransactionPriority = 10_000_000_000;

// Silt: Frontier/EVM configuration (EVM, Ethereum, EVMChainId, BaseFee) removed.

fn contracts_schedule<T: pallet_contracts::Config>() -> pallet_contracts::Schedule<T> {
    pallet_contracts::Schedule {
        limits: pallet_contracts::Limits {
            runtime_memory: 1024 * 1024 * 1024,
            validator_runtime_memory: 1024 * 1024 * 1024 * 2,
            ..Default::default()
        },
        ..Default::default()
    }
}

const CONTRACT_STORAGE_KEY_PERCENT: u64 = 15;
const CONTRACT_STORAGE_BYTE_PERCENT: u64 = 6;

/// Contracts deposits charged at 15% of the existential deposit per key, 6% per byte.
pub const fn contract_deposit(items: u32, bytes: u32) -> Balance {
    let key_fee = EXISTENTIAL_DEPOSIT.saturating_mul(CONTRACT_STORAGE_KEY_PERCENT) / 100;
    let byte_fee = EXISTENTIAL_DEPOSIT.saturating_mul(CONTRACT_STORAGE_BYTE_PERCENT) / 100;

    TaoBalance::new(
        (items as u64)
            .saturating_mul(key_fee)
            .saturating_add((bytes as u64).saturating_mul(byte_fee)),
    )
}

parameter_types! {
    pub const ContractDepositPerItem: Balance = contract_deposit(1, 0);
    pub const ContractDepositPerByte: Balance = contract_deposit(0, 1);
    pub const ContractDefaultDepositLimit: Balance = contract_deposit(1024, 1024 * 1024);
    pub ContractsSchedule: pallet_contracts::Schedule<Runtime> = contracts_schedule::<Runtime>();
    pub const CodeHashLockupDepositPercent: Perbill = Perbill::from_percent(30);
    pub const ContractMaxDelegateDependencies: u32 = 32;
}

pub struct ContractCallFilter;

/// Whitelist dispatchables that are allowed to be called from contracts
impl Contains<RuntimeCall> for ContractCallFilter {
    fn contains(call: &RuntimeCall) -> bool {
        match call {
            RuntimeCall::Proxy(inner) => matches!(inner, pallet_proxy::Call::proxy { .. }),
            // Since the proxy origin-filter inheritance fix (release 453), calls
            // dispatched *inside* Proxy::proxy must also pass this filter. A
            // contract holding an explicit user proxy delegation could
            // previously execute transfer_stake on the user's behalf; allow
            // that inner call again. Security is unchanged: the transfer still
            // requires the user to have registered the contract as a proxy,
            // and the inherited-filter fix keeps every other call blocked.
            RuntimeCall::SubtensorModule(inner) => {
                matches!(inner, pallet_subtensor::Call::transfer_stake { .. })
            }
            _ => false,
        }
    }
}

/// CT-1: Root only, a second barrier behind `npos::not_part_of_silt`. The sudo key would pay
/// the contract's storage deposit. Sudo and upgrades both end at day 90.
pub struct EnsureRootAsSudoKey;
impl frame_support::traits::EnsureOrigin<RuntimeOrigin> for EnsureRootAsSudoKey {
    type Success = AccountId;

    fn try_origin(o: RuntimeOrigin) -> Result<AccountId, RuntimeOrigin> {
        let raw: Result<frame_system::RawOrigin<AccountId>, RuntimeOrigin> = o.clone().into();
        match raw {
            Ok(frame_system::RawOrigin::Root) => pallet_sudo::Key::<Runtime>::get().ok_or(o),
            _ => Err(o),
        }
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn try_successful_origin() -> Result<RuntimeOrigin, ()> {
        Ok(RuntimeOrigin::root())
    }
}

impl pallet_contracts::Config for Runtime {
    type Time = Timestamp;
    type Randomness = RandomnessCollectiveFlip;
    type Currency = Balances;
    type RuntimeEvent = RuntimeEvent;
    type RuntimeCall = RuntimeCall;
    type CallFilter = ContractCallFilter;
    type DepositPerItem = ContractDepositPerItem;
    type DepositPerByte = ContractDepositPerByte;
    type DefaultDepositLimit = ContractDefaultDepositLimit;
    type CallStack = [pallet_contracts::Frame<Self>; 5];
    type WeightPrice = pallet_transaction_payment::Pallet<Self>;
    type WeightInfo = pallet_contracts::weights::SubstrateWeight<Self>;
    type ChainExtension = subtensor_chain_extensions::SubtensorChainExtension<Self>;
    type Schedule = ContractsSchedule;
    type AddressGenerator = pallet_contracts::DefaultAddressGenerator;
    type MaxCodeLen = ConstU32<{ 128 * 1024 }>;
    type MaxStorageKeyLen = ConstU32<128>;
    type UnsafeUnstableInterface = ConstBool<false>;
    type MaxDebugBufferLen = ConstU32<{ 2 * 1024 * 1024 }>;
    type RuntimeHoldReason = RuntimeHoldReason;
    #[cfg(not(feature = "runtime-benchmarks"))]
    type Migrations = ();
    #[cfg(feature = "runtime-benchmarks")]
    type Migrations = pallet_contracts::migration::codegen::BenchMigrations;
    type MaxDelegateDependencies = ContractMaxDelegateDependencies;
    type CodeHashLockupDepositPercent = CodeHashLockupDepositPercent;
    type Debug = ();
    type Environment = ();
    type Xcm = ();
    type MaxTransientStorageSize = ConstU32<{ 1024 * 1024 }>;
    // CT-1: contract upload and instantiation are not part of Silt: their chain-extension
    // getters can do more work than they pay for. Sudo refuses them
    // (`npos::not_part_of_silt`); this origin is a second barrier.
    type UploadOrigin = EnsureRootAsSudoKey;
    type InstantiateOrigin = EnsureRootAsSudoKey;
    type ApiVersion = ();
}

// Create the runtime by composing the FRAME pallets that were previously configured.
construct_runtime!(
    pub struct Runtime
    {
        System: frame_system = 0,
        RandomnessCollectiveFlip: pallet_insecure_randomness_collective_flip = 1,
        Timestamp: pallet_timestamp = 2,
        // Silt: pallet_aura (Aura) was 3
        // Silt: pallet_grandpa (Grandpa) was 4
        Balances: pallet_balances = 5,
        TransactionPayment: pallet_transaction_payment = 6,
        SubtensorModule: pallet_subtensor = 7,
        // pallet_collective::<Instance1> (triumvirate) was 8
        // pallet_membership::<Instance1> (triumvirate members) was 9
        // pallet_membership::<Instance2> (senate members) was 10
        Utility: pallet_utility = 11,
        Sudo: pallet_sudo = 12,
        Multisig: pallet_multisig = 13,
        Preimage: pallet_preimage = 14,
        Scheduler: pallet_scheduler = 15,
        Proxy: pallet_proxy = 16,
        // pallet_registry was 17
        Commitments: pallet_commitments = 18,
        AdminUtils: pallet_admin_utils = 19,
        SafeMode: pallet_safe_mode = 20,

        // Silt: Frontier/EVM removed.
        // pallet_ethereum (Ethereum) was 21
        // pallet_evm (EVM) was 22
        // pallet_evm_chain_id (EVMChainId) was 23
        // pallet_dynamic_fee was 24
        // pallet_base_fee (BaseFee) was 25

        Drand: pallet_drand = 26,
        // Silt: pallet_crowdloan (Crowdloan) was 27
        // Silt: pallet_subtensor_swap (Swap) was 28 (phase 2: no pools)
        Contracts: pallet_contracts = 29,
        MevShield: pallet_shield = 30,
        AlphaAssets: pallet_alpha_assets = 31,
        // Silt: pallet_limit_orders (LimitOrders) was 32
        HashedAccounts: pallet_hashed_accounts = 33,
        // Silt: phase-2 native order book.
        OrderBook: pallet_silt_orderbook = 34,
        // Silt: phase-3 seats (Silt slots and Silt finality).
        Seats: pallet_silt_seats = 35,
        // Silt v2: Polkadot NPoS (silt/NPOS.md). Declaration order matters: Session comes
        // after Seats (a session ends in the block where Seats starts a new epoch) and after
        // Staking (Staking's genesis must exist before Session's genesis asks it for the
        // first validators).
        Staking: pallet_staking = 38,
        Session: pallet_session = 36,
        Historical: pallet_session::historical = 37,
        Offences: pallet_offences = 39,
        // Index 40 was AutoBuy (removed Dec 10, silt/AUTOBUY-REMOVAL.md); never reuse it.
        // rc12 (spec 506): staking's voter list, sorted by stake (silt/NPOS.md deviation 24).
        VoterList: pallet_bags_list::<Instance1> = 41,
    }
);

// The address format for describing accounts.
pub type Address = sp_runtime::MultiAddress<AccountId, ()>;
// Block header type as expected by this runtime.
pub type Header = generic::Header<BlockNumber, BlakeTwo256>;
// Block type as expected by this runtime.
pub type Block = generic::Block<Header, UncheckedExtrinsic>;
// The extensions to the basic transaction logic.
pub type SystemTxExtension = (
    check_nonzero_sender::CheckNonZeroSender<Runtime>,
    frame_system::CheckSpecVersion<Runtime>,
    frame_system::CheckTxVersion<Runtime>,
    frame_system::CheckGenesis<Runtime>,
    check_mortality::CheckMortality<Runtime>,
    check_nonce::CheckNonce<Runtime>,
    frame_system::CheckWeight<Runtime>,
);
pub type CustomTxExtension<const AUTHORIZED: bool = false> = (
    ChargeTransactionPaymentWrapper<Runtime, AUTHORIZED>,
    SudoTransactionExtension<Runtime>,
    pallet_shield::CheckShieldedTxValidity<Runtime>,
    pallet_subtensor::SubtensorTransactionExtension<Runtime>,
    pallet_drand::drand_priority::DrandPriority<Runtime>,
);
pub type TxExtension<const AUTHORIZED: bool = false> = (
    SystemTxExtension,
    CustomTxExtension<AUTHORIZED>,
    frame_metadata_hash_extension::CheckMetadataHash<Runtime>,
);

/// Silt v2: no upstream Bittensor migrations. A v2 chain starts from a fresh genesis in the
/// current storage format, and the upstream entries (alpha v2 conversion, staking-hotkey
/// restore, share-pool reconcile, emission-weight seeding, subnet-state backfill) are guarded
/// only by `HasMigrationRun` stamps a v2 genesis never writes, so the first set_code would
/// have run them against live v2 state. Silt's own migrations run from the pallets' hooks.
///
/// The one Silt runtime migration: gamma credits, the TAO/USD TWAP and the auto-buy pallet were
/// removed (Lee, Dec 11). It clears their storage so a chain that ran them (the testnet) keeps
/// no orphaned keys. Idempotent; a no-op on a fresh v2 genesis.
// Each one-shot cleanup runs only on the upgrade from a spec below the one that added it
// (R10-L2): never again, and never on a chain born with a newer runtime.
type Migrations = (
    upgrade_gate::FromSpecBelow<503, remove_gamma_storage::RemoveGammaAndTwapStorage<Runtime>, Runtime>,
    upgrade_gate::FromSpecBelow<504, remove_registration_settings::RemoveRegistrationSettings<Runtime>, Runtime>,
    upgrade_gate::FromSpecBelow<504, remove_registration_settings::SetNetworkBurnFloor, Runtime>,
    upgrade_gate::FromSpecBelow<506, populate_voter_list::PopulateVoterList, Runtime>,
);

// Unchecked extrinsic type as expected by this runtime.
pub use hashed_extrinsic::UncheckedExtrinsic;

/// Extrinsic type that has already been checked.
pub use hashed_extrinsic::CheckedExtrinsic;

// The payload being signed in transactions.
pub type SignedPayload = generic::SignedPayload<RuntimeCall, TxExtension>;

// Chain context for the executive.
pub type ChainContext = frame_system::ChainContext<Runtime>;
// Executive: handles dispatch to the various modules.
pub type Executive = frame_executive::Executive<
    Runtime,
    Block,
    ChainContext,
    Runtime,
    AllPalletsWithSystem,
    Migrations,
>;

#[cfg(feature = "runtime-benchmarks")]
#[macro_use]
extern crate frame_benchmarking;

#[cfg(feature = "runtime-benchmarks")]
mod benches {
    define_benchmarks!(
        [frame_benchmarking, BaselineBench::<Runtime>]
        [frame_system, SystemBench::<Runtime>]
        [pallet_balances, Balances]
        [pallet_timestamp, Timestamp]
        [pallet_sudo, Sudo]
        [pallet_commitments, Commitments]
        [pallet_admin_utils, AdminUtils]
        [pallet_subtensor, SubtensorModule]
        [pallet_drand, Drand]
        [pallet_shield, MevShield]
        [pallet_subtensor_proxy, Proxy]
        [pallet_subtensor_utility, Utility]
        [pallet_hashed_accounts, HashedAccounts]
        [pallet_silt_orderbook, OrderBook]
        [pallet_staking, Staking]
    );
}

/// `0x`-prefixed lower-case hex.
fn hex_0x(bytes: &[u8]) -> alloc::string::String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = alloc::string::String::with_capacity(bytes.len().saturating_mul(2).saturating_add(2));
    out.push_str("0x");
    for b in bytes {
        out.push(char::from(DIGITS[<usize as From<u8>>::from(b >> 4)]));
        out.push(char::from(DIGITS[<usize as From<u8>>::from(b & 0x0f)]));
    }
    out
}

/// The ML-DSA-65 public key of a dev seat seed (`sp_silt_consensus::dev_seed`), as hex.
/// Computed directly (not with the std-only `Signer`) so presets also work in wasm.
fn dev_seat_key_hex(name: &str) -> alloc::string::String {
    let public = subtensor_hashed::mldsa::public_key_from_seed(&sp_silt_consensus::dev_seed(name))
        .unwrap_or([0u8; sp_silt_consensus::PUBLIC_KEY_LEN]);
    hex_0x(&public)
}

/// The `seats` genesis section (PHASE3.md 11.1): mainnet parameters, the dev emergency
/// key (`//Emergency`) and one Active seat owned by Alice with the dev key `//One`.
pub fn seats_genesis_json() -> serde_json::Value {
    serde_json::json!({
        "epochLength": 1200,
        "checkInWindow": 300,
        "probationWindows": 4,
        "committeeSize": 150,
        "certNoteInterval": 400,
        "roundPeriodMs": 30000,
        "emergencyStallSlots": 28800,
        "recentProducerWindow": 2400,
        "emergencyKey": dev_seat_key_hex("//Emergency"),
        "initialSeats": [
            {
                "owner": "5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY",
                "key": dev_seat_key_hex("//One"),
            }
        ],
        // Alice, the genesis validator, keeps her seat until she ends it (P-1).
        "guaranteedValidator": "5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY",
    })
}

/// The session-key hash of a dev seat seed, as hex.
fn dev_session_key_hex(name: &str) -> alloc::string::String {
    let public = subtensor_hashed::mldsa::public_key_from_seed(&sp_silt_consensus::dev_seed(name))
        .unwrap_or([0u8; sp_silt_consensus::PUBLIC_KEY_LEN]);
    let hash = sp_silt_consensus::ConsensusKey::mldsa65_from_slice(&public)
        .map(|k| k.key_hash())
        .unwrap_or_default();
    hex_0x(hash.as_bytes())
}

/// Silt v2: Alice is the one genesis validator, with the 1,000 SILT minimum self-stake and the
/// dev key `//One` as session key (silt/NPOS.md 5.6).
pub fn npos_genesis_json() -> (serde_json::Value, serde_json::Value) {
    let alice = "5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY";
    let session = serde_json::json!({
        "keys": [[alice, alice, { "silt": dev_session_key_hex("//One") }]],
    });
    // Staking's benchmarks bond small amounts (a multiple of the ED), so the benchmark build
    // has no minimum bonds.
    let (min_validator_bond, min_nominator_bond) = if cfg!(feature = "runtime-benchmarks") {
        (0u64, 0u64)
    } else {
        (1_000_000_000_000u64, 1_000_000_000u64)
    };
    let staking = serde_json::json!({
        "validatorCount": 1,
        "minimumValidatorCount": 1,
        "stakers": [[alice, alice, 1_000_000_000_000u64, "Validator"]],
        "minValidatorBond": min_validator_bond,
        "minNominatorBond": min_nominator_bond,
        "slashRewardFraction": 100_000_000u32,
        // rc14: at most the election's target bound (npos::MaxElectableTargets), or staking
        // would refuse every election.
        "maxValidatorCount": npos::MaxElectableTargets::get(),
        "maxNominatorCount": 50_000,
    });
    (session, staking)
}

/// The `benchmark` genesis preset (also used by the runtime tests).
pub fn generate_genesis_json() -> Vec<u8> {
    let (session, staking) = npos_genesis_json();
    let genesis = serde_json::json!({
        "balances": {
            "balances": [
                ["5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY", 1_000_000_000_000_000u64],
                ["5FHneW46xGXgs5mUiveU4sbTyGBzmstUspZC92UhjJM694ty", 1_000_000_000_000_000u64],
            ]
        },
        "seats": seats_genesis_json(),
        "session": session,
        "staking": staking,
        "sudo": {
            "key": "5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY"
        },
        "subtensorModule": {
            "balancesIssuance": 0,
            "stakes": [],
            "subnetRegistrationStartBlock": 0,
            "siltHeightOffset": 0
        }
    });
    serde_json::to_vec(&genesis).unwrap_or_default()
}

type EventRecord = frame_system::EventRecord<RuntimeEvent, Hash>;

impl_runtime_apis! {
    impl sp_api::Core<Block> for Runtime {
        fn version() -> RuntimeVersion {
            VERSION
        }

        fn execute_block(block: Block) {
            Executive::execute_block(block);
        }

        fn initialize_block(header: &<Block as BlockT>::Header) -> sp_runtime::ExtrinsicInclusionMode {
            Executive::initialize_block(header)
        }
    }

    impl sp_api::Metadata<Block> for Runtime {
        fn metadata() -> OpaqueMetadata {
            OpaqueMetadata::new(Runtime::metadata().into())
        }

        fn metadata_at_version(version: u32) -> Option<OpaqueMetadata> {
            hashed_extrinsic::metadata_at_version(version)
        }

        fn metadata_versions() -> sp_std::vec::Vec<u32> {
            Runtime::metadata_versions()
        }
    }

    impl sp_block_builder::BlockBuilder<Block> for Runtime {
        fn apply_extrinsic(extrinsic: <Block as BlockT>::Extrinsic) -> ApplyExtrinsicResult {
            Executive::apply_extrinsic(extrinsic)
        }

        fn finalize_block() -> <Block as BlockT>::Header {
            Executive::finalize_block()
        }

        fn inherent_extrinsics(data: sp_inherents::InherentData) -> Vec<<Block as BlockT>::Extrinsic> {
            data.create_extrinsics()
        }

        fn check_inherents(
            block: Block,
            data: sp_inherents::InherentData,
        ) -> sp_inherents::CheckInherentsResult {
            data.check_extrinsics(&block)
        }
    }

    impl sp_genesis_builder::GenesisBuilder<Block> for Runtime {
        fn build_state(config: Vec<u8>) -> sp_genesis_builder::Result {
            build_state::<RuntimeGenesisConfig>(config)
        }

        fn get_preset(id: &Option<sp_genesis_builder::PresetId>) -> Option<Vec<u8>> {
            // W7 sweep: the "benchmark" preset has Alice as sudo and public dev seat seeds,
            // so it exists only in runtime-benchmarks builds, never in a production wasm.
            #[cfg(feature = "runtime-benchmarks")]
            {
                get_preset::<RuntimeGenesisConfig>(id, |preset_id| {
                    let benchmark_id: sp_genesis_builder::PresetId = "benchmark".into();
                    if *preset_id == benchmark_id {
                        Some(generate_genesis_json())
                    } else {
                        None
                    }
                })
            }
            #[cfg(not(feature = "runtime-benchmarks"))]
            {
                get_preset::<RuntimeGenesisConfig>(id, |_| None)
            }
        }

        fn preset_names() -> Vec<sp_genesis_builder::PresetId> {
            #[cfg(feature = "runtime-benchmarks")]
            {
                vec!["benchmark".into()]
            }
            #[cfg(not(feature = "runtime-benchmarks"))]
            {
                Vec::new()
            }
        }
    }

    impl sp_transaction_pool::runtime_api::TaggedTransactionQueue<Block> for Runtime {
        fn validate_transaction(
            source: TransactionSource,
            tx: <Block as BlockT>::Extrinsic,
            block_hash: <Block as BlockT>::Hash,
        ) -> TransactionValidity {
            use codec::DecodeLimit;
            use frame_support::pallet_prelude::{InvalidTransaction, TransactionValidityError};
            use sp_runtime::traits::ExtrinsicCall;
            let encoded = tx.call().encode();
            if RuntimeCall::decode_all_with_depth_limit(8, &mut encoded.as_slice()).is_err() {
                log::warn!("failed to decode with depth limit of 8");
                return Err(TransactionValidityError::Invalid(InvalidTransaction::Call));
            }
            Executive::validate_transaction(source, tx, block_hash)
        }
    }

    impl sp_offchain::OffchainWorkerApi<Block> for Runtime {
        fn offchain_worker(header: &<Block as BlockT>::Header) {
            Executive::offchain_worker(header)
        }
    }

    impl sp_session::SessionKeys<Block> for Runtime {
        // Silt: no session keys (seat keys are ML-DSA-65 and live outside the session
        // keystore), so `author_rotateKeys` returns nothing.
        fn generate_session_keys(_seed: Option<Vec<u8>>) -> Vec<u8> {
            Vec::new()
        }

        fn decode_session_keys(
            _encoded: Vec<u8>,
        ) -> Option<Vec<(Vec<u8>, KeyTypeId)>> {
            None
        }
    }

    impl sp_silt_consensus::SiltConsensusApi<Block> for Runtime {
        fn slot_duration() -> u64 {
            SLOT_DURATION
        }

        fn genesis_hash() -> sp_core::H256 {
            pallet_silt_seats::GenesisHash::<Runtime>::get()
        }

        fn clock() -> sp_silt_consensus::ChainClock {
            Seats::clock()
        }

        fn slot_leader(
            slot: u64,
        ) -> Option<(sp_silt_consensus::SeatId, sp_silt_consensus::KeyGen, sp_silt_consensus::ConsensusKey)> {
            Seats::slot_leader(slot)
        }

        fn seat_key(
            seat: sp_silt_consensus::SeatId,
            key_gen: sp_silt_consensus::KeyGen,
        ) -> Option<sp_silt_consensus::ConsensusKey> {
            pallet_silt_seats::SeatKeys::<Runtime>::get(seat, key_gen)
        }

        fn seats_for_keys(
            keys: Vec<sp_silt_consensus::KeyHash>,
        ) -> Vec<(sp_silt_consensus::KeyHash, sp_silt_consensus::SeatInfo)> {
            Seats::seats_for_keys(keys)
        }

        fn committee(
            set_id: sp_silt_consensus::SetId,
        ) -> Option<Vec<(sp_silt_consensus::SeatId, sp_silt_consensus::KeyGen, sp_silt_consensus::ConsensusKey)>> {
            Seats::committee(set_id)
        }

        fn finality_config() -> sp_silt_consensus::FinalityConfig {
            Seats::finality_config()
        }

        fn finality_state() -> sp_silt_consensus::FinalityState {
            Seats::finality_state()
        }

        fn submit_check_in(
            seat: sp_silt_consensus::SeatId,
            window: u32,
            key_gen: sp_silt_consensus::KeyGen,
            signature: sp_silt_consensus::Signature,
        ) -> bool {
            Seats::submit_check_in(seat, window, key_gen, signature)
        }

        fn submit_block_equivocation_report(
            proof: sp_silt_consensus::BlockEquivocationProof<<Block as BlockT>::Header>,
        ) -> bool {
            Seats::submit_block_equivocation_report(proof)
        }

        fn submit_vote_equivocation_report(proof: sp_silt_consensus::VoteEquivocationProof) -> bool {
            Seats::submit_vote_equivocation_report(proof)
        }
    }

    impl frame_system_rpc_runtime_api::AccountNonceApi<Block, AccountId, Index> for Runtime {
        fn account_nonce(account: AccountId) -> Index {
            System::account_nonce(account)
        }
    }

    impl pallet_transaction_payment_rpc_runtime_api::TransactionPaymentApi<Block, Balance> for Runtime {
        fn query_info(
            uxt: <Block as BlockT>::Extrinsic,
            len: u32,
        ) -> pallet_transaction_payment_rpc_runtime_api::RuntimeDispatchInfo<Balance> {
            use frame_support::dispatch::GetDispatchInfo;
            use sp_runtime::traits::ExtrinsicLike;
            staking_fee::query_info(uxt.call(), &uxt.get_dispatch_info(), len, uxt.is_bare())
        }
        fn query_fee_details(
            uxt: <Block as BlockT>::Extrinsic,
            len: u32,
        ) -> pallet_transaction_payment::FeeDetails<Balance> {
            use frame_support::dispatch::GetDispatchInfo;
            use sp_runtime::traits::ExtrinsicLike;
            staking_fee::query_fee_details(uxt.call(), &uxt.get_dispatch_info(), len, uxt.is_bare())
        }
        fn query_weight_to_fee(weight: Weight) -> Balance {
            TransactionPayment::weight_to_fee(weight)
        }
        fn query_length_to_fee(length: u32) -> Balance {
            TransactionPayment::length_to_fee(length)
        }
    }

    impl pallet_transaction_payment_rpc_runtime_api::TransactionPaymentCallApi<Block, Balance, RuntimeCall>
        for Runtime
    {
        fn query_call_info(
            call: RuntimeCall,
            len: u32,
        ) -> pallet_transaction_payment::RuntimeDispatchInfo<Balance> {
            use frame_support::dispatch::GetDispatchInfo;
            staking_fee::query_info(&call, &call.get_dispatch_info(), len, false)
        }
        fn query_call_fee_details(
            call: RuntimeCall,
            len: u32,
        ) -> pallet_transaction_payment::FeeDetails<Balance> {
            use frame_support::dispatch::GetDispatchInfo;
            staking_fee::query_fee_details(&call, &call.get_dispatch_info(), len, false)
        }
        fn query_weight_to_fee(weight: Weight) -> Balance {
            TransactionPayment::weight_to_fee(weight)
        }
        fn query_length_to_fee(length: u32) -> Balance {
            TransactionPayment::length_to_fee(length)
        }
    }

    impl pallet_contracts::ContractsApi<Block, AccountId, Balance, BlockNumber, Hash, EventRecord>
        for Runtime
    {
        fn call(
            origin: AccountId,
            dest: AccountId,
            value: Balance,
            gas_limit: Option<Weight>,
            storage_deposit_limit: Option<Balance>,
            input_data: Vec<u8>,
        ) -> pallet_contracts::ContractExecResult<Balance, EventRecord> {
            let gas_limit = gas_limit.unwrap_or(BlockWeights::get().max_block);
            Contracts::bare_call(
                origin,
                dest,
                value,
                gas_limit,
                storage_deposit_limit,
                input_data,
                pallet_contracts::DebugInfo::Skip,
                pallet_contracts::CollectEvents::Skip,
                pallet_contracts::Determinism::Enforced,
            )
        }

        fn instantiate(
            origin: AccountId,
            value: Balance,
            gas_limit: Option<Weight>,
            storage_deposit_limit: Option<Balance>,
            code: pallet_contracts::Code<Hash>,
            data: Vec<u8>,
            salt: Vec<u8>,
        ) -> pallet_contracts::ContractInstantiateResult<AccountId, Balance, EventRecord>
        {
            let gas_limit = gas_limit.unwrap_or(BlockWeights::get().max_block);
            Contracts::bare_instantiate(
                origin,
                value,
                gas_limit,
                storage_deposit_limit,
                code,
                data,
                salt,
                pallet_contracts::DebugInfo::Skip,
                pallet_contracts::CollectEvents::Skip,
            )
        }

        fn upload_code(
            origin: AccountId,
            code: Vec<u8>,
            storage_deposit_limit: Option<Balance>,
            determinism: pallet_contracts::Determinism,
        ) -> pallet_contracts::CodeUploadResult<Hash, Balance> {
            Contracts::bare_upload_code(
                origin,
                code,
                storage_deposit_limit,
                determinism,
            )
        }

        fn get_storage(
            address: AccountId,
            key: Vec<u8>,
        ) -> pallet_contracts::GetStorageResult {
            Contracts::get_storage(address, key)
        }
    }

    #[cfg(feature = "runtime-benchmarks")]
    impl frame_benchmarking::Benchmark<Block> for Runtime {
        fn benchmark_metadata(extra: bool) -> (
            Vec<frame_benchmarking::BenchmarkList>,
            Vec<frame_support::traits::StorageInfo>,
        ) {
            use frame_benchmarking::{baseline, BenchmarkList};
            use frame_support::traits::StorageInfoTrait;
            use frame_system_benchmarking::Pallet as SystemBench;
            use baseline::Pallet as BaselineBench;

            let mut list = Vec::<BenchmarkList>::new();
            list_benchmarks!(list, extra);

            let storage_info = AllPalletsWithSystem::storage_info();

            (list, storage_info)
        }

        fn dispatch_benchmark(
            config: frame_benchmarking::BenchmarkConfig
        ) -> Result<Vec<frame_benchmarking::BenchmarkBatch>, alloc::string::String> {
            use frame_benchmarking::{baseline, BenchmarkBatch};
            use sp_storage::TrackedStorageKey;

            use frame_system_benchmarking::Pallet as SystemBench;
            use baseline::Pallet as BaselineBench;

            #[allow(non_local_definitions)]
            impl frame_system_benchmarking::Config for Runtime {}

            #[allow(non_local_definitions)]
            impl baseline::Config for Runtime {}

            use frame_support::traits::WhitelistedStorageKeys;
            let whitelist: Vec<TrackedStorageKey> = AllPalletsWithSystem::whitelisted_storage_keys();

            let mut batches = Vec::<BenchmarkBatch>::new();
            let params = (&config, &whitelist);
            add_benchmarks!(params, batches);

            Ok(batches)
        }
    }

    #[cfg(feature = "try-runtime")]
    impl frame_try_runtime::TryRuntime<Block> for Runtime {
        #[allow(clippy::unwrap_used)]
        fn on_runtime_upgrade(checks: frame_try_runtime::UpgradeCheckSelect) -> (Weight, Weight) {
            // NOTE: intentional unwrap: we don't want to propagate the error backwards, and want to
            // have a backtrace here. If any of the pre/post migration checks fail, we shall stop
            // right here and right now.
            let weight = Executive::try_runtime_upgrade(checks).unwrap();
            (weight, BlockWeights::get().max_block)
        }

        #[allow(clippy::expect_used)]
        fn execute_block(
            block: Block,
            state_root_check: bool,
            signature_check: bool,
            select: frame_try_runtime::TryStateSelect
        ) -> Weight {
            // NOTE: intentional unwrap: we don't want to propagate the error backwards, and want to
            // have a backtrace here.
            Executive::try_execute_block(block, state_root_check, signature_check, select).expect("execute-block failed")
        }
    }

    impl subtensor_custom_rpc_runtime_api::DelegateInfoRuntimeApi<Block> for Runtime {
        fn get_delegates() -> Vec<DelegateInfo<AccountId32>> {
            SubtensorModule::get_delegates()
        }

        fn get_delegate(delegate_account: AccountId32) -> Option<DelegateInfo<AccountId32>> {
            SubtensorModule::get_delegate(delegate_account)
        }

        fn get_delegated(delegatee_account: AccountId32) -> Vec<(DelegateInfo<AccountId32>, (Compact<NetUid>, Compact<AlphaBalance>))> {
            SubtensorModule::get_delegated(delegatee_account)
        }
    }

    impl subtensor_custom_rpc_runtime_api::NeuronInfoRuntimeApi<Block> for Runtime {
        fn get_neurons_lite(netuid: NetUid) -> Vec<NeuronInfoLite<AccountId32>> {
            SubtensorModule::get_neurons_lite(netuid)
        }

        fn get_neuron_lite(netuid: NetUid, uid: u16) -> Option<NeuronInfoLite<AccountId32>> {
            SubtensorModule::get_neuron_lite(netuid, uid)
        }

        fn get_neurons(netuid: NetUid) -> Vec<NeuronInfo<AccountId32>> {
            SubtensorModule::get_neurons(netuid)
        }

        fn get_neuron(netuid: NetUid, uid: u16) -> Option<NeuronInfo<AccountId32>> {
            SubtensorModule::get_neuron(netuid, uid)
        }
    }

    #[api_version(4)]
    impl subtensor_custom_rpc_runtime_api::SubnetInfoRuntimeApi<Block> for Runtime {
        fn get_subnet_info(netuid: NetUid) -> Option<SubnetInfo<AccountId32>> {
            SubtensorModule::get_subnet_info(netuid)
        }

        fn get_subnets_info() -> Vec<Option<SubnetInfo<AccountId32>>> {
            SubtensorModule::get_subnets_info()
        }

        fn get_subnet_info_v2(netuid: NetUid) -> Option<SubnetInfov2<AccountId32>> {
            SubtensorModule::get_subnet_info_v2(netuid)
        }

        fn get_subnets_info_v2() -> Vec<Option<SubnetInfov2<AccountId32>>> {
            SubtensorModule::get_subnets_info_v2()
        }

        #[allow(deprecated)]
        fn get_subnet_hyperparams(netuid: NetUid) -> Option<SubnetHyperparams> {
            SubtensorModule::get_subnet_hyperparams(netuid)
        }

        #[allow(deprecated)]
        fn get_subnet_hyperparams_v2(netuid: NetUid) -> Option<SubnetHyperparamsV2> {
            SubtensorModule::get_subnet_hyperparams_v2(netuid)
        }

        fn get_subnet_hyperparams_v3(netuid: NetUid) -> Option<SubnetHyperparamsV3> {
            SubtensorModule::get_subnet_hyperparams_v3(netuid)
        }

        fn get_dynamic_info(netuid: NetUid) -> Option<DynamicInfo<AccountId32>> {
            SubtensorModule::get_dynamic_info(netuid)
        }

        fn get_metagraph(netuid: NetUid) -> Option<Metagraph<AccountId32>> {
            SubtensorModule::get_metagraph(netuid)
        }

        fn get_mechagraph(netuid: NetUid, mecid: MechId) -> Option<Metagraph<AccountId32>> {
            SubtensorModule::get_mechagraph(netuid, mecid)
        }

        fn get_subnet_state(netuid: NetUid) -> Option<SubnetState<AccountId32>> {
            SubtensorModule::get_subnet_state(netuid)
        }

        fn get_all_metagraphs() -> Vec<Option<Metagraph<AccountId32>>> {
            SubtensorModule::get_all_metagraphs()
        }

        fn get_all_mechagraphs() -> Vec<Option<Metagraph<AccountId32>>> {
            SubtensorModule::get_all_mechagraphs()
        }

        fn get_all_dynamic_info() -> Vec<Option<DynamicInfo<AccountId32>>> {
            SubtensorModule::get_all_dynamic_info()
        }

        fn get_selective_metagraph(netuid: NetUid, metagraph_indexes: Vec<u16>) -> Option<SelectiveMetagraph<AccountId32>> {
            SubtensorModule::get_selective_metagraph(netuid, metagraph_indexes)
        }
        fn get_subnet_to_prune() -> Option<NetUid> {
            // Silt: phase-2 subnets are permanent and never pruned.
            None
        }

        fn get_coldkey_auto_stake_hotkey(coldkey: AccountId32, netuid: NetUid) -> Option<AccountId32> {
            SubtensorModule::get_coldkey_auto_stake_hotkey(coldkey, netuid)
        }

        fn get_selective_mechagraph(netuid: NetUid, mecid: MechId, metagraph_indexes: Vec<u16>) -> Option<SelectiveMetagraph<AccountId32>> {
            SubtensorModule::get_selective_mechagraph(netuid, mecid, metagraph_indexes)
        }

        fn get_subnet_account_id(netuid: NetUid) -> Option<AccountId32> {
            SubtensorModule::get_subnet_account_id(netuid)
        }

        fn get_next_epoch_start_block(netuid: NetUid) -> Option<u64> {
            SubtensorModule::get_next_epoch_start_block(netuid)
        }

        fn get_block_emission() -> TaoBalance {
            match SubtensorModule::calculate_block_emission() {
                Ok(block_emission) => block_emission.into(),
                Err(_) => TaoBalance::ZERO,
            }
        }

        #[allow(deprecated)]
        fn get_subnet_emission_weights(netuid: NetUid) -> Option<SubnetEmissionWeightsInfo> {
            SubtensorModule::get_subnet_emission_weights_info(netuid)
        }

        fn get_subnet_emission_weights_v2(netuid: NetUid) -> Option<SubnetEmissionWeightsInfoV2> {
            SubtensorModule::get_subnet_emission_weights_info_v2(netuid)
        }
    }

    impl subtensor_custom_rpc_runtime_api::StakeInfoRuntimeApi<Block> for Runtime {
        fn get_stake_info_for_coldkey( coldkey_account: AccountId32 ) -> Vec<StakeInfo<AccountId32>> {
            SubtensorModule::get_stake_info_for_coldkey( coldkey_account )
        }

        fn get_stake_info_for_coldkeys( coldkey_accounts: Vec<AccountId32> ) -> Vec<(AccountId32, Vec<StakeInfo<AccountId32>>)> {
            SubtensorModule::get_stake_info_for_coldkeys( coldkey_accounts )
        }

        fn get_stake_info_for_hotkey_coldkey_netuid( hotkey_account: AccountId32, coldkey_account: AccountId32, netuid: NetUid ) -> Option<StakeInfo<AccountId32>> {
            SubtensorModule::get_stake_info_for_hotkey_coldkey_netuid( hotkey_account, coldkey_account, netuid )
        }

        fn get_stake_availability_for_coldkeys( coldkey_accounts: Vec<AccountId32>, netuids: Option<Vec<NetUid>> ) -> BTreeMap<AccountId32, BTreeMap<NetUid, StakeAvailability>> {
            SubtensorModule::get_stake_availability_for_coldkeys( coldkey_accounts, netuids )
        }

        fn get_stake_fee( origin: Option<(AccountId32, NetUid)>, origin_coldkey_account: AccountId32, destination: Option<(AccountId32, NetUid)>, destination_coldkey_account: AccountId32, amount: u64 ) -> u64 {
            SubtensorModule::get_stake_fee( origin, origin_coldkey_account, destination, destination_coldkey_account, amount )
        }

        fn get_coldkey_lock(coldkey: AccountId32, netuid: NetUid) -> Option<pallet_subtensor::staking::lock::LockState> {
            SubtensorModule::get_coldkey_lock(&coldkey, netuid)
        }

        fn get_hotkey_conviction(hotkey: AccountId32, netuid: NetUid) -> U64F64 {
            SubtensorModule::hotkey_conviction(&hotkey, netuid)
        }

        fn get_most_convicted_hotkey_on_subnet(netuid: NetUid) -> Option<AccountId32> {
            SubtensorModule::subnet_king(netuid)
        }
    }

    impl silt_orderbook_runtime_api::OrderBookRuntimeApi<Block, AccountId> for Runtime {
        fn book(netuid: NetUid, depth: u32) -> pallet_silt_orderbook::BookDepth {
            OrderBook::book_depth(netuid, depth)
        }

        fn offer(offer_id: u64) -> Option<pallet_silt_orderbook::Offer<AccountId>> {
            OrderBook::offer(offer_id)
        }

        fn offers_of(account: AccountId) -> Vec<pallet_silt_orderbook::Offer<AccountId>> {
            OrderBook::offers_of(&account)
        }

        fn last_price(netuid: NetUid) -> Option<silt_market_interface::Price> {
            OrderBook::last_price(netuid)
        }
    }

    #[api_version(3)]
    impl subtensor_custom_rpc_runtime_api::SubnetRegistrationRuntimeApi<Block> for Runtime {
        fn get_network_registration_cost() -> TaoBalance {
            SubtensorModule::get_network_burn_cost()
        }
        fn get_next_network_registration_block() -> u64 {
            SubtensorModule::get_next_network_registration_block()
        }
        fn get_commit_burn(netuid: NetUid, mecid: MechId, channel: u8) -> Option<pallet_commitments::CommitBurnParameters> {
            SubtensorModule::get_commit_burn(netuid, mecid, channel)
        }
        fn get_channel_commitment(netuid: NetUid, mecid: MechId, channel: u8, hotkey: AccountId32) -> Option<Vec<u8>> {
            Commitments::get_channel_commitment(netuid, mecid, channel, &hotkey).map(|registration| registration.encode())
        }
        fn get_mech_weight_delegate(netuid: NetUid, mecid: MechId, hotkey: AccountId32) -> Option<AccountId32> {
            let index = SubtensorModule::get_mechanism_storage_index(netuid, mecid);
            pallet_subtensor::MechWeightDelegate::<Runtime>::get((index, hotkey))
        }
    }

    // Silt: `GammaRuntimeApi` removed with gamma credits (Dec 10: no gamma credits, nothing
    // reads the alpha price).

    impl subtensor_custom_rpc_runtime_api::ProxyFilterRuntimeApi<Block> for Runtime {
        fn get_proxy_types() -> Vec<ProxyTypeInfo> {
            proxy_filters::get_all_proxy_type_infos()
        }

        fn get_proxy_filters(proxy_types: Option<Vec<u8>>) -> Vec<ProxyFilterInfo> {
            proxy_filters::get_proxy_filters(proxy_types)
        }
    }

    // Silt: phase-2 `SwapRuntimeApi` removed with the swap pallet. Prices come from the
    // order book's runtime API (phase 2B).

    impl stp_shield::ShieldApi<Block> for Runtime {
        fn try_decode_shielded_tx(uxt: <Block as BlockT>::Extrinsic) -> Option<ShieldedTransaction> {
            decode_shielded_tx(uxt)
        }

        fn is_shielded_using_current_key(key_hash: &[u8; 16]) -> bool {
            MevShield::is_shielded_using_current_key(key_hash)
        }

        fn try_unshield_tx(dec_key_bytes: Vec<u8>, shielded_tx: ShieldedTransaction) -> Option<<Block as BlockT>::Extrinsic> {
            unshield_signed_tx(dec_key_bytes, shielded_tx)
        }
    }
}

#[test]
fn check_whitelist() {
    use crate::*;
    use frame_support::traits::WhitelistedStorageKeys;
    use sp_core::hexdisplay::HexDisplay;
    use std::collections::HashSet;
    let whitelist: HashSet<String> = AllPalletsWithSystem::whitelisted_storage_keys()
        .iter()
        .map(|e| HexDisplay::from(&e.key).to_string())
        .collect();

    // Block Number
    assert!(whitelist.contains("26aa394eea5630e07c48ae0c9558cef702a5c1b19ab7a04f536c519aca4983ac"));
    // Total Issuance
    assert!(whitelist.contains("c2261276cc9d1f8598ea4b6a74b15c2f57c875e4cff74148e4628f264b974c80"));
    // Execution Phase
    assert!(whitelist.contains("26aa394eea5630e07c48ae0c9558cef7ff553b5a9862a516939d82b3d3d8661a"));
    // Event Count
    assert!(whitelist.contains("26aa394eea5630e07c48ae0c9558cef70a98fdbe9ce6c55837576c60c7af3850"));
    // System Events
    assert!(whitelist.contains("26aa394eea5630e07c48ae0c9558cef780d41e5e16056765bc8461851072c9d7"));
}
