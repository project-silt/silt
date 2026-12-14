//! Service and ServiceFactory implementation: a Silt node with Silt slots (block production)
//! and Silt finality (`sc-silt-finality`).

use crate::consensus::silt_slots::{SiltSlotWorker, SiltVerifier, SlotProvider};
use futures::{FutureExt, StreamExt as _, channel::mpsc};
use node_subtensor_runtime::{RuntimeApi, opaque::Block};
use sc_client_api::{Backend as BackendT, BlockBackend, HeaderBackend};
use sc_consensus::{BasicQueue, BoxBlockImport};
use sc_consensus_slots::SlotProportion;
use sc_network::config::SyncMode;
use sc_service::{Configuration, PartialComponents, TaskManager, error::Error as ServiceError};
use sc_silt_finality::{
    ClientChain, SeatKeystore, SiltBlockImport, VoteJournal,
    environment::{Doppelganger, Shared},
    gossip::{GossipNetwork, GossipValidator},
    metrics::Metrics,
};
use sc_telemetry::{Telemetry, TelemetryWorker, log};
use sc_transaction_pool::TransactionPoolHandle;
use sc_transaction_pool_api::OffchainTransactionPoolFactory;
use sc_transaction_pool_api::TransactionPool as _;
use sp_api::ProvideRuntimeApi;
use sp_core::H256;
use sp_runtime::traits::Block as BlockT;
use sp_silt_consensus::{FinalityCertificate, SiltConsensusApi};
use stc_shield::{self, MemoryShieldKeystore};
use std::path::PathBuf;

/// Silt finality gossip slots for non-reserved peers (reserved peers come on top). Enough for
/// RPC nodes, explorers and exchanges to follow finality without unbounded fan-out.
const FINALITY_IN_PEERS: u32 = 25;
const FINALITY_OUT_PEERS: u32 = 15;

/// Silt (G1): share of the 3 s slot the block builder may spend filling a block (~1 s), leaving
/// the rest of the slot for import and gossip on other nodes.
const BLOCK_PROPOSAL_SLOT_PORTION: f32 = 1.0 / 3.0;

/// Silt (G1): largest block this node builds, 3 MiB of normal transactions plus 64 KiB for the
/// header and inherents (3,211,264 bytes). Builder-only: import still accepts anything up to the
/// runtime's `BlockLength`.
///
/// The builder skips any extrinsic that does not fit, so the cap must stay above:
/// - the largest extrinsic the runtime accepts into the pool (normal-class max length, 3 MiB
///   from rc14). A valid transaction larger than the cap would never be included and would sit
///   in the pool forever, holding its account's later nonces;
/// - the steward runtime-upgrade extrinsic (multisig -> sudo -> `set_code`, 2,309,238-2,310,375
///   bytes for the rc13 wasm), or runtime upgrades would be impossible.
const BLOCK_SIZE_LIMIT: usize = 3 * 1024 * 1024 + 64 * 1024;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{sync::Arc, time::Duration};
use stp_shield::ShieldKeystorePtr;
use substrate_prometheus_endpoint::Registry;

use crate::cli::Sealing;
use crate::client::{FullBackend, FullClient, HostFunctions, RuntimeExecutor};

const LOG_TARGET: &str = "node-service";

pub type FullSelectChain = sc_consensus::LongestChain<FullBackend, Block>;
/// Silt chain access over the full client.
pub type FullChain = ClientChain<Block, FullBackend, FullClient>;
/// The block import: the client wrapped by Silt finality (justification import).
pub type FullBlockImport = SiltBlockImport<Block, FullBackend, FullClient, Arc<FullClient>>;

/// Silt node options from the command line.
#[derive(Clone, Debug, Default)]
pub struct SiltOptions {
    pub seat_keystore_path: Option<PathBuf>,
    pub voter: bool,
    pub skip_doppelganger: bool,
    /// `--first-use-of-key=i-have-fenced-the-primary` (silt/NPOS.md 6.3).
    pub first_use_of_key: bool,
    /// `--pq-peer-pin` and the per-IP handshake cap (silt/PQNET-N1.md).
    pub pq: crate::pqnet::PqOptions,
}

/// Consensus parts shared by the import queue, the slot worker and Silt finality.
pub struct SiltParts {
    pub chain: Arc<FullChain>,
    pub block_import: FullBlockImport,
    pub keystore: Arc<SeatKeystore>,
    pub doppelganger: Arc<Doppelganger>,
    pub slot_duration_ms: u64,
    pub round_period_ms: u64,
    pub genesis: H256,
}

