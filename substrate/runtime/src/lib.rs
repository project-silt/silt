#![cfg_attr(not(feature = "std"), no_std)]
//! FRAME ledger used by the native, checkpointed Silt localnet importer.
//! Block seals authenticate the enclosing Substrate header at import. Accounts
//! authorize balances and stake independently with genesis-bound signatures.
extern crate alloc;
pub mod account_auth;
mod accounting;
pub use accounting::NativeHoldings;
pub mod delegation;
pub mod economy;
pub mod epochs;
#[cfg(feature = "sdk")]
pub mod holder;
#[cfg(feature = "key-migration-wire")]
pub mod migration;
pub mod market;
pub mod reward_buy;
#[cfg(feature = "sdk")]
pub mod sdk;
pub mod services;
pub mod staking;
pub mod subnets;
#[cfg(feature = "serving-v36")]
pub mod subtensor_compat;
pub use economy::{EconomicCall, FeePayment, BASE_FEE};

use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use frame_support::{
    construct_runtime, derive_impl, storage::transactional::with_transaction_opaque_err,
};
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};
use silt_consensus::Vote;
pub use silt_election::Account;
use silt_election::{elect, BondedPosition, Exposures, MAX_NOMINEES, MAX_SEATS};
use sp_runtime::{generic, traits::BlakeTwo256, TransactionOutcome};
#[cfg(not(feature = "sdk"))]
use sp_runtime::{AccountId32, MultiAddress, MultiSignature};

pub type Header = generic::Header<u32, BlakeTwo256>;
#[cfg(not(feature = "sdk"))]
pub type Extrinsic =
    generic::UncheckedExtrinsic<MultiAddress<AccountId32, ()>, RuntimeCall, MultiSignature, ()>;
#[cfg(feature = "sdk")]
pub type Extrinsic = generic::UncheckedExtrinsic<(), RuntimeCall, (), ()>;
pub type Block = generic::Block<Header, Extrinsic>;

#[cfg(not(feature = "sdk"))]
construct_runtime!(pub enum Runtime {
    System: frame_system,
    Silt: pallet,
});
#[cfg(all(feature = "sdk", not(feature = "serving-v36")))]
construct_runtime!(pub enum Runtime {
    System: frame_system = 0,
    Silt: pallet = 1,
    SiltTransactions: sdk::transactions = 2,
});
#[cfg(feature = "serving-v36")]
construct_runtime!(pub enum Runtime {
    System: frame_system = 0,
    Silt: pallet = 1,
    SiltTransactions: sdk::transactions = 2,
    SubtensorModule: subtensor_compat::pallet = 3,
});

fn profile(
    bootstrap_height: u32,
    pow_bootstrap_recovery: bool,
    bootstrap_ratification: bool,
    anchored_launch: bool,
    economy: bool,
    sessions: bool,
    timed_pow: bool,
) -> (&'static str, u32) {
    if timed_pow {
        ("silt-native-timed-pow-v9", 9)
    } else if sessions {
        ("silt-native-sessions-v8", 8)
    } else if economy {
        ("silt-native-economy-v7", 7)
    } else if anchored_launch {
        ("silt-native-localnet-pow-npos-v6", 6)
    } else if bootstrap_ratification {
        ("silt-native-localnet-pow-npos-v5", 5)
    } else if pow_bootstrap_recovery {
        ("silt-native-localnet-pow-npos-v4", 4)
    } else if bootstrap_height == 0 {
        ("silt-native-localnet-pow-npos-v2", 2)
    } else {
        ("silt-native-localnet-pow-npos-v3", 3)
    }
}

fn stored_profile() -> (&'static str, u32) {
    #[cfg(feature = "sdk")]
    if sdk::transactions::Enabled::<Runtime>::get() {
        return ("silt-sdk", sdk::VERSION.spec_version);
    }
    profile(
        BootstrapHeight::<Runtime>::get(),
        PowBootstrapRecovery::<Runtime>::get(),
        BootstrapRatification::<Runtime>::get(),
        AnchoredLaunch::<Runtime>::get(),
        EconomyEnabled::<Runtime>::get(),
        SessionsEnabled::<Runtime>::get(),
        MiningStartMillis::<Runtime>::get() != 0,
    )
}

fn sdk_economy() -> bool {
    #[cfg(feature = "sdk")]
    {
        sdk::transactions::Enabled::<Runtime>::get()
    }
    #[cfg(not(feature = "sdk"))]
    {
        false
    }
}

fn profile_id(name: &str) -> [u8; 32] {
    sp_io::hashing::blake2_256(name.as_bytes())
}

fn runtime_version() -> sp_version::RuntimeVersion {
    #[cfg(feature = "sdk")]
    if sdk::transactions::Enabled::<Runtime>::get() {
        return sdk::VERSION;
    }
    sp_version::RuntimeVersion {
        spec_name: alloc::borrow::Cow::Borrowed(stored_profile().0),
        impl_name: alloc::borrow::Cow::Borrowed("silt-native"),
        authoring_version: 1,
        spec_version: stored_profile().1,
        impl_version: 1,
        apis: alloc::borrow::Cow::Borrowed(&[]),
        transaction_version: 1,
        system_version: 2, // V1 trie layout for both state and extrinsics.
    }
}
frame_support::parameter_types! {
    pub Version: sp_version::RuntimeVersion = runtime_version();
}
#[cfg(feature = "sdk")]
frame_support::parameter_types! {
    pub SdkBlockWeights: frame_system::limits::BlockWeights = {
        let mut limits = frame_system::limits::BlockWeights::with_sensible_defaults(
            sdk::weights::BLOCK_LIMIT, sp_runtime::Perbill::from_percent(75),
        );
        // The SDK signs and meters its mandatory stage like every other body
        // item. FRAME's default mandatory class is exempt from the block ceiling.
        let stage = limits.per_class.get_mut(frame_support::dispatch::DispatchClass::Mandatory);
        stage.max_total = Some(limits.max_block);
        stage.reserved = Some(frame_support::weights::Weight::zero());
        limits
    };
}

#[cfg(not(feature = "sdk"))]
pub type SdkBlockWeights = ();

#[derive_impl(frame_system::config_preludes::SolochainDefaultConfig)]
impl frame_system::Config for Runtime {
    type Block = Block;
    type Version = Version;
    type SS58Prefix = frame_support::traits::ConstU16<42>;
    type BlockWeights = SdkBlockWeights;
}

