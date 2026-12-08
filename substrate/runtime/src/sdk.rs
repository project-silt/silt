//! Standard SDK block building and execution for the standalone chain.
//! The import queue validates the SHA-384 seal or elected quorum certificate.
//! The runtime independently enforces phase, target, accounts and payouts.
pub(super) mod participation;
#[cfg(any(feature = "private-pow-bridge-v33", feature = "private-scp-v39"))]
pub mod pow_bridge;
#[cfg(feature = "private-scp-v39")]
pub mod scp;
pub mod slots;
pub mod upgrade;
#[cfg(feature = "steward-wire")]
pub mod stewards;
pub(crate) mod weights;
use super::*;
pub use super::{Block, Extrinsic};
use alloc::borrow::Cow;
use codec::DecodeAll;
use frame_support::pallet_prelude::*;
pub use participation::{signed_stage_extrinsic, CommitVotes, PARENT_COMMITS_INHERENT};
use sp_inherents::{CheckInherentsResult, InherentData};
use sp_runtime::{
    generic::{DigestItem, Preamble},
    traits::{Block as BlockT, Header as HeaderT, LazyBlock},
    transaction_validity::{
        InvalidTransaction, TransactionSource, TransactionValidity, ValidTransaction,
    },
    ApplyExtrinsicResult, ExtrinsicInclusionMode,
};

pub const STAGE_INHERENT: [u8; 8] = *b"siltstag";
pub const ENGINE: [u8; 4] = *b"SILT";
const WINDOW: u32 = 16;
const TARGET_MS: u64 = 3_000;

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
)]
pub enum Stage {
    Pow(Account),
    Pos,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo)]
pub struct ConsensusState {
    pub first_election: Option<u32>,
    pub terminal_height: Option<u32>,
    pub pos_active: bool,
    pub committee: Vec<(Account, u64)>,
    pub min_signers: u32,
    pub min_signing_stake: u64,
    pub next_difficulty: u32,
    pub last_timestamp: u64,
    pub mining_start_ms: u64,
    pub bootstrap_height: u32,
    pub snapshot_height: u32,
    pub pow_blocks: u32,
}

sp_api::decl_runtime_apis! {
    #[api_version(3)]
    pub trait SiltApi {
        fn consensus_state() -> ConsensusState;
        fn account_nonce(account: Account) -> u64;
        fn staking_reward(account: Account) -> u64;
        fn holder_query(query: holder::Query) -> holder::Answer;
    }
}

#[cfg(feature = "private-scp-v41")]
sp_api::decl_runtime_apis! {
    pub trait SiltScpApi {
        fn wallet_state(account: Account) -> (bool, bool, Option<u32>, bool);
    }
}

#[cfg(feature = "instant-exit-v29")]
sp_api::decl_runtime_apis! {
    pub trait SiltStakeExitApi { fn active() -> bool; }
}

// Silt advertises the registration-cost v1 contract and additionally serves the
// delegate lookup. Upstream's full v2 includes separate commitment-channel APIs.
#[cfg(feature = "serving-v36")]
sp_api::decl_runtime_apis! {
    pub trait SubnetRegistrationRuntimeApi {
        fn get_network_registration_cost() -> u64;
        fn get_mech_weight_delegate(netuid: u16, mecid: u8, hotkey: sp_runtime::AccountId32) -> Option<sp_runtime::AccountId32>;
    }
}

#[cfg(feature = "slot-wire")]
sp_api::decl_runtime_apis! {
    pub trait SiltSlotApi {
        fn staking_slot_floor() -> Result<Option<u64>, ()>;
    }
}

#[cfg(feature = "finality-wire")]
sp_api::decl_runtime_apis! {
    pub trait SiltFinalityApi {
        /// Rule applicable to a checkpoint whose signing electorate comes from this state.
        fn equal_votes() -> bool;
    }
}

macro_rules! sdk_version {
    ($version:tt) => { sdk_version!($version, "silt-sdk"); };
    ($version:tt, $spec:tt) => {
#[sp_version::runtime_version]
pub const VERSION: sp_version::RuntimeVersion = sp_version::RuntimeVersion {
    spec_name: Cow::Borrowed($spec),
    impl_name: Cow::Borrowed("silt-sdk"),
    authoring_version: 1,
    spec_version: $version,
    impl_version: 1,
    apis: RUNTIME_API_VERSIONS,
    transaction_version: 1,
    system_version: 2,
};
    };
}
#[cfg(feature = "pre-upgrade-v23")]
sdk_version!(23);
#[cfg(not(any(feature = "pre-upgrade-v23", feature = "stake-layout-v25")))]
sdk_version!(24);
#[cfg(all(feature = "stake-layout-v25", not(feature = "release-stewards-v26")))]
sdk_version!(25);
#[cfg(all(feature = "release-stewards-v26", not(feature = "release-stewards-v27")))]
sdk_version!(26);
#[cfg(all(feature = "release-stewards-v27", not(feature = "launch-quorum-v28")))]
sdk_version!(27);
#[cfg(all(feature = "launch-quorum-v28", not(feature = "instant-exit-v29")))]
sdk_version!(28);
#[cfg(all(feature = "instant-exit-v29", not(feature = "equal-votes-v30")))]
sdk_version!(29);
#[cfg(all(feature = "equal-votes-v30", not(feature = "key-migration-v31")))]
sdk_version!(30);
#[cfg(all(feature = "key-migration-v31", not(feature = "quantum-accounts-v32")))]
sdk_version!(31);
// A distinct spec name prevents an ordinary v31 code upgrade from locking legacy funds.
#[cfg(all(feature = "quantum-accounts-v32", not(feature = "aligned-slots-v33")))]
sdk_version!(32, "silt-pq");
#[cfg(all(feature = "aligned-slots-v33", not(feature = "staking-payee-v34")))]
sdk_version!(33, "silt-pq");
#[cfg(all(feature = "staking-payee-v34", not(feature = "subnet-start-v35")))]
sdk_version!(34, "silt-pq");
#[cfg(all(feature = "subnet-start-v35", not(feature = "serving-v36")))]
sdk_version!(35, "silt-pq");
#[cfg(all(feature = "serving-v36", not(feature = "pq-grades-v37")))]
sdk_version!(36, "silt-pq");
#[cfg(all(feature = "pq-grades-v37", not(feature = "private-fee-v38")))]
sdk_version!(37, "silt-pq");
#[cfg(all(feature = "private-fee-v38", not(feature = "private-scp-v39")))]
sdk_version!(38, "silt-pq");
#[cfg(all(feature = "private-scp-v39", not(feature = "private-scp-v40")))]
sdk_version!(39, "silt-scp-lab");
#[cfg(all(feature = "private-scp-v40", not(feature = "private-scp-v41")))]
sdk_version!(40, "silt-scp-lab");
#[cfg(feature = "private-scp-v42")]
sdk_version!(42, "silt-scp-lab");
#[cfg(all(feature = "private-scp-v45", not(feature = "mainnet-scp-v45")))]
sdk_version!(45, "silt-scp-lab");
// Mainnet launch release: v45 consensus with closed SCP admission and checkpoints.
#[cfg(all(feature = "mainnet-scp-v45", not(feature = "mainnet-scp-v47")))]
sdk_version!(46, "silt-pq");
// Mainnet v47: v46 plus no SILT subsidy after the last mined block.
#[cfg(feature = "mainnet-scp-v47")]
sdk_version!(47, "silt-pq");
#[cfg(all(feature = "private-scp-v44", not(feature = "private-scp-v45")))]
sdk_version!(44, "silt-scp-lab");
#[cfg(all(feature = "private-scp-v43", not(feature = "private-scp-v44")))]
sdk_version!(43, "silt-scp-lab");
#[cfg(all(feature = "private-scp-v41", not(any(feature = "private-scp-v42",feature="private-scp-v43"))))]
sdk_version!(41, "silt-scp-lab");
#[cfg(all(feature = "stake-layout-v25", feature = "pre-upgrade-v23"))]
compile_error!("select a single runtime release");

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
pub struct Pending {
    stage: Stage,
    signed: participation::Signers,
    fees: u64,
    transactions: u32,
    bytes: u32,
    changed_stake: bool,
    upgraded: bool,
}