fn slot_now(slot_ms: u64) -> SlotProvider {
    SlotProvider::from_timestamp(sp_timestamp::Timestamp::current(), slot_ms)
}

#[allow(clippy::expect_used, clippy::type_complexity)]
/// A real network: a live spec, an id naming mainnet, testnet or the v1 chain, or a genesis
/// migrated from Silt v1 (it holds the predecessor record, which the chain type and id cannot
/// fake away). Dev keys and the no-watermark build are refused there (R-M3, C-L4).
pub fn is_real_network(spec: &dyn sc_service::ChainSpec) -> bool {
    let local = matches!(spec.chain_type(), sc_service::ChainType::Local | sc_service::ChainType::Development);
    let id = spec.id();
    let named = ["mainnet", "testnet", "silt-pq"].iter().any(|n| id.contains(n));
    !local
        || named
        || spec
            .as_storage_builder()
            .build_storage()
            .map_or(true, |s| s.top.contains_key(pallet_silt_seats::PREDECESSOR_KEY))
}

/// The fewest compiled runtimes the node keeps cached (`--runtime-cache-size` raises it).
pub const MIN_RUNTIME_CACHE_SIZE: u8 = 8;

pub fn new_partial(
    config: &Configuration,
    options: Option<&SiltOptions>,
) -> Result<
    PartialComponents<
        FullClient,
        FullBackend,
        FullSelectChain,
        BasicQueue<Block>,
        TransactionPoolHandle<Block, FullClient>,
        (Option<Telemetry>, SiltParts),
    >,
    ServiceError,