impl pallet::Config for Runtime {}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    MaxEncodedLen,
    Serialize,
    Deserialize,
    Default,
)]
#[serde(deny_unknown_fields)]
pub struct Genesis {
    pub pow_blocks: u32,
    /// PoW election whose winners take over for the terminal mining checkpoint and PoS.
    pub snapshot_height: u32,
    /// If enabled, the earlier election authorizes finality during mining and the next election.
    /// It has its own trie key so that legacy Params storage retains its original encoding.
    #[serde(default)]
    #[codec(skip)]
    pub bootstrap_height: u32,
    /// Enable native PoW fork choice for the unsettled first election. Stored separately
    /// so historical genesis states and signed transactions retain their original identity.
    #[serde(default)]
    #[codec(skip)]
    pub pow_bootstrap_recovery: bool,
    /// Allow the displaced first electorate to recognize an already certified checkpoint.
    #[serde(default)]
    #[codec(skip)]
    pub bootstrap_ratification: bool,
    /// V6 keeps mining until a funded first election and requires a common launch anchor.
    #[serde(default)]
    #[codec(skip)]
    pub anchored_launch: bool,
    #[serde(default)]
    #[codec(skip)]
    pub economy: bool,
    #[serde(default)]
    #[codec(skip)]
    pub sessions: bool,
    /// A nonzero Unix epoch in milliseconds enables the v9 timed mining experiment.
    #[serde(default)]
    #[codec(skip)]
    pub mining_start_ms: u64,
    /// Opt-in migration from economic rules to rotating sessions, on a finalized PoS chain.
    #[serde(default)]
    #[codec(skip)]
    pub session_upgrade_at: u32,
    pub difficulty: u32,
    pub seats: u16,
    pub min_signers: u32,
    pub min_signing_stake: u64,
    pub min_self_bond: u64,
    pub maturity: u32,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Action {
    Bond { amount: u64 },
    Nominate { amount: u64, targets: Vec<Account> },
    Transfer { to: Account, amount: u64 },
    Paid { fee: FeePayment, call: EconomicCall },
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct SignedTx {
    pub nonce: u64,
    pub action: Action,
    pub auth: Vote,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Payload {
    Pow { miner: Account, txs: Vec<SignedTx> },
    Pos,
    PosTransactions { txs: Vec<SignedTx> },
}

#[frame_support::pallet]
pub mod pallet {
    use super::*;
    use frame_support::pallet_prelude::*;
    #[pallet::pallet]
    #[pallet::without_storage_info]
    pub struct Pallet<T>(_);
    #[pallet::config]
    pub trait Config: frame_system::Config {}
    #[pallet::storage]
    pub type ProfileId<T> = StorageValue<_, [u8; 32], ValueQuery>;
    #[pallet::storage]
    pub type Params<T> = StorageValue<_, Genesis, ValueQuery>;
    #[pallet::storage]
    pub type BootstrapHeight<T> = StorageValue<_, u32, ValueQuery>;
    #[pallet::storage]
    pub type PowBootstrapRecovery<T> = StorageValue<_, bool, ValueQuery>;
    #[pallet::storage]
    pub type BootstrapRatification<T> = StorageValue<_, bool, ValueQuery>;
    #[pallet::storage]
    pub type AnchoredLaunch<T> = StorageValue<_, bool, ValueQuery>;
    #[pallet::storage]
    pub type MiningStartMillis<T> = StorageValue<_, u64, ValueQuery>;
    #[pallet::storage]
    pub type EconomyEnabled<T> = StorageValue<_, bool, ValueQuery>;
    #[pallet::storage]
    pub type SessionsEnabled<T> = StorageValue<_, bool, ValueQuery>;
    #[pallet::storage]
    pub type SessionUpgradeAt<T> = StorageValue<_, u32, ValueQuery>;
    #[pallet::storage]
    pub type SessionUpgradedAt<T> = StorageValue<_, u32>;
    #[pallet::storage]
    pub type NativeBurned<T> = StorageValue<_, u64, ValueQuery>;
    #[pallet::storage]
    pub type FirstElection<T> = StorageValue<_, u32>;
    #[pallet::storage]
    pub type TerminalPow<T> = StorageValue<_, [u8; 32]>;
    #[pallet::storage]
    pub type PowIssued<T> = StorageValue<_, u64, ValueQuery>;
    #[pallet::storage]
    pub type PosIssued<T> = StorageValue<_, u64, ValueQuery>;
    #[pallet::storage]
    pub type Free<T> = StorageMap<_, Blake2_128Concat, Account, u64, ValueQuery>;
    #[pallet::storage]
    pub type Bonds<T> = StorageMap<_, Blake2_128Concat, Account, u64, ValueQuery>;
    #[pallet::storage]
    pub type Nominees<T> = StorageMap<_, Blake2_128Concat, Account, (u64, Vec<Account>)>;
    #[pallet::storage]
    pub type NextNonce<T> = StorageMap<_, Blake2_128Concat, Account, u64, ValueQuery>;
    #[pallet::storage]
    pub type Immature<T> = StorageMap<_, Twox64Concat, u32, (Account, u64)>;
    #[pallet::storage]
    pub type Elected<T> = StorageValue<_, Exposures, ValueQuery>;
}

use pallet::*;

impl Genesis {
    pub fn validate(&self) -> Result<(), String> {
        if self.snapshot_height == 0
            || (self.mining_start_ms != 0 && !self.economy)
            || (self.economy && !self.anchored_launch)
            || (self.anchored_launch
                && (self.bootstrap_height == 0
                    || self.pow_bootstrap_recovery
                    || self.bootstrap_ratification))
            || (self.pow_bootstrap_recovery && self.bootstrap_height == 0)
            || (self.bootstrap_ratification && !self.pow_bootstrap_recovery)
            || self.snapshot_height >= self.pow_blocks
            || self.pow_blocks >= u32::MAX
            || self.difficulty == 0
            || self.min_signers == 0
            || self.min_signers > self.seats.into()
            || self.seats > MAX_SEATS
            || self.min_self_bond == 0
            || self.min_signing_stake == 0
            || self.maturity == 0
        {
            return Err("invalid Silt localnet genesis parameters".into());
        }
        let first_election = if self.bootstrap_height == 0 {
            self.snapshot_height
        } else {
            if self
                .bootstrap_height
                .checked_add(2)
                .is_none_or(|h| h >= self.snapshot_height)
            {
                return Err(
                    "the first mining checkpoint must precede the successor election".into(),
                );
            }
            self.bootstrap_height
        };
        let latest_election = if self.anchored_launch {
            (u32::MAX - 1) - (self.pow_blocks - first_election)
        } else {
            first_election
        };
        let available = issued_through(latest_election.saturating_sub(self.maturity));
        if available < self.min_signing_stake
            || u128::from(available) < u128::from(self.min_signers) * u128::from(self.min_self_bond)
        {
            return Err(
                "handoff stake cannot be funded by matured mining rewards at the election snapshot"
                    .into(),
            );
        }
        Ok(())
    }
}

#[cfg(feature = "std")]
pub fn genesis_storage(spec: &Genesis) -> Result<sp_core::storage::Storage, String> {
    use sp_runtime::BuildStorage;
    spec.validate()?;
    if spec.session_upgrade_at != 0
        && (!spec.economy
            || spec.sessions
            || spec.mining_start_ms != 0
            || spec.session_upgrade_at <= spec.pow_blocks)
    {
        return Err(
            "a scheduled session upgrade requires a v7 chain and a post-mining height".into(),
        );
    }
    if spec.sessions && !spec.economy {
        return Err("staking sessions require economic transactions".into());
    }
    let mut storage = sp_core::storage::Storage::default();
    if spec.bootstrap_height > 0 {
        storage.top.insert(
            BootstrapHeight::<Runtime>::hashed_key().to_vec(),
            spec.bootstrap_height.encode(),
        );
    }
    if spec.pow_bootstrap_recovery {
        storage.top.insert(
            PowBootstrapRecovery::<Runtime>::hashed_key().to_vec(),
            true.encode(),
        );
    }
    if spec.bootstrap_ratification {
        storage.top.insert(
            BootstrapRatification::<Runtime>::hashed_key().to_vec(),
            true.encode(),
        );
    }
    if spec.anchored_launch {
        storage.top.insert(
            AnchoredLaunch::<Runtime>::hashed_key().to_vec(),
            true.encode(),
        );
    }
    if spec.mining_start_ms != 0 {
        storage.top.insert(
            MiningStartMillis::<Runtime>::hashed_key().to_vec(),
            spec.mining_start_ms.encode(),
        );
    }
    if spec.economy {
        storage.top.insert(
            EconomyEnabled::<Runtime>::hashed_key().to_vec(),
            true.encode(),
        );
    }
    if spec.session_upgrade_at > 0 {
        storage.top.insert(
            SessionUpgradeAt::<Runtime>::hashed_key().to_vec(),
            spec.session_upgrade_at.encode(),
        );
    }
    if spec.sessions {
        storage.top.insert(
            SessionsEnabled::<Runtime>::hashed_key().to_vec(),
            true.encode(),
        );
    }
    RuntimeGenesisConfig::default().assimilate_storage(&mut storage)?;
    storage
        .top
        .insert(Params::<Runtime>::hashed_key().to_vec(), spec.encode());
    storage.top.insert(
        ProfileId::<Runtime>::hashed_key().to_vec(),
        profile_id(
            profile(
                spec.bootstrap_height,
                spec.pow_bootstrap_recovery,
                spec.bootstrap_ratification,
                spec.anchored_launch,
                spec.economy,
                spec.sessions,
                spec.mining_start_ms != 0,
            )
            .0,
        )
        .encode(),
    );
    Ok(storage)
}

/// Metadata constants such as System::Version depend on the selected genesis profile.
#[cfg(feature = "std")]
pub fn frame_metadata(spec: Option<&Genesis>) -> Result<Vec<u8>, String> {
    let storage = match spec {
        Some(spec) => genesis_storage(spec)?,
        None => Default::default(),
    };
    let mut ext = sp_io::TestExternalities::new(storage);
    Ok(ext.execute_with(|| {
        if spec.is_none() {
            EconomyEnabled::<Runtime>::put(true);
        }
        Runtime::metadata().encode()
    }))
}

pub const ERA: u32 = 42_000_000;
pub const INITIAL_SUBSIDY: u64 = 250_000_000;
pub fn subsidy(height: u32) -> u64 {
    if height == 0 {
        return 0;
    }
    INITIAL_SUBSIDY.checked_shr((height - 1) / ERA).unwrap_or(0)
}
/// SILT minted for the block at `height`. With `no-bridge-subsidy`, blocks
/// after the last mined block mint nothing: the founder-only finality bridge
/// keeps supply at the mined total until a later runtime (Silt v2) replaces it.
pub fn block_subsidy(height: u32) -> u64 {
    if cfg!(feature = "no-bridge-subsidy") && height > LAST_SUBSIDIZED {
        return 0;
    }
    subsidy(height)
}

/// SILT minted through `height` under [`block_subsidy`].
pub fn supply_through(height: u32) -> u64 {
    if cfg!(feature = "no-bridge-subsidy") {
        return issued_through(height.min(LAST_SUBSIDIZED));
    }
    issued_through(height)
}

/// The last mined mainnet block. Only `no-bridge-subsidy` builds use it.
pub const LAST_SUBSIDIZED: u32 = 400_000;

pub fn issued_through(height: u32) -> u64 {
    let mut remaining = height;
    let mut reward = INITIAL_SUBSIDY;
    let mut total = 0;
    while remaining > 0 && reward > 0 {
        let blocks = remaining.min(ERA);
        total += u64::from(blocks) * reward;
        remaining -= blocks;
        reward >>= 1;
    }
    total
}

pub fn committee() -> Vec<(Account, u64)> {
    Elected::<Runtime>::get()
        .into_iter()
        .map(|(candidate, backing)| {
            (
                if SessionsEnabled::<Runtime>::get() {
                    staking::signing_key(candidate)
                } else {
                    candidate
                },
                backing.values().sum(),
            )
        })
        .collect()
}

fn elect_funded_stake(seats: u16) -> Result<Exposures, String> {
    let mut candidates = Vec::new();
    let mut positions = Vec::new();
    let sessions = SessionsEnabled::<Runtime>::get();
    for (owner, grains) in Bonds::<Runtime>::iter() {
        if sessions && !staking::eligible(&owner) {
            continue;
        }
        candidates.push(owner);
        positions.push(BondedPosition {
            owner,
            id: 0,
            grains,
            targets: vec![owner],
        });
    }
    for (owner, (grains, targets)) in Nominees::<Runtime>::iter() {
        positions.push(BondedPosition {
            owner,
            id: 1,
            grains,
            targets,
        });
    }
    elect(seats, candidates, positions).map_err(|_| "invalid NPoS election".into())
}

#[cfg(feature = "std")]
pub fn projected_election() -> Result<(usize, u64), String> {
    let exposures = elect_funded_stake(Params::<Runtime>::get().seats)?;
    let backing = exposures.values().flat_map(|owners| owners.values()).sum();
    Ok((exposures.len(), backing))
}

fn install_election(exposures: Exposures) {
    #[cfg(feature = "sdk")]
    if sdk::transactions::Enabled::<Runtime>::get() {
        let count = exposures
            .values()
            .flat_map(|backers| backers.keys())
            .copied()
            .collect::<alloc::collections::BTreeSet<_>>()
            .len();
        sdk::transactions::RewardAccounts::<Runtime>::put(count as u64);
    }
    Elected::<Runtime>::put(exposures);
}

fn lock_election(spec: &Genesis) -> Result<(), String> {
    install_election(elect_funded_stake(spec.seats)?);
    Ok(())
}

fn funded(elected: &Exposures, min_members: u32, min_backing: u64) -> bool {
    let backing: u64 = elected.values().flat_map(|owners| owners.values()).sum();
    elected.len() >= min_members as usize && backing >= min_backing
}

fn launch_minimum(spec: &Genesis) -> u32 {
    #[cfg(feature = "launch-quorum-v28")]
    if let Some(count) = sdk::transactions::MinLaunchValidators::<Runtime>::get() {
        return count;
    }
    spec.min_signers
}

fn launch_candidates(spec: &Genesis, required: u32) -> Result<Exposures, String> {
    let elected = elect_funded_stake(spec.seats)?;
    #[cfg(feature = "instant-exit-v29")]
    if sdk_economy() {
        return Ok(staking::instant::founding_candidates(spec, required, elected));
    }
    let _ = required;
    Ok(elected)
}

// At the successor checkpoint the existing funded set continues for the first
// staking session if the new election cannot meet the genesis requirements.
fn update_launch_election(
    spec: &Genesis,
    minimum: u32,
    height: u32,
    changed_stake: bool,
) -> Result<(), String> {
    if let Some(first) = FirstElection::<Runtime>::get() {
        if height == first + (spec.snapshot_height - minimum) {
            let required = launch_minimum(spec);
            let successor = launch_candidates(spec, required)?;
            if funded(&successor, required, spec.min_signing_stake) {
                #[cfg(feature = "instant-exit-v29")]
                staking::instant::record_founding(&successor)?;
                install_election(successor);
            }
        }
    } else if height >= minimum && (height == minimum || changed_stake) {
        let required = launch_minimum(spec);
        #[cfg(feature = "sdk")]
        if sdk::transactions::Enabled::<Runtime>::get() {
            let totals = sdk::transactions::NativeTotals::<Runtime>::get();
            // These are necessary funding conditions. Passing them still requires
            // a complete NPoS election and a check of the actual elected backing.
            if totals.candidates < u64::from(required)
                || u128::from(totals.bonds)
                    < u128::from(required) * u128::from(spec.min_self_bond)
                || u128::from(totals.bonds) + u128::from(totals.nominations)
                    < u128::from(spec.min_signing_stake)
            {
                return Ok(());
            }
        }
        let first = launch_candidates(spec, required)?;
        if funded(&first, required, spec.min_signing_stake) {
            height
                .checked_add(spec.pow_blocks - minimum)
                .and_then(|h| h.checked_add(1))
                .ok_or("insufficient remaining block numbers for launch")?;
            #[cfg(feature = "instant-exit-v29")]
            staking::instant::record_founding(&first)?;
            install_election(first);
            FirstElection::<Runtime>::put(height);
        }
    }
    Ok(())
}

fn terminal_height(spec: &Genesis) -> Option<u32> {
    #[cfg(feature = "private-scp-v39")]
    if sdk::scp::active() { return Some(sdk::scp::TERMINAL); }
    if AnchoredLaunch::<Runtime>::get() {
        FirstElection::<Runtime>::get()
            .map(|h| h + (spec.pow_blocks - BootstrapHeight::<Runtime>::get()))
    } else {
        Some(spec.pow_blocks)
    }
}

fn add_balance(owner: &Account, grains: u64) -> Result<(), String> {
    Free::<Runtime>::try_mutate(owner, |balance| {
        let next = balance
            .checked_add(grains)
            .ok_or("native balance overflow")?;
        accounting::replace(accounting::Bucket::Free, *balance, next)?;
        *balance = next;
        Ok(())
    })
}

fn mature_reward(height: u32) -> Result<(), String> {
    if let Some((miner, amount)) = Immature::<Runtime>::take(height) {
        accounting::replace(accounting::Bucket::Immature, amount, 0)?;
        add_balance(&miner, amount)?;
    }
    Ok(())
}

pub const MAX_BLOCK_TRANSACTIONS: usize = 64;
pub const MAX_BLOCK_TX_BYTES: usize = 512 * 1024;

fn execute_transactions(
    genesis: &[u8; 32],
    spec: &Genesis,
    height: u32,
    txs: &[SignedTx],
) -> Result<u64, String> {
    if txs.len() > MAX_BLOCK_TRANSACTIONS
        || (EconomyEnabled::<Runtime>::get() && txs.encoded_size() > MAX_BLOCK_TX_BYTES)
    {
        return Err("block transaction capacity exceeded".into());
    }
    txs.iter().try_fold(0u64, |fees, tx| {
        fees.checked_add(apply_tx(genesis, spec, height, tx)?)
            .ok_or_else(|| "fee overflow".into())
    })
}

/// Execute eligible transactions in a disposable host overlay, in block order.
#[cfg(feature = "std")]
fn preview_actions<'a>(
    genesis: &[u8; 32],
    actions: impl Iterator<Item = &'a SignedTx>,
    strict: bool,
    pos: bool,
) -> Result<Vec<SignedTx>, String> {
    if pos != TerminalPow::<Runtime>::exists() || (pos && !EconomyEnabled::<Runtime>::get()) {
        return Err("transaction pool closed for this chain phase".into());
    }
    let height = System::block_number()
        .checked_add(1)
        .ok_or("height overflow")?;
    apply_scheduled_upgrade(height);
    mature_reward(height)?;
    let spec = Params::<Runtime>::get();
    let mut valid = Vec::new();
    let mut bytes = 0usize;
    let economic = EconomyEnabled::<Runtime>::get();
    if economic {
        economy::begin_block();
    }
    for tx in actions {
        let next_bytes = bytes.saturating_add(tx.encoded_size());
        let length_bytes = codec::Compact((valid.len() + 1) as u32).encoded_size();
        if valid.len() >= MAX_BLOCK_TRANSACTIONS
            || (economic && next_bytes.saturating_add(length_bytes) > MAX_BLOCK_TX_BYTES)
        {
            if strict {
                return Err("block transaction capacity exceeded".into());
            }
            continue;
        }
        let result = with_transaction_opaque_err(|| match apply_tx(genesis, &spec, height, tx) {
            Ok(_) => TransactionOutcome::Commit(Ok::<_, String>(())),
            Err(e) => TransactionOutcome::Rollback(Err(e)),
        })
        .map_err(|_| "could not open pool preview transaction".to_string())?;
        match result {
            Ok(()) => {
                bytes = next_bytes;
                valid.push(tx.clone());
            }
            Err(e) if strict => return Err(e),
            Err(_) => continue,
        }
    }
    Ok(valid)
}

#[cfg(feature = "std")]
pub fn preview_mining_actions<'a>(
    genesis: &[u8; 32],
    actions: impl Iterator<Item = &'a SignedTx>,
    strict: bool,
) -> Result<Vec<SignedTx>, String> {
    preview_actions(genesis, actions, strict, false)
}

#[cfg(feature = "std")]
pub fn preview_pos_actions<'a>(
    genesis: &[u8; 32],
    actions: impl Iterator<Item = &'a SignedTx>,
    strict: bool,
) -> Result<Vec<SignedTx>, String> {
    preview_actions(genesis, actions, strict, true)
}