#[frame_support::pallet]
pub mod transactions {
    use super::*;
    #[pallet::pallet]
    pub struct Pallet<T>(_);
    #[pallet::config]
    pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {}
    #[pallet::event]
    #[pallet::generate_deposit(pub(crate) fn deposit_event)]
    pub enum Event<T: Config> {
        /// A fee-paying transaction was included. The receipt also records an inner call failure.
        TransactionSettled { receipt: economy::Receipt },
        #[cfg(feature = "steward-wire")]
        ReleaseApproved { proposal: sp_core::H256, height: u32 },
        #[cfg(feature = "steward-wire")]
        RotationActivated { proposal: sp_core::H256, generation: u64 },
        #[cfg(feature = "steward-wire")]
        ReleaseCancelled { proposal: sp_core::H256 },
        #[cfg(feature = "steward-wire")]
        StewardAccepted { proposal: sp_core::H256, member: Account },
    }
    #[pallet::storage]
    pub type Enabled<T> = StorageValue<_, bool, ValueQuery>;
    /// Absent on existing chains. Only the two mining-phase elections read this setting.
    #[cfg(feature = "launch-quorum-v28")]
    #[pallet::storage]
    pub type MinLaunchValidators<T> = StorageValue<_, u32>;
    #[pallet::genesis_config]
    #[derive(frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        pub parameters: Option<Genesis>,
        #[serde(skip)]
        pub marker: core::marker::PhantomData<T>,
    }
    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            if let Some(spec) = &self.parameters {
                write_genesis(spec);
            }
        }
    }
    // Removed before the state root is calculated.
    #[pallet::storage]
    pub type Current<T> = StorageValue<_, Pending>;
    #[pallet::storage]
    pub type NativeTotals<T> = StorageValue<_, NativeHoldings, ValueQuery>;
    #[pallet::storage]
    pub type RewardAccounts<T> = StorageValue<_, u64, ValueQuery>;
    #[pallet::storage]
    pub type Difficulty<T> = StorageValue<_, u32>;
    #[pallet::storage]
    pub type MiningTimestamps<T> = StorageMap<_, Twox64Concat, u32, u64>;
    #[cfg(feature = "slot-wire")]
    #[pallet::storage]
    pub type StakingSlot<T> = StorageValue<_, slots::Phase>;
    #[pallet::storage]
    pub type ScheduledUpgrade<T> = StorageValue<_, upgrade::Plan>;
    #[pallet::storage]
    pub type AppliedUpgrade<T> = StorageValue<_, upgrade::Record>;
    #[cfg(feature = "steward-wire")]
    #[pallet::storage]
    pub type ReleaseStewards<T> = StorageValue<_, stewards::State>;
    #[cfg(feature = "steward-wire")]
    #[pallet::storage]
    pub type StewardProposal<T> = StorageValue<_, (stewards::Intent, u32)>;
    #[cfg(feature = "steward-wire")]
    #[pallet::storage]
    pub type StewardAcceptances<T> = StorageValue<_, u8, ValueQuery>;
    #[pallet::call]
    impl<T: Config> Pallet<T> {
        #[pallet::call_index(0)]
        #[pallet::weight((super::weights::stage(*stage), frame_support::dispatch::DispatchClass::Mandatory))]
        pub fn begin(origin: OriginFor<T>, stage: Stage) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            start_stage(stage, None).map_err(sp_runtime::DispatchError::Other)
        }
        #[pallet::call_index(2)]
        #[pallet::weight((super::weights::signed_stage(commits.len()), frame_support::dispatch::DispatchClass::Mandatory))]
        pub fn begin_pos(origin: OriginFor<T>, view: u64, commits: CommitVotes) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            start_stage(Stage::Pos, Some((view, commits))).map_err(sp_runtime::DispatchError::Other)
        }

        #[cfg(feature = "private-scp-v39")]
        #[pallet::call_index(8)]
        #[pallet::weight((super::weights::signed_stage(attendance.len()), frame_support::dispatch::DispatchClass::Mandatory))]
        pub fn begin_scp(origin: OriginFor<T>, attendance: CommitVotes) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            scp::legacy_begin(attendance).map_err(sp_runtime::DispatchError::Other)
        }

        #[cfg(feature = "private-scp-v42")]
        #[pallet::call_index(9)]
        #[pallet::weight((super::weights::signed_stage(batch.work()), frame_support::dispatch::DispatchClass::Mandatory))]
        pub fn begin_scp_pages(origin: OriginFor<T>, batch: scp::pages::Batch) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            scp::pages::begin(batch).map_err(sp_runtime::DispatchError::Other)
        }

        #[cfg(feature="private-scp-v43")]
        #[pallet::call_index(10)]
        #[pallet::weight((super::weights::signed_stage(batch.work()), frame_support::dispatch::DispatchClass::Mandatory))]
        pub fn begin_scp_bonded(origin: OriginFor<T>, batch: scp::bonded::Batch) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            scp::bonded::begin(batch).map_err(sp_runtime::DispatchError::Other)
        }

        #[pallet::call_index(3)]
        #[pallet::weight((upgrade::enact_weight(), frame_support::dispatch::DispatchClass::Operational))]
        pub fn enact_upgrade(origin: OriginFor<T>, code: upgrade::Code) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            upgrade::enact(code).map_err(sp_runtime::DispatchError::Other)
        }

        #[cfg(feature = "steward-wire")]
        #[pallet::call_index(4)]
        #[pallet::weight((stewards::approval_weight(), frame_support::dispatch::DispatchClass::Operational))]
        pub fn approve_release(origin: OriginFor<T>, intent: stewards::Intent, votes: [Vote; 2]) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            stewards::approve(&intent, &votes).map_err(sp_runtime::DispatchError::Other)
        }

        #[cfg(feature = "steward-wire")]
        #[pallet::call_index(6)]
        #[pallet::weight((stewards::approval_weight(), frame_support::dispatch::DispatchClass::Operational))]
        pub fn accept_steward(origin: OriginFor<T>, proposal: sp_core::H256, vote: Vote) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            stewards::accept(proposal, &vote).map_err(sp_runtime::DispatchError::Other)
        }

        #[cfg(feature = "steward-wire")]
        #[pallet::call_index(5)]
        #[pallet::weight((stewards::rotation_weight(), frame_support::dispatch::DispatchClass::Operational))]
        pub fn activate_rotation(origin: OriginFor<T>, proposal: sp_core::H256) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            stewards::activate(proposal).map_err(sp_runtime::DispatchError::Other)
        }

        #[pallet::call_index(1)]
        #[pallet::weight(super::weights::transaction(transaction))]
        pub fn submit(origin: OriginFor<T>, transaction: SignedTx) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            include_tx(&transaction)
                .map_err(|_| sp_runtime::DispatchError::Other("invalid Silt transaction"))
        }
    }
    use frame_system::pallet_prelude::OriginFor;
}
impl transactions::Config for Runtime {}

