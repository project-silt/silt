//! Standard SDK block building and execution for the v10 standalone chain.
//! The import queue validates the SHA-384 seal or elected quorum certificate.
//! The runtime independently enforces phase, target, accounts and payouts.
mod weights;
use super::*;
pub use super::{Block, Extrinsic};
use alloc::borrow::Cow;
use codec::DecodeAll;
use frame_support::pallet_prelude::*;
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
    pub trait SiltApi {
        fn consensus_state() -> ConsensusState;
        fn account_nonce(account: Account) -> u64;
        fn holder_query(query: holder::Query) -> holder::Answer;
    }
}

#[sp_version::runtime_version]
pub const VERSION: sp_version::RuntimeVersion = sp_version::RuntimeVersion {
    spec_name: Cow::Borrowed("silt-sdk"),
    impl_name: Cow::Borrowed("silt-sdk"),
    authoring_version: 1,
    spec_version: 10,
    impl_version: 1,
    apis: RUNTIME_API_VERSIONS,
    transaction_version: 1,
    system_version: 2,
};

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
pub struct Pending {
    stage: Stage,
    fees: u64,
    transactions: u32,
    bytes: u32,
    changed_stake: bool,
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
    }
    #[pallet::storage]
    pub type Enabled<T> = StorageValue<_, bool, ValueQuery>;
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
    #[pallet::call]
    impl<T: Config> Pallet<T> {
        #[pallet::call_index(0)]
        #[pallet::weight((super::weights::stage(*stage), frame_support::dispatch::DispatchClass::Mandatory))]
        pub fn begin(origin: OriginFor<T>, stage: Stage) -> DispatchResult {
            frame_system::ensure_none(origin)?;
            start_stage(stage).map_err(sp_runtime::DispatchError::Other)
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

fn start_stage(stage: Stage) -> Result<(), &'static str> {
    if transactions::Current::<Runtime>::exists() || System::extrinsic_index() != Some(0) {
        return Err("Silt requires exactly one initial stage inherent");
    }
    let height = System::block_number();
    let spec = Params::<Runtime>::get();
    let must_stake = terminal_height(&spec).is_some_and(|end| height > end);
    let digest = System::digest();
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
            transactions::Difficulty::<Runtime>::put(difficulty);
            transactions::MiningTimestamps::<Runtime>::insert(height, timestamp);
            if height > WINDOW + 2 {
                transactions::MiningTimestamps::<Runtime>::remove(height - WINDOW - 3);
            }
        }
        Stage::Pos if must_stake && digest.logs.is_empty() => {}
        _ => return Err("stage disagrees with funded handoff or header"),
    }
    transactions::Current::<Runtime>::put(Pending {
        stage,
        fees: 0,
        transactions: 0,
        bytes: 0,
        changed_stake: false,
    });
    Ok(())
}

fn include_tx(tx: &SignedTx) -> Result<(), String> {
    let mut pending = transactions::Current::<Runtime>::get().ok_or("missing stage inherent")?;
    if pending.stage == Stage::Pos && !TerminalPow::<Runtime>::exists() {
        return Err("transactions open after the first staking block".into());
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
    System::initialize(header.number(), header.parent_hash(), header.digest());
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
                start_stage(stage).map_err(|_| InvalidTransaction::BadMandatory)
            }
            RuntimeCall::SiltTransactions(transactions::Call::submit { transaction }) => {
                include_tx(&transaction).map_err(|_| InvalidTransaction::Payment)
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
        Stage::Pos => settle_pos(&spec, height, &System::parent_hash().0, pending.fees),
    }
    .expect("valid block settlement");
    finish_ledger(&spec, height).expect("balanced block");
    System::note_finished_extrinsics();
    System::finalize()
}

fn validate(xt: Extrinsic, at: sp_core::H256) -> TransactionValidity {
    let (
        Preamble::Bare(5),
        RuntimeCall::SiltTransactions(transactions::Call::submit { transaction: tx }),
    ) = (xt.preamble, xt.function)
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
    let account = verify_action(&genesis, &(tx.nonce, &tx.action).encode(), &tx.auth)
        .map_err(|_| InvalidTransaction::BadProof)?;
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
                apply_authenticated_tx(&genesis, &Params::<Runtime>::get(), height, &tx, account)
            }))
        })
        .map_err(|_| InvalidTransaction::ExhaustsResources)?
        .map_err(|_| InvalidTransaction::Payment)?;
    }
    valid.build()
}

sp_api::impl_runtime_apis! {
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
            let spec = serde_json::from_slice::<Genesis>(&config).map_err(|e| e.to_string())?;
            configuration(&spec)?.build();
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
            vec![stage_extrinsic(data.get_data(&STAGE_INHERENT).expect("valid stage data").expect("missing author stage"))]
        }
        fn check_inherents(block: <Block as BlockT>::LazyBlock, data: InherentData) -> CheckInherentsResult {
            let expected = data.get_data::<Stage>(&STAGE_INHERENT).ok().flatten();
            let mut extrinsics = block.extrinsics();
            let actual = extrinsics.next().and_then(Result::ok).and_then(|xt| match (xt.preamble, xt.function) {
                (Preamble::Bare(5), RuntimeCall::SiltTransactions(transactions::Call::begin { stage })) => Some(stage),
                _ => None,
            });
            let duplicate_or_malformed = extrinsics.any(|result| !matches!(result, Ok(xt) if matches!(xt.function, RuntimeCall::SiltTransactions(transactions::Call::submit { .. }))));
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
    impl self::SiltApi<Block> for Runtime {
        fn consensus_state() -> ConsensusState { consensus_state() }
        fn account_nonce(account: Account) -> u64 { NextNonce::<Runtime>::get(account) }
        fn holder_query(query: holder::Query) -> holder::Answer { holder::execute(query) }
    }
}

#[cfg(test)]
mod tests;