fn debit_free(owner: &Account, amount: u64) -> Result<(), String> {
    Free::<Runtime>::try_mutate_exists(owner, |value| {
        let left = value
            .unwrap_or_default()
            .checked_sub(amount)
            .ok_or("insufficient free balance")?;
        accounting::replace(accounting::Bucket::Free, value.unwrap_or_default(), left)?;
        *value = (left > 0).then_some(left);
        Ok(())
    })
}

fn burn_free(owner: &Account, amount: u64) -> Result<(), String> {
    debit_free(owner, amount)?;

    NativeBurned::<Runtime>::try_mutate(|burned| {
        *burned = burned.checked_add(amount).ok_or("native burn overflow")?;
        Ok(())
    })
}

fn apply_tx(genesis: &[u8; 32], spec: &Genesis, height: u32, tx: &SignedTx) -> Result<u64, String> {
    apply_tx_with_outcome(genesis, spec, height, tx).map(|(fee, _)| fee)
}

fn apply_tx_with_outcome(
    genesis: &[u8; 32],
    spec: &Genesis,
    height: u32,
    tx: &SignedTx,
) -> Result<(u64, bool), String> {
    let account = account_auth::authenticate_tx(genesis, tx)?;
    apply_authenticated_tx(genesis, spec, height, tx, account)
}