fn configuration(spec: &Genesis) -> Result<RuntimeGenesisConfig, String> {
    spec.validate()?;
    #[cfg(feature = "equal-votes-v30")]
    if !participation::supports_equal_votes(spec) {
        return Err("a full committee of at least four must tolerate one offline validator using the other validators' minimum self-bonds".into());
    }
    if !spec.economy
        || !spec.sessions
        || !spec.anchored_launch
        || spec.mining_start_ms == 0
        || spec.session_upgrade_at != 0
    {
        return Err(
            "SDK testnet requires a timed launch, common election and rotating economic sessions"
                .into(),
        );
    }
    Ok(RuntimeGenesisConfig {
        silt_transactions: transactions::GenesisConfig {
            parameters: Some(spec.clone()),
            marker: Default::default(),
        },
        ..Default::default()
    })
}

fn write_genesis(spec: &Genesis) {
    #[cfg(feature = "serving-v36")]
    crate::subtensor_compat::initialize_symbols();
    #[cfg(feature = "equal-votes-v30")]
    participation::activate_equal_votes(spec, 0);
    #[cfg(feature = "instant-exit-v29")]
    staking::instant::initialize_genesis();
    transactions::Enabled::<Runtime>::put(true);
    Params::<Runtime>::put(spec);
    BootstrapHeight::<Runtime>::put(spec.bootstrap_height);
    AnchoredLaunch::<Runtime>::put(true);
    MiningStartMillis::<Runtime>::put(spec.mining_start_ms);
    EconomyEnabled::<Runtime>::put(true);
    SessionsEnabled::<Runtime>::put(true);
    ProfileId::<Runtime>::put(profile_id(stored_profile().0));
    transactions::MiningTimestamps::<Runtime>::insert(0, spec.mining_start_ms);
    subnets::enable_parallel_work();
    // Only genesis selects shared slots. Installing the same Wasm on an older
    // network preserves its original header format and pacing.
    #[cfg(feature = "aligned-slots-v33")]
    transactions::StakingSlot::<Runtime>::put(slots::Phase::WaitingForHandoff);
    #[cfg(feature = "stake-layout-v25")]
    delegation::member_layout::initialize_genesis();
    frame_system::LastRuntimeUpgrade::<Runtime>::put(frame_system::LastRuntimeUpgradeInfo::from(
        VERSION,
    ));
}

#[cfg(feature = "std")]
pub fn genesis_storage(spec: &Genesis, wasm: Vec<u8>) -> Result<sp_core::storage::Storage, String> {
    use sp_runtime::BuildStorage;
    if wasm.is_empty() {
        return Err("SDK genesis requires runtime Wasm".into());
    }
    let mut storage = configuration(spec)?.build_storage()?;
    storage
        .top
        .insert(sp_core::storage::well_known_keys::CODE.to_vec(), wasm);
    Ok(storage)
}

pub fn stage_extrinsic(stage: Stage) -> Extrinsic {
    Extrinsic::new_bare(RuntimeCall::SiltTransactions(transactions::Call::begin {
        stage,
    }))
}
pub fn transaction_extrinsic(transaction: SignedTx) -> Extrinsic {
    Extrinsic::new_bare(RuntimeCall::SiltTransactions(transactions::Call::submit {
        transaction,
    }))
}

fn next_difficulty(parent: u32) -> u32 {
    let current = transactions::Difficulty::<Runtime>::get()
        .unwrap_or_else(|| Params::<Runtime>::get().difficulty);
    if parent < WINDOW + 2 || (parent - 2) % WINDOW != 0 {
        return current;
    }
    let last = parent - 1;
    let recent = transactions::MiningTimestamps::<Runtime>::get(last).expect("recent timestamp");
    let prior =
        transactions::MiningTimestamps::<Runtime>::get(last - WINDOW).expect("prior timestamp");
    let expected = u64::from(WINDOW) * TARGET_MS;
    let elapsed = recent
        .saturating_sub(prior)
        .clamp(expected / 4, expected * 4);
    (u64::from(current) * expected / elapsed).clamp(1, u64::from(u32::MAX)) as u32
}