> {
    let telemetry = config
        .telemetry_endpoints
        .clone()
        .filter(|x| !x.is_empty())
        .map(|endpoints| -> Result<_, sc_telemetry::Error> {
            let worker = TelemetryWorker::new(16)?;
            let telemetry = worker.handle().new_telemetry(endpoints);
            Ok((worker, telemetry))
        })
        .transpose()?;

    // Silt: keep at least `MIN_RUNTIME_CACHE_SIZE` compiled runtimes (upstream default 2). An
    // archive or RPC node re-executing across several runtime upgrades otherwise recompiles the
    // wasm over and over (testnet archive at #10,246: 740% CPU, "Ran out of free WASM
    // instances"; with 8 it passed at 6%).
    let mut executor_config = config.executor.clone();
    executor_config.runtime_cache_size = executor_config.runtime_cache_size.max(MIN_RUNTIME_CACHE_SIZE);
    let executor = sc_service::new_wasm_executor::<HostFunctions>(&executor_config);
    let (client, backend, keystore_container, task_manager) =
        sc_service::new_full_parts::<Block, RuntimeApi, RuntimeExecutor>(
            config,
            telemetry.as_ref().map(|(_, telemetry)| telemetry.handle()),
            executor,
        )?;
    let client = Arc::new(client);

    let telemetry = telemetry.map(|(worker, telemetry)| {
        task_manager
            .spawn_handle()
            .spawn("telemetry", None, worker.run());
        telemetry
    });

    let select_chain = sc_consensus::LongestChain::new(backend.clone());

    let transaction_pool = Arc::from(
        sc_transaction_pool::Builder::new(
            task_manager.spawn_essential_handle(),
            client.clone(),
            config.role.is_authority().into(),
        )
        .with_options(config.transaction_pool.clone())
        .with_prometheus(config.prometheus_registry())
        .build(),
    );

    // Seat keys: the keystore directory (or memory for chain operations), plus the dev seed
    // of `--dev`/`--one` etc. (test keys only).
    sc_silt_finality::watermark::set_first_use(options.is_some_and(|o| o.first_use_of_key));
    let keystore = match options {
        Some(o) => {
            let dir = o
                .seat_keystore_path
                .clone()
                .unwrap_or_else(|| config.data_path.join("seat-keys"));
            Arc::new(SeatKeystore::open(&dir).map_err(ServiceError::Other)?)
        }
        None => Arc::new(SeatKeystore::in_memory()),
    };
    // R-M3: public dev seat keys (`--alice`, `--one`, `seat-key insert-dev`) never run on a
    // real chain: anyone can recompute their seeds and sign as that seat.
    if options.is_some() && is_real_network(&*config.chain_spec) {
        if config.dev_key_seed.is_some() {
            return Err(ServiceError::Other(format!(
                "dev seat keys (--alice, --one, ...) are refused on chain {}",
                config.chain_spec.id()
            )));
        }
        if let Some(kh) = keystore.key_hashes().into_iter().find(sp_silt_consensus::dev_keys::is_dev_seat_key) {
            return Err(ServiceError::Other(format!(
                "the seat keystore holds the public dev key {kh:?}; it is refused on chain {}",
                config.chain_spec.id()
            )));
        }
    }
    if let (Some(_), Some(seed)) = (options, config.dev_key_seed.as_ref()) {
        let kh = keystore
            .insert_unused_seed(sp_silt_consensus::dev_seed(seed))
            .map_err(ServiceError::Other)?;
        log::info!(target: LOG_TARGET, "🔑 Dev seat key {seed} loaded ({})", sc_silt_finality::keystore::short(&kh));
    }

    let genesis = client.info().genesis_hash;
    // Read at the best block: a restarted node with a pruned database no longer has the
    // genesis state (these values never change after genesis).
    let at = client.info().best_hash;
    let api = client.runtime_api();
    let slot_duration_ms = api
        .slot_duration(at)
        .map_err(|e| ServiceError::Other(format!("SiltConsensusApi missing in the runtime: {e}")))?;
    let round_period_ms = api
        .finality_config(at)
        .map(|c| c.round_period_ms)
        .unwrap_or(30_000);
    let doppelganger_window = Duration::from_millis(
        2u64.saturating_mul(slot_duration_ms)
            .saturating_add(2u64.saturating_mul(round_period_ms)),
    );
    let doppelganger = Arc::new(Doppelganger::new(
        doppelganger_window,
        options.is_none_or(|o| o.skip_doppelganger),
    ));

    let pool_factory = OffchainTransactionPoolFactory::new(transaction_pool.clone());
    let chain = Arc::new(ClientChain::new(client.clone(), Some(pool_factory.clone())));
    let block_import = SiltBlockImport::new(client.clone(), chain.clone());

    let import_queue = {
        let verifier = SiltVerifier {
            client: client.clone(),
            create_inherent_data_providers: move |_, ()| async move { Ok((slot_now(slot_duration_ms),)) },
            genesis,
            pool: Some(pool_factory),
            keystore: keystore.clone(),
            doppelganger: doppelganger.clone(),
            started_slot: u64::from(slot_now(slot_duration_ms).0),
        };
        BasicQueue::new(
            verifier,
            Box::new(block_import.clone()),
            Some(Box::new(block_import.clone())),
            &task_manager.spawn_essential_handle(),
            config.prometheus_registry(),
        )
    };

    Ok(PartialComponents {
        client,
        backend,
        keystore_container,
        task_manager,
        select_chain,
        import_queue,
        transaction_pool,
        other: (
            telemetry,
            SiltParts {
                chain,
                block_import,
                keystore,
                doppelganger,
                slot_duration_ms,
                round_period_ms,
                genesis,
            },
        ),
    })
}

/// The finality certificate to put in the next block's `note_finality` inherent, if one is
/// due: every `cert_note_interval` blocks, or at once when it proves a pending committee
/// change.
pub fn cert_to_note(client: &FullClient, shared: &Shared, parent: H256) -> Option<FinalityCertificate> {
    let cert = shared.state.lock().latest_cert.clone()?;
    let api = client.runtime_api();
    let st = api.finality_state(parent).ok()?;
    let interval = api.finality_config(parent).ok()?.cert_note_interval.max(1);
    let last = st.last_noted.0;
    if cert.target_number <= last {
        return None;
    }
    let closes_change = st.pending_change.is_some_and(|(_, b)| b > last && b <= cert.target_number);
    (closes_change || cert.target_number >= last.saturating_add(interval)).then_some(cert)
}