fn apply_authenticated_tx(
    genesis: &[u8; 32],
    spec: &Genesis,
    height: u32,
    tx: &SignedTx,
    account: Account,
) -> Result<(u64, bool), String> {
    #[cfg(feature = "private-scp-v39")]
    if !sdk::scp::accepts_action(&tx.action) { return Err("native NPoS disabled in private SCP genesis".into()); }
    if tx.nonce != NextNonce::<Runtime>::get(account) {
        return Err("invalid account nonce".into());
    }
    let fee = if EconomyEnabled::<Runtime>::get() {
        economy::execute_signed(genesis, spec, height, &account, tx)?
    } else {
        if !matches!(tx.action, Action::Transfer { .. })
            && FirstElection::<Runtime>::get().is_some_and(|first| {
                height > first + (spec.snapshot_height - BootstrapHeight::<Runtime>::get())
            })
        {
            return Err("staking is closed after the final election in this fixed session".into());
        }
        basic_action(spec, &account, &tx.action)?;
        (0, true)
    };
    NextNonce::<Runtime>::insert(account, tx.nonce.checked_add(1).ok_or("nonce overflow")?);
    account_auth::remember(account, &tx.auth);
    Ok(fee)
}

fn basic_action(spec: &Genesis, account: &Account, action: &Action) -> Result<(), String> {
    let quantity = match action {
        Action::Bond { amount }
        | Action::Transfer { amount, .. }
        | Action::Nominate { amount, .. } => *amount,
        Action::Paid { .. } => return Err("unexpected nested economic action".into()),
    };
    if quantity == 0 {
        return Err("zero amount".into());
    }
    let old_free = Free::<Runtime>::get(account);
    let free = old_free
        .checked_sub(quantity)
        .ok_or("insufficient free balance")?;
    accounting::replace(accounting::Bucket::Free, old_free, free)?;
    Free::<Runtime>::insert(account, free);
    match action {
        Action::Transfer { to, .. } => add_balance(to, quantity)?,
        Action::Bond { .. } => {
            if SessionsEnabled::<Runtime>::get() && !staking::can_bond(account) {
                return Err("validator identity unavailable".into());
            }
            let previous = Bonds::<Runtime>::get(account);
            let bonded = previous.checked_add(quantity).ok_or("bond overflow")?;
            if bonded < spec.min_self_bond {
                return Err("candidate self-bond below minimum".into());
            }
            accounting::replace(accounting::Bucket::Bonds, previous, bonded)?;
            Bonds::<Runtime>::insert(account, bonded);
            #[cfg(feature = "staking-payee-v34")]
            if previous == 0 { staking::payee::refresh(account); }
        }
        Action::Nominate { targets, .. } => {
            if targets.is_empty() || targets.len() > MAX_NOMINEES {
                return Err("invalid nomination size".into());
            }
            let mut targets = targets.clone();
            targets.sort_unstable();
            if targets.windows(2).any(|pair| pair[0] == pair[1])
                || targets
                    .iter()
                    .any(|who| !Bonds::<Runtime>::contains_key(who))
            {
                return Err("invalid or repeated nomination target".into());
            }
            let previous = Nominees::<Runtime>::get(account)
                .map(|(amount, _)| amount)
                .unwrap_or(0);
            let value = previous
                .checked_add(quantity)
                .ok_or("nomination overflow")?;
            accounting::replace(accounting::Bucket::Nominations, previous, value)?;
            Nominees::<Runtime>::insert(account, (value, targets));
            #[cfg(feature = "staking-payee-v34")]
            if previous == 0 { staking::payee::refresh(account); }
        }
        Action::Paid { .. } => return Err("unexpected nested economic action".into()),
    }
    Ok(())
}

// Historical native profiles pay the entire elected exposure.
fn pay_elected(reward: u64, height: u32) -> Result<(), String> {
    let exposure = Elected::<Runtime>::get();
    distribute_reward(exposure.values(), reward, height).map(|_| ())
}

type RoundingCutoff = Option<(u64, Account)>;

/// Split the entire reward among the supplied exposures. An owner backing
/// several signers is rounded once, after summing those active allocations.
fn distribute_reward<'a>(
    exposures: impl Iterator<Item = &'a BTreeMap<Account, u64>>,
    reward: u64,
    height: u32,
) -> Result<(u64, RoundingCutoff), String> {
    let mut owners = BTreeMap::<Account, u64>::new();
    for exposure in exposures {
        for (&who, &grains) in exposure {
            *owners.entry(who).or_default() += grains;
        }
    }
    let total: u64 = owners.values().sum();
    if total == 0 {
        return Err("election has no backing".into());
    }
    let mut remainder = reward;
    let mut shares = Vec::new();
    for (owner, stake) in owners {
        let numerator = u128::from(stake) * u128::from(reward);
        let whole = (numerator / u128::from(total)) as u64;
        remainder -= whole;
        shares.push((owner, whole, (numerator % u128::from(total)) as u64));
    }
    shares.sort_unstable_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    let cutoff = remainder.checked_sub(1).map(|i| {
        let (owner, _, rem) = shares[i as usize];
        (rem, owner)
    });
    #[cfg(feature = "staking-payee-v34")]
    let mut batch = staking::payee::Payout::new();
    for (i, (owner, whole, _)) in shares.into_iter().enumerate() {
        let credit = whole + u64::from((i as u64) < remainder);
        if credit > 0 || !cfg!(feature = "sdk") {
            #[cfg(feature = "staking-payee-v34")]
            batch.credit(&owner, reward_buy::reserve_purchase(&owner, credit, height)?)?;
            #[cfg(not(feature = "staking-payee-v34"))]
            reward_buy::credit_staking_reward(&owner, credit, height)?;
        }
    }
    #[cfg(feature = "staking-payee-v34")]
    batch.finish()?;
    Ok((total, cutoff))
}