fn consensus_state() -> ConsensusState {
    let spec = Params::<Runtime>::get();
    let height = System::block_number();
    let cutoff = terminal_height(&spec);
    let mined = cutoff.map_or(height, |end| end.min(height));
    ConsensusState {
        first_election: FirstElection::<Runtime>::get(),
        terminal_height: cutoff,
        pos_active: TerminalPow::<Runtime>::exists(),
        committee: committee(),
        min_signers: spec.min_signers,
        min_signing_stake: spec.min_signing_stake,
        next_difficulty: next_difficulty(mined),
        last_timestamp: transactions::MiningTimestamps::<Runtime>::get(mined)
            .expect("timestamp at mining head"),
        mining_start_ms: MiningStartMillis::<Runtime>::get(),
        bootstrap_height: BootstrapHeight::<Runtime>::get(),
        snapshot_height: spec.snapshot_height,
        pow_blocks: spec.pow_blocks,
    }
}

fn start_stage(stage: Stage, proof: Option<(u64, CommitVotes)>) -> Result<(), &'static str> {
    if transactions::Current::<Runtime>::exists() || System::extrinsic_index() != Some(0) {
        return Err("Silt requires exactly one initial stage inherent");
    }
    let height = System::block_number();
    let spec = Params::<Runtime>::get();
    let must_stake = terminal_height(&spec).is_some_and(|end| height > end);
    let digest = System::digest();
    let mut signed = participation::Signers::default();
    match stage {
        Stage::Pow(_) if !must_stake => {
            let [DigestItem::PreRuntime(ENGINE, data)] = digest.logs.as_slice() else {
                return Err("expected timed mining header");
            };
            let (timestamp, difficulty) =
                <(u64, u32)>::decode_all(&mut &data[..]).map_err(|_| "invalid mining header")?;
            let parent = height.checked_sub(1).ok_or("genesis cannot pay")?;
            let last = transactions::MiningTimestamps::<Runtime>::get(parent)
                .ok_or("missing parent mining timestamp")?;
            if difficulty != next_difficulty(parent) || timestamp <= last {
                return Err("invalid mining timestamp or difficulty");
            }
            participation::remember_snapshot(height, &spec);
            transactions::Difficulty::<Runtime>::put(difficulty);
            transactions::MiningTimestamps::<Runtime>::insert(height, timestamp);
            if height > WINDOW + 2 {
                transactions::MiningTimestamps::<Runtime>::remove(height - WINDOW - 3);
            }
        }
        Stage::Pos if must_stake => {
            #[cfg(feature = "private-scp-v39")]
            if scp::active() { return Err("SCP attendance inherent required"); }
            #[cfg(feature = "aligned-slots-v33")]
            let next_slot = validate_staking_digest(height.saturating_sub(1), &digest.logs)?;
            #[cfg(not(feature = "aligned-slots-v33"))]
            if !digest.logs.is_empty() {
                return Err("unexpected staking header digest");
            }
            let (view, commits) = proof.ok_or("missing parent commit evidence")?;
            signed = participation::verify(height, view, commits, &spec)?;
            epochs::on_height(height).map_err(|_| "invalid subnet epoch settlement")?;
            // Run after the epoch planner uses the parent migration status for its reservations.
            #[cfg(feature = "stake-layout-v25")]
            delegation::member_layout::step()?;
            #[cfg(feature = "aligned-slots-v33")]
            if let Some(slot) = next_slot {
                transactions::StakingSlot::<Runtime>::put(slots::Phase::Active(slot));
            }
        }
        _ => return Err("stage disagrees with funded handoff or header"),
    }
    #[cfg(feature = "serving-v36")]
    crate::subtensor_compat::backfill_step();
    transactions::Current::<Runtime>::put(Pending {
        stage,
        signed,
        fees: 0,
        transactions: 0,
        bytes: 0,
        changed_stake: false,
        upgraded: false,
    });
    Ok(())
}

fn include_tx(tx: &SignedTx) -> Result<(), String> {
    let mut pending = transactions::Current::<Runtime>::get().ok_or("missing stage inherent")?;
    if pending.stage == Stage::Pos && !TerminalPow::<Runtime>::exists() {
        #[cfg(feature = "private-scp-v39")]
        let first_enrollment = scp::active() && matches!(&tx.action, Action::Paid {
            fee: FeePayment::Native, call: EconomicCall::BondScpParticipation });
        #[cfg(not(feature = "private-scp-v39"))]
        let first_enrollment = false;
        if !first_enrollment { return Err("transactions open after the first staking block".into()); }
    }
    if pending.upgraded {
        return Err("runtime upgrade block is reserved".into());
    }
    let count = pending.transactions + 1;
    let bytes = usize::try_from(pending.bytes).unwrap() + tx.encoded_size();
    if count as usize > MAX_BLOCK_TRANSACTIONS
        || bytes + codec::Compact(count).encoded_size() > MAX_BLOCK_TX_BYTES
    {
        return Err("block transaction capacity exceeded".into());
    }
    let genesis = System::block_hash(0).0;
    let (fee, succeeded) = apply_tx_with_outcome(
        &genesis,
        &Params::<Runtime>::get(),
        System::block_number(),
        tx,
    )?;
    pending.fees = pending.fees.checked_add(fee).ok_or("fee overflow")?;
    // An included failure still pays its fee. It leaves the funded election
    // inputs unchanged, as do transfers and ordinary economic calls.
    pending.changed_stake |= matches!(pending.stage, Stage::Pow(_))
        && succeeded
        && matches!(tx.action, Action::Bond { .. } | Action::Nominate { .. });
    #[cfg(feature = "instant-exit-v29")]
    {
        let changes_funding = staking::instant::mining_call(&tx.action);
        #[cfg(feature = "staking-payee-v34")]
        let changes_funding = changes_funding && !matches!(&tx.action,
            Action::Paid { call: EconomicCall::Stake(staking::StakeCall::SetPayee { .. }), .. });
        pending.changed_stake |= matches!(pending.stage, Stage::Pow(_)) && succeeded && changes_funding;
    }
    pending.transactions = count;
    pending.bytes = bytes as u32;
    transactions::Current::<Runtime>::put(pending);
    Ok(())
}