/// Builds a new service for a full client.
#[allow(clippy::expect_used)]
pub async fn new_full<NB>(
    config: Configuration,
    sealing: Option<Sealing>,
    options: SiltOptions,
) -> Result<TaskManager, ServiceError>
where
    NB: sc_network::NetworkBackend<Block, <Block as BlockT>::Hash>,
{
    match config.network.sync_mode {
        SyncMode::Full => {}
        SyncMode::Warp => {
            return Err(ServiceError::Other(
                "warp sync is not supported by Silt finality yet (phase 3); use --sync full".into(),
            ));
        }
        other => {
            log::error!("Supported sync mode: full. Provided: {other:?}");
            return Err(ServiceError::Other("Unsupported sync mode".to_string()));
        }
    }

    // Silt N1: litep2p only, TCP only (silt/PQNET-N1.md).
    crate::pqnet::check_network_config(&config).map_err(ServiceError::Other)?;

    let PartialComponents {
        client,
        backend,
        mut task_manager,
        import_queue,
        keystore_container,
        select_chain,
        transaction_pool,
        other: (mut telemetry, silt),
    } = new_partial(&config, Some(&options))?;

    let maybe_registry = config.prometheus_config.as_ref().map(|cfg| &cfg.registry);
    let mut net_config = sc_network::config::FullNetworkConfiguration::<_, _, NB>::new(
        &config.network,
        maybe_registry.cloned(),
    );
    let peer_store_handle = net_config.peer_store_handle();
    let metrics = NB::register_notification_metrics(maybe_registry);

    let genesis_hash = client.block_hash(0u32)?.expect("Genesis block exists; qed");
    let finality_trusted: Vec<_> =
        config.network.default_peers_set.reserved_nodes.iter().map(|r| r.peer_id).collect();
    let finality_protocol = sc_silt_finality::protocol_name(&genesis_hash);
    let (finality_protocol_config, finality_notification_service) = NB::notification_config(
        finality_protocol.clone().into(),
        Vec::new(),
        sc_silt_finality::MAX_NOTIFICATION_SIZE,
        None,
        // Silt (Dec 10, W6): any connected peer may join, in bounded slots, so every full node
        // (RPC, explorer, exchange) receives commits and follows finality. It used to be
        // reserved-only (in/out 0, Deny): a full node reached by --bootnodes never finalized.
        // Reserved peers keep their own slots and are trusted by the gossip validator; others
        // are rate-limited there and get commits but not votes (client/silt-finality gossip.rs).
        sc_network::config::SetConfig {
            in_peers: FINALITY_IN_PEERS,
            out_peers: FINALITY_OUT_PEERS,
            reserved_nodes: config.network.default_peers_set.reserved_nodes.clone(),
            non_reserved_mode: config.network.default_peers_set.non_reserved_mode.clone(),
        },
        metrics.clone(),
        peer_store_handle,
    );
    if sealing.is_none() {
        net_config.add_notification_protocol(finality_protocol_config);
    }

    // Silt N1: install the post-quantum link setting before the network starts.
    let pq_config = crate::pqnet::install(&config, genesis_hash.0, &options.pq)
        .map_err(ServiceError::Other)?;

    let (network, system_rpc_tx, tx_handler_controller, sync_service) =
        sc_service::build_network(sc_service::BuildNetworkParams {
            config: &config,
            net_config,
            client: client.clone(),
            transaction_pool: transaction_pool.clone(),
            spawn_handle: task_manager.spawn_handle(),
            import_queue,
            block_announce_validator_builder: None,
            warp_sync_config: None,
            block_relay: None,
            metrics,
        })?;

    // Fail closed: never run with stock Noise only because the setting didn't reach litep2p.
    crate::pqnet::ensure_active().map_err(ServiceError::Other)?;
    task_manager.spawn_handle().spawn(
        "silt-pqnet-metrics",
        None,
        crate::pqnet::run_metrics(pq_config, config.prometheus_registry().cloned()),
    );

    if config.offchain_worker.enabled && config.role.is_authority() {
        let public_keys = keystore_container
            .keystore()
            .sr25519_public_keys(pallet_drand::KEY_TYPE);

        if public_keys.is_empty() {
            match sp_keystore::Keystore::sr25519_generate_new(
                &*keystore_container.keystore(),
                pallet_drand::KEY_TYPE,
                None,
            ) {
                Ok(_) => {
                    log::debug!("Offchain worker key generated");
                }
                Err(e) => {
                    log::error!("Failed to create SR25519 key for offchain worker: {e:?}");
                }
            }
        } else {
            log::debug!("Offchain worker key already exists");
        }

        task_manager.spawn_essential_handle().spawn(
            "offchain-workers-runner",
            None,
            sc_offchain::OffchainWorkers::new(sc_offchain::OffchainWorkerOptions {
                runtime_api_provider: client.clone(),
                is_validator: config.role.is_authority(),
                keystore: Some(keystore_container.keystore()),
                offchain_db: backend.offchain_storage(),
                transaction_pool: Some(OffchainTransactionPoolFactory::new(
                    transaction_pool.clone(),
                )),
                network_provider: Arc::new(network.clone()),
                enable_http_requests: true,
                custom_extensions: |_| vec![],
            })?
            .run(client.clone(), task_manager.spawn_handle())
            .boxed(),
        );
    }

    let role = config.role;
    let force_authoring = config.force_authoring;
    let prometheus_registry = config.prometheus_registry().cloned();

    // Silt finality state shared by the voters, the RPC and the slot worker's inherent.
    let finality_metrics = Metrics::new(prometheus_registry.as_ref())
        .map_err(|e| ServiceError::Other(format!("prometheus: {e}")))?;
    let journal = Arc::new(VoteJournal::new(Some(config.data_path.join("silt-votes"))));
    let shared = Arc::new(Shared::new(
        genesis_hash,
        Duration::from_millis(silt.round_period_ms),
        finality_metrics,
        journal,
        silt.doppelganger.clone(),
    ));
    if let Some(cert) = silt.chain.load_latest() {
        shared.state.lock().latest_cert = Some(cert);
    }

    // Channel for the rpc handler to communicate with the authorship task.
    let (command_sink, commands_stream) = mpsc::channel(1000);

    let rpc_builder = {
        let client = client.clone();
        let pool = transaction_pool.clone();
        let silt_rpc: jsonrpsee::Methods = {
            use sc_silt_finality::rpc::{SiltConsensusRpcImpl, SiltConsensusRpcServer};
            SiltConsensusRpcImpl::new(silt.chain.clone(), shared.clone(), silt.keystore.clone())
                .into_rpc()
                .into()
        };
        let rpc_methods = vec![silt_rpc];
        Box::new(move |_subscription_task_executor| {
            let deps = crate::rpc::FullDeps {
                client: client.clone(),
                pool: pool.clone(),
                command_sink: if sealing.is_some() {
                    Some(command_sink.clone())
                } else {
                    None
                },
            };
            crate::rpc::create_full(deps, rpc_methods.as_slice()).map_err(Into::into)
        })
    };

    let _rpc_handlers = sc_service::spawn_tasks(sc_service::SpawnTasksParams {
        config,
        client: client.clone(),
        backend: backend.clone(),
        task_manager: &mut task_manager,
        keystore: keystore_container.keystore(),
        transaction_pool: transaction_pool.clone(),
        rpc_builder,
        network: network.clone(),
        system_rpc_tx,
        tx_handler_controller,
        sync_service: sync_service.clone(),
        telemetry: telemetry.as_mut(),
    })?;

    if let Some(sealing) = sealing {
        if role.is_authority() {
            // manual-seal authorship — use a fixed keystore so the single-validator dev
            // node doesn't drift: MemoryShieldKeystore rolls on every own-block import
            // (every block in single-validator mode), advancing current_dec_key() 2 pairs
            // ahead of PendingKey on-chain. DevShieldKeystore avoids this by keeping the
            // same keypair for both next_enc_key() and current_dec_key().
            let dev_shield_keystore: stp_shield::ShieldKeystorePtr =
                Arc::new(crate::dev_keystore::DevShieldKeystore::new());
            run_manual_seal_authorship(
                sealing,
                client,
                transaction_pool,
                select_chain.clone(),
                Box::new(silt.block_import),
                &task_manager,
                prometheus_registry.as_ref(),
                telemetry.as_ref(),
                commands_stream,
                dev_shield_keystore,
            )?;
            log::info!("Manual Seal Ready");
        }
        return Ok(task_manager);
    }

    if role.is_authority() {
        let shield_keystore = Arc::new(MemoryShieldKeystore::new());

        stc_shield::spawn_key_rotation_on_own_import(
            &task_manager.spawn_handle(),
            client.clone(),
            shield_keystore.clone(),
        );

        let mut proposer_factory = sc_basic_authorship::ProposerFactory::new(
            task_manager.spawn_handle(),
            client.clone(),
            transaction_pool.clone(),
            prometheus_registry.as_ref(),
            telemetry.as_ref().map(|x| x.handle()),
            shield_keystore.clone(),
        );
        proposer_factory.set_default_block_size_limit(BLOCK_SIZE_LIMIT);

        let slot_ms = silt.slot_duration_ms;
        let cidp_client = client.clone();
        let cidp_shared = shared.clone();
        let create_inherent_data_providers = move |parent: H256, ()| {
            let keystore = shield_keystore.clone();
            let cert = cert_to_note(&cidp_client, &cidp_shared, parent);
            async move {
                let timestamp = sp_timestamp::InherentDataProvider::from_system_time();
                let slot = SlotProvider::from_timestamp(*timestamp, slot_ms);
                Ok((
                    slot,
                    timestamp,
                    stc_shield::InherentDataProvider::new(keystore),
                    sp_silt_consensus::InherentDataProvider(cert),
                ))
            }
        };

        // Silt: no authoring backoff. Blocks continue at full rate while finality stalls
        // (DESIGN.md "Consensus"); see PHASE3.md "Deviations".
        let worker = SiltSlotWorker {
            client: client.clone(),
            block_import: silt.block_import.clone(),
            env: proposer_factory,
            sync_oracle: sync_service.clone(),
            justification_sync_link: sync_service.clone(),
            keystore: silt.keystore.clone(),
            doppelganger: silt.doppelganger.clone(),
            genesis: silt.genesis,
            force_authoring,
            block_proposal_slot_portion: SlotProportion::new(BLOCK_PROPOSAL_SLOT_PORTION),
            _p: std::marker::PhantomData,
        };
        let slots = sc_consensus_slots::start_slot_worker(
            sp_consensus_slots::SlotDuration::from_millis(slot_ms),
            select_chain.clone(),
            sc_consensus_slots::SimpleSlotWorkerToSlotWorker(worker),
            sync_service.clone(),
            create_inherent_data_providers,
        );
        task_manager
            .spawn_essential_handle()
            .spawn_blocking("silt-slots", Some("block-authoring"), slots);
    }

    // Silt finality: voters for local committee seats, or an observer.
    let (inbound_tx, inbound_rx) = mpsc::unbounded();
    let validator = Arc::new(GossipValidator::new(shared.clone(), inbound_tx));
    validator.set_trusted(finality_trusted);
    // R-M1: the hellos that prove our seats name this network identity.
    validator.set_local_peer(sc_network::NetworkStateInfo::local_peer_id(&*network));
    let engine = sc_network_gossip::GossipEngine::new(
        network.clone(),
        sync_service.clone(),
        finality_notification_service,
        finality_protocol,
        validator.clone(),
        prometheus_registry.as_ref(),
    );
    let net = Arc::new(GossipNetwork::new(
        Arc::new(parking_lot::Mutex::new(engine)),
        validator,
        shared.clone(),
    ));
    {
        use sc_network::NetworkSyncForkRequest;
        let sync = sync_service.clone();
        silt.chain.set_fork_request(Box::new(move |hash, number| sync.set_sync_fork_request(Vec::new(), hash, number)));
    }
    let finality = sc_silt_finality::run_finality(sc_silt_finality::FinalityParams {
        chain: silt.chain.clone(),
        net,
        inbound: inbound_rx,
        shared,
        keystore: silt.keystore.clone(),
        voter_enabled: options.voter && role.is_authority(),
        sync: sync_service.clone(),
    });
    task_manager
        .spawn_essential_handle()
        .spawn_blocking("silt-finality", None, finality);
    // A validator that can't sign for its seats says so every minute (keys added after start
    // need a restart: W6, A13 stage L).
    if role.is_authority() {
        task_manager.spawn_handle().spawn(
            "silt-seat-key-watch",
            None,
            sc_silt_finality::worker::watch_seat_keys(silt.chain.client.clone(), silt.keystore.clone()),
        );
    }

    Ok(task_manager)
}