/// Only call after the import verifier has authenticated the PoW seal or
/// certificate against the parent state. Failure rolls back all FRAME writes.
pub fn apply_block(
    genesis: &[u8; 32],
    parent: &[u8; 32],
    height: u32,
    body: &Payload,
) -> Result<Header, String> {
    with_transaction_opaque_err(|| {
        let result = execute(genesis, parent, height, body);
        if result.is_ok() {
            TransactionOutcome::Commit(result)
        } else {
            TransactionOutcome::Rollback(result)
        }
    })
    .map_err(|_| "could not open storage transaction".to_string())??;
    // The FRAME transaction-level storage key is gone before finalization.
    Ok(System::finalize())
}

// SCALE entry point for the SDK Wasm executor. The host has already verified
// the block envelope and supplies the parent state as externalities.
#[cfg(target_arch = "wasm32")]
sp_core::wasm_export_functions! {
    fn silt_apply_block(genesis: [u8; 32], parent: [u8; 32], height: u32, body: Payload) -> Result<Header, String> {
        apply_block(&genesis, &parent, height, &body)
    }
}

// The last v7 committee certifies the upgrade block. The new session clock
// starts after that block's transactions and outgoing backing have been paid.
pub fn session_upgrade_due(height: u32) -> bool {
    let at = SessionUpgradeAt::<Runtime>::get();
    at != 0
        && height >= at
        && TerminalPow::<Runtime>::exists()
        && !SessionsEnabled::<Runtime>::get()
}
fn apply_scheduled_upgrade(height: u32) {
    if !cfg!(feature = "pre-session-upgrade") && session_upgrade_due(height) {
        SessionsEnabled::<Runtime>::put(true);
        ProfileId::<Runtime>::put(profile_id(stored_profile().0));
        SessionUpgradedAt::<Runtime>::put(height);
    }
}

fn execute(
    genesis: &[u8; 32],
    parent: &[u8; 32],
    height: u32,
    body: &Payload,
) -> Result<(), String> {
    #[cfg(feature = "private-scp-v39")]
    if sdk::scp::active() && height > sdk::scp::TERMINAL {
        return Err("use SDK block execution for the private SCP handoff".into());
    }
    if System::block_number().checked_add(1) != Some(height) {
        return Err("nonconsecutive block height".into());
    }
    if ProfileId::<Runtime>::get() != profile_id(stored_profile().0) {
        return Err("unsupported native consensus profile".into());
    }
    apply_scheduled_upgrade(height);
    System::reset_events();
    System::initialize(&height, &(*parent).into(), &Default::default());
    System::note_finished_initialize();
    System::note_extrinsic(body.encode());
    begin_ledger(height)?;
    let spec = Params::<Runtime>::get();
    let pos_active = TerminalPow::<Runtime>::exists();
    match body {
        Payload::Pow { miner, txs } => {
            if pos_active {
                return Err("mining closed".into());
            }
            let fees = execute_transactions(genesis, &spec, height, txs)?;
            let changed_stake = txs
                .iter()
                .any(|tx| !matches!(tx.action, Action::Transfer { .. }));
            settle_pow(&spec, height, miner, fees, changed_stake)?;
        }
        Payload::Pos => {
            if EconomyEnabled::<Runtime>::get() && pos_active {
                return Err("economic PoS blocks must commit their transaction list".into());
            }
            settle_pos(&spec, height, parent, 0)?;
        }
        Payload::PosTransactions { txs } => {
            if !EconomyEnabled::<Runtime>::get() || !pos_active {
                return Err("economic transactions require the finalized handoff".into());
            }
            let fees = execute_transactions(genesis, &spec, height, txs)?;
            settle_pos(&spec, height, parent, fees)?;
        }
    }
    finish_ledger(&spec, height)?;
    System::note_applied_extrinsic(&Ok(Default::default()), Default::default());
    System::note_finished_extrinsics();
    Ok(())
}

fn begin_ledger(height: u32) -> Result<(), String> {
    mature_reward(height)?;
    if EconomyEnabled::<Runtime>::get() {
        economy::begin_block();
    }
    Ok(())
}

fn settle_pow(
    spec: &Genesis,
    height: u32,
    miner: &Account,
    fees: u64,
    changed_stake: bool,
) -> Result<(), String> {
    let reward = subsidy(height);
    let payout = reward.checked_add(fees).ok_or("coinbase overflow")?;
    if payout > 0 {
        let unlock = height
            .checked_add(spec.maturity)
            .ok_or("coinbase unlock overflow")?;
        let before = Immature::<Runtime>::get(unlock).map_or(0, |row| row.1);
        accounting::replace(accounting::Bucket::Immature, before, payout)?;
        Immature::<Runtime>::insert(unlock, (*miner, payout));
    }
    PowIssued::<Runtime>::put(PowIssued::<Runtime>::get() + reward);
    #[cfg(feature = "private-scp-v39")]
    if sdk::scp::active() {
        if height > sdk::scp::TERMINAL { return Err("mining closed at the SCP handoff".into()); }
        return Ok(());
    }
    let bootstrap_height = BootstrapHeight::<Runtime>::get();
    if AnchoredLaunch::<Runtime>::get() {
        update_launch_election(spec, bootstrap_height, height, changed_stake)?;
    } else if height == bootstrap_height || height == spec.snapshot_height {
        lock_election(spec)?;
    }
    Ok(())
}

fn settle_pos(spec: &Genesis, height: u32, parent: &[u8; 32], fees: u64) -> Result<(), String> {
    settle_staking_block(spec, height, parent, fees, pay_elected)
}

fn settle_staking_block(
    spec: &Genesis,
    height: u32,
    parent: &[u8; 32],
    fees: u64,
    pay: impl FnOnce(u64, u32) -> Result<(), String>,
) -> Result<(), String> {
    if !TerminalPow::<Runtime>::exists() {
        if terminal_height(spec).and_then(|h| h.checked_add(1)) != Some(height) {
            return Err("first PoS child must extend the checkpoint".into());
        }
        let members = committee();
        if members.len() < spec.min_signers as usize
            || members.iter().map(|m| m.1).sum::<u64>() < spec.min_signing_stake
        {
            return Err("insufficient elected checkpoint backing".into());
        }
        TerminalPow::<Runtime>::put(parent);
    }
    let reward = block_subsidy(height);
    pay(
        reward.checked_add(fees).ok_or("staking payout overflow")?,
        height,
    )?;
    reward_buy::on_block(height)?;
    PosIssued::<Runtime>::put(PosIssued::<Runtime>::get() + reward);
    Ok(())
}

fn finish_ledger(spec: &Genesis, height: u32) -> Result<(), String> {
    #[cfg(feature = "private-scp-v39")]
    if sdk::scp::active() { return audit(height); }
    if SessionsEnabled::<Runtime>::get() && TerminalPow::<Runtime>::exists() {
        staking::turnover(spec, height)?;
    }
    audit(height)
}