fn initialize(header: &Header) -> ExtrinsicInclusionMode {
    assert!(
        transactions::Enabled::<Runtime>::get(),
        "missing SDK genesis configuration"
    );
    assert!(
        !transactions::Current::<Runtime>::exists(),
        "stale block-stage state"
    );
    System::reset_events();
    // RuntimeEnvironmentUpdated is an execution output and must be independently
    // regenerated when importing the header, just like a final state root.
    let mut input = header.digest().clone();
    input.logs.retain(|item| !matches!(item, DigestItem::RuntimeEnvironmentUpdated));
    System::initialize(header.number(), header.parent_hash(), &input);
    // Earlier v36 development states can predate the public identity map.
    // Schedule its bounded migration before the stage reserves block weight.
    #[cfg(feature = "serving-v36")]
    crate::subtensor_compat::initialize_symbols();
    if System::last_runtime_upgrade_spec_version() != VERSION.spec_version {
        #[cfg(feature = "equal-votes-v30")]
        participation::activate_equal_votes(&Params::<Runtime>::get(), *header.number());
        frame_system::LastRuntimeUpgrade::<Runtime>::put(frame_system::LastRuntimeUpgradeInfo::from(VERSION));
    }
    begin_ledger(*header.number()).expect("valid ledger parent");
    System::note_finished_initialize();
    ExtrinsicInclusionMode::AllExtrinsics
}

fn apply(xt: Extrinsic) -> ApplyExtrinsicResult {
    if !matches!(xt.preamble, Preamble::Bare(5)) {
        return Err(InvalidTransaction::Call.into());
    }
    use frame_support::dispatch::GetDispatchInfo;
    let info = xt.function.get_dispatch_info();
    let encoded = xt.encode();
    with_transaction_opaque_err(|| {
        let prepared = frame_system::CheckWeight::<Runtime>::do_validate(&info, encoded.len())
            .and_then(|(_, size)| {
                frame_system::CheckWeight::<Runtime>::do_prepare(&info, encoded.len(), size)
            });
        if let Err(reason) = prepared {
            return TransactionOutcome::Rollback(Err(reason));
        }
        let result = match xt.function {
            RuntimeCall::SiltTransactions(transactions::Call::begin { stage }) => {
                start_stage(stage, None).map_err(|_| InvalidTransaction::BadMandatory)
            }
            #[cfg(feature = "private-scp-v39")]
            RuntimeCall::SiltTransactions(transactions::Call::begin_scp { attendance }) => {
                scp::legacy_begin(attendance).map_err(|_| InvalidTransaction::BadMandatory)
            }
            #[cfg(feature = "private-scp-v42")]
            RuntimeCall::SiltTransactions(transactions::Call::begin_scp_pages { batch }) => {
                scp::pages::begin(batch).map_err(|_| InvalidTransaction::BadMandatory)
            }
            #[cfg(feature="private-scp-v43")]
            RuntimeCall::SiltTransactions(transactions::Call::begin_scp_bonded {batch}) => {
                scp::bonded::begin(batch).map_err(|_|InvalidTransaction::BadMandatory)
            }
            RuntimeCall::SiltTransactions(transactions::Call::begin_pos { view, commits }) => {
                start_stage(Stage::Pos, Some((view, commits)))
                    .map_err(|_| InvalidTransaction::BadMandatory)
            }
            RuntimeCall::SiltTransactions(transactions::Call::submit { transaction }) => {
                include_tx(&transaction).map_err(|_| InvalidTransaction::Payment)
            }
            RuntimeCall::SiltTransactions(transactions::Call::enact_upgrade { code }) => {
                upgrade::enact(code).map_err(|_| InvalidTransaction::Call)
            }
            #[cfg(feature = "steward-wire")]
            RuntimeCall::SiltTransactions(transactions::Call::approve_release { intent, votes }) => {
                stewards::approve(&intent, &votes).map_err(|_| InvalidTransaction::Call)
            }
            #[cfg(feature = "steward-wire")]
            RuntimeCall::SiltTransactions(transactions::Call::accept_steward { proposal, vote }) => {
                stewards::accept(proposal, &vote).map_err(|_| InvalidTransaction::Call)
            }
            #[cfg(feature = "steward-wire")]
            RuntimeCall::SiltTransactions(transactions::Call::activate_rotation { proposal }) => {
                stewards::activate(proposal).map_err(|_| InvalidTransaction::Call)
            }
            _ => Err(InvalidTransaction::Call),
        };
        match result {
            Ok(()) => {
                System::note_extrinsic(encoded);
                System::note_applied_extrinsic(&Ok(Default::default()), info);
                TransactionOutcome::Commit(Ok(Ok(())))
            }
            Err(error) => TransactionOutcome::Rollback(Err(error.into())),
        }
    })
    .unwrap_or_else(|_| Err(InvalidTransaction::ExhaustsResources.into()))
}

fn finalize() -> Header {
    let pending = transactions::Current::<Runtime>::take().expect("missing stage inherent");
    let spec = Params::<Runtime>::get();
    let height = System::block_number();
    match pending.stage {
        Stage::Pow(miner) => settle_pow(&spec, height, &miner, pending.fees, pending.changed_stake),
        #[cfg(feature = "private-scp-v39")]
        Stage::Pos if scp::active() => scp::settle(height, pending.fees, &pending.signed),
        Stage::Pos => settle_staking_block(
            &spec,
            height,
            &System::parent_hash().0,
            pending.fees,
            |reward, height| participation::pay(height, reward, pending.signed),
        ),
    }
    .expect("valid block settlement");
    finish_ledger(&spec, height).expect("balanced block");
    #[cfg(all(feature = "private-pow-bridge-v33", not(feature = "private-scp-v39"), target_arch = "wasm32"))]
    pow_bridge::enact().expect("invalid private PoW transition");
    System::note_finished_extrinsics();
    System::finalize()
}