pub async fn build_full(
    config: Configuration,
    sealing: Option<Sealing>,
    options: SiltOptions,
) -> Result<TaskManager, ServiceError> {
    match config.network.network_backend {
        sc_network::config::NetworkBackendType::Libp2p => Err(ServiceError::Other(
            "--network-backend libp2p is refused: Silt node links need the litep2p backend for \
             post-quantum encryption (silt/PQNET-N1.md)"
                .into(),
        )),
        sc_network::config::NetworkBackendType::Litep2p => {
            new_full::<sc_network::Litep2pNetworkBackend>(config, sealing, options).await
        }
    }
}

#[allow(clippy::type_complexity)]
pub fn new_chain_ops(
    config: &mut Configuration,
) -> Result<
    (
        Arc<FullClient>,
        Arc<FullBackend>,
        BasicQueue<Block>,
        TaskManager,
    ),
    ServiceError,
> {
    config.keystore = sc_service::config::KeystoreConfig::InMemory;
    let PartialComponents {
        client,
        backend,
        import_queue,
        task_manager,
        ..
    } = new_partial(config, None)?;
    Ok((client, backend, import_queue, task_manager))
}

type SealStream = std::pin::Pin<
    Box<
        dyn futures::Stream<
                Item = sc_consensus_manual_seal::rpc::EngineCommand<<Block as BlockT>::Hash>,
            > + Send,
    >,