fn audit(height: u32) -> Result<(), String> {
    let pow = PowIssued::<Runtime>::get();
    let pos = PosIssued::<Runtime>::get();
    if pow.checked_add(pos) != Some(supply_through(height)) {
        return Err("issuance disagrees with the subsidy schedule".into());
    }
    if TerminalPow::<Runtime>::exists() {
        let cutoff =
            terminal_height(&Params::<Runtime>::get()).ok_or("missing funded launch election")?;
        if pow != issued_through(cutoff) || height <= cutoff {
            return Err("handoff issuance mismatch".into());
        }
    } else if pos != 0 {
        return Err("premature PoS issuance".into());
    }
    let holdings = accounting::block_holdings()?;
    let economic_custody = if EconomyEnabled::<Runtime>::get() {
        u128::from(market::native_escrow())
            + u128::from(reward_buy::native_escrow())
            + u128::from(services::native_escrow())
            + u128::from(economy::sponsor_escrow())
            + u128::from(staking::unbonding_total())
            + u128::from(NativeBurned::<Runtime>::get())
    } else {
        0
    };
    #[cfg(feature = "private-scp-v39")]
    let economic_custody = economic_custody + sdk::scp::custody();
    if holdings + economic_custody != u128::from(supply_through(height)) {
        return Err("balances and issuance disagree".into());
    }
    Ok(())
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Status {
    pub profile_version: u32,
    pub profile_id: [u8; 32],
    pub height: u32,
    pub snapshot_height: u32,
    #[serde(skip_serializing_if = "is_zero")]
    pub bootstrap_height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_election: Option<u32>,
    pub pow_issued: u64,
    pub pos_issued: u64,
    pub total_issued: u64,
    #[serde(skip_serializing_if = "zero_grains")]
    pub native_burned: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub receipts: Vec<economy::Receipt>,
    pub pos_active: bool,
    pub terminal_pow_hash: Option<[u8; 32]>,
    pub balances: Vec<(Account, u64)>,
    pub bonds: Vec<(Account, u64)>,
    pub nominations: Vec<(Account, u64, Vec<Account>)>,
    pub immature: Vec<(u32, Account, u64)>,
    pub nonces: Vec<(Account, u64)>,
    pub committee: Vec<(Account, u64)>,
}

fn zero_grains(v: &u64) -> bool {
    *v == 0
}

fn is_zero(height: &u32) -> bool {
    *height == 0
}

pub fn status() -> Status {
    let pow_issued = PowIssued::<Runtime>::get();
    let pos_issued = PosIssued::<Runtime>::get();
    let terminal_pow_hash = TerminalPow::<Runtime>::get();
    let mut balances: Vec<_> = Free::<Runtime>::iter().collect();
    let mut bonds: Vec<_> = Bonds::<Runtime>::iter().collect();
    let mut nonces: Vec<_> = NextNonce::<Runtime>::iter().collect();
    let mut nominations: Vec<_> = Nominees::<Runtime>::iter()
        .map(|(who, (v, t))| (who, v, t))
        .collect();
    let mut immature: Vec<_> = Immature::<Runtime>::iter()
        .map(|(h, (who, v))| (h, who, v))
        .collect();
    balances.sort_unstable();
    bonds.sort_unstable();
    nonces.sort_unstable();
    nominations.sort_unstable();
    immature.sort_unstable();
    Status {
        profile_version: stored_profile().1,
        profile_id: ProfileId::<Runtime>::get(),
        height: System::block_number(),
        snapshot_height: Params::<Runtime>::get().snapshot_height,
        bootstrap_height: BootstrapHeight::<Runtime>::get(),
        first_election: FirstElection::<Runtime>::get(),
        pow_issued,
        pos_issued,
        total_issued: pow_issued + pos_issued,
        native_burned: NativeBurned::<Runtime>::get(),
        receipts: economy::receipts(),
        pos_active: terminal_pow_hash.is_some(),
        terminal_pow_hash,
        balances,
        bonds,
        nominations,
        immature,
        nonces,
        committee: committee(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use silt_consensus::Signer;
    const DOMAIN: [u8; 32] = [9; 32];
    fn config() -> Genesis {
        Genesis {
            pow_blocks: 6,
            snapshot_height: 4,
            bootstrap_height: 0,
            pow_bootstrap_recovery: false,
            bootstrap_ratification: false,
            anchored_launch: false,
            economy: false,
            mining_start_ms: 0,
            session_upgrade_at: 0,
            sessions: false,
            difficulty: 1,
            seats: 2,
            min_signers: 2,
            min_signing_stake: 15,
            min_self_bond: 5,
            maturity: 1,
        }
    }
    fn pow(miner: Account, txs: Vec<SignedTx>) -> Payload {
        Payload::Pow { miner, txs }
    }
    fn tx(signer: &Signer, nonce: u64, action: Action) -> SignedTx {
        let auth = signer.sign_action(&DOMAIN, &(nonce, &action).encode());
        SignedTx {
            nonce,
            action,
            auth,
        }
    }
    fn apply(height: u32, payload: &Payload) -> Result<(), String> {
        apply_block(&DOMAIN, &[height as u8 - 1; 32], height, payload).map(|_| ())
    }

    #[test]
    fn funded_npos_checkpoint_and_sibling_issue_once_on_their_own_history() {
        let a = Signer::from_seed(&[1; 32]);
        let b = Signer::from_seed(&[2; 32]);
        let n = Signer::from_seed(&[3; 32]);
        let checkpoint = || {
            let mut state = sp_io::TestExternalities::new(genesis_storage(&config()).unwrap());
            state.execute_with(|| {
                apply(1, &pow(a.account(), vec![])).unwrap();
                apply(
                    2,
                    &pow(b.account(), vec![tx(&a, 0, Action::Bond { amount: 10 })]),
                )
                .unwrap();
                apply(
                    3,
                    &pow(n.account(), vec![tx(&b, 0, Action::Bond { amount: 5 })]),
                )
                .unwrap();
                let vote = tx(
                    &n,
                    0,
                    Action::Nominate {
                        amount: 100,
                        targets: vec![a.account(), b.account()],
                    },
                );
                apply(4, &pow(a.account(), vec![vote])).unwrap();
                apply(5, &pow(a.account(), vec![])).unwrap();
                assert!(apply(6, &Payload::Pos).is_err());
                apply(6, &pow(a.account(), vec![])).unwrap();
                assert_eq!(committee().len(), 2);
                assert_eq!(committee().iter().map(|c| c.1).sum::<u64>(), 115);
            });
            state
        };
        let mut canonical = checkpoint();
        let mut provisional = checkpoint();
        provisional.execute_with(|| {
            apply(
                7,
                &pow(
                    n.account(),
                    vec![tx(
                        &a,
                        1,
                        Action::Transfer {
                            to: n.account(),
                            amount: 10_000,
                        },
                    )],
                ),
            )
            .unwrap();
            assert_eq!(status().pow_issued, 7 * INITIAL_SUBSIDY);
            let before = status();
            assert!(apply(8, &Payload::Pos).is_err());
            assert_eq!(status(), before);
        });
        canonical.execute_with(|| {
            apply(7, &Payload::Pos).unwrap();
            let after = status();
            assert_eq!(
                (after.pow_issued, after.pos_issued, after.total_issued),
                (6 * INITIAL_SUBSIDY, INITIAL_SUBSIDY, 7 * INITIAL_SUBSIDY)
            );
            assert_eq!(after.terminal_pow_hash, Some([6; 32]));
            assert_eq!(NextNonce::<Runtime>::get(a.account()), 1);
            assert!(apply(7, &Payload::Pos).is_err());
            assert!(apply(8, &pow(a.account(), vec![])).is_err());
            assert_eq!(status(), after);
            apply(8, &Payload::Pos).unwrap();
        });
    }

    #[test]
    fn split_terminal_blocks_keep_the_same_snapshot_and_one_subsidy_per_height() {
        let a = Signer::from_seed(&[1; 32]);
        let b = Signer::from_seed(&[2; 32]);
        let c = Signer::from_seed(&[3; 32]);
        let n = Signer::from_seed(&[4; 32]);
        let spec = Genesis {
            pow_blocks: 32,
            snapshot_height: 24,
            ..config()
        };
        let branch = |renominate| {
            let mut ext = sp_io::TestExternalities::new(genesis_storage(&spec).unwrap());
            ext.execute_with(|| {
                let mut parent = DOMAIN;
                let mut anchor = None;
                let mut snapshot = None;
                for height in 1..=32 {
                    let (miner, transactions) = match height {
                        1 => (a.account(), vec![]),
                        2 => (b.account(), vec![tx(&a, 0, Action::Bond { amount: 25 })]),
                        3 => (n.account(), vec![tx(&b, 0, Action::Bond { amount: 15 })]),
                        4 => (c.account(), vec![]),
                        5 => (n.account(), vec![tx(&c, 0, Action::Bond { amount: 5 })]),
                        24 => (
                            n.account(),
                            vec![tx(
                                &n,
                                0,
                                Action::Nominate {
                                    amount: 30,
                                    targets: vec![b.account()],
                                },
                            )],
                        ),
                        32 if renominate => (
                            c.account(),
                            vec![tx(
                                &n,
                                1,
                                Action::Nominate {
                                    amount: 500,
                                    targets: vec![c.account()],
                                },
                            )],
                        ),
                        32 => (a.account(), vec![]),
                        _ => (n.account(), vec![]),
                    };
                    let header =
                        apply_block(&DOMAIN, &parent, height, &pow(miner, transactions)).unwrap();
                    parent = header.hash().0;
                    if height == 23 {
                        assert!(committee().is_empty());
                    }
                    if height == spec.snapshot_height {
                        anchor = Some(parent);
                        assert_eq!(
                            committee().into_iter().collect::<BTreeMap<_, _>>(),
                            BTreeMap::from([(a.account(), 25), (b.account(), 45)])
                        );
                        snapshot = Some(Elected::<Runtime>::get());
                    }
                }
                assert_eq!(
                    Nominees::<Runtime>::get(n.account()).unwrap(),
                    if renominate {
                        (530, vec![c.account()])
                    } else {
                        (30, vec![b.account()])
                    }
                );
                assert_eq!(Some(Elected::<Runtime>::get()), snapshot);
                let terminal = parent;
                let header = apply_block(&DOMAIN, &terminal, 33, &Payload::Pos).unwrap();
                let after = status();
                assert_eq!(after.terminal_pow_hash, Some(terminal));
                assert_eq!(
                    (after.pow_issued, after.pos_issued, after.total_issued),
                    (32 * INITIAL_SUBSIDY, INITIAL_SUBSIDY, 33 * INITIAL_SUBSIDY)
                );
                assert!(apply_block(&DOMAIN, &terminal, 33, &Payload::Pos).is_err());
                assert!(
                    apply_block(&DOMAIN, &header.hash().0, 34, &pow(c.account(), vec![])).is_err()
                );
                assert_eq!(status(), after);
                (anchor.unwrap(), terminal, snapshot.unwrap())
            })
        };
        let left = branch(true);
        let right = branch(false);
        assert_eq!(left.0, right.0);
        assert_ne!(left.1, right.1);
        assert_eq!(left.2, right.2);
    }

    #[test]
    fn election_must_be_fundable_before_the_terminal_block() {
        let mut spec = config();
        for height in [0, spec.pow_blocks, spec.pow_blocks + 1] {
            spec.snapshot_height = height;
            assert!(genesis_storage(&spec).is_err());
        }
        spec.snapshot_height = 3;
        spec.maturity = 2;
        spec.min_signing_stake = INITIAL_SUBSIDY;
        assert!(genesis_storage(&spec).is_ok());
        spec.min_signing_stake += 1;
        assert!(genesis_storage(&spec)
            .unwrap_err()
            .contains("election snapshot"));
    }

    #[test]
    fn both_mined_elections_pay_only_the_miner_and_the_successor_earns_from_handoff() {
        let a = Signer::from_seed(&[1; 32]);
        let b = Signer::from_seed(&[2; 32]);
        let spec = Genesis {
            bootstrap_height: 4,
            snapshot_height: 8,
            pow_blocks: 10,
            seats: 1,
            min_signers: 1,
            min_signing_stake: 10,
            ..config()
        };
        let state = genesis_storage(&spec).unwrap();
        let alternate = Genesis {
            bootstrap_height: 5,
            ..spec.clone()
        };
        assert_ne!(state.top, genesis_storage(&alternate).unwrap().top);
        assert!(genesis_storage(&Genesis {
            bootstrap_height: 6,
            ..spec
        })
        .is_err());
        sp_io::TestExternalities::new(state).execute_with(|| {
            assert_eq!(status().profile_version, 3);
            for h in 1..=10 {
                let txs = match h {
                    2 => vec![tx(&a, 0, Action::Bond { amount: 10 })],
                    3 => vec![tx(&b, 0, Action::Bond { amount: 5 })],
                    8 => vec![tx(&b, 1, Action::Bond { amount: 20 })],
                    _ => vec![],
                };
                let miner = if h == 2 { b.account() } else { a.account() };
                apply(h, &pow(miner, txs)).unwrap();
                if (4..8).contains(&h) {
                    assert_eq!(committee(), vec![(a.account(), 10)]);
                } else if h >= 8 {
                    assert_eq!(committee(), vec![(b.account(), 25)]);
                }
                assert_eq!(PowIssued::<Runtime>::get(), issued_through(h));
                assert_eq!(PosIssued::<Runtime>::get(), 0);
            }
            let free = Free::<Runtime>::get(b.account());
            apply(11, &Payload::Pos).unwrap();
            assert_eq!(Free::<Runtime>::get(b.account()) - free, INITIAL_SUBSIDY);
            assert!(apply(11, &Payload::Pos).is_err());
            assert_eq!(PosIssued::<Runtime>::get(), INITIAL_SUBSIDY);
        });
    }

    #[test]
    fn unfunded_launch_mines_beyond_the_nominal_handoff_until_a_late_bond_qualifies() {
        let validator = Signer::from_seed(&[17; 32]);
        let spec = Genesis {
            anchored_launch: true,
            bootstrap_height: 4,
            snapshot_height: 8,
            pow_blocks: 10,
            seats: 1,
            min_signers: 1,
            min_signing_stake: 50,
            maturity: 12,
            ..config()
        };
        let mut ext = sp_io::TestExternalities::new(genesis_storage(&spec).unwrap());
        ext.execute_with(|| {
            for h in 1..=14 {
                assert!(apply(h, &Payload::Pos).is_err());
                let actions = match h {
                    13 => vec![tx(&validator, 0, Action::Bond { amount: 49 })],
                    14 => vec![tx(&validator, 1, Action::Bond { amount: 1 })],
                    _ => vec![],
                };
                apply(h, &pow(validator.account(), actions)).unwrap();
                assert_eq!(status().first_election, (h == 14).then_some(14));
            }
            for height in 15..=20 {
                assert!(apply(height, &Payload::Pos).is_err());
                apply(height, &pow(validator.account(), vec![])).unwrap();
            }
            apply(21, &Payload::Pos).unwrap();
            let first = status();
            assert_eq!(first.pow_issued, issued_through(20));
            assert_eq!(first.pos_issued, subsidy(21));
            assert_eq!(first.total_issued, issued_through(21));
        });
    }

    #[test]
    fn anchored_launch_keeps_funding_open_and_retains_viable_backing_at_the_successor() {
        let a = Signer::from_seed(&[21; 32]);
        let b = Signer::from_seed(&[22; 32]);
        let voter = Signer::from_seed(&[23; 32]);
        let spec = Genesis {
            anchored_launch: true,
            bootstrap_height: 4,
            snapshot_height: 8,
            pow_blocks: 10,
            seats: 1,
            min_signers: 1,
            min_signing_stake: 150,
            ..config()
        };
        assert!(genesis_storage(&Genesis {
            pow_bootstrap_recovery: true,
            ..spec.clone()
        })
        .is_err());
        let mut ext = sp_io::TestExternalities::new(genesis_storage(&spec).unwrap());
        ext.execute_with(|| {
            assert_eq!(status().profile_version, 6);
            for h in 1..=6 {
                let miner = match h {
                    2 => b.account(),
                    3 => voter.account(),
                    _ => a.account(),
                };
                apply(h, &pow(miner, vec![])).unwrap();
                assert_eq!(status().first_election, None);
                assert!(committee().is_empty());
            }
            let bonds = vec![
                tx(&a, 0, Action::Bond { amount: 100 }),
                tx(&b, 0, Action::Bond { amount: 5 }),
                tx(
                    &voter,
                    0,
                    Action::Nominate {
                        amount: 100,
                        targets: vec![a.account()],
                    },
                ),
            ];
            apply(7, &pow(a.account(), bonds)).unwrap();
            assert_eq!(status().first_election, Some(7));
            assert_eq!(committee(), vec![(a.account(), 200)]);
            for h in 8..=13 {
                assert!(apply(h, &Payload::Pos).is_err());
                let actions = if h == 10 {
                    vec![tx(
                        &voter,
                        1,
                        Action::Nominate {
                            amount: 1,
                            targets: vec![b.account()],
                        },
                    )]
                } else {
                    vec![]
                };
                if h == 12 {
                    assert!(apply(
                        h,
                        &pow(a.account(), vec![tx(&a, 1, Action::Bond { amount: 10 })])
                    )
                    .is_err());
                }
                apply(h, &pow(a.account(), actions)).unwrap();
                assert_eq!(status().first_election, Some(7));
                assert_eq!(committee(), vec![(a.account(), 200)]);
                if h >= 10 {
                    assert_eq!(projected_election().unwrap(), (1, 106));
                }
            }
            let balances_before = (
                Free::<Runtime>::get(a.account()),
                Free::<Runtime>::get(voter.account()),
                Free::<Runtime>::get(b.account()),
            );
            let old_bonds = status().bonds;
            let old_nominations = status().nominations;
            apply(14, &Payload::Pos).unwrap();
            let first = status();
            assert_eq!(first.pow_issued, issued_through(13));
            assert_eq!(first.pos_issued, subsidy(14));
            assert_eq!(first.total_issued, issued_through(14));
            assert_eq!(
                Free::<Runtime>::get(a.account()) - balances_before.0,
                subsidy(13) + subsidy(14) / 2
            );
            assert_eq!(
                Free::<Runtime>::get(voter.account()) - balances_before.1,
                subsidy(14) / 2
            );
            assert_eq!(Free::<Runtime>::get(b.account()), balances_before.2);
            assert_eq!(first.bonds, old_bonds);
            assert_eq!(first.nominations, old_nominations);
            assert!(apply(14, &Payload::Pos).is_err());
            assert!(apply(15, &pow(a.account(), vec![])).is_err());
            assert_eq!(first, status());
        });
    }

    #[test]
    fn bootstrap_recovery_is_a_genesis_rule_and_preserves_the_subsidy_schedule() {
        let bootstrap = Genesis {
            pow_blocks: 10,
            snapshot_height: 8,
            bootstrap_height: 4,
            ..config()
        };
        let recovery = Genesis {
            pow_bootstrap_recovery: true,
            ..bootstrap.clone()
        };
        let v3 = genesis_storage(&bootstrap).unwrap();
        let v4 = genesis_storage(&recovery).unwrap();
        let v5 = genesis_storage(&Genesis {
            bootstrap_ratification: true,
            ..recovery.clone()
        })
        .unwrap();
        assert!(genesis_storage(&Genesis {
            bootstrap_ratification: true,
            ..bootstrap
        })
        .is_err());
        let params_key = Params::<Runtime>::hashed_key();
        assert_eq!(
            v3.top.get(params_key.as_slice()),
            v4.top.get(params_key.as_slice())
        );
        assert_ne!(v3.top, v4.top);
        assert_eq!(
            v4.top.get(params_key.as_slice()),
            v5.top.get(params_key.as_slice())
        );
        assert_ne!(v4.top, v5.top);
        assert!(genesis_storage(&Genesis {
            bootstrap_height: 0,
            ..recovery
        })
        .is_err());
        for (storage, version) in [(v3, 3), (v4, 4), (v5, 5)] {
            sp_io::TestExternalities::new(storage).execute_with(|| {
                assert_eq!(status().profile_version, version);
                apply(1, &pow([7; 32], vec![])).unwrap();
                assert_eq!(
                    (status().pow_issued, status().pos_issued),
                    (INITIAL_SUBSIDY, 0)
                );
            });
        }
    }

    #[test]
    fn unauthorized_or_invalid_later_call_rolls_back_maturities_and_entire_block() {
        let signer = Signer::from_seed(&[1; 32]);
        let mut ext = sp_io::TestExternalities::new(genesis_storage(&config()).unwrap());
        ext.execute_with(|| {
            apply(1, &pow(signer.account(), vec![])).unwrap();
            let before = status();
            let bond = tx(&signer, 0, Action::Bond { amount: 10 });
            let mut invalid = tx(&signer, 1, Action::Bond { amount: 10 });
            invalid.action = Action::Bond { amount: 11 };
            assert!(apply(2, &pow(signer.account(), vec![bond.clone(), invalid])).is_err());
            assert_eq!(status(), before);
            assert!(apply_block(
                &[8; 32],
                &[1; 32],
                2,
                &pow(signer.account(), vec![bond.clone()])
            )
            .is_err());
            assert_eq!(status(), before);
            apply(2, &pow(signer.account(), vec![bond])).unwrap();
            assert_eq!(status().bonds, vec![(signer.account(), 10)]);
        });
    }

    #[test]
    fn frame_header_matches_the_committed_externalities_and_encoded_body() {
        use sp_runtime::traits::{Hash, Header as _};
        let mut ext = sp_io::TestExternalities::new_with_state_version(
            genesis_storage(&config()).unwrap(),
            sp_runtime::StateVersion::V1,
        );
        ext.execute_with(|| {
            let parent = [7; 32];
            let body = pow([1; 32], vec![]);
            let header = apply_block(&DOMAIN, &parent, 1, &body).unwrap();
            let actual = sp_io::storage::root(sp_runtime::StateVersion::V1);
            assert_eq!(header.state_root().as_bytes(), actual.as_slice());
            assert_eq!(
                *header.extrinsics_root(),
                BlakeTwo256::ordered_trie_root(vec![body.encode()], sp_runtime::StateVersion::V1)
            );
            assert_eq!(System::parent_hash().as_bytes(), &parent);
            assert_eq!(System::block_hash(0).as_bytes(), &parent);
        });
    }

    #[test]
    fn alternate_native_profile_commits_a_different_genesis_and_fails_import() {
        use sp_runtime::traits::Hash;
        let normal = genesis_storage(&config()).unwrap();
        let mut previous = normal.clone();
        previous.top.insert(
            ProfileId::<Runtime>::hashed_key().to_vec(),
            [0u8; 32].encode(),
        );
        let state_root = |storage: sp_core::storage::Storage| {
            BlakeTwo256::trie_root(
                storage.top.into_iter().collect(),
                sp_runtime::StateVersion::V1,
            )
        };
        assert_ne!(state_root(normal), state_root(previous.clone()));
        sp_io::TestExternalities::new(previous).execute_with(|| {
            assert_eq!(
                apply(1, &pow([1; 32], vec![])).unwrap_err(),
                "unsupported native consensus profile"
            );
            assert_eq!(System::block_number(), 0);
        });
    }

    #[test]
    fn mining_rewards_mature_across_staking_blocks_without_reissuance() {
        let signer = Signer::from_seed(&[12; 32]);
        let spec = Genesis {
            maturity: 3,
            seats: 1,
            min_signers: 1,
            min_self_bond: 15,
            ..config()
        };
        let state = genesis_storage(&spec).unwrap();
        sp_io::TestExternalities::new(state).execute_with(|| {
            for h in 1..=6 {
                let miner = if h == 1 {
                    signer.account()
                } else {
                    [h as u8; 32]
                };
                let txs = if h == 4 {
                    vec![tx(&signer, 0, Action::Bond { amount: 15 })]
                } else {
                    vec![]
                };
                apply(h, &pow(miner, txs)).unwrap();
            }
            let last_mined = status();
            assert_eq!(last_mined.immature.len(), 3);
            assert_eq!(last_mined.pow_issued, 6 * INITIAL_SUBSIDY);
            for (unlock, miner, amount) in last_mined.immature {
                let previous_signer = Free::<Runtime>::get(signer.account());
                assert_eq!(Free::<Runtime>::get(miner), 0);
                apply(unlock, &Payload::Pos).unwrap();
                assert_eq!(Free::<Runtime>::get(miner), amount);
                assert_eq!(amount, INITIAL_SUBSIDY);
                assert_eq!(
                    Free::<Runtime>::get(signer.account()),
                    previous_signer + INITIAL_SUBSIDY
                );
                let now = status();
                assert_eq!(now.immature.len(), (9 - unlock) as usize);
                assert_eq!(now.pow_issued, 6 * INITIAL_SUBSIDY);
                assert_eq!(now.pos_issued, u64::from(unlock - 6) * INITIAL_SUBSIDY);
                assert_eq!(now.total_issued, issued_through(unlock));
                assert!(apply(unlock, &Payload::Pos).is_err());
                assert_eq!(status(), now);
            }
        });
    }

    #[test]
    fn subsidy_is_height_based_and_clipped_at_integer_grain() {
        assert_eq!(issued_through(1), INITIAL_SUBSIDY);
        assert_eq!(
            issued_through(ERA + 1),
            INITIAL_SUBSIDY * u64::from(ERA) + INITIAL_SUBSIDY / 2
        );
        assert_eq!(issued_through(u32::MAX), 20_999_999_454_000_000);
    }

    #[test]
    fn bridge_subsidy_stops_after_the_last_mined_block_only_when_enabled() {
        assert_eq!(block_subsidy(LAST_SUBSIDIZED), INITIAL_SUBSIDY);
        assert_eq!(supply_through(LAST_SUBSIDIZED), 100_000_000_000_000);
        if cfg!(feature = "no-bridge-subsidy") {
            assert_eq!(block_subsidy(LAST_SUBSIDIZED + 1), 0);
            assert_eq!(supply_through(LAST_SUBSIDIZED + 1_000_000), supply_through(LAST_SUBSIDIZED));
        } else {
            assert_eq!(block_subsidy(LAST_SUBSIDIZED + 1), INITIAL_SUBSIDY);
            assert_eq!(supply_through(LAST_SUBSIDIZED + 1), issued_through(LAST_SUBSIDIZED + 1));
        }
    }

    #[cfg(not(feature = "sdk"))]
    #[test]
    fn legacy_zero_share_keeps_its_historical_balance_key() {
        let mut state = sp_io::TestExternalities::new(genesis_storage(&config()).unwrap());
        state.execute_with(|| {
            let winner = [1; 32];
            let other = [2; 32];
            install_election(BTreeMap::from([
                (winner, BTreeMap::from([(winner, 5)])),
                (other, BTreeMap::from([(other, 5)])),
            ]));
            assert!(!Free::<Runtime>::contains_key(other));
            pay_elected(1, 10).unwrap();
            assert_eq!(Free::<Runtime>::get(winner), 1);
            assert_eq!(Free::<Runtime>::get(other), 0);
            assert!(Free::<Runtime>::contains_key(other));
        });
    }
}