fn validate(xt: Extrinsic, at: sp_core::H256) -> TransactionValidity {
    use frame_support::dispatch::GetDispatchInfo;
    if let (Preamble::Bare(5), RuntimeCall::SiltTransactions(transactions::Call::enact_upgrade { code })) = (&xt.preamble, &xt.function) {
        return upgrade::validate(code);
    }
    #[cfg(feature = "steward-wire")]
    if let (Preamble::Bare(5), RuntimeCall::SiltTransactions(call)) = (&xt.preamble, &xt.function) {
        match call {
            transactions::Call::approve_release { intent, votes } => {
                return stewards::validate_approval(intent, votes);
            }
            transactions::Call::accept_steward { proposal, vote } => return stewards::validate_accept(*proposal, vote),
            transactions::Call::activate_rotation { proposal } => return stewards::validate_rotation(*proposal),
            _ => (),
        }
    }
    let (
        Preamble::Bare(5),
        RuntimeCall::SiltTransactions(transactions::Call::submit { transaction: tx }),
    ) = (&xt.preamble, &xt.function)
    else {
        return InvalidTransaction::Call.into();
    };
    if tx.encoded_size() + 1 > MAX_BLOCK_TX_BYTES {
        return InvalidTransaction::ExhaustsResources.into();
    }
    let genesis = if System::block_number() == 0 {
        at.0
    } else {
        System::block_hash(0).0
    };
    let account = account_auth::authenticate_tx(&genesis, tx)
        .map_err(|_| InvalidTransaction::BadProof)?;
    // Block construction checks the same per-extrinsic cap. Do not queue a
    // signed call whose declared work cannot fit even in an empty block.
    let info = xt.function.get_dispatch_info();
    let limit = SdkBlockWeights::get().get(info.class).max_extrinsic;
    if limit.is_some_and(|max| {
        info.total_weight().saturating_add_proof_size(xt.encoded_size() as u64).any_gt(max)
    }) {
        return InvalidTransaction::ExhaustsResources.into();
    }
    #[cfg(feature = "pq-grades-v37")]
    if let Action::Paid { call: EconomicCall::Epoch(grade), .. } = &tx.action {
        // Future-nonce transactions skip stateful preflight below. Apply
        // permanent protocol exclusions to them as well.
        epochs::timed_grades::allow_submission(grade).map_err(|_| InvalidTransaction::Call)?;
    }
    #[cfg(feature = "private-scp-v39")]
    if !scp::accepts_action(&tx.action) { return InvalidTransaction::Call.into(); }
    let next = NextNonce::<Runtime>::get(account);
    if tx.nonce < next {
        return InvalidTransaction::Stale.into();
    }
    let mut valid = ValidTransaction::with_tag_prefix("silt/pq-tx")
        .and_provides((account, tx.nonce))
        .longevity(64);
    if tx.nonce > next {
        valid = valid.and_requires((account, tx.nonce - 1));
    } else {
        let height = System::block_number()
            .checked_add(1)
            .ok_or(InvalidTransaction::ExhaustsResources)?;
        with_transaction_opaque_err(|| {
            TransactionOutcome::Rollback(begin_ledger(height).and_then(|()| {
                if TerminalPow::<Runtime>::exists() {
                    preview_epoch_payments(&tx.action, height)?;
                }
                apply_authenticated_tx(&genesis, &Params::<Runtime>::get(), height, tx, account)
            }))
        })
        .map_err(|_| InvalidTransaction::ExhaustsResources)?
        .map_err(|_| InvalidTransaction::Payment)?;
    }
    valid.build()
}

/// Only outer errors exclude a fee-paying extrinsic from a block. A failed
/// inner call with a valid native payment or grant still produces its paid receipt.
/// Epoch settlements never change SILT balances, grants, or account nonces.
fn preview_epoch_payments(action: &Action, height: u32) -> Result<(), String> {
    let relevant = admission_epochs(action);
    if relevant.is_empty() {
        return Ok(());
    }
    let plan = weights::epoch_plan(height);
    delegation::deferred::drain_ready()?;
    // Subnet settlement cannot credit another subnet's alpha. This avoids
    // running unrelated expensive Yuma epochs for every transaction in the pool.
    for asset in plan.assets {
        if relevant.contains(&asset) {
            epochs::preview_window(&asset, height)?;
        }
    }
    Ok(())
}

/// At most one grade policy and one fee currency can affect outer validity.
fn admission_epochs(action: &Action) -> Vec<subnets::AssetId> {
    let Action::Paid { fee, call } = action else { return Vec::new() };
    let mut assets = Vec::new();
    if let EconomicCall::Epoch(grade) = call {
        let needs_policy = match grade {
            #[cfg(feature = "serving-v36")]
            epochs::EpochCall::SetMechanismWeightsFor { .. } | epochs::EpochCall::RevealMechanismWeightsFor { .. } =>
                epochs::weights_version::get(grade.asset()).pending.is_some(),
            epochs::EpochCall::RelayTimedWeights { .. } | epochs::EpochCall::MechanismGrade{grade:epochs::lane_grade::Grade::Relay{..},..} => epochs::timed_grades::matching(grade).is_some(),
            epochs::EpochCall::SetWeights { .. } | epochs::EpochCall::SetWeightsVersioned { .. }
            | epochs::EpochCall::MechanismGrade{grade:epochs::lane_grade::Grade::Reveal(_),..}
            | epochs::EpochCall::RevealWeights { .. } | epochs::EpochCall::SetMechanismWeights { .. } =>
                epochs::weights_version::get(grade.asset()).pending.is_some(),
            _ => false,
        };
        if needs_policy { assets.push(grade.asset().clone()); }
    }
    let fee_asset = match (fee, call) {
        (FeePayment::Book(fee) | FeePayment::StakedBook { limits: fee, .. }, _) => Some(fee.asset.clone()),
        (FeePayment::Service, EconomicCall::Service(services::ServiceCall::Buy { offer, .. })) =>
            services::offer(offer).map(|sale| sale.asset),
        _ => None,
    };
    if let Some(asset) = fee_asset {
        if !assets.contains(&asset) { assets.push(asset); }
    }
    assets
}

#[cfg(test)]
fn epoch_affects_pool_admission(action: &Action, height: u32) -> bool {
    let relevant = admission_epochs(action);
    !relevant.is_empty() && weights::epoch_plan(height).assets.iter().any(|a| relevant.contains(a))
}

#[cfg(feature = "aligned-slots-v33")]
fn validate_staking_digest(parent: u32, logs: &[DigestItem]) -> Result<Option<u64>, &'static str> {
    match (staking_slot_floor(parent)?, logs) {
        (Some(floor), [DigestItem::PreRuntime(slots::ENGINE, bytes)]) => {
            let slot = u64::decode_all(&mut &bytes[..]).map_err(|_| "invalid staking slot")?;
            slots::check_child(floor, slot)?;
            Ok(Some(slot))
        }
        (None, []) => Ok(None),
        _ => Err("staking header disagrees with the genesis schedule"),
    }
}

