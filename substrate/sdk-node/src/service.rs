use crate::Block;
use crate::{
    consensus::{ImportVerifier, LaunchAnchor},
    finality, mining,
};
use sc_consensus::import_queue::{BasicQueue, ImportQueue};
use sc_network::{Litep2pNetworkBackend, NetworkBackend};
use sc_service::{Configuration, Error, TaskManager};
use silt_runtime::sdk::RuntimeApi;
use sp_blockchain::HeaderBackend;
use sp_core::H256;
use std::{path::Path, sync::Arc};

pub type Client = sc_service::TFullClient<
    Block,
    RuntimeApi,
    sc_executor::WasmExecutor<sp_io::SubstrateHostFunctions>,
>;
pub type Pool = sc_transaction_pool::TransactionPoolHandle<Block>;

pub fn run(
    config: Configuration,
    mine_to: Option<[u8; 32]>,
    mine_until: Option<u32>,
    anchor: Option<LaunchAnchor>,
    validator_key: Option<&Path>,
) -> Result<TaskManager, Error> {
    if config.rpc.addr.iter().flatten().any(|endpoint| !endpoint.listen_addr.ip().is_loopback()) {
        return Err(Error::Other("Silt RPC listeners must use loopback. Expose the authenticated RPC gateway.".into()));
    }
    if config.prometheus_config.as_ref().is_some_and(|metrics| !metrics.port.ip().is_loopback()) {
        return Err(Error::Other("Silt metrics listeners must use loopback.".into()));
    }
    let network = &config.network;
    let peers = network.boot_nodes.iter().chain(&network.default_peers_set.reserved_nodes);
    for address in network.listen_addresses.iter().chain(&network.public_addresses)
        .chain(peers.map(|peer| &peer.multiaddr))
    {
        use sc_network::multiaddr::Protocol;
        let mut parts = address.iter();
        let host = matches!(parts.next(), Some(Protocol::Ip4(_) | Protocol::Ip6(_) |
            Protocol::Dns(_) | Protocol::Dns4(_) | Protocol::Dns6(_)));
        if !host || !matches!(parts.next(), Some(Protocol::Tcp(_))) || parts.next().is_some() {
            return Err(Error::Other(format!("Silt peer address {address} must use native TCP with post-quantum TLS")));
        }
    }
    if !matches!(config.network.sync_mode, sc_network::config::SyncMode::Full) {
        return Err(Error::Other(
            "Silt requires full block-by-block synchronization".into(),
        ));
    }
    let executor = sc_service::new_wasm_executor::<sp_io::SubstrateHostFunctions>(&config.executor);
    let (client, backend, keystore, mut tasks) =
        sc_service::new_full_parts::<Block, RuntimeApi, _>(&config, None, executor, vec![])?;
    let client = Arc::new(client);
    let verifier =
        ImportVerifier::new(client.clone(), backend.clone(), anchor).map_err(Error::Other)?;
    let pool = sc_transaction_pool::Builder::new(
        tasks.spawn_essential_handle(),
        client.clone(),
        config.role.is_authority().into(),
    )
    .with_options(config.transaction_pool.clone())
    .with_prometheus(config.prometheus_registry())
    .build();
    #[cfg(feature = "steward-wire")]
    let pool: Arc<Pool> = Arc::new(crate::release_pool::ReleasePool {
        inner: pool,
        api: sc_transaction_pool::FullChainApi::new(
            client.clone(), None, &tasks.spawn_essential_handle(),
        ),
    });
    let queue = BasicQueue::new(
        verifier.clone(),
        Box::new(verifier.clone()),
        Some(Box::new(verifier.clone())),
        &tasks.spawn_essential_handle(),
        config.prometheus_registry(),
    );
    let miner_queue = queue.service();
    let voter_queue = queue.service();
    let mut net_config = sc_network::config::FullNetworkConfiguration::<
        Block,
        H256,
        Litep2pNetworkBackend,
    >::new(&config.network, config.prometheus_registry().cloned());
    let (protocol, compact_protocol, receiver) = finality::protocol(&mut net_config, client.info().genesis_hash);
    let metrics =
        <Litep2pNetworkBackend as NetworkBackend<Block, H256>>::register_notification_metrics(
            config.prometheus_registry(),
        );
    let (network, system_rpc_tx, tx_handler_controller, sync_service, _) =
        sc_service::build_network(sc_service::BuildNetworkParams {
            config: &config,
            net_config,
            client: client.clone(),
            transaction_pool: pool.clone(),
            spawn_handle: tasks.spawn_handle(),
            spawn_essential_handle: tasks.spawn_essential_handle(),
            import_queue: queue,
            block_announce_validator_builder: None,
            warp_sync_config: None,
            block_relay: None,
            metrics,
            gap_sync_body_policy: None,
        })?;
    let journal = config
        .base_path
        .config_dir(config.chain_spec.id())
        .join("silt-votes");
    finality::start(
        &tasks,
        finality::Tasks {
            verifier: verifier.clone(),
            pool: pool.clone(),
            network: network.clone(),
            sync: sync_service.clone(),
            max_blocks_per_request: config.network.max_blocks_per_request,
            protocol,
            compact_protocol,
            receiver,
            imports: voter_queue,
        },
        validator_key,
        &journal,
    )
    .map_err(Error::Other)?;
    sc_service::spawn_tasks(sc_service::SpawnTasksParams {
        network: Arc::new(network),
        client: client.clone(),
        keystore: keystore.keystore(),
        task_manager: &mut tasks,
        transaction_pool: pool.clone(),
        backend,
        rpc_builder: Box::new(move |_| {
            let mut rpc = jsonrpsee::RpcModule::new(());
            let v = verifier.clone();
            rpc.register_method("silt_electionManifest", move |_, _, _| -> Result<_, jsonrpsee::types::ErrorObjectOwned> {
                let info = v.client.info();
                let manifest = || -> Result<serde_json::Value, String> {
                    let state = v.state(info.best_hash)?;
                    let Some(height) = state.first_election else { return Ok(serde_json::Value::Null); };
                    let hash = v.ancestor(info.best_hash, height)?;
                    Ok(serde_json::json!({"genesis":info.genesis_hash, "height":height, "hash":hash, "committee":v.state(hash)?.committee}))
                };
                manifest().map_err(|e| jsonrpsee::types::ErrorObjectOwned::owned(-32000, e, None::<bool>))
            }).map_err(|e| Error::Other(e.to_string()))?;
            Ok(rpc)
        }),
        system_rpc_tx,
        tx_handler_controller,
        sync_service,
        config,
        telemetry: None,
        tracing_execute_block: None,
    })?;
    if let Some(account) = mine_to {
        tasks.spawn_essential_handle().spawn_blocking(
            "silt-mining",
            Some("block-authoring"),
            mining::run(client, pool, miner_queue, account, mine_until),
        );
    }
    Ok(tasks)
}