>;

#[allow(clippy::too_many_arguments)]
fn run_manual_seal_authorship(
    sealing: Sealing,
    client: Arc<FullClient>,
    transaction_pool: Arc<TransactionPoolHandle<Block, FullClient>>,
    select_chain: FullSelectChain,
    block_import: BoxBlockImport<Block>,
    task_manager: &TaskManager,
    prometheus_registry: Option<&Registry>,
    telemetry: Option<&Telemetry>,
    commands_stream: mpsc::Receiver<
        sc_consensus_manual_seal::rpc::EngineCommand<<Block as BlockT>::Hash>,
    >,
    shield_keystore: ShieldKeystorePtr,
) -> Result<(), ServiceError> {
    let proposer_factory = sc_basic_authorship::ProposerFactory::new(
        task_manager.spawn_handle(),
        client.clone(),
        transaction_pool.clone(),
        prometheus_registry,
        telemetry.as_ref().map(|x| x.handle()),
        shield_keystore.clone(),
    );

    let timestamp = Arc::new(AtomicU64::new(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u64::MAX as u128) as u64,
    ));

    /// Provide a synthetic timestamp starting after the current wall-clock slot.
    /// Each call advances by one slot, allowing interval sealing to run faster
    /// than real time while remaining ahead of cloned consensus state.
    struct MockTimestampInherentDataProvider {
        timestamp: Arc<AtomicU64>,
    }

    #[async_trait::async_trait]
    impl sp_inherents::InherentDataProvider for MockTimestampInherentDataProvider {
        async fn provide_inherent_data(
            &self,
            inherent_data: &mut sp_inherents::InherentData,
        ) -> Result<(), sp_inherents::Error> {
            let slot_duration = subtensor_runtime_common::time::SLOT_DURATION;
            let timestamp = self
                .timestamp
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                    Some(current.saturating_add(slot_duration))
                })
                .map(|previous| previous.saturating_add(slot_duration))
                .unwrap_or(u64::MAX);
            inherent_data.put_data(sp_timestamp::INHERENT_IDENTIFIER, &timestamp)
        }

        async fn try_handle_error(
            &self,
            _identifier: &sp_inherents::InherentIdentifier,
            _error: &[u8],
        ) -> Option<Result<(), sp_inherents::Error>> {
            // The pallet never reports error.
            None
        }
    }

    let create_inherent_data_providers = move |_, ()| {
        let keystore = shield_keystore.clone();
        let timestamp = timestamp.clone();
        async move {
            Ok((
                MockTimestampInherentDataProvider { timestamp },
                stc_shield::InherentDataProvider::new(keystore),
            ))
        }
    };

    let silt_data_provider = crate::consensus::silt_slots::SiltConsensusDataProvider {
        client: client.clone(),
        slot_duration_ms: subtensor_runtime_common::time::SLOT_DURATION,
        _p: std::marker::PhantomData,
    };

    let seal_stream: SealStream = match sealing {
        Sealing::Manual => Box::pin(commands_stream),
        Sealing::Instant => Box::pin(transaction_pool.import_notification_stream().map(|_| {
            sc_consensus_manual_seal::rpc::EngineCommand::SealNewBlock {
                create_empty: false,
                finalize: false,
                parent_hash: None,
                sender: None,
            }
        })),
        Sealing::Interval(millis) => Box::pin(
            futures::stream::unfold(
                tokio::time::interval(std::time::Duration::from_millis(millis)),
                |mut interval| async move {
                    interval.tick().await;
                    Some(((), interval))
                },
            )
            .map(
                |_| sc_consensus_manual_seal::rpc::EngineCommand::SealNewBlock {
                    create_empty: true,
                    finalize: true,
                    parent_hash: None,
                    sender: None,
                },
            ),
        ),
    };

    let manual_seal =
        sc_consensus_manual_seal::run_manual_seal(sc_consensus_manual_seal::ManualSealParams {
            block_import,
            env: proposer_factory,
            client,
            pool: transaction_pool,
            commands_stream: seal_stream,
            select_chain,
            consensus_data_provider: Some(Box::new(silt_data_provider)),
            create_inherent_data_providers,
        });

    // we spawn the future on a background thread managed by service.
    task_manager
        .spawn_essential_handle()
        .spawn_blocking("manual-seal", None, manual_seal);
    Ok(())
}