#[cfg(feature = "slot-wire")]
fn staking_slot_floor(parent_height: u32) -> Result<Option<u64>, &'static str> {
    match transactions::StakingSlot::<Runtime>::get() {
        None => Ok(None),
        Some(slots::Phase::Active(slot)) => Ok(Some(slot)),
        Some(slots::Phase::WaitingForHandoff) => transactions::MiningTimestamps::<Runtime>::get(parent_height)
            .map(|timestamp| Some(slots::slot_at(timestamp)))
            .ok_or("missing terminal mining timestamp"),
    }
}

sp_api::impl_runtime_apis! {
    #[cfg(not(feature = "pre-upgrade-v23"))]
    impl upgrade::SiltUpgradeAuditApi<Block> for Runtime {
        fn active_receipt() -> Option<upgrade::Record> { upgrade::active_receipt() }
    }
    impl upgrade::SiltUpgradeApi<Block> for Runtime {
        fn status() -> upgrade::Status { upgrade::status() }
    }
    impl sp_api::Core<Block> for Runtime {
        fn version() -> sp_version::RuntimeVersion { VERSION }
        fn initialize_block(header: &Header) -> ExtrinsicInclusionMode { initialize(header) }
        fn execute_block(block: <Block as BlockT>::LazyBlock) {
            let expected = block.header();
            initialize(expected);
            for xt in block.extrinsics() {
                apply(xt.expect("invalid SDK extrinsic encoding")).expect("invalid SDK extrinsic").expect("Silt outer call failed");
            }
            assert_eq!(&finalize(), expected, "SDK header execution mismatch");
        }
    }
    impl sp_genesis_builder::GenesisBuilder<Block> for Runtime {
        fn build_state(config: Vec<u8>) -> sp_genesis_builder::Result {
            use frame_support::traits::BuildGenesisConfig;
            let parameters = serde_json::from_slice(&config).map_err(|e| e.to_string())?;
            #[cfg(feature = "steward-wire")]
            let (parameters, authority) = stewards::launch_parameters(parameters)?;
            #[cfg(feature = "launch-quorum-v28")]
            let (parameters, launch_count) = {
                let mut parameters = parameters;
                let count = parameters.as_object_mut().ok_or("expected genesis parameters")?
                    .remove("min_launch_validators")
                    .map(serde_json::from_value::<u32>).transpose().map_err(|e| e.to_string())?;
                (parameters, count)
            };
            #[cfg(feature = "private-scp-v39")]
            let (parameters, private_scp_roster) = {
                let mut parameters = parameters;
                let flag = parameters.as_object_mut().ok_or("expected genesis parameters")?
                    .remove("private_scp").map(serde_json::from_value::<bool>).transpose()
                    .map_err(|e| e.to_string())?.unwrap_or(false);
                let root = parameters.as_object_mut().ok_or("expected genesis parameters")?
                    .remove("private_scp_roster").map(serde_json::from_value::<String>).transpose()
                    .map_err(|e| e.to_string())?;
                if flag != root.is_some() { return Err("private SCP requires its genesis roster commitment".into()); }
                let root = root.map(|text| -> Result<[u8;32], String> {
                    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                        return Err("invalid SCP roster commitment hex".into());
                    }
                    let mut bytes=[0;32];
                    for (index, byte) in bytes.iter_mut().enumerate() {
                        *byte = u8::from_str_radix(&text[index*2..index*2+2],16).map_err(|e|e.to_string())?;
                    }
                    Ok(bytes)
                }).transpose()?;
                (parameters, root)
            };
            let (spec, plan) = upgrade::launch_parameters(parameters)?;
            let config = configuration(&spec)?;
            #[cfg(feature = "launch-quorum-v28")]
            if let Some(count) = launch_count {
                if count < spec.min_signers || count > u32::from(spec.seats) {
                    return Err("min_launch_validators must be between min_signers and seats".into());
                }
                let last_election = (u32::MAX - 1) - (spec.pow_blocks - spec.bootstrap_height);
                let available = issued_through(last_election.saturating_sub(spec.maturity));
                if u128::from(count) * u128::from(spec.min_self_bond) > u128::from(available) {
                    return Err("mined supply cannot fund the required founding self-bonds".into());
                }
                transactions::MinLaunchValidators::<Runtime>::put(count);
            }
            config.build();
            #[cfg(feature = "private-scp-v39")]
            if let Some(root) = private_scp_roster { scp::enable_private_genesis(root)?; }
            if let Some(plan) = plan { transactions::ScheduledUpgrade::<Runtime>::put(plan); }
            #[cfg(feature = "steward-wire")]
            if let Some(state) = authority { transactions::ReleaseStewards::<Runtime>::put(state); }
            Ok(())
        }
        fn get_preset(id: &Option<sp_genesis_builder::PresetId>) -> Option<Vec<u8>> {
            // Launch parameters are explicit in the agreed chain specification.
            id.is_none().then(|| b"{}".to_vec())
        }
        fn preset_names() -> Vec<sp_genesis_builder::PresetId> { Vec::new() }
    }
    impl sp_api::Metadata<Block> for Runtime {
        fn metadata() -> sp_core::OpaqueMetadata { sp_core::OpaqueMetadata::new(Runtime::metadata().encode()) }
        fn metadata_at_version(version: u32) -> Option<sp_core::OpaqueMetadata> { Runtime::metadata_at_version(version) }
        fn metadata_versions() -> Vec<u32> { Runtime::metadata_versions() }
    }
    impl sp_block_builder::BlockBuilder<Block> for Runtime {
        fn apply_extrinsic(extrinsic: Extrinsic) -> ApplyExtrinsicResult { apply(extrinsic) }
        fn finalize_block() -> Header { finalize() }
        fn inherent_extrinsics(data: InherentData) -> Vec<Extrinsic> {
            let stage = data.get_data::<Stage>(&STAGE_INHERENT).expect("valid stage data").expect("missing author stage");
            let xt = match stage {
                Stage::Pow(_) => stage_extrinsic(stage),
                #[cfg(feature = "private-scp-v42")]
                Stage::Pos if scp::active() => scp::pages::extrinsic(data.get_data(b"scppages")
                    .expect("valid paged attendance data").expect("missing paged attendance")),
                #[cfg(all(feature = "private-scp-v39", not(any(feature = "private-scp-v42",feature="private-scp-v43"))))]
                Stage::Pos if scp::active() => scp::extrinsic(data.get_data(&scp::ATTENDANCE_INHERENT)
                    .expect("valid SCP attendance data").expect("missing SCP attendance")),
                #[cfg(feature="private-scp-v43")]
                Stage::Pos if scp::active() => scp::bonded::extrinsic(data.get_data(b"scpact43").expect("valid vote batch").expect("missing vote batch")),
                Stage::Pos => {
                    let (view, commits): (u64, CommitVotes) = data.get_data(&PARENT_COMMITS_INHERENT)
                        .expect("valid parent commit evidence").expect("missing parent commits");
                    participation::commit_extrinsic(view, commits)
                }
            };
            vec![xt]
        }
        fn check_inherents(block: <Block as BlockT>::LazyBlock, data: InherentData) -> CheckInherentsResult {
            let expected = data.get_data::<Stage>(&STAGE_INHERENT).ok().flatten();
            let mut extrinsics = block.extrinsics();
            let actual = extrinsics.next().and_then(Result::ok).and_then(|xt| match (xt.preamble, xt.function) {
                (Preamble::Bare(5), RuntimeCall::SiltTransactions(transactions::Call::begin { stage: Stage::Pow(miner) })) => Some(Stage::Pow(miner)),
                #[cfg(feature = "private-scp-v42")]
                (Preamble::Bare(5), RuntimeCall::SiltTransactions(transactions::Call::begin_scp_pages { .. })) if scp::active() => Some(Stage::Pos),
                #[cfg(all(feature = "private-scp-v39", not(any(feature = "private-scp-v42",feature="private-scp-v43"))))]
                (Preamble::Bare(5), RuntimeCall::SiltTransactions(transactions::Call::begin_scp { .. })) if scp::active() => Some(Stage::Pos),
                #[cfg(feature="private-scp-v43")]
                (Preamble::Bare(5), RuntimeCall::SiltTransactions(transactions::Call::begin_scp_bonded { .. })) if scp::active() => Some(Stage::Pos),
                (Preamble::Bare(5), RuntimeCall::SiltTransactions(transactions::Call::begin_pos { .. })) => {
                    #[cfg(feature = "private-scp-v39")]
                    if scp::active() { return None; }
                    Some(Stage::Pos)
                }
                _ => None,
            });
            let duplicate_or_malformed = extrinsics.any(|result| match result {
                Ok(xt) => match xt.function {
                    RuntimeCall::SiltTransactions(transactions::Call::submit { .. } | transactions::Call::enact_upgrade { .. }) => false,
                    #[cfg(feature = "steward-wire")]
                    RuntimeCall::SiltTransactions(transactions::Call::approve_release { .. } | transactions::Call::activate_rotation { .. } | transactions::Call::accept_steward { .. }) => false,
                    _ => true,
                },
                Err(_) => true,
            });
            let mut checked = CheckInherentsResult::new();
            if actual.is_none() || expected.is_none() || expected != actual || duplicate_or_malformed {
                checked.put_error(STAGE_INHERENT, &sp_inherents::MakeFatalError::from("invalid Silt stage")).expect("one error");
            }
            checked
        }
    }
    impl sp_transaction_pool::runtime_api::TaggedTransactionQueue<Block> for Runtime {
        fn validate_transaction(_source: TransactionSource, tx: Extrinsic, block_hash: sp_core::H256) -> TransactionValidity {
            validate(tx, block_hash)
        }
    }
    impl sp_session::SessionKeys<Block> for Runtime {
        fn generate_session_keys(_owner: Vec<u8>, _seed: Option<Vec<u8>>) -> sp_session::OpaqueGeneratedSessionKeys {
            panic!("generate an ML-DSA key with the Silt wallet, then submit its signed rotation proof")
        }
        fn decode_session_keys(encoded: Vec<u8>) -> Option<Vec<(Vec<u8>,sp_core::crypto::KeyTypeId)>> {
            (encoded.len() == 1952).then(|| vec![(encoded, sp_core::crypto::KeyTypeId(*b"silt"))])
        }
    }
    #[cfg(feature = "instant-exit-v29")]
    impl self::SiltStakeExitApi<Block> for Runtime {
        fn active() -> bool { staking::instant::active() }
    }
    #[cfg(feature = "serving-v36")]
    impl self::SubnetRegistrationRuntimeApi<Block> for Runtime {
        fn get_network_registration_cost() -> u64 {
            // This API quotes the state of the queried block. Safe on valid history:
            // every previous burn was bounded by Silt's lifetime native supply.
            subnets::registration_price(System::block_number()).expect("valid registration history")
        }
        fn get_mech_weight_delegate(netuid: u16, mecid: u8, hotkey: sp_runtime::AccountId32) -> Option<sp_runtime::AccountId32> {
            let asset = subnets::Symbols::get(u64::from(netuid))?;
            epochs::weight_delegates::get(&asset, mecid, hotkey.as_ref()).map(Into::into)
        }
    }
    #[cfg(feature = "finality-wire")]
    impl self::SiltFinalityApi<Block> for Runtime {
        fn equal_votes() -> bool { participation::equal_at(System::block_number()) }
    }
    #[cfg(feature = "slot-wire")]
    impl self::SiltSlotApi<Block> for Runtime {
        fn staking_slot_floor() -> Result<Option<u64>, ()> {
            staking_slot_floor(System::block_number()).map_err(|_| ())
        }
    }
    #[cfg(feature = "private-scp-v41")]
    impl self::SiltScpApi<Block> for Runtime {
        fn wallet_state(account: Account) -> (bool, bool, Option<u32>, bool) { scp::wallet_state(&account) }
    }
    impl self::SiltApi<Block> for Runtime {
        fn consensus_state() -> ConsensusState { consensus_state() }
        fn account_nonce(account: Account) -> u64 { NextNonce::<Runtime>::get(account) }
        fn holder_query(query: holder::Query) -> holder::Answer { holder::execute(query) }
        fn staking_reward(account: Account) -> u64 {
            #[cfg(feature = "private-scp-v41")]
            if scp::active() { return scp::credit(&account); }
            participation::credit(&account)
        }
    }
}

#[cfg(test)]
mod tests;