#[cfg(test)]
mod g1_tests {
    use super::*;
    use codec::Encode;
    use node_subtensor_runtime::{RuntimeCall, SystemCall};

    /// A steward upgrade carrying a 2.4 MB wasm still fits the 3 MiB builder cap, with room for
    /// the multisig and sudo wrappers, the ML-DSA-65 signature (1,952 B key + 3,309 B
    /// signature) and the block's inherents.
    #[test]
    fn block_size_limit_fits_a_2_4_mb_runtime_upgrade() {
        let set_code = RuntimeCall::System(SystemCall::set_code { code: vec![0u8; 2_400_000] });
        let call_len = set_code.encode().len();
        assert!(call_len >= 2_400_000);
        // Generous: measured steward wrapper + signature overhead is a few KiB.
        let extrinsic_overhead = 64 * 1024;
        let block_overhead = 64 * 1024;
        assert!(call_len + extrinsic_overhead + block_overhead <= BLOCK_SIZE_LIMIT);
    }

    /// Size the builder counts for a block with 2 inherents and one `ext_len`-byte extrinsic:
    /// header plus the encoded extrinsics vector, as `BlockBuilder::estimate_block_size` does.
    fn estimated_block_size(ext_len: usize) -> usize {
        use sp_runtime::{
            generic::{Digest, DigestItem},
            traits::Header as _,
            OpaqueExtrinsic,
        };
        // An extrinsic whose full encoding (compact length prefix included) is `len` bytes.
        let opaque = |len: usize| {
            let prefix = (1..=5)
                .find(|k| codec::Compact((len - k) as u32).encode().len() == *k)
                .expect("a compact prefix length fits");
            let mut encoded = codec::Compact((len - prefix) as u32).encode();
            encoded.extend(vec![0u8; len - prefix]);
            let xt = OpaqueExtrinsic::from_bytes(&encoded).expect("valid opaque extrinsic");
            assert_eq!(xt.encode().len(), len);
            xt
        };
        // Generous header: worst block number and a 4 KiB pre-runtime digest (the slot claim is
        // a few bytes; the seal is added after the size check).
        let header = node_subtensor_runtime::Header::new(
            u32::MAX,
            Default::default(),
            Default::default(),
            Default::default(),
            Digest { logs: vec![DigestItem::PreRuntime(*b"silt", vec![0u8; 4096])] },
        );
        // 2 inherents, 4 KiB each (a real empty block, header included, is ~1.2 KB).
        let extrinsics = vec![opaque(4096), opaque(4096), opaque(ext_len)];
        header.encoded_size() + extrinsics.encoded_size()
    }

    /// Any transaction the rc14 runtime accepts (normal max length 3 MiB) fits in a block with a
    /// header and 2 inherents, so the builder can always include it.
    #[test]
    fn block_size_limit_fits_the_largest_normal_extrinsic() {
        let size = estimated_block_size(3_145_000);
        assert!(size <= BLOCK_SIZE_LIMIT, "{size} > cap {BLOCK_SIZE_LIMIT}");
        let size = estimated_block_size(3 * 1024 * 1024);
        assert!(size <= BLOCK_SIZE_LIMIT, "{size} > cap {BLOCK_SIZE_LIMIT}");
        assert_eq!(BLOCK_SIZE_LIMIT, 3_211_264);
    }

    #[test]
    fn block_proposal_is_a_third_of_the_slot() {
        let slot = Duration::from_millis(3000); // mainnet slot (fast-runtime uses 250 ms)
        let build = slot.mul_f32(SlotProportion::new(BLOCK_PROPOSAL_SLOT_PORTION).get());
        assert!(build >= Duration::from_millis(990) && build <= Duration::from_millis(1010));
    }
}
